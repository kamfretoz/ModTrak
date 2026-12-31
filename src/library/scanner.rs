use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use ignore::{WalkBuilder, WalkState};
use modtrak_audio_core::TrackerEngineChoice;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use crate::{
    audio::midi::smf,
    audio::{read, tracker::Tracker},
    library::import::{is_chip_extension, is_midi_extension, is_supported_extension},
    persistence::{CacheDb, LibrarySource},
};

use super::{LibraryEntry, MAX_LIBRARY_ENTRIES, mtime_to_secs};

const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const WORKER_BATCH_SIZE: usize = 128;

#[derive(Debug)]
pub enum ScanCommand {
    Scan {
        generation: u64,
        cache_path: Option<PathBuf>,
        sources: Vec<LibrarySource>,
        known: HashMap<PathBuf, (u64, u64)>,
        tracker_engine: TrackerEngineChoice,
    },
    LoadCacheAndScan {
        generation: u64,
        cache_path: PathBuf,
        sources: Vec<LibrarySource>,
        tracker_engine: TrackerEngineChoice,
    },
    Prune {
        cache_path: PathBuf,
        sources: Vec<LibrarySource>,
    },
    Shutdown,
}

#[derive(Debug)]
pub enum ScanEvent {
    CacheLoaded {
        generation: u64,
        entries: Vec<LibraryEntry>,
        pruned: bool,
    },
    Progress {
        generation: u64,
        scanned: usize,
    },
    Batch {
        generation: u64,
        entries: Vec<LibraryEntry>,
    },
    Finished {
        generation: u64,
        seen_paths: HashSet<PathBuf>,
        error: Option<String>,
    },
}

pub struct LibraryScanner {
    tx: Sender<ScanCommand>,
    rx: Receiver<ScanEvent>,
    active_generation: Arc<AtomicU64>,
    worker: Option<JoinHandle<()>>,
}

impl Default for LibraryScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl LibraryScanner {
    pub fn new() -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (evt_tx, evt_rx) = mpsc::channel();
        let active_generation = Arc::new(AtomicU64::new(0));
        let gen_ref = Arc::clone(&active_generation);
        let worker = thread::Builder::new()
            .name("modtrak-library-scanner".to_owned())
            .spawn(move || scanner_loop(cmd_rx, evt_tx, gen_ref))
            .ok();
        Self {
            tx: cmd_tx,
            rx: evt_rx,
            active_generation,
            worker,
        }
    }

    pub fn start_scan(
        &self,
        cache_path: Option<PathBuf>,
        sources: Vec<LibrarySource>,
        known: HashMap<PathBuf, (u64, u64)>,
        tracker_engine: TrackerEngineChoice,
    ) -> u64 {
        let generation = self.active_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.tx.send(ScanCommand::Scan {
            generation,
            cache_path,
            sources,
            known,
            tracker_engine,
        });
        generation
    }

    pub fn start_cache_load_and_scan(
        &self,
        cache_path: PathBuf,
        sources: Vec<LibrarySource>,
        tracker_engine: TrackerEngineChoice,
    ) -> u64 {
        let generation = self.active_generation.fetch_add(1, Ordering::SeqCst) + 1;
        let _ = self.tx.send(ScanCommand::LoadCacheAndScan {
            generation,
            cache_path,
            sources,
            tracker_engine,
        });
        generation
    }

    pub fn prune_cache(&self, cache_path: PathBuf, sources: Vec<LibrarySource>) {
        let _ = self.tx.send(ScanCommand::Prune {
            cache_path,
            sources,
        });
    }

    pub fn cancel(&self) {
        self.active_generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn poll(&self) -> Vec<ScanEvent> {
        let mut events = Vec::new();
        while let Ok(event) = self.rx.try_recv() {
            events.push(event);
        }
        events
    }
}

