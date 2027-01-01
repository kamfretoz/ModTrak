mod picker;
mod worker;
pub use picker::{Picker, PickerSpec};


use std::{
    cell::Cell,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread::JoinHandle,
};

use crate::audio::midi::score::midi::{MidiTimeline, TimelineError};
use crate::library::import::{Candidate, Mode};
use crate::persistence::{
    self, LoadedQueue, PlaylistListing, Settings, TrackBookmark, TrackLoopRegion,
};
use worker::{
    InitialDirs, Mailbox, PlaylistRequest, Reply, Request, SaveRequest, TrackMetaRequest,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SortOrder {
    #[default]
    NameAsc,
    NameDesc,
    Format,
}

impl SortOrder {
    pub const fn next(self) -> Self {
        match self {
            Self::NameAsc => Self::NameDesc,
            Self::NameDesc => Self::Format,
            Self::Format => Self::NameAsc,
        }
    }

    pub const fn label(self, ascii: bool) -> &'static str {
        match self {
            Self::NameAsc => {
                if ascii {
                    "A-Z"
                } else {
                    "A→Z"
                }
            }
            Self::NameDesc => {
                if ascii {
                    "Z-A"
                } else {
                    "Z→A"
                }
            }
            Self::Format => "FMT",
        }
    }
}

pub fn matches_query(haystack: &str, query: &str) -> bool {
    let mut tokens = query.split_whitespace();
    let Some(first) = tokens.next() else {
        return true;
    };
    let lower = haystack.to_lowercase();
    if !lower.contains(&first.to_lowercase()) {
        return false;
    }
    tokens.all(|token| lower.contains(&token.to_lowercase()))
}

fn sort_entries_slice(entries: &mut [Entry], sort: SortOrder) {
    entries.sort_by(|a, b| {
        b.parent
            .cmp(&a.parent)
            .then_with(|| b.directory.cmp(&a.directory))
            .then_with(|| match sort {
                SortOrder::NameAsc => a
                    .name
                    .to_lowercase()
                    .cmp(&b.name.to_lowercase())
                    .then_with(|| a.name.cmp(&b.name)),
                SortOrder::NameDesc => b
                    .name
                    .to_lowercase()
                    .cmp(&a.name.to_lowercase())
                    .then_with(|| b.name.cmp(&a.name)),
                SortOrder::Format => {
                    if a.directory && b.directory {
                        a.name
                            .to_lowercase()
                            .cmp(&b.name.to_lowercase())
                            .then_with(|| a.name.cmp(&b.name))
                    } else {
                        let ext_a = a
                            .path
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("")
                            .to_lowercase();
                        let ext_b = b
                            .path
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("")
                            .to_lowercase();
                        ext_a
                            .cmp(&ext_b)
                            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                            .then_with(|| a.name.cmp(&b.name))
                    }
                }
            })
    });
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub directory: bool,
    pub parent: bool,
    pub size: Option<u64>,
}

pub type StartupReply = (
    Result<Option<Settings>, String>,
    Result<Option<LoadedQueue>, String>,
    HashMap<PathBuf, (bool, u64)>,
);

pub type TrackMarkersReply = (
    u64,
    PathBuf,
    Vec<TrackBookmark>,
    Vec<TrackLoopRegion>,
    Option<String>,
    Option<String>,
    Option<f32>,
    Option<String>,
);

