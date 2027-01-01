use std::{
    cell::Cell,
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
};

use super::{
    Browser, Entry, Movement, matches_query,
    worker::{PickerAction, PickerRequest},
};

/// Describes one kind of file/folder picker: what it accepts and how it is labelled.
/// An empty `exts` list makes it a folder picker.
#[derive(Clone, Copy, Debug)]
pub struct PickerSpec {
    pub title: &'static str,
    pub name: &'static str,
    pub short: &'static str,
    pub input_noun: &'static str,
    pub empty_hint: &'static str,
    pub exts: &'static [&'static str],
    pub system_dirs: bool,
    pub stackable: bool,
}

impl PickerSpec {
    pub const SOUNDFONT: Self = Self {
        title: "SoundFont (.sf2)",
        name: "SoundFont",
        short: "SF2",
        input_noun: "an SF2/SF3 file path",
        empty_hint: "No .sf2 files",
        exts: &["sf2", "sf3"],
        system_dirs: true,
        stackable: true,
    };
    pub const OPL_BANK: Self = Self {
        title: "Custom OPL Bank",
        name: "OPL bank",
        short: "OPL",
        input_noun: "an OPL bank file path",
        empty_hint: "No .wopl/.op2/.ad/.opl/.tmb files",
        exts: &["wopl", "op2", "ad", "opl", "tmb"],
        system_dirs: false,
        stackable: false,
    };
    pub const HVSC_ROOT: Self = Self {
        title: "HVSC Root",
        name: "HVSC root",
        short: "Dir",
        input_noun: "a folder path",
        empty_hint: "No folders",
        exts: &[],
        system_dirs: false,
        stackable: false,
    };
    pub const LIBRARY_FOLDER: Self = Self {
        title: "Library Folder",
        name: "Folder",
        short: "Dir",
        input_noun: "a folder path",
        empty_hint: "No folders",
        exts: &[],
        system_dirs: false,
        stackable: false,
    };

    pub const fn picks_dirs(&self) -> bool {
        self.exts.is_empty()
    }

    pub(super) fn keeps(&self, path: &Path, is_dir: bool) -> bool {
        is_dir || (!self.picks_dirs() && path.is_file() && has_ext(path, self.exts))
    }
}

pub struct Picker {
    pub cwd: PathBuf,
    pub entries: Vec<Entry>,
    pub query: String,
    pub filter_active: bool,
    filter_snapshot: Option<String>,
    pub hidden: bool,
    pub loading: bool,
    pub error: Option<io::Error>,
    pub notice: Option<String>,
    pub candidate: Option<(u64, io::Result<PathBuf>)>,
    selected: Option<PathBuf>,
    pub scroll_offset: Cell<usize>,
    pub page_size: Cell<usize>,
}

impl Picker {
    pub(super) fn new(cwd: PathBuf) -> Self {
        Self {
            cwd,
            entries: Vec::new(),
            query: String::new(),
            filter_active: false,
            filter_snapshot: None,
            hidden: false,
            loading: true,
            error: None,
            notice: None,
            candidate: None,
            selected: None,
            scroll_offset: Cell::new(0),
            page_size: Cell::new(8),
        }
    }

    pub fn visible(&self) -> Vec<&Entry> {
        if self.query.is_empty() {
            return self.entries.iter().collect();
        }
        self.entries
            .iter()
            .filter(|entry| entry.parent || matches_query(&entry.name, &self.query))
            .collect()
    }

    pub fn counts(&self) -> (usize, usize) {
        let total = self.entries.iter().filter(|e| !e.parent).count();
        if self.query.is_empty() {
            return (total, total);
        }
        let matched = self.visible().into_iter().filter(|e| !e.parent).count();
        (matched, total)
    }

    pub fn selected(&self) -> Option<&Entry> {
        self.visible()
            .into_iter()
            .find(|entry| Some(&entry.path) == self.selected.as_ref())
    }

    pub fn select_visible(&mut self, index: usize) -> bool {
        let Some(path) = self.visible().get(index).map(|entry| entry.path.clone()) else {
            return false;
        };
        self.selected = Some(path);
        true
    }

