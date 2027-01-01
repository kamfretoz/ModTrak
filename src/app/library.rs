use std::{
    fs,
    path::{Path, PathBuf},
    time::Instant,
};

use crate::{
    files::Movement,
    library::scanner::{LibraryScanner, LibraryWatcher, ScanEvent},
    persistence::{self, LibrarySource, NativePath},
};

use super::{ActiveTab, App, Overlay};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AddFolderFocus {
    Browse,
    Path,
}

#[derive(Debug, Clone)]
pub struct AddFolderState {
    pub focus: AddFolderFocus,
    pub path_text: String,
    pub recursive: bool,
    pub path_dirty: bool,
    pub selected_dirs: std::collections::BTreeSet<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct LibrarySourcesDialog {
    pub selected: usize,
    pub adding: Option<AddFolderState>,
    pub confirm_delete: Option<usize>,
    pub error: Option<String>,
}

impl App {
    pub fn init_library(&mut self) {
        if let Some(cache_dir) = persistence::cache_dir() {
            let cache_path = persistence::cache_db_path(&cache_dir);
            if !self.library_sources.is_empty() {
                let watcher = self.library_watcher.get_or_insert_with(LibraryWatcher::new);
                watcher.sync(&self.library_sources);
            }
            let scanner = self.library_scanner.get_or_insert_with(LibraryScanner::new);
            let generation = scanner.start_cache_load_and_scan(
                cache_path,
                self.library_sources.clone(),
                self.tracker_engine,
            );
            self.library.scan.generation = generation;
            self.library.scan.active = !self.library_sources.is_empty();
            self.library.scan.scanned = 0;
            self.library.scan.error = None;
        } else if !self.library_sources.is_empty() {
            self.start_library_scan();
        }
    }

    pub fn poll_library(&mut self) -> bool {
        let mut changed = false;
        if let Some(watcher) = &mut self.library_watcher
            && watcher.poll_debounced(Instant::now())
            && !self.library.scan.active
            && !self.library_sources.is_empty()
        {
            self.start_library_scan();
            changed = true;
        }
        let Some(scanner) = &self.library_scanner else {
            return changed;
        };
        let events = scanner.poll();
        let had_events = !events.is_empty();
        let current_gen = self.library.scan.generation;
        for event in events {
            match event {
                ScanEvent::CacheLoaded {
                    generation,
                    entries,
                } if generation == current_gen => {
                    self.library.apply_loaded_cache(entries);
                    self.library.apply_user_data(&self.storage.track_user_data);
                    self.library.scan.dirty_rebuild = false;
                    changed = true;
                }
                ScanEvent::Progress {
                    generation,
                    scanned,
                } if generation == current_gen => {
                    self.library.scan.scanned = scanned;
                    changed = true;
                }
                ScanEvent::Batch {
                    generation,
                    mut entries,
                } if generation == current_gen => {
                    for entry in &mut entries {
                        if let Some(&(fav, played)) = self.storage.track_user_data.get(&entry.path)
                        {
                            entry.favorite = fav;
                            entry.last_played_secs = played;
                        }
                    }
                    if self.library.upsert_batch_deferred(entries) {
                        self.library.scan.dirty_rebuild = true;
                    }
                    changed = true;
                }
                ScanEvent::Finished {
                    generation,
                    seen_paths,
                    error,
                } if generation == current_gen => {
                    self.library.scan.active = false;
                    self.library.scan.error = error;
                    self.library
                        .retain_covered(&self.library_sources, Some(&seen_paths));
                    if self.library.scan.dirty_rebuild {
                        self.library.rebuild_filtered(true);
                        self.library.scan.dirty_rebuild = false;
                        self.library.scan.last_scan_rebuild = None;
                    }
                    changed = true;
                }
                _ => {}
            }
        }
        if self.library.scan.dirty_rebuild
            && (!self.library.scan.active
                || self
                    .library
                    .scan
                    .last_scan_rebuild
                    .is_none_or(|t| t.elapsed() >= std::time::Duration::from_millis(500)))
        {
            self.library.rebuild_filtered(true);
            self.library.scan.dirty_rebuild = false;
            self.library.scan.last_scan_rebuild = Some(Instant::now());
            changed = true;
        }
        if had_events {
            self.sync_library_picker_path();
        }
        changed
    }