pub struct Browser {
    mailbox: Arc<Mailbox>,
    replies: Option<Receiver<Reply>>,
    worker: Option<JoinHandle<()>>,
    pub cwd: PathBuf,
    pub entries: Vec<Entry>,
    pub query: String,
    pub filter_active: bool,
    filter_snapshot: Option<String>,
    pub sort: SortOrder,
    pub hidden: bool,
    pub loading: bool,
    pub requested_path: PathBuf,
    pub error: Option<String>,
    pub selected_file: Option<PathBuf>,
    selected: Option<PathBuf>,
    cursor_memory: HashMap<PathBuf, PathBuf>,
    pub(crate) scroll_offset: Cell<usize>,
    pub(crate) center_on_next_draw: Cell<bool>,
    pub(crate) page_size: Cell<usize>,
    request_id: u64,
    picker_id: u64,
    pub picker: Option<Picker>,
    import_id: u64,
    pub import_result: Option<(u64, Result<Vec<Candidate>, String>)>,
    timeline_id: u64,
    pub timeline_result: Option<(u64, PathBuf, Result<MidiTimeline, TimelineError>)>,
    file_info_id: u64,
    pub file_info_result: Option<(
        u64,
        PathBuf,
        Result<crate::audio::InspectedFileInfo, String>,
    )>,
    pub startup: Option<StartupReply>,
    pub saved: Option<(u64, Result<(), String>)>,
    pub playlist_result: Option<(u64, Result<Option<LoadedQueue>, persistence::Error>)>,
    pub playlist_list: Option<(u64, Result<PlaylistListing, String>)>,
    pub playlist_deleted: Option<(u64, String, Result<(), String>)>,
    pub playlist_renamed: Option<(u64, String, String, Result<(), String>)>,
    pub playlist_exported: Option<(u64, PathBuf, Result<(), String>)>,
    pub track_markers: Option<TrackMarkersReply>,
    pub recovered: Option<(bool, Result<(), String>)>,
}

impl Browser {
    pub fn new(cwd: PathBuf) -> std::io::Result<Self> {
        let process = std::env::current_dir()?;
        let cwd = if cwd.is_absolute() {
            cwd
        } else {
            process.join(cwd)
        };
        let mailbox = Mailbox::new();
        let (sender, replies) = mpsc::sync_channel(1);
        let worker = worker::spawn(
            Arc::clone(&mailbox),
            sender,
            InitialDirs {
                library: cwd.clone(),
                process,
            },
        )?;
        let mut browser = Self {
            mailbox,
            replies: Some(replies),
            worker: Some(worker),
            cwd: cwd.clone(),
            entries: Vec::new(),
            query: String::new(),
            filter_active: false,
            filter_snapshot: None,
            sort: SortOrder::default(),
            hidden: false,
            loading: false,
            requested_path: cwd.clone(),
            error: None,
            selected_file: None,
            selected: None,
            cursor_memory: HashMap::new(),
            scroll_offset: Cell::new(0),
            center_on_next_draw: Cell::new(false),
            page_size: Cell::new(12),
            request_id: 0,
            picker_id: 0,
            picker: None,
            import_id: 0,
            import_result: None,
            timeline_id: 0,
            timeline_result: None,
            file_info_id: 0,
            file_info_result: None,
            startup: None,
            saved: None,
            playlist_result: None,
            playlist_list: None,
            playlist_deleted: None,
            playlist_renamed: None,
            playlist_exported: None,
            track_markers: None,
            recovered: None,
        };
        browser.navigate(cwd);
        Ok(browser)
    }

    pub fn navigate(&mut self, path: PathBuf) {
        self.request_id = self.request_id.wrapping_add(1);
        self.loading = true;
        self.requested_path = path.clone();
        self.error = None;
        self.mailbox.navigate(Request {
            id: self.request_id,
            path,
            hidden: self.hidden,
        });
    }

    pub fn reveal(&mut self, path: PathBuf) {
        let Some(parent) = path.parent().map(Path::to_path_buf) else {
            return;
        };
        if self.cwd == parent {
            self.query.clear();
            self.filter_active = false;
            self.filter_snapshot = None;
            if self.entries.iter().any(|entry| entry.path == path) {
                self.selected = Some(path);
                self.center_on_next_draw.set(true);
            }
        } else {
            self.cursor_memory.insert(parent.clone(), path);
            self.navigate(parent);
        }
    }

    pub fn refresh(&mut self) {
        self.navigate(self.cwd.clone());
    }

    pub fn toggle_hidden(&mut self) {
        self.hidden = !self.hidden;
        self.refresh();
    }

    pub fn import_text(&mut self, text: String, mode: Mode) -> u64 {
        self.import(worker::ImportSource::Text(text, mode))
    }

    pub fn import_paths(&mut self, paths: Vec<PathBuf>) -> u64 {
        self.import_cli_paths(paths, false)
    }

    pub fn import_cli_paths(&mut self, paths: Vec<PathBuf>, recursive: bool) -> u64 {
        self.import(worker::ImportSource::Paths { paths, recursive })
    }

    pub fn import_directory(&mut self, path: PathBuf) -> u64 {
        self.import(worker::ImportSource::Directory {
            path,
            hidden: self.hidden,
        })
    }

