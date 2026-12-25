use std::path::PathBuf;

use super::{App, Overlay};
use crate::files::Movement;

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
    pub text: String,
    pub focus: Focus,
    pub phase: Phase,
}

impl Dialog {
    pub fn new(text: String) -> Self {
        Self {
            text,
            focus: Focus::Browse,
            phase: Phase::Idle,
        }
    }
}

impl App {
    pub fn open_bank(&mut self) {
        if matches!(self.overlay, Overlay::Bank(_)) {
            let pending = (self.pending_entry, self.waiting_bank);
            self.cancel_bank();
            (self.pending_entry, self.waiting_bank) = pending;
        }
        let text = self
            .bank
            .as_ref()
            .map_or_else(String::new, |bank| bank.to_string_lossy().into_owned());
        if let Some(browser) = &mut self.browser {
            let library = Some(browser.cwd.clone());
            browser.open_picker(self.bank.clone(), library);
        }
        self.overlay = Overlay::Bank(Dialog::new(text));
    }

    pub fn cancel_bank(&mut self) {
        if let Some(browser) = &mut self.browser {
            browser.close_picker();
        }
        self.bank_validation = None;
        self.clear_restore_bank(true);
        self.waiting_bank = false;
        self.pending_entry = None;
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
        match result {
            Ok(path) => self.select_bank(path),
            Err(error) => {
                let reason = format!("! ERROR SoundFont path: {error}");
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
            dialog.phase = Phase::Error("! ERROR Enter an SF2/SF3 file path".to_owned());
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
            dialog.phase = Phase::Error("! ERROR SoundFont browser unavailable".to_owned());
        }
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