    pub fn start_filter(&mut self) {
        if !self.filter_active {
            self.filter_snapshot = Some(self.query.clone());
            self.filter_active = true;
        }
    }

    pub fn commit_filter(&mut self) {
        self.filter_snapshot = None;
        self.filter_active = false;
    }

    pub fn cancel_filter(&mut self) {
        let prev = self.filter_snapshot.take().unwrap_or_default();
        self.filter_active = false;
        self.search(prev);
    }

    pub fn clear_filter(&mut self) {
        self.filter_snapshot = None;
        self.filter_active = false;
        self.search(String::new());
    }

    pub fn search(&mut self, query: String) {
        self.query = query;
        if self.selected().is_none_or(|entry| entry.parent) {
            self.selected = self
                .visible()
                .into_iter()
                .find(|entry| !entry.parent)
                .or_else(|| self.visible().first().copied())
                .map(|entry| entry.path.clone());
        }
    }

    pub fn move_selection(&mut self, movement: Movement) {
        let visible = self.visible();
        if visible.is_empty() {
            self.selected = None;
            return;
        }
        let current = visible
            .iter()
            .position(|entry| Some(&entry.path) == self.selected.as_ref())
            .unwrap_or(0);
        let page = self.page_size.get().max(1);
        let next = movement.apply(current, visible.len(), page);
        self.selected = Some(visible[next].path.clone());
    }

    pub(super) fn listing(&mut self, result: io::Result<(PathBuf, Vec<Entry>)>) {
        self.loading = false;
        match result {
            Ok((cwd, entries)) => {
                if self.cwd != cwd {
                    self.query.clear();
                    self.filter_active = false;
                    self.filter_snapshot = None;
                }
                self.cwd = cwd;
                self.entries = entries;
                self.selected = self
                    .selected
                    .take()
                    .filter(|path| self.entries.iter().any(|entry| &entry.path == path))
                    .or_else(|| self.entries.first().map(|entry| entry.path.clone()));
                self.error = None;
                self.notice = None;
            }
            Err(error) => {
                if error.kind() == io::ErrorKind::NotFound
                    && (error.to_string() == "No standard SoundFont folder found"
                        || error.to_string() == "No Music folder found")
                {
                    self.notice = Some(error.to_string());
                    self.error = None;
                } else {
                    self.error = Some(error);
                    self.notice = None;
                }
            }
        }
    }
}

impl Browser {
    fn picker_request(&mut self, action: PickerAction) -> u64 {
        self.picker_id = self.picker_id.wrapping_add(1);
        if let Some(picker) = &mut self.picker {
            picker.loading = true;
            picker.error = None;
            picker.notice = None;
            picker.candidate = None;
        }
        self.mailbox.picker(PickerRequest {
            id: self.picker_id,
            action,
        });
        self.picker_id
    }

    pub fn open_picker(
        &mut self,
        spec: PickerSpec,
        accepted: Option<PathBuf>,
        library: Option<PathBuf>,
    ) -> u64 {
        let initial = library
            .clone()
            .filter(|_| spec.picks_dirs())
            .unwrap_or_else(|| self.cwd.clone());
        self.picker = Some(Picker::new(initial));
        self.picker_request(PickerAction::Start {
            accepted,
            library,
            spec,
        })
    }

    pub fn close_picker(&mut self) {
        self.picker_id = self.picker_id.wrapping_add(1);
        self.picker = None;
        self.mailbox.cancel_picker();
    }

    pub fn picker_navigate(&mut self, path: PathBuf) -> Option<u64> {
        self.picker.as_ref()?;
        Some(self.picker_request(PickerAction::Navigate(path)))
    }

    pub fn picker_parent(&mut self) -> Option<u64> {
        let cwd = &self.picker.as_ref()?.cwd;
        let path = if let Some(parent) = cwd.parent() {
            parent.to_path_buf()
        } else if cfg!(windows) && !cwd.as_os_str().is_empty() {
            PathBuf::new()
        } else {
            return None;
        };
        self.picker_navigate(path)
    }