    pub fn start_library_scan(&mut self) {
        if self.library_sources.is_empty() {
            self.library.scan.active = false;
            self.library.scan.scanned = 0;
            self.library.scan.error = None;
            self.library.scan.dirty_rebuild = false;
            self.library.scan.last_scan_rebuild = None;
            if let Some(watcher) = &mut self.library_watcher {
                watcher.sync(&[]);
            }
            return;
        }
        let watcher = self.library_watcher.get_or_insert_with(LibraryWatcher::new);
        watcher.sync(&self.library_sources);
        let scanner = self.library_scanner.get_or_insert_with(LibraryScanner::new);
        let cache_path = persistence::cache_dir().map(|dir| persistence::cache_db_path(&dir));
        let known = self.library.existing_metadata_map();
        let generation = scanner.start_scan(
            cache_path,
            self.library_sources.clone(),
            known,
            self.tracker_engine,
        );
        self.library.scan.generation = generation;
        self.library.scan.active = true;
        self.library.scan.scanned = 0;
        self.library.scan.error = None;
        self.library.scan.dirty_rebuild = false;
        self.library.scan.last_scan_rebuild = None;
    }

    pub fn cancel_library_scan(&mut self) {
        if let Some(scanner) = &self.library_scanner {
            scanner.cancel();
        }
        self.library.scan.active = false;
    }

    pub fn set_library_source(&mut self, split_source: super::SplitSource, library_mode: bool) {
        self.commit_active_filters();
        self.active_tab = ActiveTab::Library;
        self.last_library_tab = ActiveTab::Library;
        self.split_source = split_source;
        self.library_mode = library_mode && split_source == super::SplitSource::Files;
        self.focus = super::Focus::Browser;
        if self.library_mode
            && !self.library_sources.is_empty()
            && self.library.is_empty()
            && !self.library.scan.active
        {
            self.start_library_scan();
        }
    }

    pub fn toggle_library_mode(&mut self) {
        match (self.split_source, self.library_mode) {
            (super::SplitSource::Files, false) => {
                self.set_library_source(super::SplitSource::Files, true);
            }
            (super::SplitSource::Files, true) => {
                self.set_library_source(super::SplitSource::Playlists, false);
            }
            (super::SplitSource::Playlists, _) => {
                self.set_library_source(super::SplitSource::Files, false);
            }
        }
    }

    pub fn open_library_sources(&mut self) {
        if let Some(browser) = &mut self.browser {
            browser.close_picker();
        }
        self.overlay = Overlay::LibrarySources(LibrarySourcesDialog {
            selected: 0,
            adding: None,
            confirm_delete: None,
            error: None,
        });
    }

    pub fn close_library_sources(&mut self) {
        if let Some(browser) = &mut self.browser {
            browser.close_picker();
        }
        self.overlay = Overlay::None;
    }

    pub fn open_library_folder_picker(&mut self) {
        let (focus, path_text, path_dirty) = if let Some(browser) = &mut self.browser {
            let start = (!browser.cwd.as_os_str().is_empty()).then(|| browser.cwd.clone());
            browser.open_picker(crate::files::PickerSpec::LIBRARY_FOLDER, None, start);
            let initial = browser
                .picker
                .as_ref()
                .map(|p| p.cwd.to_string_lossy().into_owned())
                .unwrap_or_default();
            (AddFolderFocus::Browse, initial, false)
        } else {
            (AddFolderFocus::Path, String::new(), true)
        };
        self.modal_cursor = path_text.len();
        let state = AddFolderState {
            focus,
            path_text,
            recursive: true,
            path_dirty,
            selected_dirs: std::collections::BTreeSet::new(),
        };
        if let Overlay::LibrarySources(dialog) = &mut self.overlay {
            dialog.adding = Some(state);
            dialog.error = None;
        } else {
            self.overlay = Overlay::LibrarySources(LibrarySourcesDialog {
                selected: 0,
                adding: Some(state),
                confirm_delete: None,
                error: None,
            });
        }
    }

    pub fn close_library_folder_picker(&mut self) {
        if let Some(browser) = &mut self.browser {
            browser.close_picker();
        }
        if let Overlay::LibrarySources(dialog) = &mut self.overlay {
            dialog.adding = None;
            dialog.error = None;
        }
    }

    pub fn move_library_picker(&mut self, movement: Movement) {
        if let Some(picker) = self.browser.as_mut().and_then(|b| b.picker.as_mut())
            && !picker.loading
        {
            picker.move_selection(movement);
        }
    }