impl Drop for LibraryScanner {
    fn drop(&mut self) {
        self.cancel();
        let _ = self.tx.send(ScanCommand::Shutdown);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn open_cache_slot<'a>(
    slot: &'a mut Option<(PathBuf, CacheDb)>,
    path: &Path,
) -> Option<&'a mut CacheDb> {
    if slot.as_ref().is_some_and(|(p, _)| p == path) {
        return slot.as_mut().map(|(_, db)| db);
    }
    *slot = None;
    match CacheDb::open_or_recreate(path) {
        Ok(db) => {
            *slot = Some((path.to_path_buf(), db));
            slot.as_mut().map(|(_, db)| db)
        }
        Err(err) => {
            log::warn!("Failed to open library cache '{}': {err}", path.display());
            None
        }
    }
}

fn scanner_loop(
    cmd_rx: Receiver<ScanCommand>,
    evt_tx: Sender<ScanEvent>,
    active_generation: Arc<AtomicU64>,
) {
    crate::concurrency::set_current_thread_nice(15);
    let mut cache_slot: Option<(PathBuf, CacheDb)> = None;
    let mut failed_probes: HashMap<PathBuf, (u64, u64)> = HashMap::new();
    while let Ok(command) = cmd_rx.recv() {
        match command {
            ScanCommand::Shutdown => break,
            ScanCommand::Scan {
                generation,
                cache_path,
                sources,
                known,
                tracker_engine,
            } => {
                // Coalesce if a newer scan was already queued.
                if active_generation.load(Ordering::SeqCst) != generation {
                    continue;
                }
                let db = cache_path
                    .as_deref()
                    .and_then(|path| open_cache_slot(&mut cache_slot, path));
                run_scan(
                    generation,
                    &sources,
                    &known,
                    &HashSet::new(),
                    &mut failed_probes,
                    tracker_engine,
                    &active_generation,
                    &evt_tx,
                    db,
                );
            }
            ScanCommand::LoadCacheAndScan {
                generation,
                cache_path,
                sources,
                tracker_engine,
            } => {
                if active_generation.load(Ordering::SeqCst) != generation {
                    continue;
                }
                let mut db = open_cache_slot(&mut cache_slot, &cache_path);
                let (known, missing_sid_durations) = if let Some(db) = db.as_deref_mut() {
                    match db.load_entries() {
                        Ok(mut entries) => {
                            let pruned = if !sources.is_empty() {
                                let changed = crate::library::prune_entries_for_sources(
                                    &mut entries,
                                    &sources,
                                );
                                if changed {
                                    let _ = db.prune_uncovered(&sources);
                                }
                                changed
                            } else {
                                false
                            };
                            let known: HashMap<PathBuf, (u64, u64)> = entries
                                .iter()
                                .map(|e| (e.path.clone(), (e.size, e.mtime_secs)))
                                .collect();
                            let missing_sid_durations: HashSet<PathBuf> = entries
                                .iter()
                                .filter(|e| {
                                    e.duration.is_none()
                                        && e.path
                                            .extension()
                                            .and_then(|ext| ext.to_str())
                                            .is_some_and(|ext| ext.eq_ignore_ascii_case("sid"))
                                })
                                .map(|e| e.path.clone())
                                .collect();
                            if active_generation.load(Ordering::SeqCst) == generation {
                                let _ = evt_tx.send(ScanEvent::CacheLoaded {
                                    generation,
                                    entries,
                                    pruned,
                                });
                            }
                            (known, missing_sid_durations)
                        }
                        Err(err) => {
                            log::warn!(
                                "Failed to load library cache '{}': {err}",
                                cache_path.display()
                            );
                            (HashMap::new(), HashSet::new())
                        }
                    }
                } else {
                    (HashMap::new(), HashSet::new())
                };
                if !sources.is_empty() && active_generation.load(Ordering::SeqCst) == generation {
                    run_scan(
                        generation,
                        &sources,
                        &known,
                        &missing_sid_durations,
                        &mut failed_probes,
                        tracker_engine,
                        &active_generation,
                        &evt_tx,
                        db,
                    );
                }
            }
            ScanCommand::Prune {
                cache_path,
                sources,
            } => {
                if let Some(db) = open_cache_slot(&mut cache_slot, &cache_path)
                    && let Err(err) = db.prune_uncovered(&sources)
                {
                    log::warn!(
                        "Failed to prune library cache '{}': {err}",
                        cache_path.display()
                    );
                }
            }
        }
    }
}