    pub fn picker_home(&mut self) -> Option<u64> {
        self.picker.as_ref()?;
        Some(self.picker_request(PickerAction::Home))
    }

    pub fn picker_system_dir(&mut self) -> Option<u64> {
        let current = self.picker.as_ref()?.cwd.clone();
        Some(self.picker_request(PickerAction::SystemDir { current }))
    }

    pub fn picker_music_dir(&mut self) -> Option<u64> {
        self.picker.as_ref()?;
        Some(self.picker_request(PickerAction::MusicDir))
    }

    pub fn picker_toggle_hidden(&mut self) -> Option<u64> {
        let (current, next_hidden) = {
            let picker = self.picker.as_mut()?;
            picker.hidden = !picker.hidden;
            (picker.cwd.clone(), picker.hidden)
        };
        Some(self.picker_request(PickerAction::ToggleHidden {
            current,
            hidden: next_hidden,
        }))
    }

    pub fn picker_resolve_text(&mut self, text: String) -> Option<u64> {
        let base = self.picker.as_ref()?.cwd.clone();
        Some(self.picker_request(PickerAction::Text { text, base }))
    }

    pub fn picker_select(&mut self) -> Option<u64> {
        let entry = self.picker.as_ref()?.selected()?.clone();
        if entry.directory {
            return self.picker_navigate(entry.path);
        }
        let base = self.picker.as_ref()?.cwd.clone();
        Some(self.picker_request(PickerAction::Pick {
            path: entry.path,
            base,
        }))
    }
}

fn absolute(path: &Path, base: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        base.join(path)
    }
}

fn home_variant(text: &str, home: Option<&Path>) -> Option<PathBuf> {
    #[cfg(unix)]
    let suffix = text.strip_prefix("~/");
    #[cfg(windows)]
    let suffix = text.strip_prefix("~/").or_else(|| text.strip_prefix("~\\"));
    suffix.and_then(|suffix| home.map(|home| home.join(suffix)))
}

fn has_ext(path: &Path, exts: &[&str]) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| exts.iter().any(|want| ext.eq_ignore_ascii_case(want)))
}

fn regular_dir(path: &Path) -> io::Result<PathBuf> {
    if !fs::metadata(path)?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a directory",
        ));
    }
    Ok(path.to_path_buf())
}

fn regular_file(path: &Path, spec: PickerSpec) -> io::Result<PathBuf> {
    if spec.picks_dirs() {
        return regular_dir(path);
    }
    let what = spec.name;
    let ext_ok = has_ext(path, spec.exts);
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() || !ext_ok {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("not a regular {what} file"),
        ));
    }
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
    }
    if !options.open(path)?.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("not a regular {what} file"),
        ));
    }
    Ok(path.to_path_buf())
}

pub(super) fn picked(path: &Path, base: &Path, spec: PickerSpec) -> io::Result<PathBuf> {
    regular_file(&absolute(path, base), spec)
}

pub(super) fn resolve(
    text: &str,
    base: &Path,
    home: Option<&Path>,
    spec: PickerSpec,
) -> io::Result<PathBuf> {
    let trimmed = text.trim();
    let unquoted = trimmed
        .strip_prefix('\'')
        .and_then(|value| value.strip_suffix('\''))
        .or_else(|| {
            trimmed
                .strip_prefix('"')
                .and_then(|value| value.strip_suffix('"'))
        });
    let mut paths = vec![absolute(Path::new(text), base)];
    if trimmed != text {
        paths.push(absolute(Path::new(trimmed), base));
    }
    if let Some(path) = home_variant(trimmed, home) {
        paths.push(path);
    }
    if let Some(unquoted) = unquoted {
        paths.push(absolute(Path::new(unquoted), base));
        if let Some(path) = home_variant(unquoted, home) {
            paths.push(path);
        }
    }
    let mut seen = HashSet::new();
    for path in paths {
        if !seen.insert(path.clone()) {
            continue;
        }
        match regular_file(&path, spec) {
            Ok(path) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("{} path not found", spec.name),
    ))
}