    pub fn open_library_picker_selected(&mut self) {
        let Some(browser) = &mut self.browser else {
            return;
        };
        if browser.picker.as_ref().is_some_and(|p| p.loading) {
            return;
        }
        let Some(entry) = browser.picker.as_ref().and_then(|p| p.selected()).cloned() else {
            return;
        };
        if entry.directory {
            browser.picker_navigate(entry.path);
            if let Overlay::LibrarySources(dialog) = &mut self.overlay {
                dialog.error = None;
            }
        }
    }

    pub fn toggle_library_picker_selected(&mut self) {
        let Some(entry) = self
            .browser
            .as_ref()
            .and_then(|b| b.picker.as_ref())
            .and_then(|p| p.selected())
            .cloned()
        else {
            return;
        };
        if !entry.directory || entry.parent {
            return;
        }
        let path = fs::canonicalize(&entry.path).unwrap_or(entry.path);
        if let Overlay::LibrarySources(dialog) = &mut self.overlay {
            dialog.error = None;
            if let Some(add) = &mut dialog.adding
                && !add.selected_dirs.remove(&path)
            {
                add.selected_dirs.insert(path);
            }
        }
    }

    pub fn add_library_picker_current(&mut self) {
        let (selected_dirs, recursive) = match &self.overlay {
            Overlay::LibrarySources(dialog) => match &dialog.adding {
                Some(add) => (
                    add.selected_dirs.iter().cloned().collect::<Vec<_>>(),
                    add.recursive,
                ),
                None => (Vec::new(), true),
            },
            _ => (Vec::new(), true),
        };
        if !selected_dirs.is_empty() {
            match self.add_library_source_dirs(selected_dirs, recursive) {
                Ok(added) if added > 0 => {
                    if let Some(browser) = &mut self.browser {
                        browser.close_picker();
                    }
                    if let Overlay::LibrarySources(dialog) = &mut self.overlay {
                        dialog.adding = None;
                        dialog.error = None;
                        dialog.selected = self.library_sources.len().saturating_sub(1);
                    }
                    self.set_notice(if added == 1 {
                        "Added library folder".to_owned()
                    } else {
                        format!("Added {added} library folders")
                    });
                }
                Ok(_) => {
                    if let Overlay::LibrarySources(dialog) = &mut self.overlay {
                        dialog.error = Some("Selected folders are already in Library".to_owned());
                    }
                }
                Err(err) => {
                    if let Overlay::LibrarySources(dialog) = &mut self.overlay {
                        dialog.error = Some(err);
                    }
                }
            }
            return;
        }

        let cwd = self
            .browser
            .as_ref()
            .and_then(|b| b.picker.as_ref())
            .map(|p| p.cwd.clone());
        let Some(cwd) = cwd else {
            return;
        };
        if cwd.as_os_str().is_empty() {
            if let Overlay::LibrarySources(dialog) = &mut self.overlay {
                dialog.error = Some("Select a drive or folder first".to_owned());
            }
            return;
        }
        match self.add_library_source_dir(cwd, recursive) {
            Ok(true) => {
                if let Some(browser) = &mut self.browser {
                    browser.close_picker();
                }
                if let Overlay::LibrarySources(dialog) = &mut self.overlay {
                    dialog.adding = None;
                    dialog.error = None;
                    dialog.selected = self.library_sources.len().saturating_sub(1);
                }
                self.set_notice("Added library folder");
            }
            Ok(false) => {
                if let Overlay::LibrarySources(dialog) = &mut self.overlay {
                    dialog.error = Some("Folder already in Library".to_owned());
                }
            }
            Err(err) => {
                if let Overlay::LibrarySources(dialog) = &mut self.overlay {
                    dialog.error = Some(err);
                }
            }
        }
    }

    pub fn sync_library_picker_path(&mut self) {
        let Some(cwd) = self
            .browser
            .as_ref()
            .and_then(|b| b.picker.as_ref())
            .map(|p| p.cwd.clone())
        else {
            return;
        };
        if cwd.as_os_str().is_empty() {
            return;
        }
        let Overlay::LibrarySources(dialog) = &mut self.overlay else {
            return;
        };
        let Some(adding) = &mut dialog.adding else {
            return;
        };
        if !adding.path_dirty {
            let next = cwd.to_string_lossy().into_owned();
            if adding.path_text != next {
                adding.path_text = next;
                self.modal_cursor = adding.path_text.len();
            }
        }
    }

    pub fn find_library_source_index(&self, path: &Path) -> Option<usize> {
        let canonical = fs::canonicalize(path).ok();
        self.library_sources.iter().position(|src| {
            let Ok(Some(src_path)) = src.path.on_host(None) else {
                return false;
            };
            src_path == path || canonical.as_ref().is_some_and(|c| c == &src_path)
        })
    }