fn resolve_scan_engine(fallback: TrackerEngineChoice) -> TrackerEngineChoice {
    // Use a reentrant backend for background scanning so replayer global-state
    // locks never stall the scanner or cause unrelated formats to be skipped.
    let available = crate::audio::registry::available_tracker_engines();
    if available.contains(&TrackerEngineChoice::OpenMpt) {
        TrackerEngineChoice::OpenMpt
    } else if available.contains(&TrackerEngineChoice::LibXmp) {
        TrackerEngineChoice::LibXmp
    } else {
        fallback
    }
}

fn flush_worker_entries(
    entries: &mut Vec<LibraryEntry>,
    generation: u64,
    active_generation: &AtomicU64,
    evt_tx: &Sender<ScanEvent>,
    cache_db: &Mutex<Option<&mut CacheDb>>,
) {
    if entries.is_empty() || active_generation.load(Ordering::Acquire) != generation {
        entries.clear();
        return;
    }
    let batch = std::mem::take(entries);
    if let Ok(mut guard) = cache_db.lock()
        && let Some(db) = guard.as_deref_mut()
        && let Err(err) = db.upsert_batch(&batch)
    {
        log::warn!("Failed to persist scanned library batch: {err}");
    }
    let _ = evt_tx.send(ScanEvent::Batch {
        generation,
        entries: batch,
    });
}

struct WorkerState<'a, 'db> {
    generation: u64,
    active_generation: &'a AtomicU64,
    evt_tx: &'a Sender<ScanEvent>,
    cache_db: &'a Mutex<Option<&'db mut CacheDb>>,
    new_failed: &'a Mutex<Vec<(PathBuf, u64, u64)>>,
    entries: Vec<LibraryEntry>,
    failed: Vec<(PathBuf, u64, u64)>,
}

impl WorkerState<'_, '_> {
    fn push_entry(&mut self, entry: LibraryEntry) {
        self.entries.push(entry);
        if self.entries.len() >= WORKER_BATCH_SIZE {
            flush_worker_entries(
                &mut self.entries,
                self.generation,
                self.active_generation,
                self.evt_tx,
                self.cache_db,
            );
        }
    }
}

