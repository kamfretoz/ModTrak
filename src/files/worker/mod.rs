use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
        mpsc::SyncSender,
    },
    thread,
    time::{Duration, Instant},
};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

use super::Entry;
use crate::audio::midi::score::midi::{MidiTimeline, TimelineError};
use crate::{
    audio::{InspectedFileInfo, TrackerEngineChoice, inspect_audio_file},
    library::import::{self, Candidate, Mode},
    persistence::{
        self, CacheDb, DataDb, LoadedQueue, PlaylistListing, Settings, TrackBookmark,
        TrackLoopRegion, TrackLoudness,
    },
    queue::Availability,
};

#[path = "picker.rs"]
mod picker_work;


fn supported_file(path: &Path, is_dir: bool) -> bool {
    is_dir || (path.is_file() && crate::library::import::is_browsable_file(path))
}

fn is_hidden_entry(path: &Path, name: &std::ffi::OsStr) -> bool {
    if name.to_string_lossy().starts_with('.') {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        return std::fs::symlink_metadata(path)
            .is_ok_and(|meta| (meta.file_attributes() & FILE_ATTRIBUTE_HIDDEN) != 0);
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        false
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn windows_drive_entries() -> Vec<Entry> {
    use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;
    // SAFETY: `GetLogicalDrives` takes no arguments and returns a bitmask of available drive letters.
    let mask = unsafe { GetLogicalDrives() };
    let mut entries = Vec::new();
    for bit in 0..26_u32 {
        if (mask & (1_u32 << bit)) != 0 {
            let letter = (b'A' + bit as u8) as char;
            let name = format!("{letter}:\\");
            entries.push(Entry {
                path: PathBuf::from(&name),
                name,
                directory: true,
                parent: false,
                size: None,
            });
        }
    }
    entries
}

fn load(
    path: &Path,
    hidden: bool,
    keep: fn(&Path, bool) -> bool,
) -> std::io::Result<(PathBuf, Vec<Entry>)> {
    #[cfg(windows)]
    if path.as_os_str().is_empty() {
        return Ok((PathBuf::new(), windows_drive_entries()));
    }
    if crate::audio::archive::is_browsable_archive(path) && path.is_file() {
        let members = crate::audio::archive::list_playable_members(path)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err.to_string()))?;
        let mut entries = Vec::with_capacity(members.len() + 1);
        entries.push(Entry {
            path: path.parent().unwrap_or(path).to_path_buf(),
            name: "../".to_owned(),
            directory: true,
            parent: true,
            size: None,
        });
        for m in members {
            let vpath = PathBuf::from(format!(
                "{}{}{}",
                path.display(),
                crate::audio::archive::ARCHIVE_SEP,
                m.name
            ));
            let safe_name: String = m.name.chars().filter(|c| !c.is_control()).collect();
            entries.push(Entry {
                path: vpath,
                name: safe_name,
                directory: false,
                parent: false,
                size: Some(m.size),
            });
        }
        return Ok((path.to_path_buf(), entries));
    }
    let mut entries = Vec::new();
    for item in std::fs::read_dir(path)? {
        let item = item?;
        let entry_path = item.path();
        let file_name = item.file_name();
        if !hidden && is_hidden_entry(&entry_path, &file_name) {
            continue;
        }
        let is_dir = entry_path.is_dir();
        if !keep(&entry_path, is_dir) {
            continue;
        }
        let is_archive_dir = !is_dir && crate::audio::archive::is_browsable_archive(&entry_path);
        let directory = is_dir || is_archive_dir;
        entries.push(Entry {
            size: (!directory)
                .then(|| std::fs::metadata(&entry_path).ok().map(|m| m.len()))
                .flatten(),
            name: file_name.to_string_lossy().into_owned(),
            path: entry_path,
            directory,
            parent: false,
        });
    }
    entries.sort_by(|a, b| {
        b.directory
            .cmp(&a.directory)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    if let Some(parent) = path.parent() {
        entries.insert(
            0,
            Entry {
                path: parent.to_path_buf(),
                name: "../".to_owned(),
                directory: true,
                parent: true,
                size: None,
            },
        );
    } else {
        #[cfg(windows)]
        entries.insert(
            0,
            Entry {
                path: PathBuf::new(),
                name: "../".to_owned(),
                directory: true,
                parent: true,
                size: None,
            },
        );
    }
    Ok((path.to_path_buf(), entries))
}

pub(super) struct Request {
    pub id: u64,
    pub path: PathBuf,
    pub hidden: bool,
}

#[allow(clippy::large_enum_variant)]
pub(super) enum Reply {
    Startup {
        settings: Result<Option<Settings>, String>,
        session: Result<Option<LoadedQueue>, String>,
        track_user_data: HashMap<PathBuf, (bool, u64)>,
    },
    Saved {
        revision: u64,
        result: Result<(), String>,
    },
    Playlist {
        id: u64,
        result: Result<Option<LoadedQueue>, persistence::Error>,
    },
    PlaylistList {
        id: u64,
        result: Result<PlaylistListing, String>,
    },
    PlaylistDeleted {
        id: u64,
        name: String,
        result: Result<(), String>,
    },
    PlaylistRenamed {
        id: u64,
        from: String,
        to: String,
        result: Result<(), String>,
    },
    PlaylistExported {
        id: u64,
        dest: PathBuf,
        result: Result<(), String>,
    },
    Recovered {
        settings: bool,
        result: Result<(), String>,
    },
    Navigation {
        id: u64,
        result: std::io::Result<(PathBuf, Vec<Entry>)>,
    },
    Refresh {
        cwd: PathBuf,
        result: std::io::Result<(PathBuf, Vec<Entry>)>,
    },
    PickerListing {
        id: u64,
        result: std::io::Result<(PathBuf, Vec<Entry>)>,
    },
    PickerCandidate {
        id: u64,
        result: std::io::Result<PathBuf>,
    },
    Import {
        id: u64,
        result: Result<Vec<Candidate>, String>,
    },
    Timeline {
        id: u64,
        path: PathBuf,
        result: Result<MidiTimeline, TimelineError>,
    },
    FileInfo {
        id: u64,
        path: PathBuf,
        result: Result<InspectedFileInfo, String>,
    },
    TrackMarkers {
        id: u64,
        path: PathBuf,
        bookmarks: Vec<TrackBookmark>,
        loop_regions: Vec<TrackLoopRegion>,
        preferred_engine: Option<String>,
        overrides_toml: Option<String>,
        loudness_lufs: Option<f32>,
        error: Option<String>,
    },
}

pub(super) enum TrackMetaRequest {
    Load {
        id: u64,
        path: PathBuf,
        measure_loudness: bool,
        tracker_engine: TrackerEngineChoice,
    },
    SaveBookmark {
        id: u64,
        path: PathBuf,
        bookmark: TrackBookmark,
    },
    DeleteBookmark {
        id: u64,
        path: PathBuf,
        bookmark_id: i64,
    },
    SaveLoopRegion {
        id: u64,
        path: PathBuf,
        region: TrackLoopRegion,
    },
    DeleteLoopRegion {
        id: u64,
        path: PathBuf,
        region_id: i64,
    },
    SetPreferredEngine {
        path: PathBuf,
        engine: Option<String>,
    },
    SetTrackOverrides {
        path: PathBuf,
        toml: Option<String>,
    },
}

pub(super) struct SaveRequest {
    pub revision: u64,
    pub settings: Settings,
    pub queue: LoadedQueue,
}
#[allow(clippy::large_enum_variant)]
pub(super) enum PlaylistRequest {
    List {
        id: u64,
    },
    Load {
        id: u64,
        name: String,
    },
    LoadExternal {
        id: u64,
        path: PathBuf,
    },
    ExportExternal {
        id: u64,
        name: String,
        dest: PathBuf,
        format: crate::queue::m3u_pls::ExternalPlaylistFormat,
        overwrite: bool,
    },
    Save {
        id: u64,
        name: String,
        queue: LoadedQueue,
        overwrite: bool,
    },
    Delete {
        id: u64,
        name: String,
    },
    Rename {
        id: u64,
        from: String,
        to: String,
    },
}

pub(super) enum ImportSource {
    Text(String, Mode),
    Paths {
        paths: Vec<PathBuf>,
        recursive: bool,
    },
    Directory {
        path: PathBuf,
        hidden: bool,
    },
}
pub(super) struct ImportRequest {
    pub id: u64,
    pub source: ImportSource,
}

pub(super) struct InitialDirs {
    pub library: PathBuf,
    pub process: PathBuf,
}

pub(super) enum PickerMode {
    SoundFont,
    Directory,
}

pub(super) enum PickerAction {
    Start {
        accepted: Option<PathBuf>,
        library: Option<PathBuf>,
        mode: PickerMode,
    },
    Navigate(PathBuf),
    Home,
    SystemDir {
        current: PathBuf,
    },
    MusicDir,
    ToggleHidden {
        current: PathBuf,
        hidden: bool,
    },
    Text {
        text: String,
        base: PathBuf,
    },
    Pick {
        path: PathBuf,
        base: PathBuf,
    },
}
pub(super) struct PickerRequest {
    pub id: u64,
    pub action: PickerAction,
}

#[derive(Default)]
struct PendingWork {
    save: Option<SaveRequest>,
    recovery: Option<bool>,
    playlist: Option<PlaylistRequest>,
    track_favorites: HashMap<PathBuf, bool>,
    track_played: HashMap<PathBuf, u64>,
    track_meta: Vec<TrackMetaRequest>,
    import: Option<ImportRequest>,
    navigation: Option<Request>,
    picker: Option<PickerRequest>,
    timeline: Option<(u64, PathBuf)>,
    file_info: Option<(u64, PathBuf, TrackerEngineChoice)>,
    dir_dirty: bool,
}

impl PendingWork {
    fn is_empty(&self) -> bool {
        self.save.is_none()
            && self.playlist.is_none()
            && self.recovery.is_none()
            && self.track_favorites.is_empty()
            && self.track_played.is_empty()
            && self.track_meta.is_empty()
            && self.navigation.is_none()
            && self.picker.is_none()
            && self.import.is_none()
            && self.timeline.is_none()
            && self.file_info.is_none()
            && !self.dir_dirty
    }
}

#[derive(Default)]
struct Slot {
    pending: PendingWork,
    stop: bool,
}

pub(super) struct Mailbox {
    slot: Mutex<Slot>,
    wake: Condvar,
    timeline_id: AtomicU64,
    file_info_id: AtomicU64,
}

impl Mailbox {
    pub(super) fn new() -> Arc<Self> {
        Arc::new(Self {
            slot: Mutex::new(Slot::default()),
            wake: Condvar::new(),
            timeline_id: AtomicU64::new(0),
            file_info_id: AtomicU64::new(0),
        })
    }

    fn lock_slot(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn with_slot<R>(&self, notify: bool, f: impl FnOnce(&mut Slot) -> R) -> R {
        let mut slot = self.lock_slot();
        let out = f(&mut slot);
        if notify {
            self.wake.notify_one();
        }
        out
    }

    pub(super) fn navigate(&self, request: Request) {
        self.with_slot(true, |slot| slot.pending.navigation = Some(request));
    }

    pub(super) fn picker(&self, request: PickerRequest) {
        self.with_slot(true, |slot| slot.pending.picker = Some(request));
    }

    pub(super) fn cancel_picker(&self) {
        self.with_slot(false, |slot| slot.pending.picker = None);
    }

    pub(super) fn import(&self, request: ImportRequest) {
        self.with_slot(true, |slot| slot.pending.import = Some(request));
    }

    pub(super) fn save(&self, request: SaveRequest) {
        self.with_slot(true, |slot| slot.pending.save = Some(request));
    }

    pub(super) fn playlist(&self, request: PlaylistRequest) {
        self.with_slot(true, |slot| slot.pending.playlist = Some(request));
    }

    pub(super) fn recover(&self, settings: bool) {
        self.with_slot(true, |slot| slot.pending.recovery = Some(settings));
    }

    pub(super) fn set_track_favorite(&self, path: PathBuf, favorite: bool) {
        self.with_slot(true, |slot| {
            slot.pending.track_favorites.insert(path, favorite);
        });
    }

    pub(super) fn set_track_played(&self, path: PathBuf, last_played_secs: u64) {
        self.with_slot(true, |slot| {
            slot.pending.track_played.insert(path, last_played_secs);
        });
    }

    pub(super) fn track_meta(&self, req: TrackMetaRequest) {
        self.with_slot(true, |slot| {
            slot.pending.track_meta.push(req);
        });
    }

    pub(super) fn timeline(&self, id: u64, path: PathBuf) {
        self.timeline_id.store(id, Ordering::SeqCst);
        self.with_slot(true, |slot| slot.pending.timeline = Some((id, path)));
    }

    pub(super) fn cancel_timeline(&self, id: u64) {
        self.timeline_id.store(id, Ordering::SeqCst);
        self.with_slot(false, |slot| slot.pending.timeline = None);
    }

    pub(super) fn file_info(&self, id: u64, path: PathBuf, engine: TrackerEngineChoice) {
        self.file_info_id.store(id, Ordering::SeqCst);
        self.with_slot(true, |slot| {
            slot.pending.file_info = Some((id, path, engine))
        });
    }

    pub(super) fn stop(&self) {
        self.with_slot(true, |slot| {
            slot.stop = true;
            slot.pending = PendingWork::default();
            self.timeline_id.fetch_add(1, Ordering::SeqCst);
        });
    }

    pub(super) fn mark_dir_dirty(&self) {
        let mut slot = self.lock_slot();
        if !slot.stop {
            slot.pending.dir_dirty = true;
            self.wake.notify_one();
        }
    }
}

struct WorkerEnv {
    settings_path: Option<PathBuf>,
    data_db_path: Option<PathBuf>,
    data_db: Option<DataDb>,
    cache_db_path: Option<PathBuf>,
    cache_db: Option<CacheDb>,
    explorer_cwd: PathBuf,
}

impl WorkerEnv {
    fn new(explorer_cwd: PathBuf) -> Self {
        let locations = persistence::locations();
        let settings_path = locations
            .as_ref()
            .map(|(config, _)| config.join("settings.toml"));
        let data_db_path = locations
            .as_ref()
            .map(|(_, data)| persistence::data_db_path(data));
        let cache_db_path = persistence::cache_dir().map(|dir| persistence::cache_db_path(&dir));
        Self {
            settings_path,
            data_db_path,
            data_db: None,
            cache_db_path,
            cache_db: None,
            explorer_cwd,
        }
    }

    fn has_existing_data_db(&self) -> Result<bool, persistence::Error> {
        let path = self
            .data_db_path
            .as_ref()
            .ok_or(persistence::Error::Invalid("platform storage unavailable"))?;
        persistence::db::check_target_regular_or_missing(path)
    }

    fn ensure_data_db(&mut self) -> Result<&mut DataDb, persistence::Error> {
        if self.data_db.is_none() {
            let path = self
                .data_db_path
                .as_ref()
                .ok_or(persistence::Error::Invalid("platform storage unavailable"))?;
            self.data_db = Some(DataDb::open(path)?);
        }
        self.data_db
            .as_mut()
            .ok_or(persistence::Error::Invalid("platform storage unavailable"))
    }

    fn ensure_cache_db(&mut self) -> Result<&mut CacheDb, persistence::Error> {
        if self.cache_db.is_none() {
            let path = self
                .cache_db_path
                .as_ref()
                .ok_or(persistence::Error::Invalid("platform cache unavailable"))?;
            self.cache_db = Some(CacheDb::open_or_recreate(path)?);
        }
        self.cache_db
            .as_mut()
            .ok_or(persistence::Error::Invalid("platform cache unavailable"))
    }

    fn lookup_or_measure_loudness(
        &mut self,
        path: &Path,
        measure_if_missing: bool,
        tracker_engine: TrackerEngineChoice,
    ) -> Option<f32> {
        let meta = std::fs::symlink_metadata(path).ok()?;
        if !meta.file_type().is_file() || meta.len() > 64 * 1024 * 1024 {
            return None;
        }
        let size = meta.len();
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        if let Ok(cache) = self.ensure_cache_db()
            && let Ok(Some(cached)) = cache.get_loudness(path, size, mtime)
        {
            return Some(cached.integrated_lufs as f32);
        }
        if !measure_if_missing || import::is_midi_extension(path) || import::is_chip_extension(path)
        {
            return None;
        }
        let (lufs, peak_db) =
            crate::audio::export::measure_file_loudness(path, tracker_engine, 48_000).ok()?;
        if let Ok(cache) = self.ensure_cache_db() {
            let _ = cache.upsert_loudness(
                path,
                &TrackLoudness {
                    size,
                    mtime_secs: mtime,
                    integrated_lufs: lufs,
                    true_peak_db: peak_db,
                    measured_at: 0,
                },
            );
        }
        Some(lufs as f32)
    }
}

fn wait_for_work(mailbox: &Mailbox, last_fs_event: Option<Instant>) -> Option<PendingWork> {
    let mut slot = mailbox.lock_slot();
    while !slot.stop && slot.pending.is_empty() {
        if let Some(at) = last_fs_event {
            let remaining = Duration::from_millis(80).saturating_sub(at.elapsed());
            if remaining.is_zero() {
                break;
            }
            let (next_slot, timeout) = mailbox
                .wake
                .wait_timeout(slot, remaining)
                .unwrap_or_else(PoisonError::into_inner);
            slot = next_slot;
            if timeout.timed_out() {
                break;
            }
        } else {
            slot = mailbox
                .wake
                .wait(slot)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
    if slot.stop {
        return None;
    }
    Some(std::mem::take(&mut slot.pending))
}

fn send_startup(env: &mut WorkerEnv, replies: &SyncSender<Reply>) -> bool {
    let settings = match env.settings_path.as_ref() {
        None => Err("platform storage unavailable".to_owned()),
        Some(path) => match persistence::read_bounded(path) {
            Ok(text) => toml::from_str::<Settings>(&text)
                .map_err(|error| error.to_string())
                .and_then(|mut settings| {
                    settings.validate().map_err(|error| error.to_string())?;
                    Ok(settings)
                })
                .map(Some),
            Err(persistence::Error::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(None)
            }
            Err(error) => Err(format!("settings: {error}")),
        },
    };
    let (session, track_user_data, initial_playlists) = match env.has_existing_data_db() {
        Err(persistence::Error::Invalid(msg)) => {
            (Err(msg.to_owned()), HashMap::new(), Err(msg.to_owned()))
        }
        Err(error) => (
            Err(format!("session: {error}")),
            HashMap::new(),
            Err(error.to_string()),
        ),
        Ok(false) => (Ok(None), HashMap::new(), Ok(PlaylistListing::default())),
        Ok(true) => match env.ensure_data_db() {
            Ok(db) => {
                let session = db
                    .load_session()
                    .map(|opt| opt.map(mark_missing))
                    .map_err(|error| format!("session: {error}"));
                let user_data = db.load_track_user_data().unwrap_or_default();
                let playlists = db.list_playlists().map_err(|error| error.to_string());
                (session, user_data, playlists)
            }
            Err(error) => (
                Err(format!("session: {error}")),
                HashMap::new(),
                Err(error.to_string()),
            ),
        },
    };
    if replies
        .send(Reply::Startup {
            settings,
            session,
            track_user_data,
        })
        .is_err()
    {
        return false;
    }
    replies
        .send(Reply::PlaylistList {
            id: 0,
            result: initial_playlists,
        })
        .is_ok()
}

fn handle_save(
    env: &mut WorkerEnv,
    mailbox: &Mailbox,
    save: SaveRequest,
    replies: &SyncSender<Reply>,
) -> bool {
    let _ = mailbox;
    let result = match (env.settings_path.clone(), env.data_db_path.is_some()) {
        (Some(settings), true) => persistence::db::ValidatedQueue::from_loaded(&save.queue)
            .and_then(|validated| {
                persistence::save_settings(&settings, &save.settings)?;
                env.ensure_data_db()?.save_validated_session(&validated)
            })
            .map_err(|error| error.to_string()),
        _ => Err("platform storage unavailable".to_owned()),
    };
    replies
        .send(Reply::Saved {
            revision: save.revision,
            result,
        })
        .is_ok()
}

fn handle_recovery(env: &mut WorkerEnv, settings: bool, replies: &SyncSender<Reply>) -> bool {
    if !settings {
        env.data_db = None;
    }
    let path = if settings {
        env.settings_path.as_ref()
    } else {
        env.data_db_path.as_ref()
    };
    let result = path
        .ok_or_else(|| "platform storage unavailable".to_owned())
        .and_then(|path| {
            backup_corrupt(path).map_err(|error| error.to_string())?;
            if !settings {
                persistence::db::remove_sqlite_sidecars(path);
            }
            Ok(())
        });
    replies.send(Reply::Recovered { settings, result }).is_ok()
}

fn handle_track_user_data(
    env: &mut WorkerEnv,
    favorites: HashMap<PathBuf, bool>,
    played: HashMap<PathBuf, u64>,
) {
    if favorites.is_empty() && played.is_empty() {
        return;
    }
    let db = match env.ensure_data_db() {
        Ok(db) => db,
        Err(error) => {
            log::warn!("Failed to open data database for track user data: {error}");
            return;
        }
    };
    for (path, favorite) in favorites {
        if let Err(error) = db.set_track_favorite(&path, favorite) {
            log::warn!(
                "Failed to persist favorite for '{}': {error}",
                path.display()
            );
        }
    }
    for (path, secs) in played {
        if let Err(error) = db.set_track_last_played(&path, secs) {
            log::warn!(
                "Failed to persist play timestamp for '{}': {error}",
                path.display()
            );
        }
    }
}

fn send_track_markers(
    env: &mut WorkerEnv,
    id: u64,
    path: PathBuf,
    loudness_lufs: Option<f32>,
    error: Option<String>,
    replies: &SyncSender<Reply>,
) -> bool {
    let (bookmarks, loop_regions, preferred_engine, overrides_toml, load_err) =
        match env.has_existing_data_db() {
            Ok(false) => (Vec::new(), Vec::new(), None, None, None),
            Ok(true) => match env.ensure_data_db() {
                Ok(db) => (
                    db.list_bookmarks(&path).unwrap_or_default(),
                    db.list_loop_regions(&path).unwrap_or_default(),
                    db.get_preferred_engine(&path).ok().flatten(),
                    db.get_track_overrides(&path).ok().flatten(),
                    None,
                ),
                Err(err) => (Vec::new(), Vec::new(), None, None, Some(err.to_string())),
            },
            Err(err) => (Vec::new(), Vec::new(), None, None, Some(err.to_string())),
        };
    replies
        .send(Reply::TrackMarkers {
            id,
            path,
            bookmarks,
            loop_regions,
            preferred_engine,
            overrides_toml,
            loudness_lufs,
            error: error.or(load_err),
        })
        .is_ok()
}

fn handle_track_meta(
    env: &mut WorkerEnv,
    requests: Vec<TrackMetaRequest>,
    replies: &SyncSender<Reply>,
) -> bool {
    for req in requests {
        match req {
            TrackMetaRequest::Load {
                id,
                path,
                measure_loudness,
                tracker_engine,
            } => {
                let lufs = env.lookup_or_measure_loudness(&path, measure_loudness, tracker_engine);
                if !send_track_markers(env, id, path, lufs, None, replies) {
                    return false;
                }
            }
            TrackMetaRequest::SaveBookmark { id, path, bookmark } => {
                let err = env
                    .ensure_data_db()
                    .and_then(|db| db.upsert_bookmark(&path, &bookmark).map(|_| ()))
                    .err()
                    .map(|e| e.to_string());
                if !send_track_markers(env, id, path, None, err, replies) {
                    return false;
                }
            }
            TrackMetaRequest::DeleteBookmark {
                id,
                path,
                bookmark_id,
            } => {
                let err = env
                    .ensure_data_db()
                    .and_then(|db| db.delete_bookmark(bookmark_id).map(|_| ()))
                    .err()
                    .map(|e| e.to_string());
                if !send_track_markers(env, id, path, None, err, replies) {
                    return false;
                }
            }
            TrackMetaRequest::SaveLoopRegion { id, path, region } => {
                let err = env
                    .ensure_data_db()
                    .and_then(|db| db.save_loop_region(&path, &region).map(|_| ()))
                    .err()
                    .map(|e| e.to_string());
                if !send_track_markers(env, id, path, None, err, replies) {
                    return false;
                }
            }
            TrackMetaRequest::DeleteLoopRegion {
                id,
                path,
                region_id,
            } => {
                let err = env
                    .ensure_data_db()
                    .and_then(|db| db.delete_loop_region(region_id).map(|_| ()))
                    .err()
                    .map(|e| e.to_string());
                if !send_track_markers(env, id, path, None, err, replies) {
                    return false;
                }
            }
            TrackMetaRequest::SetPreferredEngine { path, engine } => {
                if let Ok(db) = env.ensure_data_db()
                    && let Err(err) = db.set_preferred_engine(&path, engine.as_deref())
                {
                    log::warn!(
                        "Failed to persist preferred engine for '{}': {err}",
                        path.display()
                    );
                }
            }
            TrackMetaRequest::SetTrackOverrides { path, toml } => {
                if let Ok(db) = env.ensure_data_db()
                    && let Err(err) = db.set_track_overrides(&path, toml.as_deref())
                {
                    log::warn!(
                        "Failed to persist track overrides for '{}': {err}",
                        path.display()
                    );
                }
            }
        }
    }
    true
}

fn handle_playlist(
    env: &mut WorkerEnv,
    mailbox: &Mailbox,
    request: PlaylistRequest,
    replies: &SyncSender<Reply>,
) -> bool {
    let _ = mailbox;
    match request {
        PlaylistRequest::List { id } => {
            let result = match env.has_existing_data_db() {
                Ok(false) => Ok(PlaylistListing::default()),
                Ok(true) => env
                    .ensure_data_db()
                    .and_then(|db| db.list_playlists())
                    .map_err(|error| error.to_string()),
                Err(error) => Err(error.to_string()),
            };
            replies.send(Reply::PlaylistList { id, result }).is_ok()
        }
        PlaylistRequest::Delete { id, name } => {
            let result = persistence::validate_playlist_name(&name)
                .and_then(|()| {
                    if !env.has_existing_data_db()? {
                        return Err(persistence::Error::Io(std::io::Error::new(
                            std::io::ErrorKind::NotFound,
                            format!("playlist '{name}' not found"),
                        )));
                    }
                    env.ensure_data_db()?.delete_playlist(&name)
                })
                .map_err(|error| error.to_string());
            let ok = result.is_ok();
            if replies
                .send(Reply::PlaylistDeleted { id, name, result })
                .is_err()
            {
                return false;
            }
            if ok {
                let list = env
                    .ensure_data_db()
                    .and_then(|db| db.list_playlists())
                    .map_err(|error| error.to_string());
                return replies
                    .send(Reply::PlaylistList { id, result: list })
                    .is_ok();
            }
            true
        }
        PlaylistRequest::Rename { id, from, to } => {
            let result = persistence::validate_playlist_name(&from)
                .and_then(|()| persistence::validate_playlist_name(&to))
                .and_then(|()| {
                    if !env.has_existing_data_db()? {
                        return Err(persistence::Error::Io(std::io::Error::new(
                            std::io::ErrorKind::NotFound,
                            format!("playlist '{from}' not found"),
                        )));
                    }
                    env.ensure_data_db()?.rename_playlist(&from, &to)
                })
                .map_err(|error| error.to_string());
            let ok = result.is_ok();
            if replies
                .send(Reply::PlaylistRenamed {
                    id,
                    from,
                    to,
                    result,
                })
                .is_err()
            {
                return false;
            }
            if ok {
                let list = env
                    .ensure_data_db()
                    .and_then(|db| db.list_playlists())
                    .map_err(|error| error.to_string());
                return replies
                    .send(Reply::PlaylistList { id, result: list })
                    .is_ok();
            }
            true
        }
        PlaylistRequest::Load { id, name } => {
            let result = persistence::validate_playlist_name(&name)
                .and_then(|()| {
                    if !env.has_existing_data_db()? {
                        return Err(persistence::Error::Io(std::io::Error::new(
                            std::io::ErrorKind::NotFound,
                            format!("playlist '{name}' not found"),
                        )));
                    }
                    env.ensure_data_db()?.load_playlist(&name)
                })
                .map(mark_missing)
                .map(Some);
            replies.send(Reply::Playlist { id, result }).is_ok()
        }
        PlaylistRequest::LoadExternal { id, path } => {
            let result = crate::queue::m3u_pls::read_external_playlist(&path)
                .map(mark_missing)
                .map(Some);
            replies.send(Reply::Playlist { id, result }).is_ok()
        }
        PlaylistRequest::ExportExternal {
            id,
            name,
            dest,
            format,
            overwrite,
        } => {
            let result = persistence::validate_playlist_name(&name)
                .and_then(|()| {
                    if !env.has_existing_data_db()? {
                        return Err(persistence::Error::Io(std::io::Error::new(
                            std::io::ErrorKind::NotFound,
                            format!("playlist '{name}' not found"),
                        )));
                    }
                    let loaded = env.ensure_data_db()?.load_playlist(&name)?;
                    crate::queue::m3u_pls::write_external_playlist(
                        &dest, &loaded, format, overwrite,
                    )
                })
                .map_err(|error| error.to_string());
            replies
                .send(Reply::PlaylistExported { id, dest, result })
                .is_ok()
        }
        PlaylistRequest::Save {
            id,
            name,
            queue,
            overwrite,
        } => {
            let result = persistence::validate_playlist_name(&name)
                .and_then(|()| persistence::db::ValidatedQueue::from_loaded(&queue))
                .and_then(|validated| {
                    let db = env.ensure_data_db()?;
                    db.save_validated_playlist(&name, &validated, overwrite)
                });
            let ok = result.is_ok();
            if replies
                .send(Reply::Playlist {
                    id,
                    result: result.map(|()| None),
                })
                .is_err()
            {
                return false;
            }
            if ok {
                let list = env
                    .ensure_data_db()
                    .and_then(|db| db.list_playlists())
                    .map_err(|error| error.to_string());
                return replies
                    .send(Reply::PlaylistList { id, result: list })
                    .is_ok();
            }
            true
        }
    }
}

fn handle_import(explorer_cwd: &Path, request: ImportRequest, replies: &SyncSender<Reply>) -> bool {
    let resolve = |path: PathBuf| {
        if path.is_absolute() {
            path
        } else {
            explorer_cwd.join(path)
        }
    };
    let result = match request.source {
        ImportSource::Text(text, mode) => import::parse(&text, mode)
            .map(|paths| import::validate(paths.into_iter().map(resolve).collect())),
        ImportSource::Paths { paths, recursive } => {
            if !recursive {
                if paths.len() > import::MAX_PATHS {
                    Err("more than 10,000 paths".to_owned())
                } else {
                    Ok(import::validate(paths.into_iter().map(resolve).collect()))
                }
            } else {
                let mut candidates = Vec::new();
                let mut error = None;
                for path in paths {
                    let resolved = resolve(path);
                    if std::fs::metadata(&resolved).is_ok_and(|meta| meta.is_dir()) {
                        match import::collect_directory(&resolved, false) {
                            Ok(collected) => {
                                for file in collected {
                                    if candidates.len() >= import::MAX_PATHS {
                                        error = Some("more than 10,000 paths".to_owned());
                                        break;
                                    }
                                    candidates.push(Candidate {
                                        path: file,
                                        kind: import::Kind::File,
                                    });
                                }
                            }
                            Err(err) => {
                                error = Some(err);
                                break;
                            }
                        }
                    } else {
                        for candidate in import::validate(vec![resolved]) {
                            if candidates.len() >= import::MAX_PATHS {
                                error = Some("more than 10,000 paths".to_owned());
                                break;
                            }
                            candidates.push(candidate);
                        }
                    }
                    if error.is_some() {
                        break;
                    }
                }
                match error {
                    Some(err) => Err(err),
                    None => Ok(candidates),
                }
            }
        }
        ImportSource::Directory { path, hidden } => {
            import::collect_directory(&resolve(path), hidden).map(|paths| {
                paths
                    .into_iter()
                    .map(|path| Candidate {
                        path,
                        kind: import::Kind::File,
                    })
                    .collect()
            })
        }
    };
    replies
        .send(Reply::Import {
            id: request.id,
            result,
        })
        .is_ok()
}

pub(super) fn spawn(
    mailbox: Arc<Mailbox>,
    replies: SyncSender<Reply>,
    dirs: InitialDirs,
) -> std::io::Result<thread::JoinHandle<()>> {
    thread::Builder::new()
        .name("modtrak-filesystem".to_owned())
        .spawn(move || {
            crate::concurrency::set_current_thread_nice(15);
            let mut env = WorkerEnv::new(dirs.library.clone());
            if !send_startup(&mut env, &replies) {
                return;
            }
            let mut picker = picker_work::WorkerPicker::new(dirs.process);
            let initial_cwd = if dirs.library.is_dir() {
                dirs.library
            } else {
                std::env::temp_dir()
            };
            let watch_mailbox = Arc::clone(&mailbox);
            let mut watcher =
                notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                    if let Ok(event) = event
                        && !matches!(event.kind, EventKind::Access(_))
                    {
                        watch_mailbox.mark_dir_dirty();
                    }
                })
                .ok();
            let mut watched_dir = None;
            let mut current_hidden = false;
            let mut last_fs_event: Option<Instant> = None;
            update_watch(&mut watcher, &mut watched_dir, &initial_cwd);
            while let Some(work) = wait_for_work(&mailbox, last_fs_event) {
                if work.dir_dirty {
                    last_fs_event = Some(Instant::now());
                }
                if let Some(save) = work.save
                    && !handle_save(&mut env, &mailbox, save, &replies)
                {
                    break;
                }
                if let Some(settings) = work.recovery
                    && !handle_recovery(&mut env, settings, &replies)
                {
                    break;
                }
                if let Some(request) = work.playlist
                    && !handle_playlist(&mut env, &mailbox, request, &replies)
                {
                    break;
                }
                if !work.track_favorites.is_empty() || !work.track_played.is_empty() {
                    handle_track_user_data(&mut env, work.track_favorites, work.track_played);
                }
                if !work.track_meta.is_empty()
                    && !handle_track_meta(&mut env, work.track_meta, &replies)
                {
                    break;
                }
                if let Some(request) = work.import
                    && !handle_import(&env.explorer_cwd, request, &replies)
                {
                    break;
                }
                if let Some(request) = work.navigation {
                    let result = load(&request.path, request.hidden, supported_file);
                    if let Ok((cwd, _)) = &result {
                        current_hidden = request.hidden;
                        last_fs_event = None;
                        update_watch(&mut watcher, &mut watched_dir, cwd);
                    }
                    if replies
                        .send(Reply::Navigation {
                            id: request.id,
                            result,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
                if let Some(at) = last_fs_event
                    && at.elapsed() >= Duration::from_millis(80)
                {
                    last_fs_event = None;
                    if let Some(cwd) = watched_dir.as_ref() {
                        let result = load(cwd, current_hidden, supported_file);
                        if replies
                            .send(Reply::Refresh {
                                cwd: cwd.clone(),
                                result,
                            })
                            .is_err()
                        {
                            break;
                        }
                    }
                }
                if let Some(request) = work.picker {
                    if replies.send(picker.execute(request)).is_err() {
                        break;
                    }
                }
                if let Some((id, path)) = work.timeline {
                    let result = MidiTimeline::open(&path, || {
                        mailbox.timeline_id.load(Ordering::SeqCst) == id
                    });
                    if mailbox.timeline_id.load(Ordering::SeqCst) == id
                        && replies.send(Reply::Timeline { id, path, result }).is_err()
                    {
                        break;
                    }
                }
                if let Some((id, path, engine)) = work.file_info {
                    let result = inspect_audio_file(&path, engine);
                    if mailbox.file_info_id.load(Ordering::SeqCst) == id
                        && replies.send(Reply::FileInfo { id, path, result }).is_err()
                    {
                        break;
                    }
                }
            }
        })
}

fn update_watch(
    watcher: &mut Option<RecommendedWatcher>,
    watched_dir: &mut Option<PathBuf>,
    next_dir: &Path,
) {
    if next_dir.as_os_str().is_empty() {
        if let (Some(watcher), Some(old_dir)) = (watcher.as_mut(), watched_dir.take()) {
            let _ = watcher.unwatch(&old_dir);
        }
        return;
    }
    if watched_dir.as_deref() == Some(next_dir) {
        return;
    }
    let Some(watcher) = watcher.as_mut() else {
        return;
    };
    if let Some(old_dir) = watched_dir.take() {
        let _ = watcher.unwatch(&old_dir);
    }
    if watcher.watch(next_dir, RecursiveMode::NonRecursive).is_ok() {
        *watched_dir = Some(next_dir.to_path_buf());
    }
}

fn mark_missing(mut loaded: LoadedQueue) -> LoadedQueue {
    let missing: Vec<_> = loaded
        .entries()
        .iter()
        .filter(|entry| !entry.path.as_os_str().is_empty() && !entry.path.is_file())
        .map(|entry| entry.id)
        .collect();
    for id in missing {
        loaded.set_availability(
            id,
            Availability::Unavailable("file missing or unavailable".to_owned()),
        );
    }
    loaded
}

fn backup_corrupt(path: &std::path::Path) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("state has no parent"))?;
    let backup = tempfile::Builder::new()
        .prefix("modtrak-corrupt-")
        .tempfile_in(parent)?;
    let backup_path = backup.path().to_path_buf();
    drop(backup);
    // The original bytes are moved aside only after explicit user confirmation.
    std::fs::rename(path, backup_path)
}