    pub fn add_library_source_dir(
        &mut self,
        dir: PathBuf,
        recursive: bool,
    ) -> Result<bool, String> {
        Ok(self.add_library_source_dirs(vec![dir], recursive)? > 0)
    }

    pub fn add_library_source_dirs(
        &mut self,
        dirs: Vec<PathBuf>,
        recursive: bool,
    ) -> Result<usize, String> {
        let mut added = 0_usize;
        for dir in dirs {
            match fs::metadata(&dir) {
                Ok(meta) if meta.is_dir() => {}
                Ok(_) => return Err(format!("not a directory: {}", dir.display())),
                Err(error) => return Err(error.to_string()),
            }
            let canonical = fs::canonicalize(&dir).unwrap_or(dir);
            if self
                .library_sources
                .iter()
                .any(|src| src.path.on_host(None).ok().flatten().as_ref() == Some(&canonical))
            {
                continue;
            }
            self.library_sources.push(LibrarySource {
                path: NativePath::from_path(&canonical),
                recursive,
            });
            added += 1;
        }
        if added > 0 {
            self.commit_state();
            self.start_library_scan();
        }
        Ok(added)
    }

    pub fn add_library_source_path(&mut self, raw: &str, recursive: bool) -> Result<bool, String> {
        let base = self
            .browser
            .as_ref()
            .and_then(|b| b.picker.as_ref())
            .map(|p| p.cwd.clone())
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| {
                self.browser
                    .as_ref()
                    .map(|b| b.cwd.clone())
                    .filter(|p| !p.as_os_str().is_empty())
            })
            .or_else(|| std::env::current_dir().ok())
            .or_else(|| directories::BaseDirs::new().map(|d| d.home_dir().to_path_buf()))
            .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { r"C:\" } else { "/" }));
        let resolved = resolve_library_dir_input(&base, raw)?;
        self.add_library_source_dir(resolved, recursive)
    }

    pub fn toggle_library_source_recursive(&mut self, index: usize) {
        let Some(source) = self.library_sources.get_mut(index) else {
            return;
        };
        source.recursive = !source.recursive;
        let now_recursive = source.recursive;
        self.commit_state();
        if !now_recursive {
            self.library.retain_covered(&self.library_sources, None);
        }
        self.start_library_scan();
    }

    pub fn remove_library_source(&mut self, index: usize) {
        if index >= self.library_sources.len() {
            return;
        }
        self.library_sources.remove(index);
        self.commit_state();
        self.library.retain_covered(&self.library_sources, None);
        if self.library_sources.is_empty() {
            self.cancel_library_scan();
            if let Some(watcher) = &mut self.library_watcher {
                watcher.sync(&[]);
            }
            if let Some(cache_dir) = persistence::cache_dir() {
                let cache_path = persistence::cache_db_path(&cache_dir);
                let scanner = self.library_scanner.get_or_insert_with(LibraryScanner::new);
                scanner.prune_cache(cache_path, Vec::new());
            }
        } else {
            self.start_library_scan();
        }
    }

    pub fn play_library_selected(&mut self) -> bool {
        let Some(entry) = self.library.selected_entry() else {
            return false;
        };
        let path = entry.path.clone();
        self.append_file(path, true)
    }

    pub fn enqueue_library_selected(&mut self) -> bool {
        let Some(entry) = self.library.selected_entry() else {
            return false;
        };
        let path = entry.path.clone();
        self.append_file(path, false)
    }

    pub fn play_next_library_selected(&mut self) {
        let Some(entry) = self.library.selected_entry() else {
            return;
        };
        let path = entry.path.clone();
        let title = if entry.title.trim().is_empty() {
            entry.file_name.clone()
        } else {
            entry.title.trim().to_owned()
        };
        let duration = entry.duration;

        if !self.allow_queue_duplicates
            && let Some(existing_id) = self
                .queue
                .entries()
                .iter()
                .find(|e| e.path == path)
                .map(|e| e.id)
        {
            if self.queue.current() == Some(existing_id) {
                self.set_notice("Already playing");
            } else if self.queue.move_after_current(existing_id).is_some() {
                self.queue_ui.center_on_next_draw.set(true);
                self.set_notice("Moved to play next");
            } else {
                self.set_notice("Already queued next");
            }
            return;
        }

        match self.queue.append(path, title, duration) {
            Ok(id) => {
                if self.queue.current().is_some() {
                    let _ = self.queue.move_after_current(id);
                }
                self.queue_ui.center_on_next_draw.set(true);
                self.set_notice("Queued next");
            }
            Err(error) => {
                log::warn!("Failed to queue next track: {error}");
                self.message = format!("! ERROR {error}");
            }
        }
    }