impl Drop for WorkerState<'_, '_> {
    fn drop(&mut self) {
        flush_worker_entries(
            &mut self.entries,
            self.generation,
            self.active_generation,
            self.evt_tx,
            self.cache_db,
        );
        if !self.failed.is_empty()
            && self.active_generation.load(Ordering::Acquire) == self.generation
            && let Ok(mut guard) = self.new_failed.lock()
        {
            guard.extend(self.failed.drain(..));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_scan(
    generation: u64,
    sources: &[LibrarySource],
    known: &HashMap<PathBuf, (u64, u64)>,
    missing_sid_durations: &HashSet<PathBuf>,
    failed_probes: &mut HashMap<PathBuf, (u64, u64)>,
    tracker_engine: TrackerEngineChoice,
    active_generation: &AtomicU64,
    evt_tx: &Sender<ScanEvent>,
    cache_db: Option<&mut CacheDb>,
) {
    let seen_paths = Mutex::new(HashSet::new());
    let scanned = AtomicUsize::new(0);
    let mut first_error: Option<String> = None;
    let chip_cache = crate::audio::chip::ChipScanCache::default();
    let scan_engine = resolve_scan_engine(tracker_engine);
    let workers = thread::available_parallelism()
        .map_or(2, |n| n.get())
        .clamp(1, 4);
    let cache_db = Mutex::new(cache_db);
    let new_failed: Mutex<Vec<(PathBuf, u64, u64)>> = Mutex::new(Vec::new());

    {
        let seen_paths_ref = &seen_paths;
        let scanned_ref = &scanned;
        let chip_cache_ref = &chip_cache;
        let cache_db_ref = &cache_db;
        let new_failed_ref = &new_failed;
        let failed_snapshot: &HashMap<PathBuf, (u64, u64)> = failed_probes;

        for source in sources {
            if active_generation.load(Ordering::SeqCst) != generation {
                return;
            }
            let root = match source.path.on_host(None) {
                Ok(Some(path)) => path,
                Ok(None) => continue,
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error.to_string());
                    }
                    continue;
                }
            };
            if let Err(error) = std::fs::metadata(&root) {
                if first_error.is_none() {
                    first_error = Some(format!("{}: {error}", root.display()));
                }
                continue;
            }

            let mut builder = WalkBuilder::new(&root);
            builder
                .standard_filters(false)
                .follow_links(true)
                .threads(workers);
            if !source.recursive {
                builder.max_depth(Some(1));
            }

            builder.build_parallel().run(|| {
                crate::concurrency::set_current_thread_nice(15);
                let mut worker = WorkerState {
                    generation,
                    active_generation,
                    evt_tx,
                    cache_db: cache_db_ref,
                    new_failed: new_failed_ref,
                    entries: Vec::with_capacity(WORKER_BATCH_SIZE),
                    failed: Vec::new(),
                };
                Box::new(move |entry| {
                    if active_generation.load(Ordering::Acquire) != generation {
                        return WalkState::Quit;
                    }
                    let Ok(entry) = entry else {
                        return WalkState::Continue;
                    };
                    if !entry.file_type().is_some_and(|ft| ft.is_file())
                        || !is_supported_extension(entry.path())
                    {
                        return WalkState::Continue;
                    }
                    let Ok(meta) = entry.metadata() else {
                        return WalkState::Continue;
                    };
                    let path = entry.into_path();
                    {
                        let Ok(mut seen) = seen_paths_ref.lock() else {
                            return WalkState::Quit;
                        };
                        if seen.len() >= MAX_LIBRARY_ENTRIES {
                            return WalkState::Quit;
                        }
                        if !seen.insert(path.clone()) {
                            return WalkState::Continue;
                        }
                    }
                    let count = scanned_ref.fetch_add(1, Ordering::Relaxed) + 1;
                    if count.is_multiple_of(64) {
                        let _ = evt_tx.send(ScanEvent::Progress {
                            generation,
                            scanned: count,
                        });
                    }

                    let size = meta.len();
                    if size > MAX_FILE_BYTES {
                        return WalkState::Continue;
                    }
                    let mtime_secs = meta.modified().map(mtime_to_secs).unwrap_or(0);
                    let size_mtime_match = known.get(&path) == Some(&(size, mtime_secs));
                    let needs_hvsc_backfill = size_mtime_match
                        && missing_sid_durations.contains(&path)
                        && chip_cache_ref.has_songlengths(&path);
                    if size_mtime_match && !needs_hvsc_backfill {
                        return WalkState::Continue;
                    }
                    if failed_snapshot.get(&path) == Some(&(size, mtime_secs)) {
                        return WalkState::Continue;
                    }

                    match probe_entry(&path, size, mtime_secs, scan_engine, chip_cache_ref, || {
                        active_generation.load(Ordering::Acquire) == generation
                    }) {
                        Some(entry) => worker.push_entry(entry),
                        None if active_generation.load(Ordering::Acquire) == generation => {
                            worker.failed.push((path, size, mtime_secs));
                        }
                        None => return WalkState::Quit,
                    }
                    WalkState::Continue
                })
            });
        }
    }

    if active_generation.load(Ordering::SeqCst) != generation {
        return;
    }
    let seen_paths = seen_paths
        .into_inner()
        .unwrap_or_else(|e| e.into_inner());
    if let Ok(mut newly_failed) = new_failed.into_inner() {
        for (path, size, mtime_secs) in newly_failed.drain(..) {
            failed_probes.insert(path, (size, mtime_secs));
        }
    }
    failed_probes.retain(|p, _| seen_paths.contains(p));
    if let Ok(Some(db)) = cache_db.into_inner()
        && let Err(err) = db.prune_not_in(&seen_paths)
    {
        log::warn!("Failed to prune stale library cache entries: {err}");
    }
    let _ = evt_tx.send(ScanEvent::Finished {
        generation,
        seen_paths,
        error: first_error,
    });
}

