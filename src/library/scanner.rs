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

use modtrak_audio_core::TrackerEngineChoice;
use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use walkdir::WalkDir;

use crate::{
    audio::midi::smf,
    audio::{read, tracker::Tracker},
    library::import::{is_chip_extension, is_midi_extension, is_supported_extension},
    persistence::{CacheDb, LibrarySource},
};

use super::{LibraryEntry, MAX_LIBRARY_ENTRIES, mtime_to_secs};

const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const BATCH_SIZE: usize = 512;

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

fn flush_probe_batch(
    candidates: &[(PathBuf, u64, u64)],
    generation: u64,
    tracker_engine: TrackerEngineChoice,
    chip_cache: &crate::audio::chip::ChipScanCache,
    active_generation: &AtomicU64,
    evt_tx: &Sender<ScanEvent>,
    cache_db: Option<&mut CacheDb>,
) {
    if candidates.is_empty() || active_generation.load(Ordering::Acquire) != generation {
        return;
    }
    let workers = thread::available_parallelism()
        .map_or(2, |n| n.get())
        .clamp(1, 4)
        .min(candidates.len());
    let entries = if workers <= 1 {
        let mut entries = Vec::with_capacity(candidates.len());
        for (path, size, mtime_secs) in candidates {
            if active_generation.load(Ordering::Acquire) != generation {
                return;
            }
            if let Some(entry) =
                probe_entry(path, *size, *mtime_secs, tracker_engine, chip_cache, || {
                    active_generation.load(Ordering::Acquire) == generation
                })
            {
                entries.push(entry);
            }
        }
        entries
    } else {
        let next_idx = AtomicUsize::new(0);
        let out = Mutex::new(Vec::with_capacity(candidates.len()));
        thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    loop {
                        if active_generation.load(Ordering::Acquire) != generation {
                            break;
                        }
                        let idx = next_idx.fetch_add(1, Ordering::Relaxed);
                        let Some((path, size, mtime_secs)) = candidates.get(idx) else {
                            break;
                        };
                        if let Some(entry) = probe_entry(
                            path,
                            *size,
                            *mtime_secs,
                            tracker_engine,
                            chip_cache,
                            || active_generation.load(Ordering::Acquire) == generation,
                        ) && let Ok(mut guard) = out.lock()
                        {
                            guard.push(entry);
                        }
                    }
                });
            }
        });
        if active_generation.load(Ordering::Acquire) != generation {
            return;
        }
        out.lock()
            .map(|mut guard| std::mem::take(&mut *guard))
            .unwrap_or_default()
    };
    if !entries.is_empty() && active_generation.load(Ordering::Acquire) == generation {
        if let Some(db) = cache_db
            && let Err(err) = db.upsert_batch(&entries)
        {
            log::warn!("Failed to persist scanned library batch: {err}");
        }
        let _ = evt_tx.send(ScanEvent::Batch {
            generation,
            entries,
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn run_scan(
    generation: u64,
    sources: &[LibrarySource],
    known: &HashMap<PathBuf, (u64, u64)>,
    missing_sid_durations: &HashSet<PathBuf>,
    tracker_engine: TrackerEngineChoice,
    active_generation: &AtomicU64,
    evt_tx: &Sender<ScanEvent>,
    mut cache_db: Option<&mut CacheDb>,
) {
    let mut seen_paths = HashSet::new();
    let mut candidates: Vec<(PathBuf, u64, u64)> = Vec::with_capacity(BATCH_SIZE);
    let mut scanned = 0_usize;
    let mut first_error: Option<String> = None;
    let chip_cache = crate::audio::chip::ChipScanCache::default();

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

        let mut walker = WalkDir::new(&root).follow_links(true);
        if !source.recursive {
            walker = walker.max_depth(1);
        }

        for entry in walker {
            if active_generation.load(Ordering::SeqCst) != generation {
                return;
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => {
                    if error.depth() == 0 && first_error.is_none() {
                        first_error = Some(format!("{}: {error}", root.display()));
                    }
                    continue;
                }
            };
            if !entry.file_type().is_file() || !is_supported_extension(entry.path()) {
                continue;
            }
            if seen_paths.len() >= MAX_LIBRARY_ENTRIES {
                break;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let path = entry.into_path();
            if !seen_paths.insert(path.clone()) {
                continue;
            }
            scanned += 1;
            if scanned.is_multiple_of(64) {
                let _ = evt_tx.send(ScanEvent::Progress {
                    generation,
                    scanned,
                });
            }

            let size = meta.len();
            if size > MAX_FILE_BYTES {
                continue;
            }
            let mtime_secs = meta.modified().map(mtime_to_secs).unwrap_or(0);
            let size_mtime_match = known.get(&path) == Some(&(size, mtime_secs));
            let needs_hvsc_backfill = size_mtime_match
                && missing_sid_durations.contains(&path)
                && chip_cache.has_songlengths(&path);
            if size_mtime_match && !needs_hvsc_backfill {
                continue;
            }

            candidates.push((path, size, mtime_secs));
            if candidates.len() >= BATCH_SIZE {
                flush_probe_batch(
                    &candidates,
                    generation,
                    tracker_engine,
                    &chip_cache,
                    active_generation,
                    evt_tx,
                    cache_db.as_deref_mut(),
                );
                candidates.clear();
            }
        }
    }

    if active_generation.load(Ordering::SeqCst) != generation {
        return;
    }
    flush_probe_batch(
        &candidates,
        generation,
        tracker_engine,
        &chip_cache,
        active_generation,
        evt_tx,
        cache_db.as_deref_mut(),
    );
    if let Some(db) = cache_db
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
    tracker_engine: TrackerEngineChoice,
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
        let parsed = smf::parse_smf(&bytes, &mut continue_fn).ok()?;
        let secs = smf::walk_timed_events(&parsed, continue_fn, |_, _, _| {}).ok();
        let duration = secs
            .filter(|value| value.is_finite() && *value >= 0.0)
            .map(crate::secs_to_duration);
        let title = path
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        return Some(LibraryEntry::new(
            path.to_path_buf(),
            title,
            "MID".to_owned(),
            16,
            duration,
            size,
            mtime_secs,
        ));
    }

    // Use a reentrant backend for background scanning so replayer global-state
    // locks never stall the scanner or cause unrelated formats to be skipped.
    let scan_engine = if crate::audio::registry::available_tracker_engines()
        .contains(&TrackerEngineChoice::OpenMpt)
    {
        TrackerEngineChoice::OpenMpt
    } else if crate::audio::registry::available_tracker_engines()
        .contains(&TrackerEngineChoice::LibXmp)
    {
        TrackerEngineChoice::LibXmp
    } else {
        tracker_engine
    };

    let bytes = read::read_bounded_regular(path, MAX_FILE_BYTES).ok();
    if let Some(bytes) = bytes.as_deref()
        && let Some(meta) = crate::audio::registry::probe_tracker_metadata(bytes)
    {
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

    if let Ok(mut tracker) = Tracker::load_with_engine(path, 48_000, scan_engine) {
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

    let bytes = bytes?;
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
            if let Ok(event) = event
                && !matches!(event.kind, EventKind::Access(_))
            {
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