    fn import(&mut self, source: worker::ImportSource) -> u64 {
        self.import_id = self.import_id.wrapping_add(1);
        self.import_result = None;
        self.mailbox.import(worker::ImportRequest {
            id: self.import_id,
            source,
        });
        self.import_id
    }

    pub fn cancel_import(&mut self) {
        self.import_id = self.import_id.wrapping_add(1);
        self.import_result = None;
    }

    pub fn index_timeline(&mut self, path: PathBuf) -> u64 {
        self.timeline_id = self.timeline_id.wrapping_add(1);
        self.timeline_result = None;
        self.mailbox.timeline(self.timeline_id, path);
        self.timeline_id
    }

    pub fn cancel_timeline(&mut self) {
        self.timeline_id = self.timeline_id.wrapping_add(1);
        self.timeline_result = None;
        self.mailbox.cancel_timeline(self.timeline_id);
    }

    pub fn request_file_info(
        &mut self,
        path: PathBuf,
        engine: crate::audio::TrackerEngineChoice,
    ) -> u64 {
        self.file_info_id = self.file_info_id.wrapping_add(1);
        self.file_info_result = None;
        self.mailbox.file_info(self.file_info_id, path, engine);
        self.file_info_id
    }

    pub fn save(&self, revision: u64, settings: Settings, queue: LoadedQueue) {
        self.mailbox.save(SaveRequest {
            revision,
            settings,
            queue,
        });
    }

    pub fn playlist_load(&self, id: u64, name: String) {
        self.mailbox.playlist(PlaylistRequest::Load { id, name });
    }

    pub fn playlist_load_external(&self, id: u64, path: PathBuf) {
        self.mailbox
            .playlist(PlaylistRequest::LoadExternal { id, path });
    }

    pub fn playlist_export_external(
        &self,
        id: u64,
        name: String,
        dest: PathBuf,
        format: crate::queue::m3u_pls::ExternalPlaylistFormat,
        overwrite: bool,
    ) {
        self.mailbox.playlist(PlaylistRequest::ExportExternal {
            id,
            name,
            dest,
            format,
            overwrite,
        });
    }

    pub fn playlist_save(&self, id: u64, name: String, queue: LoadedQueue, overwrite: bool) {
        self.mailbox.playlist(PlaylistRequest::Save {
            id,
            name,
            queue,
            overwrite,
        });
    }

    pub fn playlist_list(&self, id: u64) {
        self.mailbox.playlist(PlaylistRequest::List { id });
    }

    pub fn playlist_delete(&self, id: u64, name: String) {
        self.mailbox.playlist(PlaylistRequest::Delete { id, name });
    }

    pub fn playlist_rename(&self, id: u64, from: String, to: String) {
        self.mailbox
            .playlist(PlaylistRequest::Rename { id, from, to });
    }

    pub fn recover(&self, settings: bool) {
        self.mailbox.recover(settings);
    }

    pub fn set_track_favorite(&self, path: PathBuf, favorite: bool) {
        self.mailbox.set_track_favorite(path, favorite);
    }

    pub fn set_track_played(&self, path: PathBuf, last_played_secs: u64) {
        self.mailbox.set_track_played(path, last_played_secs);
    }

    pub fn load_track_markers(
        &self,
        id: u64,
        path: PathBuf,
        measure_loudness: bool,
        tracker_engine: crate::audio::TrackerEngineChoice,
    ) {
        self.mailbox.track_meta(TrackMetaRequest::Load {
            id,
            path,
            measure_loudness,
            tracker_engine,
        });
    }

    pub fn save_track_bookmark(&self, id: u64, path: PathBuf, bookmark: TrackBookmark) {
        self.mailbox
            .track_meta(TrackMetaRequest::SaveBookmark { id, path, bookmark });
    }

    pub fn delete_track_bookmark(&self, id: u64, path: PathBuf, bookmark_id: i64) {
        self.mailbox.track_meta(TrackMetaRequest::DeleteBookmark {
            id,
            path,
            bookmark_id,
        });
    }

    pub fn save_track_loop_region(&self, id: u64, path: PathBuf, region: TrackLoopRegion) {
        self.mailbox
            .track_meta(TrackMetaRequest::SaveLoopRegion { id, path, region });
    }

    pub fn delete_track_loop_region(&self, id: u64, path: PathBuf, region_id: i64) {
        self.mailbox.track_meta(TrackMetaRequest::DeleteLoopRegion {
            id,
            path,
            region_id,
        });
    }