fn probe_entry(
    path: &Path,
    size: u64,
    mtime_secs: u64,
    scan_engine: TrackerEngineChoice,
    chip_cache: &crate::audio::chip::ChipScanCache,
    mut continue_fn: impl FnMut() -> bool,
) -> Option<LibraryEntry> {
    if is_chip_extension(path) {
        let meta = crate::audio::chip::ChipPlayback::inspect_file_cached(path, chip_cache).ok()?;
        let duration = meta
            .duration_seconds
            .filter(|value| value.is_finite() && *value >= 0.0)
            .map(crate::secs_to_duration);
        let title = if meta.title.trim().is_empty() {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            meta.title
        };
        let channels = u16::try_from(meta.voice_count.max(1)).unwrap_or(3);
        return Some(LibraryEntry::new(
            path.to_path_buf(),
            title,
            meta.format,
            channels,
            duration,
            size,
            mtime_secs,
        ));
    }

    if is_midi_extension(path) {
        let bytes = read::read_bounded_regular(path, smf::MIDI_LIMIT).ok()?;
        let smf_bytes = crate::audio::midi::containers::normalize_to_smf(&bytes);
        let parsed = smf::parse_smf(&smf_bytes, &mut continue_fn).ok()?;
        let secs = smf::walk_timed_events(&parsed, continue_fn, |_, _, _| {}).ok();
        let duration = secs
            .filter(|value| value.is_finite() && *value >= 0.0)
            .map(crate::secs_to_duration);
        let title = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let fmt = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_uppercase())
            .filter(|e| matches!(e.as_str(), "MUS" | "XMI" | "HMI" | "HMP" | "RMI" | "KAR"))
            .unwrap_or_else(|| "MID".to_owned());
        return Some(LibraryEntry::new(
            path.to_path_buf(),
            title,
            fmt,
            16,
            duration,
            size,
            mtime_secs,
        ));
    }

    let bytes = read::read_bounded_regular(path, MAX_FILE_BYTES).ok()?;
    if let Some(meta) = crate::audio::registry::probe_tracker_metadata(&bytes) {
        let duration = meta
            .extra
            .duration_seconds
            .filter(|value| value.is_finite() && *value >= 0.0)
            .map(crate::secs_to_duration);
        let mut entry_channels = u16::try_from(meta.channels).unwrap_or(u16::MAX);
        if entry_channels == 0 {
            entry_channels = 4;
        }
        return Some(LibraryEntry::new(
            path.to_path_buf(),
            meta.title,
            meta.format,
            entry_channels,
            duration,
            size,
            mtime_secs,
        ));
    }

    let file_name = path.file_name().and_then(|s| s.to_str());
    if let Ok(mut tracker) =
        Tracker::load_bytes_with_engine(&bytes, file_name, 48_000, scan_engine)
    {
        let meta = tracker.metadata().clone();
        let duration = tracker
            .duration_seconds()
            .or(meta.extra.duration_seconds)
            .filter(|value| value.is_finite() && *value >= 0.0)
            .map(crate::secs_to_duration);
        let mut entry_channels = u16::try_from(meta.channels).unwrap_or(u16::MAX);
        if entry_channels == 0 {
            entry_channels = 4;
        }
        return Some(LibraryEntry::new(
            path.to_path_buf(),
            meta.title,
            meta.format,
            entry_channels,
            duration,
            size,
            mtime_secs,
        ));
    }

    let parsed = modtrak_audio_core::format_info::parse_tracker_headers(&bytes)?;
    let duration = parsed
        .extra
        .duration_seconds
        .filter(|value| value.is_finite() && *value >= 0.0)
        .map(crate::secs_to_duration);
    let mut entry_channels = u16::try_from(parsed.channels).unwrap_or(u16::MAX);
    if entry_channels == 0 {
        entry_channels = 4;
    }
    Some(LibraryEntry::new(
        path.to_path_buf(),
        parsed.title,
        parsed.format_long,
        entry_channels,
        duration,
        size,
        mtime_secs,
    ))
}

enum WatchCommand {
    Sync(Vec<(PathBuf, bool)>),
    Shutdown,
}