    pub fn enqueue_all_library_filtered(&mut self) {
        const MAX_BATCH: usize = 500;
        let total_filtered = self.library.filtered_len();
        if total_filtered == 0 {
            return;
        }
        let existing: std::collections::HashSet<PathBuf> = if self.allow_queue_duplicates {
            std::collections::HashSet::new()
        } else {
            self.queue
                .entries()
                .iter()
                .map(|e| e.path.clone())
                .collect()
        };
        let batch: Vec<(PathBuf, String, Option<std::time::Duration>)> = self
            .library
            .filtered_indices()
            .iter()
            .take(MAX_BATCH)
            .filter_map(|&idx| self.library.entries().get(idx))
            .filter(|e| self.allow_queue_duplicates || !existing.contains(&e.path))
            .map(|e| {
                let title = if e.title.trim().is_empty() {
                    e.file_name.clone()
                } else {
                    e.title.trim().to_owned()
                };
                (e.path.clone(), title, e.duration)
            })
            .collect();

        if batch.is_empty() {
            self.set_notice("All matching tracks already in queue");
            return;
        }
        let mut added = 0_usize;
        for (path, title, duration) in batch {
            match self.queue.append(path, title, duration) {
                Ok(_) => added += 1,
                Err(error) => {
                    log::warn!("Failed to batch-enqueue track: {error}");
                    self.message = format!("! ERROR {error}");
                    break;
                }
            }
        }
        if added > 0 {
            if total_filtered > MAX_BATCH {
                self.set_notice(format!("Queued {added} of {total_filtered} tracks (batch cap {MAX_BATCH})"));
            } else if added == 1 {
                self.set_notice("Queued 1 track");
            } else {
                self.set_notice(format!("Queued {added} tracks"));
            }
        }
    }

    pub fn reveal_library_selected_in_files(&mut self) {
        let Some(path) = self.library.selected_entry().map(|e| e.path.clone()) else {
            return;
        };
        if let Some(browser) = &mut self.browser {
            browser.reveal(path);
            self.set_library_source(super::SplitSource::Files, false);
        }
    }
}

pub(super) fn resolve_library_dir_input(
    base: &std::path::Path,
    raw: &str,
) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("enter a folder path".to_owned());
    }
    let mut candidates = Vec::new();
    let literal = PathBuf::from(raw);
    candidates.push(if literal.is_absolute() {
        literal
    } else {
        base.join(literal)
    });
    if trimmed != raw {
        let t = PathBuf::from(trimmed);
        candidates.push(if t.is_absolute() { t } else { base.join(t) });
    }
    if let Some(expanded) = expand_tilde(trimmed) {
        candidates.push(expanded);
    }
    if let Some(unquoted) = strip_matching_quotes(trimmed) {
        let u = PathBuf::from(unquoted);
        candidates.push(if u.is_absolute() { u } else { base.join(u) });
        if let Some(expanded) = expand_tilde(unquoted) {
            candidates.push(expanded);
        }
    }

    for candidate in candidates {
        match fs::metadata(&candidate) {
            Ok(meta) if meta.is_dir() => return Ok(candidate),
            Ok(_) => return Err(format!("not a directory: {}", candidate.display())),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.to_string()),
        }
    }
    Err(format!("folder not found: {trimmed}"))
}

fn home_dir() -> Option<PathBuf> {
    directories::BaseDirs::new()
        .map(|d| d.home_dir().to_path_buf())
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
}

fn expand_tilde(input: &str) -> Option<PathBuf> {
    if input == "~" {
        return home_dir();
    }
    #[cfg(unix)]
    let rest = input.strip_prefix("~/")?;
    #[cfg(windows)]
    let rest = input
        .strip_prefix("~/")
        .or_else(|| input.strip_prefix("~\\"))?;
    Some(home_dir()?.join(rest))
}

fn strip_matching_quotes(input: &str) -> Option<&str> {
    if input.len() >= 2
        && ((input.starts_with('"') && input.ends_with('"'))
            || (input.starts_with('\'') && input.ends_with('\'')))
    {
        Some(&input[1..input.len() - 1])
    } else {
        None
    }
}
