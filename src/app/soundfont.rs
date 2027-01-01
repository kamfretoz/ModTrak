use std::path::{Path, PathBuf};

use super::{App, Overlay};
use crate::files::{Movement, PickerSpec};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    SoundFont,
    OplBank,
    HvscRoot,
}

impl Kind {
    pub const fn spec(self) -> PickerSpec {
        match self {
            Self::SoundFont => PickerSpec::SOUNDFONT,
            Self::OplBank => PickerSpec::OPL_BANK,
            Self::HvscRoot => PickerSpec::HVSC_ROOT,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Browse,
    Path,
}

#[derive(Debug)]
pub enum Phase {
    Idle,
    Resolving(u64),
    Validating(u64, PathBuf),
    Error(String),
}

#[derive(Debug)]
pub struct Dialog {
    pub kind: Kind,
    pub text: String,
    pub focus: Focus,
    pub phase: Phase,
}

impl Dialog {
    pub fn new(kind: Kind, text: String) -> Self {
        Self {
            kind,
            text,
            focus: Focus::Browse,
            phase: Phase::Idle,
        }
    }
}

impl App {
    pub fn open_bank(&mut self) {
        self.open_picker_dialog(Kind::SoundFont);
    }

    pub fn open_opl_bank_picker(&mut self) {
        self.open_picker_dialog(Kind::OplBank);
    }

    pub fn open_hvsc_root_picker(&mut self) {
        self.open_picker_dialog(Kind::HvscRoot);
    }

    pub fn picker_accepted(&self, kind: Kind) -> Option<&Path> {
        match kind {
            Kind::SoundFont => self.bank.as_deref(),
            Kind::OplBank => self.custom_opl_bank.as_deref(),
            Kind::HvscRoot => self.hvsc_root.as_deref(),
        }
    }

    fn open_picker_dialog(&mut self, kind: Kind) {
        if matches!(self.overlay, Overlay::Bank(_)) {
            let pending = (self.pending_entry, self.waiting_bank);
            self.cancel_bank();
            (self.pending_entry, self.waiting_bank) = pending;
        }
        let accepted = self.picker_accepted(kind).map(Path::to_path_buf);
        let text = accepted
            .as_ref()
            .map_or_else(String::new, |path| path.to_string_lossy().into_owned());
        if let Some(browser) = &mut self.browser {
            let library = Some(browser.cwd.clone());
            browser.open_picker(kind.spec(), accepted, library);
        }
        self.overlay = Overlay::Bank(Dialog::new(kind, text));
    }

    pub fn cancel_bank(&mut self) {
        if let Some(browser) = &mut self.browser {
            browser.close_picker();
        }
        if !matches!(&self.overlay, Overlay::Bank(dialog) if dialog.kind != Kind::SoundFont) {
            self.bank_validation = None;
            self.clear_restore_bank(true);
            self.waiting_bank = false;
            self.pending_entry = None;
        }
        self.overlay = Overlay::None;
    }

    pub fn poll_picker(&mut self) -> bool {
        let Some(browser) = &mut self.browser else {
            return false;
        };
        let Some(picker) = &mut browser.picker else {
            return false;
        };
        let Some((id, result)) = picker.candidate.take() else {
            return false;
        };
        let Overlay::Bank(dialog) = &mut self.overlay else {
            return false;
        };
        if !matches!(dialog.phase, Phase::Resolving(expected) if expected == id) {
            return false;
        }
        let kind = dialog.kind;
        match result {
            Ok(path) => match kind {
                Kind::SoundFont => self.select_bank(path),
                Kind::OplBank => self.apply_opl_bank(path),
                Kind::HvscRoot => self.apply_hvsc_root(path),
            },
            Err(error) => {
                let reason = format!("! ERROR {} path: {error}", kind.spec().name);
                if let Overlay::Bank(dialog) = &mut self.overlay {
                    dialog.phase = Phase::Error(reason.clone());
                }
                self.message = reason;
            }
        }
        true
    }

    pub fn submit_bank_text(&mut self) {
        let Overlay::Bank(dialog) = &mut self.overlay else {
            return;
        };
        if dialog.text.trim().is_empty() {
            dialog.phase = Phase::Error(format!("! ERROR Enter {}", dialog.kind.spec().input_noun));
            return;
        }
        let text = dialog.text.clone();
        self.bank_validation = None;
        if let Some(browser) = &mut self.browser {
            if browser
                .picker
                .as_ref()
                .is_some_and(|picker| picker.loading && picker.entries.is_empty())
            {
                return;
            }
            if let Some(id) = browser.picker_resolve_text(text) {
                dialog.phase = Phase::Resolving(id);
            }
        } else {
            dialog.phase = Phase::Error("! ERROR File browser unavailable".to_owned());
        }
    }

    pub fn submit_bank_current_dir(&mut self) {
        let Some(cwd) = self
            .browser
            .as_ref()
            .and_then(|browser| browser.picker.as_ref())
            .filter(|picker| !picker.loading && !picker.cwd.as_os_str().is_empty())
            .map(|picker| picker.cwd.clone())
        else {
            return;
        };
        self.apply_hvsc_root(cwd);
    }

    fn close_picker_dialog(&mut self) {
        if let Some(browser) = &mut self.browser {
            browser.close_picker();
        }
        self.overlay = Overlay::None;
    }

    fn apply_opl_bank(&mut self, path: PathBuf) {
        self.close_picker_dialog();
        self.message = format!("Custom OPL bank: {}", path.display());
        self.custom_opl_bank = Some(path);
        let _ = self.reload_current_for_engine_change(false);
    }

    fn apply_hvsc_root(&mut self, path: PathBuf) {
        self.close_picker_dialog();
        crate::audio::chip::set_hvsc_root(Some(path.clone()));
        self.message = format!("HVSC root: {}", path.display());
        self.hvsc_root = Some(path);
    }

    pub fn submit_bank_browse(&mut self) {
        let Some(browser) = &mut self.browser else {
            return;
        };
        if browser.picker.as_ref().is_some_and(|picker| picker.loading) {
            return;
        }
        let directory = browser
            .picker
            .as_ref()
            .and_then(|picker| picker.selected())
            .is_some_and(|entry| entry.directory);
        if let Some(id) = browser.picker_select() {
            self.bank_validation = None;
            if directory {
                if let Overlay::Bank(dialog) = &mut self.overlay {
                    dialog.phase = Phase::Idle;
                }
                return;
            }
            if let Overlay::Bank(dialog) = &mut self.overlay {
                dialog.phase = Phase::Resolving(id);
            }
        }
    }

    pub fn move_bank(&mut self, movement: Movement) {
        if let Some(picker) = self
            .browser
            .as_mut()
            .and_then(|browser| browser.picker.as_mut())
            && !picker.loading
        {
            picker.move_selection(movement);
        }
    }
}