pub struct LibraryWatcher {
    tx: Sender<WatchCommand>,
    dirty: Arc<AtomicBool>,
    desired: Vec<(PathBuf, bool)>,
    last_dirty_at: Option<Instant>,
}

impl Default for LibraryWatcher {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for LibraryWatcher {
    fn drop(&mut self) {
        // Send shutdown without joining so exiting never stalls on a cold HDD walk.
        let _ = self.tx.send(WatchCommand::Shutdown);
    }
}

impl LibraryWatcher {
    pub fn new() -> Self {
        let dirty = Arc::new(AtomicBool::new(false));
        let dirty_cb = Arc::clone(&dirty);
        let (tx, rx) = mpsc::channel();
        let _ = thread::Builder::new()
            .name("modtrak-library-watcher".to_owned())
            .spawn(move || watcher_loop(rx, dirty_cb));
        Self {
            tx,
            dirty,
            desired: Vec::new(),
            last_dirty_at: None,
        }
    }

    pub fn sync(&mut self, sources: &[LibrarySource]) {
        let desired: Vec<(PathBuf, bool)> = sources
            .iter()
            .filter_map(|src| {
                src.path
                    .on_host(None)
                    .ok()
                    .flatten()
                    .map(|p| (p, src.recursive))
            })
            .collect();
        if desired == self.desired {
            return;
        }
        self.desired = desired.clone();
        let _ = self.tx.send(WatchCommand::Sync(desired));
    }

    /// Returns `true` after a 500ms quiet period following filesystem events.
    pub fn poll_debounced(&mut self, now: Instant) -> bool {
        if self.dirty.swap(false, Ordering::AcqRel) {
            self.last_dirty_at = Some(now);
            return false;
        }
        if let Some(at) = self.last_dirty_at
            && now.saturating_duration_since(at) >= Duration::from_millis(500)
        {
            self.last_dirty_at = None;
            return true;
        }
        false
    }
}

fn watcher_loop(cmd_rx: Receiver<WatchCommand>, dirty_cb: Arc<AtomicBool>) {
    let mut watcher: Option<RecommendedWatcher> =
        notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
            let Ok(event) = event else {
                return;
            };
            if matches!(event.kind, EventKind::Access(_)) {
                return;
            }
            let relevant = event.paths.is_empty()
                || matches!(event.kind, EventKind::Remove(_))
                || event
                    .paths
                    .iter()
                    .any(|p| is_supported_extension(p) || p.is_dir());
            if relevant {
                dirty_cb.store(true, Ordering::Release);
            }
        })
        .ok();
    let Some(watcher) = watcher.as_mut() else {
        while let Ok(cmd) = cmd_rx.recv() {
            if matches!(cmd, WatchCommand::Shutdown) {
                break;
            }
        }
        return;
    };

    let mut watched: Vec<(PathBuf, bool)> = Vec::new();
    while let Ok(cmd) = cmd_rx.recv() {
        let mut desired = match cmd {
            WatchCommand::Sync(list) => list,
            WatchCommand::Shutdown => break,
        };
        let mut shutting_down = false;
        while let Ok(next) = cmd_rx.try_recv() {
            match next {
                WatchCommand::Sync(list) => desired = list,
                WatchCommand::Shutdown => {
                    shutting_down = true;
                    break;
                }
            }
        }
        if shutting_down {
            break;
        }

        for (old_path, old_rec) in &watched {
            if !desired.iter().any(|(p, r)| p == old_path && r == old_rec) {
                let _ = watcher.unwatch(old_path);
            }
        }
        let mut next_watched = Vec::with_capacity(desired.len());
        for (path, recursive) in desired {
            if watched.iter().any(|(p, r)| p == &path && *r == recursive) {
                next_watched.push((path, recursive));
                continue;
            }
            let mode = if recursive {
                RecursiveMode::Recursive
            } else {
                RecursiveMode::NonRecursive
            };
            if watcher.watch(&path, mode).is_ok() {
                next_watched.push((path, recursive));
            }
        }
        watched = next_watched;
    }
}