    pub fn set_track_preferred_engine(&self, path: PathBuf, engine: Option<String>) {
        self.mailbox
            .track_meta(TrackMetaRequest::SetPreferredEngine { path, engine });
    }

    pub fn set_track_overrides(&self, path: PathBuf, toml: Option<String>) {
        self.mailbox
            .track_meta(TrackMetaRequest::SetTrackOverrides { path, toml });
    }

    pub fn poll(&mut self) -> bool {
        let Some(replies) = &self.replies else {
            return false;
        };
        let mut changed = false;
        loop {
            let reply = match replies.try_recv() {
                Ok(reply) => reply,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if self.loading {
                        self.loading = false;
                        self.error =
                            Some("Background file service stopped; restart ModTrak".to_owned());
                        changed = true;
                    }
                    if let Some(picker) = &mut self.picker
                        && picker.loading
                    {
                        picker.loading = false;
                        picker.error = Some(std::io::Error::new(
                            std::io::ErrorKind::BrokenPipe,
                            "Background file service stopped; restart ModTrak",
                        ));
                        changed = true;
                    }
                    break;
                }
            };
            match reply {
                Reply::Startup {
                    settings,
                    session,
                    track_user_data,
                } => {
                    self.startup = Some((settings, session, track_user_data));
                    changed = true;
                }
                Reply::Saved { revision, result } => {
                    self.saved = Some((revision, result));
                    changed = true;
                }
                Reply::Playlist { id, result } => {
                    self.playlist_result = Some((id, result));
                    changed = true;
                }
                Reply::PlaylistList { id, result } => {
                    self.playlist_list = Some((id, result));
                    changed = true;
                }
                Reply::PlaylistDeleted { id, name, result } => {
                    self.playlist_deleted = Some((id, name, result));
                    changed = true;
                }
                Reply::PlaylistRenamed {
                    id,
                    from,
                    to,
                    result,
                } => {
                    self.playlist_renamed = Some((id, from, to, result));
                    changed = true;
                }
                Reply::PlaylistExported { id, dest, result } => {
                    self.playlist_exported = Some((id, dest, result));
                    changed = true;
                }
                Reply::Recovered { settings, result } => {
                    self.recovered = Some((settings, result));
                    changed = true;
                }
                Reply::Import { id, result } if id == self.import_id => {
                    self.import_result = Some((id, result));
                    changed = true;
                }
                Reply::Timeline { id, path, result } if id == self.timeline_id => {
                    self.timeline_result = Some((id, path, result));
                    changed = true;
                }
                Reply::FileInfo { id, path, result } if id == self.file_info_id => {
                    self.file_info_result = Some((id, path, result));
                    changed = true;
                }
                Reply::TrackMarkers {
                    id,
                    path,
                    bookmarks,
                    loop_regions,
                    preferred_engine,
                    overrides_toml,
                    loudness_lufs,
                    error,
                } => {
                    self.track_markers = Some((
                        id,
                        path,
                        bookmarks,
                        loop_regions,
                        preferred_engine,
                        overrides_toml,
                        loudness_lufs,
                        error,
                    ));
                    changed = true;
                }
                Reply::PickerListing { id, result } if id == self.picker_id => {
                    if let Some(picker) = &mut self.picker {
                        picker.listing(result);
                        changed = true;
                    }
                }
                Reply::PickerCandidate { id, result } if id == self.picker_id => {
                    if let Some(picker) = &mut self.picker {
                        picker.loading = false;
                        picker.candidate = Some((id, result));
                        changed = true;
                    }
                }
                Reply::Navigation { id, result } if id == self.request_id => {
                    changed = true;
                    self.loading = false;
                    match result {
                        Ok((cwd, entries)) => {
                            let previous_cwd = self.cwd.clone();
                            let previous = self.selected.clone();
                            let dir_changed = previous_cwd != cwd;
                            if dir_changed {
                                if self.selected().is_some_and(|entry| !entry.parent)
                                    && let Some(sel) = &previous
                                {
                                    self.cursor_memory.insert(previous_cwd.clone(), sel.clone());
                                }
                                self.query.clear();
                                self.filter_active = false;
                                self.filter_snapshot = None;
                                self.center_on_next_draw.set(true);
                            }
                            self.cwd = cwd;
                            self.entries = entries;
                            sort_entries_slice(&mut self.entries, self.sort);
                            let contains = |path: &PathBuf| {
                                self.entries.iter().any(|entry| &entry.path == path)
                            };
                            let parent_child = (dir_changed
                                && previous_cwd.parent() == Some(self.cwd.as_path()))
                            .then_some(previous_cwd)
                            .filter(contains);
                            let remembered = dir_changed
                                .then(|| self.cursor_memory.get(&self.cwd).cloned())
                                .flatten()
                                .filter(contains);
                            let retained = (!dir_changed)
                                .then_some(previous)
                                .flatten()
                                .filter(contains);
                            self.selected =
                                parent_child.or(remembered).or(retained).or_else(|| {
                                    self.entries
                                        .iter()
                                        .find(|entry| !entry.parent)
                                        .or_else(|| self.entries.first())
                                        .map(|entry| entry.path.clone())
                                });
                            self.error = None;
                        }
                        Err(error) => self.error = Some(error.to_string()),
                    }
                }
                Reply::Refresh { cwd, result } => {
                    if !self.loading
                        && self.cwd == cwd
                        && let Ok((cwd, entries)) = result
                    {
                        let previous = self.selected.clone();
                        self.cwd = cwd;
                        self.entries = entries;
                        sort_entries_slice(&mut self.entries, self.sort);
                        self.selected = previous
                            .filter(|path| self.entries.iter().any(|entry| &entry.path == path))
                            .or_else(|| self.entries.first().map(|entry| entry.path.clone()));
                        changed = true;
                    }
                }
                Reply::Import { .. }
                | Reply::Navigation { .. }
                | Reply::Timeline { .. }
                | Reply::FileInfo { .. }
                | Reply::PickerListing { .. }
                | Reply::PickerCandidate { .. } => {}
            }
        }
        changed
    }

    fn sort_entries(&mut self) {
        sort_entries_slice(&mut self.entries, self.sort);
    }

    pub fn cycle_sort(&mut self) {
        self.sort = self.sort.next();
        self.sort_entries();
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

    pub fn has_active_filter(&self) -> bool {
        !self.query.is_empty()
    }

    pub fn counts(&self) -> (usize, usize) {
        let total = self.entries.iter().filter(|entry| !entry.parent).count();
        if self.query.is_empty() {
            (total, total)
        } else {
            let matched = self
                .entries
                .iter()
                .filter(|entry| !entry.parent && matches_query(&entry.name, &self.query))
                .count();
            (matched, total)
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

    pub fn search(&mut self, query: String) {
        self.query = query;
        if !self.query.is_empty() && self.selected().is_none_or(|entry| entry.parent) {
            self.selected = self
                .visible()
                .into_iter()
                .find(|entry| !entry.parent)
                .or_else(|| self.visible().first().copied())
                .map(|entry| entry.path.clone());
        } else {
            self.ensure_selected();
        }
    }

    fn ensure_selected(&mut self) {
        if self.selected().is_none() {
            self.selected = self.visible().first().map(|entry| entry.path.clone());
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

    pub fn parent(&mut self) {
        if let Some(path) = self.cwd.parent().map(Path::to_path_buf) {
            self.navigate(path);
        } else if cfg!(windows) && !self.cwd.as_os_str().is_empty() {
            self.navigate(PathBuf::new());
        }
    }

    pub fn open(&mut self) {
        if let Some(entry) = self.selected() {
            if entry.directory {
                self.navigate(entry.path.clone());
            } else {
                self.selected_file = Some(entry.path.clone());
            }
        }
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.mailbox.stop();
        self.replies.take();
        if let Some(worker) = self.worker.take()
            && worker.is_finished()
        {
            let _ = worker.join();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Movement {
    Up,
    Down,
    First,
    Last,
    PageUp,
    PageDown,
}

impl Movement {
    pub fn apply(self, current: usize, len: usize, page: usize) -> usize {
        if len == 0 {
            return 0;
        }
        let last = len - 1;
        match self {
            Self::Up => current.saturating_sub(1),
            Self::Down => (current + 1).min(last),
            Self::First => 0,
            Self::Last => last,
            Self::PageUp => current.saturating_sub(page),
            Self::PageDown => (current + page).min(last),
        }
    }
}
