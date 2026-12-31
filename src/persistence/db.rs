use std::{
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use rusqlite::{Connection, ErrorCode, OptionalExtension, params};

use crate::{
    EntryId,
    library::{LibraryEntry, MAX_LIBRARY_ENTRIES, prune_entries_for_sources},
    persistence::{
        LibrarySource, MAX_BYTES, MAX_SAVED_PLAYLISTS, PlaylistListing, SavedPlaylistSummary,
    },
    queue::{Availability, Entry, MAX_ENTRIES, Queue, Repeat},
};

use super::{
    Error, LoadedQueue,
    path::{NativePath, decode_host_path, encode_host_path},
    validate_playlist_name,
};

pub const DATA_SCHEMA_VERSION: u32 = 3;
pub const CACHE_SCHEMA_VERSION: u32 = 6;
pub const SCHEMA_VERSION: u32 = DATA_SCHEMA_VERSION;

#[derive(Debug, Clone, PartialEq)]
pub struct CachedSubsong {
    pub idx: usize,
    pub title: String,
    pub duration_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CachedChipInfo {
    pub chip_name: String,
    pub clock_mode: String,
    pub subsong_count: usize,
    pub author: String,
    pub copyright: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrackLoudness {
    pub size: u64,
    pub mtime_secs: u64,
    pub integrated_lufs: f64,
    pub true_peak_db: f64,
    pub measured_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrackBookmark {
    pub id: i64,
    pub slot: Option<u8>,
    pub label: String,
    pub order: Option<usize>,
    pub row: Option<usize>,
    pub seconds: Option<f64>,
    pub created_at: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TrackLoopRegion {
    pub id: i64,
    pub label: String,
    pub start_order: Option<usize>,
    pub start_row: Option<usize>,
    pub end_order: Option<usize>,
    pub end_row: Option<usize>,
    pub start_secs: Option<f64>,
    pub end_secs: Option<f64>,
    pub created_at: i64,
}

const DATA_SCHEMA_V1: &str = "
CREATE TABLE IF NOT EXISTS session_state (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    selected_entry_id INTEGER,
    current_entry_id INTEGER,
    repeat TEXT NOT NULL,
    shuffle INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS session_entries (
    position INTEGER PRIMARY KEY,
    entry_id INTEGER NOT NULL UNIQUE CHECK (entry_id > 0),
    path_platform TEXT NOT NULL,
    path_kind TEXT NOT NULL,
    path_bytes BLOB NOT NULL,
    title TEXT NOT NULL,
    duration_seconds REAL,
    unavailable TEXT
);

CREATE TABLE IF NOT EXISTS playlists (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    selected_entry_id INTEGER,
    current_entry_id INTEGER,
    repeat TEXT NOT NULL,
    shuffle INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS playlist_entries (
    playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    entry_id INTEGER NOT NULL CHECK (entry_id > 0),
    path_platform TEXT NOT NULL,
    path_kind TEXT NOT NULL,
    path_bytes BLOB NOT NULL,
    title TEXT NOT NULL,
    duration_seconds REAL,
    unavailable TEXT,
    PRIMARY KEY (playlist_id, position),
    UNIQUE (playlist_id, entry_id)
);

CREATE TABLE IF NOT EXISTS track_user_data (
    path_bytes BLOB PRIMARY KEY,
    favorite INTEGER NOT NULL DEFAULT 0,
    last_played_secs INTEGER NOT NULL DEFAULT 0,
    overrides_toml TEXT
);

PRAGMA user_version = 1;
";

const DATA_MIGRATE_V1_TO_V2: &str = "
CREATE TABLE IF NOT EXISTS track_bookmarks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path_bytes BLOB NOT NULL,
    slot INTEGER,
    label TEXT NOT NULL,
    order_idx INTEGER,
    row_idx INTEGER,
    seconds REAL,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_track_bookmarks_path ON track_bookmarks(path_bytes);

CREATE TABLE IF NOT EXISTS track_loop_regions (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    path_bytes BLOB NOT NULL,
    label TEXT NOT NULL,
    start_order INTEGER,
    start_row INTEGER,
    end_order INTEGER,
    end_row INTEGER,
    start_secs REAL,
    end_secs REAL,
    created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_track_loop_regions_path ON track_loop_regions(path_bytes);

ALTER TABLE track_user_data ADD COLUMN preferred_engine TEXT;
PRAGMA user_version = 2;
";

const DATA_MIGRATE_V2_TO_V3: &str = "
ALTER TABLE track_user_data ADD COLUMN play_count INTEGER NOT NULL DEFAULT 0;
ALTER TABLE track_user_data ADD COLUMN tags TEXT NOT NULL DEFAULT '';
CREATE TABLE IF NOT EXISTS smart_playlists (
    name TEXT PRIMARY KEY,
    query TEXT NOT NULL,
    updated_at INTEGER NOT NULL
);
PRAGMA user_version = 3;
";

const CACHE_SCHEMA_V1: &str = "
CREATE TABLE IF NOT EXISTS library_tracks (
    path_bytes BLOB PRIMARY KEY,
    title TEXT NOT NULL,
    format TEXT NOT NULL,
    channels INTEGER NOT NULL,
    duration_ms INTEGER,
    size INTEGER NOT NULL,
    mtime_secs INTEGER NOT NULL
);

PRAGMA user_version = 1;
";

const CACHE_MIGRATE_V1_TO_V2: &str = "
CREATE TABLE IF NOT EXISTS track_loudness (
    path_bytes BLOB PRIMARY KEY,
    size INTEGER NOT NULL,
    mtime_secs INTEGER NOT NULL,
    integrated_lufs REAL NOT NULL,
    true_peak_db REAL NOT NULL,
    measured_at INTEGER NOT NULL
);

PRAGMA user_version = 2;
";

const CACHE_MIGRATE_V2_TO_V3: &str = "
CREATE TABLE IF NOT EXISTS subsongs (
    path_bytes BLOB NOT NULL,
    idx INTEGER NOT NULL,
    title TEXT NOT NULL,
    duration_ms INTEGER,
    PRIMARY KEY (path_bytes, idx)
);

CREATE TABLE IF NOT EXISTS chip_info (
    path_bytes BLOB PRIMARY KEY,
    chip_name TEXT NOT NULL,
    clock_mode TEXT NOT NULL,
    subsong_count INTEGER NOT NULL,
    author TEXT NOT NULL,
    copyright TEXT NOT NULL
);

PRAGMA user_version = 3;
";

const CACHE_MIGRATE_V3_TO_V4: &str = "
PRAGMA user_version = 4;
";

const CACHE_MIGRATE_V4_TO_V5: &str = "
DROP TRIGGER IF EXISTS archive_catalog_ai;
DROP TRIGGER IF EXISTS archive_catalog_ad;
DROP TRIGGER IF EXISTS archive_catalog_au;
DROP TABLE IF EXISTS archive_catalog_fts;
DROP TABLE IF EXISTS archive_catalog;
DROP TABLE IF EXISTS archive_downloads;
DROP TABLE IF EXISTS archive_sync_state;
DROP TABLE IF EXISTS hvsc_songlengths;

PRAGMA user_version = 5;
";

const CACHE_MIGRATE_V5_TO_V6: &str = "
ALTER TABLE library_tracks ADD COLUMN search_text TEXT NOT NULL DEFAULT '';
CREATE VIRTUAL TABLE IF NOT EXISTS library_tracks_fts USING fts5(
    title,
    format,
    search_text,
    content='library_tracks',
    content_rowid='rowid'
);
PRAGMA user_version = 6;
";

pub(crate) fn check_target_regular_or_missing(path: &Path) -> Result<bool, Error> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.file_type().is_file() => Err(Error::UnsafeTarget),
        Ok(_) => Ok(true),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(err) => Err(Error::Io(err)),
    }
}

pub(crate) fn remove_sqlite_sidecars(path: &Path) {
    for suffix in ["-wal", "-shm"] {
        let mut sidecar = path.as_os_str().to_os_string();
        sidecar.push(suffix);
        let sidecar_path = PathBuf::from(sidecar);
        if let Err(err) = fs::remove_file(&sidecar_path)
            && err.kind() != io::ErrorKind::NotFound
        {
            log::debug!(
                "Failed to remove SQLite sidecar '{}': {err}",
                sidecar_path.display()
            );
        }
    }
}

fn open_connection(path: &Path, max_version: u32) -> Result<(Connection, u32), Error> {
    check_target_regular_or_missing(path)?;
    let parent = path
        .parent()
        .ok_or(Error::Invalid("database path has no parent"))?;
    fs::create_dir_all(parent)?;
    let conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA busy_timeout = 5000;")?;
    let version: u32 = conn.pragma_query_value(None, "user_version", |row| row.get(0))?;
    if version > max_version {
        return Err(Error::UnsupportedVersion(version));
    }
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA temp_store = MEMORY;",
    )?;
    Ok((conn, version))
}

struct ValidatedEntryRow {
    position: i64,
    entry_id: i64,
    path_platform: &'static str,
    path_kind: &'static str,
    path_bytes: Vec<u8>,
    title: String,
    duration_seconds: Option<f64>,
    unavailable: Option<String>,
}

pub(crate) struct ValidatedQueue {
    selected: Option<i64>,
    current: Option<i64>,
    repeat: &'static str,
    shuffle: i64,
    entries: Vec<ValidatedEntryRow>,
}

impl ValidatedQueue {
    pub(crate) fn from_loaded(loaded: &LoadedQueue) -> Result<Self, Error> {
        let queue_entries = loaded.queue.entries();
        if queue_entries.len() > MAX_ENTRIES {
            return Err(Error::Invalid("queue exceeds 10000 entries"));
        }
        let mut total_bytes: u64 = 0;
        let mut rows = Vec::with_capacity(queue_entries.len());
        for (pos, entry) in queue_entries.iter().enumerate() {
            if entry.id.0 == 0 {
                return Err(Error::Invalid("zero entry ID"));
            }
            let entry_id =
                i64::try_from(entry.id.0).map_err(|_| Error::Invalid("entry ID exceeds i64"))?;
            let duration_seconds = match entry.duration {
                Some(duration) => {
                    let secs = duration.as_secs_f64();
                    if !secs.is_finite() || secs > 1_000_000_000_000.0 {
                        return Err(Error::Invalid("invalid duration"));
                    }
                    Some(secs)
                }
                None => None,
            };
            let original = if entry.path.as_os_str().is_empty() {
                loaded.foreign_for(entry.id)
            } else {
                None
            };
            let native_path = if let Some(original) = &original {
                original.clone()
            } else {
                if !entry.path.is_absolute() {
                    return Err(Error::Invalid("media path must be absolute"));
                }
                NativePath::from_path(&entry.path)
            };
            native_path.validate()?;
            let path_bytes = native_path.encoding_bytes();
            let unavailable = match &entry.availability {
                Availability::Available => None,
                Availability::Unavailable(_) if original.is_some() => None,
                Availability::Unavailable(reason) => Some(reason.clone()),
            };
            total_bytes = total_bytes
                .saturating_add(entry.title.len() as u64)
                .saturating_add(path_bytes.len() as u64)
                .saturating_add(unavailable.as_ref().map_or(0, |r| r.len() as u64))
                .saturating_add(64);
            if total_bytes > MAX_BYTES {
                return Err(Error::Invalid("document exceeds 4 MiB"));
            }
            rows.push(ValidatedEntryRow {
                position: pos as i64,
                entry_id,
                path_platform: native_path.platform_tag(),
                path_kind: native_path.encoding_kind(),
                path_bytes,
                title: entry.title.clone(),
                duration_seconds,
                unavailable,
            });
        }
        let selected = loaded
            .queue
            .selected()
            .map(|id| {
                i64::try_from(id.0).map_err(|_| Error::Invalid("selected cursor exceeds i64"))
            })
            .transpose()?;
        let current = loaded
            .queue
            .current()
            .map(|id| i64::try_from(id.0).map_err(|_| Error::Invalid("current cursor exceeds i64")))
            .transpose()?;
        let repeat = match loaded.queue.repeat() {
            Repeat::Off => "off",
            Repeat::One => "one",
            Repeat::All => "all",
        };
        Ok(Self {
            selected,
            current,
            repeat,
            shuffle: i64::from(loaded.queue.shuffle()),
            entries: rows,
        })
    }
}

struct StoredEntryRow {
    entry_id: i64,
    path_platform: String,
    path_kind: String,
    path_bytes: Vec<u8>,
    title: String,
    duration_seconds: Option<f64>,
    unavailable: Option<String>,
}

fn parse_repeat(value: &str) -> Result<Repeat, Error> {
    match value {
        "off" => Ok(Repeat::Off),
        "one" => Ok(Repeat::One),
        "all" => Ok(Repeat::All),
        _ => Err(Error::Invalid("invalid repeat mode")),
    }
}

fn restore_queue(
    selected_raw: Option<i64>,
    current_raw: Option<i64>,
    repeat_str: &str,
    shuffle_raw: i64,
    rows: Vec<StoredEntryRow>,
) -> Result<LoadedQueue, Error> {
    if rows.len() > MAX_ENTRIES {
        return Err(Error::Invalid("queue exceeds 10000 entries"));
    }
    let repeat = parse_repeat(repeat_str)?;
    let shuffle = match shuffle_raw {
        0 => false,
        1 => true,
        _ => return Err(Error::Invalid("invalid shuffle flag")),
    };
    let selected = selected_raw
        .map(|id| {
            u64::try_from(id)
                .ok()
                .filter(|&v| v > 0)
                .map(EntryId)
                .ok_or(Error::Invalid("invalid selected entry ID"))
        })
        .transpose()?;
    let current = current_raw
        .map(|id| {
            u64::try_from(id)
                .ok()
                .filter(|&v| v > 0)
                .map(EntryId)
                .ok_or(Error::Invalid("invalid current entry ID"))
        })
        .transpose()?;

    let mut foreign = HashMap::new();
    let mut entries = Vec::with_capacity(rows.len());
    for row in rows {
        let id_u64 = u64::try_from(row.entry_id)
            .ok()
            .filter(|&v| v > 0)
            .ok_or(Error::Invalid("zero or negative entry ID"))?;
        let id = EntryId(id_u64);
        let duration = match row.duration_seconds {
            Some(s) if s.is_finite() && (0.0..=1_000_000_000_000.0).contains(&s) => {
                Some(Duration::from_secs_f64(s))
            }
            None => None,
            _ => return Err(Error::Invalid("invalid duration")),
        };
        let native = NativePath::from_parts(&row.path_platform, &row.path_kind, &row.path_bytes)?;
        let host_path = native.on_host(None)?;
        let (path, availability) = match host_path {
            Some(path) => (
                path,
                row.unavailable
                    .map_or(Availability::Available, Availability::Unavailable),
            ),
            None => {
                foreign.insert(id, native);
                (
                    PathBuf::new(),
                    Availability::Unavailable("media path belongs to another platform".to_owned()),
                )
            }
        };
        entries.push(Entry {
            id,
            path,
            title: row.title,
            duration,
            availability,
        });
    }

    let queue = Queue::restore(entries, selected, current, repeat, shuffle)?;
    if selected.is_some_and(|id| queue.selected() != Some(id))
        || current.is_some_and(|id| queue.current() != Some(id))
    {
        return Err(Error::Invalid("cursor references missing entry"));
    }
    Ok(LoadedQueue::from_restored(queue, foreign))
}

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

fn is_corruption_or_incompatible(err: &Error) -> bool {
    match err {
        Error::UnsupportedVersion(_) => true,
        Error::Sqlite(sql_err) => matches!(
            sql_err.sqlite_error_code(),
            Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
        ),
        _ => false,
    }
}

/// Persistent SQLite database storing user data: session queue, named playlists, and track user state.
pub struct DataDb {
    conn: Connection,
}

impl DataDb {
    /// Opens (or initializes) `data.db` at `path`, enforcing WAL mode and schema version checks.
    pub fn open(path: &Path) -> Result<Self, Error> {
        let (conn, mut version) = open_connection(path, DATA_SCHEMA_VERSION)?;
        if version == 0 {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(DATA_SCHEMA_V1)?;
            tx.commit()?;
            version = 1;
        }
        if version == 1 {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(DATA_MIGRATE_V1_TO_V2)?;
            tx.commit()?;
            version = 2;
        }
        if version == 2 {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(DATA_MIGRATE_V2_TO_V3)?;
            tx.commit()?;
        }
        ensure_track_overrides_column(&conn)?;
        Ok(Self { conn })
    }

    /// Loads the saved session queue if present, or returns `Ok(None)` when no session has been saved yet.
    pub fn load_session(&self) -> Result<Option<LoadedQueue>, Error> {
        let header: Option<(Option<i64>, Option<i64>, String, i64)> = self
            .conn
            .query_row(
                "SELECT selected_entry_id, current_entry_id, repeat, shuffle FROM session_state WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        let Some((selected, current, repeat, shuffle)) = header else {
            return Ok(None);
        };
        let mut stmt = self.conn.prepare_cached(
            "SELECT entry_id, path_platform, path_kind, path_bytes, title, duration_seconds, unavailable
             FROM session_entries
             ORDER BY position ASC",
        )?;
        let rows_iter = stmt.query_map([], |row| {
            Ok(StoredEntryRow {
                entry_id: row.get(0)?,
                path_platform: row.get(1)?,
                path_kind: row.get(2)?,
                path_bytes: row.get(3)?,
                title: row.get(4)?,
                duration_seconds: row.get(5)?,
                unavailable: row.get(6)?,
            })
        })?;
        let mut rows = Vec::new();
        for row in rows_iter {
            rows.push(row?);
            if rows.len() > MAX_ENTRIES {
                return Err(Error::Invalid("queue exceeds 10000 entries"));
            }
        }
        Ok(Some(restore_queue(
            selected, current, &repeat, shuffle, rows,
        )?))
    }

    /// Atomically saves the current session queue inside a single transaction.
    pub fn save_session(&mut self, queue: &LoadedQueue) -> Result<(), Error> {
        let validated = ValidatedQueue::from_loaded(queue)?;
        self.save_validated_session(&validated)
    }

    pub(crate) fn save_validated_session(
        &mut self,
        validated: &ValidatedQueue,
    ) -> Result<(), Error> {

        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM session_entries", [])?;
        tx.execute(
            "INSERT INTO session_state (id, selected_entry_id, current_entry_id, repeat, shuffle)
             VALUES (1, ?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET
                 selected_entry_id = excluded.selected_entry_id,
                 current_entry_id = excluded.current_entry_id,
                 repeat = excluded.repeat,
                 shuffle = excluded.shuffle",
            params![
                validated.selected,
                validated.current,
                validated.repeat,
                validated.shuffle
            ],
        )?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO session_entries
                 (position, entry_id, path_platform, path_kind, path_bytes, title, duration_seconds, unavailable)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            )?;
            for row in &validated.entries {
                stmt.execute(params![
                    row.position,
                    row.entry_id,
                    row.path_platform,
                    row.path_kind,
                    row.path_bytes,
                    row.title,
                    row.duration_seconds,
                    row.unavailable,
                ])?;
            }
        }


        tx.commit()?;


        Ok(())
    }

    /// Returns a summary listing of up to `MAX_SAVED_PLAYLISTS` playlists ordered by name.
    pub fn list_playlists(&self) -> Result<PlaylistListing, Error> {
        let mut stmt = self.conn.prepare_cached(
            "WITH page AS (
                SELECT id, name
                FROM playlists
                ORDER BY name ASC
                LIMIT ?1
            ),
            stats AS (
                SELECT
                    p.id AS playlist_id,
                    COUNT(pe.entry_id) AS track_count,
                    COUNT(pe.duration_seconds) AS known_durations,
                    COALESCE(SUM(pe.duration_seconds), 0.0) AS total_duration
                FROM page p
                LEFT JOIN playlist_entries pe ON pe.playlist_id = p.id
                GROUP BY p.id
            ),
            preview AS (
                SELECT
                    playlist_id,
                    position,
                    title,
                    ROW_NUMBER() OVER (PARTITION BY playlist_id ORDER BY position ASC) AS rn
                FROM playlist_entries
                WHERE playlist_id IN (SELECT id FROM page)
            )
            SELECT
                p.id,
                p.name,
                s.track_count,
                s.known_durations,
                s.total_duration,
                pr.title
            FROM page p
            JOIN stats s ON s.playlist_id = p.id
            LEFT JOIN preview pr ON pr.playlist_id = p.id AND pr.rn <= 12
            ORDER BY p.name ASC, pr.position ASC",
        )?;

        let limit = (MAX_SAVED_PLAYLISTS as i64).saturating_add(1);
        let mut rows = stmt.query([limit])?;
        let mut entries: Vec<SavedPlaylistSummary> = Vec::new();
        let mut current_id: Option<i64> = None;
        let mut truncated = false;

        while let Some(row) = rows.next()? {
            let pid: i64 = row.get(0)?;
            let name: String = row.get(1)?;
            let track_count: i64 = row.get(2)?;
            let known_durations: i64 = row.get(3)?;
            let total_duration: f64 = row.get(4)?;
            let preview_title: Option<String> = row.get(5)?;

            if current_id != Some(pid) {
                if entries.len() >= MAX_SAVED_PLAYLISTS {
                    truncated = true;
                    break;
                }
                current_id = Some(pid);
                let tracks = usize::try_from(track_count).unwrap_or(0);
                let duration =
                    if known_durations > 0 && total_duration.is_finite() && total_duration >= 0.0 {
                        Some(Duration::from_secs_f64(
                            total_duration.min(1_000_000_000_000.0),
                        ))
                    } else {
                        None
                    };
                entries.push(SavedPlaylistSummary {
                    name,
                    tracks: Some(tracks),
                    duration,
                    preview: Vec::new(),
                    error: None,
                });
            }
            if let (Some(title), Some(summary)) = (preview_title, entries.last_mut())
                && summary.preview.len() < 12
            {
                summary.preview.push(title);
            }
        }

        Ok(PlaylistListing { entries, truncated })
    }

    /// Loads a named playlist, returning `Error::Io(NotFound)` if it does not exist.
    pub fn load_playlist(&self, name: &str) -> Result<LoadedQueue, Error> {
        validate_playlist_name(name)?;
        type PlaylistHeaderRow = (i64, Option<i64>, Option<i64>, String, i64);
        let header: Option<PlaylistHeaderRow> = self
            .conn
            .query_row(
                "SELECT id, selected_entry_id, current_entry_id, repeat, shuffle
                 FROM playlists
                 WHERE name = ?1",
                [name],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .optional()?;
        let Some((playlist_id, selected, current, repeat, shuffle)) = header else {
            return Err(Error::Io(io::Error::new(
                io::ErrorKind::NotFound,
                format!("playlist '{name}' not found"),
            )));
        };
        let mut stmt = self.conn.prepare_cached(
            "SELECT entry_id, path_platform, path_kind, path_bytes, title, duration_seconds, unavailable
             FROM playlist_entries
             WHERE playlist_id = ?1
             ORDER BY position ASC",
        )?;
        let rows_iter = stmt.query_map([playlist_id], |row| {
            Ok(StoredEntryRow {
                entry_id: row.get(0)?,
                path_platform: row.get(1)?,
                path_kind: row.get(2)?,
                path_bytes: row.get(3)?,
                title: row.get(4)?,
                duration_seconds: row.get(5)?,
                unavailable: row.get(6)?,
            })
        })?;
        let mut rows = Vec::new();
        for row in rows_iter {
            rows.push(row?);
            if rows.len() > MAX_ENTRIES {
                return Err(Error::Invalid("queue exceeds 10000 entries"));
            }
        }
        restore_queue(selected, current, &repeat, shuffle, rows)
    }

    /// Saves a named playlist, rejecting overwrite unless `overwrite` is `true`.
    pub fn save_playlist(
        &mut self,
        name: &str,
        queue: &LoadedQueue,
        overwrite: bool,
    ) -> Result<(), Error> {
        validate_playlist_name(name)?;
        let validated = ValidatedQueue::from_loaded(queue)?;
        self.save_validated_playlist(name, &validated, overwrite)
    }

    pub(crate) fn save_validated_playlist(
        &mut self,
        name: &str,
        validated: &ValidatedQueue,
        overwrite: bool,
    ) -> Result<(), Error> {

        let tx = self.conn.transaction()?;
        let existing_id: Option<i64> = tx
            .query_row("SELECT id FROM playlists WHERE name = ?1", [name], |row| {
                row.get(0)
            })
            .optional()?;
        if existing_id.is_some() && !overwrite {
            return Err(Error::Exists);
        }

        let now = unix_now_secs();
        let playlist_id = match existing_id {
            Some(id) => {
                tx.execute("DELETE FROM playlist_entries WHERE playlist_id = ?1", [id])?;
                tx.execute(
                    "UPDATE playlists
                     SET selected_entry_id = ?1, current_entry_id = ?2, repeat = ?3, shuffle = ?4, updated_at = ?5
                     WHERE id = ?6",
                    params![validated.selected, validated.current, validated.repeat, validated.shuffle, now, id],
                )?;
                id
            }
            None => {
                tx.execute(
                    "INSERT INTO playlists (name, selected_entry_id, current_entry_id, repeat, shuffle, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![name, validated.selected, validated.current, validated.repeat, validated.shuffle, now],
                )?;
                tx.last_insert_rowid()
            }
        };

        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO playlist_entries
                 (playlist_id, position, entry_id, path_platform, path_kind, path_bytes, title, duration_seconds, unavailable)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            )?;
            for row in &validated.entries {
                stmt.execute(params![
                    playlist_id,
                    row.position,
                    row.entry_id,
                    row.path_platform,
                    row.path_kind,
                    row.path_bytes,
                    row.title,
                    row.duration_seconds,
                    row.unavailable,
                ])?;
            }
        }


        tx.commit()?;


        Ok(())
    }

    /// Renames a saved playlist, enforcing name validation and non-clobber semantics.
    pub fn rename_playlist(&mut self, from: &str, to: &str) -> Result<(), Error> {
        validate_playlist_name(from)?;
        validate_playlist_name(to)?;
        if from == to {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        let src_exists: Option<i64> = tx
            .query_row("SELECT id FROM playlists WHERE name = ?1", [from], |row| {
                row.get(0)
            })
            .optional()?;
        if src_exists.is_none() {
            return Err(Error::Io(io::Error::new(
                io::ErrorKind::NotFound,
                format!("playlist '{from}' not found"),
            )));
        }
        let dst_exists: Option<i64> = tx
            .query_row("SELECT id FROM playlists WHERE name = ?1", [to], |row| {
                row.get(0)
            })
            .optional()?;
        if dst_exists.is_some() {
            return Err(Error::Exists);
        }
        tx.execute(
            "UPDATE playlists SET name = ?1, updated_at = ?2 WHERE name = ?3",
            params![to, unix_now_secs(), from],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Deletes a saved playlist, returning `Error::Io(NotFound)` if it does not exist.
    pub fn delete_playlist(&mut self, name: &str) -> Result<(), Error> {
        validate_playlist_name(name)?;
        let deleted = self
            .conn
            .execute("DELETE FROM playlists WHERE name = ?1", [name])?;
        if deleted == 0 {
            return Err(Error::Io(io::Error::new(
                io::ErrorKind::NotFound,
                format!("playlist '{name}' not found"),
            )));
        }
        Ok(())
    }

    /// Loads all persisted per-track favorite and last-played metadata.
    pub fn load_track_user_data(&self) -> Result<HashMap<PathBuf, (bool, u64)>, Error> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT path_bytes, favorite, last_played_secs FROM track_user_data")?;
        let mut rows = stmt.query([])?;
        let mut out = HashMap::new();
        while let Some(row) = rows.next()? {
            let path_bytes: Vec<u8> = row.get(0)?;
            let fav_int: i64 = row.get(1)?;
            let last_played_raw: i64 = row.get(2)?;
            if let Ok(path) = decode_host_path(&path_bytes) {
                let favorite = fav_int != 0;
                let last_played_secs = u64::try_from(last_played_raw).unwrap_or(0);
                if favorite || last_played_secs > 0 {
                    out.insert(path, (favorite, last_played_secs));
                }
            }
        }
        Ok(out)
    }

    /// Sets or clears a track's favorite flag, pruning the row if both favorite and recency are empty.
    pub fn set_track_favorite(&mut self, path: &Path, favorite: bool) -> Result<(), Error> {
        let path_bytes = encode_host_path(path);
        let fav_int = i64::from(favorite);
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO track_user_data (path_bytes, favorite, last_played_secs)
             VALUES (?1, ?2, 0)
             ON CONFLICT(path_bytes) DO UPDATE SET favorite = excluded.favorite",
            params![path_bytes, fav_int],
        )?;
        if !favorite {
            tx.execute(
                "DELETE FROM track_user_data WHERE path_bytes = ?1 AND favorite = 0 AND last_played_secs = 0 AND preferred_engine IS NULL AND overrides_toml IS NULL",
                [&path_bytes],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Updates a track's `last_played_secs` timestamp and increments its `play_count`.
    pub fn set_track_last_played(
        &mut self,
        path: &Path,
        last_played_secs: u64,
    ) -> Result<(), Error> {
        let path_bytes = encode_host_path(path);
        let secs = i64::try_from(last_played_secs).unwrap_or(i64::MAX);
        self.conn.execute(
            "INSERT INTO track_user_data (path_bytes, favorite, last_played_secs, play_count)
             VALUES (?1, 0, ?2, 1)
             ON CONFLICT(path_bytes) DO UPDATE SET
               last_played_secs = excluded.last_played_secs,
               play_count = track_user_data.play_count + 1",
            params![path_bytes, secs],
        )?;
        Ok(())
    }

    /// Sets comma-separated user `#tags` for a track.
    pub fn set_track_tags(&mut self, path: &Path, tags: &str) -> Result<(), Error> {
        let path_bytes = encode_host_path(path);
        self.conn.execute(
            "INSERT INTO track_user_data (path_bytes, favorite, last_played_secs, tags)
             VALUES (?1, 0, 0, ?2)
             ON CONFLICT(path_bytes) DO UPDATE SET tags = excluded.tags",
            params![path_bytes, tags.trim()],
        )?;
        Ok(())
    }

    /// Saves or updates a named smart playlist query (e.g. `fmt:xm fav:yes`).
    pub fn save_smart_playlist(&mut self, name: &str, query: &str) -> Result<(), Error> {
        validate_playlist_name(name)?;
        self.conn.execute(
            "INSERT INTO smart_playlists (name, query, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(name) DO UPDATE SET query = excluded.query, updated_at = excluded.updated_at",
            params![name, query.trim(), unix_now_secs()],
        )?;
        Ok(())
    }

    pub fn get_preferred_engine(&self, path: &Path) -> Result<Option<String>, Error> {
        let path_bytes = encode_host_path(path);
        self.conn
            .query_row(
                "SELECT preferred_engine FROM track_user_data WHERE path_bytes = ?1",
                [&path_bytes],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(Error::from)
    }

    pub fn set_preferred_engine(&mut self, path: &Path, engine: Option<&str>) -> Result<(), Error> {
        let path_bytes = encode_host_path(path);
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO track_user_data (path_bytes, favorite, last_played_secs, preferred_engine)
             VALUES (?1, 0, 0, ?2)
             ON CONFLICT(path_bytes) DO UPDATE SET preferred_engine = excluded.preferred_engine",
            params![path_bytes, engine],
        )?;
        if engine.is_none() {
            tx.execute(
                "DELETE FROM track_user_data WHERE path_bytes = ?1 AND favorite = 0 AND last_played_secs = 0 AND preferred_engine IS NULL AND overrides_toml IS NULL",
                [&path_bytes],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_track_overrides(&self, path: &Path) -> Result<Option<String>, Error> {
        let path_bytes = encode_host_path(path);
        self.conn
            .query_row(
                "SELECT overrides_toml FROM track_user_data WHERE path_bytes = ?1",
                [&path_bytes],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()
            .map(Option::flatten)
            .map_err(Error::from)
    }

    pub fn set_track_overrides(&mut self, path: &Path, toml: Option<&str>) -> Result<(), Error> {
        let path_bytes = encode_host_path(path);
        let tx = self.conn.transaction()?;
        tx.execute(
            "INSERT INTO track_user_data (path_bytes, favorite, last_played_secs, overrides_toml)
             VALUES (?1, 0, 0, ?2)
             ON CONFLICT(path_bytes) DO UPDATE SET overrides_toml = excluded.overrides_toml",
            params![path_bytes, toml],
        )?;
        if toml.is_none() {
            tx.execute(
                "DELETE FROM track_user_data WHERE path_bytes = ?1 AND favorite = 0 AND last_played_secs = 0 AND preferred_engine IS NULL AND overrides_toml IS NULL",
                [&path_bytes],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_bookmarks(&self, path: &Path) -> Result<Vec<TrackBookmark>, Error> {
        let path_bytes = encode_host_path(path);
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, slot, label, order_idx, row_idx, seconds, created_at
             FROM track_bookmarks
             WHERE path_bytes = ?1
             ORDER BY COALESCE(order_idx, 0) ASC, COALESCE(row_idx, 0) ASC, COALESCE(seconds, 0.0) ASC, id ASC",
        )?;
        let mut rows = stmt.query([&path_bytes])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let slot: Option<i64> = row.get(1)?;
            let order_idx: Option<i64> = row.get(3)?;
            let row_idx: Option<i64> = row.get(4)?;
            out.push(TrackBookmark {
                id: row.get(0)?,
                slot: slot.and_then(|v| u8::try_from(v).ok()),
                label: row.get(2)?,
                order: order_idx.and_then(|v| usize::try_from(v).ok()),
                row: row_idx.and_then(|v| usize::try_from(v).ok()),
                seconds: row.get(5)?,
                created_at: row.get(6)?,
            });
        }
        Ok(out)
    }

    pub fn upsert_bookmark(&mut self, path: &Path, bookmark: &TrackBookmark) -> Result<i64, Error> {
        let path_bytes = encode_host_path(path);
        let slot = bookmark.slot.map(i64::from);
        let order_idx = bookmark.order.and_then(|v| i64::try_from(v).ok());
        let row_idx = bookmark.row.and_then(|v| i64::try_from(v).ok());
        let now = if bookmark.created_at > 0 {
            bookmark.created_at
        } else {
            unix_now_secs()
        };
        if bookmark.id > 0 {
            let updated = self.conn.execute(
                "UPDATE track_bookmarks
                 SET slot = ?1, label = ?2, order_idx = ?3, row_idx = ?4, seconds = ?5
                 WHERE id = ?6 AND path_bytes = ?7",
                params![
                    slot,
                    bookmark.label,
                    order_idx,
                    row_idx,
                    bookmark.seconds,
                    bookmark.id,
                    path_bytes
                ],
            )?;
            if updated > 0 {
                return Ok(bookmark.id);
            }
        }
        self.conn.execute(
            "INSERT INTO track_bookmarks (path_bytes, slot, label, order_idx, row_idx, seconds, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![path_bytes, slot, bookmark.label, order_idx, row_idx, bookmark.seconds, now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn delete_bookmark(&mut self, id: i64) -> Result<bool, Error> {
        let deleted = self
            .conn
            .execute("DELETE FROM track_bookmarks WHERE id = ?1", [id])?;
        Ok(deleted > 0)
    }

    pub fn list_loop_regions(&self, path: &Path) -> Result<Vec<TrackLoopRegion>, Error> {
        let path_bytes = encode_host_path(path);
        let mut stmt = self.conn.prepare_cached(
            "SELECT id, label, start_order, start_row, end_order, end_row, start_secs, end_secs, created_at
             FROM track_loop_regions
             WHERE path_bytes = ?1
             ORDER BY id ASC",
        )?;
        let mut rows = stmt.query([&path_bytes])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let so: Option<i64> = row.get(2)?;
            let sr: Option<i64> = row.get(3)?;
            let eo: Option<i64> = row.get(4)?;
            let er: Option<i64> = row.get(5)?;
            out.push(TrackLoopRegion {
                id: row.get(0)?,
                label: row.get(1)?,
                start_order: so.and_then(|v| usize::try_from(v).ok()),
                start_row: sr.and_then(|v| usize::try_from(v).ok()),
                end_order: eo.and_then(|v| usize::try_from(v).ok()),
                end_row: er.and_then(|v| usize::try_from(v).ok()),
                start_secs: row.get(6)?,
                end_secs: row.get(7)?,
                created_at: row.get(8)?,
            });
        }
        Ok(out)
    }

    pub fn save_loop_region(
        &mut self,
        path: &Path,
        region: &TrackLoopRegion,
    ) -> Result<i64, Error> {
        let path_bytes = encode_host_path(path);
        let so = region.start_order.and_then(|v| i64::try_from(v).ok());
        let sr = region.start_row.and_then(|v| i64::try_from(v).ok());
        let eo = region.end_order.and_then(|v| i64::try_from(v).ok());
        let er = region.end_row.and_then(|v| i64::try_from(v).ok());
        let now = if region.created_at > 0 {
            region.created_at
        } else {
            unix_now_secs()
        };
        self.conn.execute(
            "INSERT INTO track_loop_regions
             (path_bytes, label, start_order, start_row, end_order, end_row, start_secs, end_secs, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
            params![path_bytes, region.label, so, sr, eo, er, region.start_secs, region.end_secs, now],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn delete_loop_region(&mut self, id: i64) -> Result<bool, Error> {
        let deleted = self
            .conn
            .execute("DELETE FROM track_loop_regions WHERE id = ?1", [id])?;
        Ok(deleted > 0)
    }
}

/// Disposable SQLite database storing scanned library track metadata in `cache_dir`.
pub struct CacheDb {
    conn: Connection,
}

impl CacheDb {
    fn open(path: &Path) -> Result<Self, Error> {
        let (conn, mut version) = open_connection(path, CACHE_SCHEMA_VERSION)?;
        if version == 0 {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(CACHE_SCHEMA_V1)?;
            tx.commit()?;
            version = 1;
        }
        if version == 1 {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(CACHE_MIGRATE_V1_TO_V2)?;
            tx.commit()?;
            version = 2;
        }
        if version == 2 {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(CACHE_MIGRATE_V2_TO_V3)?;
            tx.commit()?;
            version = 3;
        }
        if version == 3 {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(CACHE_MIGRATE_V3_TO_V4)?;
            tx.commit()?;
            version = 4;
        }
        if version == 4 {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(CACHE_MIGRATE_V4_TO_V5)?;
            tx.commit()?;
            version = 5;
        }
        if version == 5 {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(CACHE_MIGRATE_V5_TO_V6)?;
            tx.commit()?;
        }
        Ok(Self { conn })
    }

    /// Opens `cache.db`, automatically recreating it if corrupted or using an incompatible schema.
    pub fn open_or_recreate(path: &Path) -> Result<Self, Error> {
        match Self::open(path) {
            Ok(db) => Ok(db),
            Err(err) if is_corruption_or_incompatible(&err) => {
                log::warn!(
                    "Recreating corrupt or incompatible cache database '{}': {err}",
                    path.display()
                );
                if let Err(rm_err) = fs::remove_file(path)
                    && rm_err.kind() != io::ErrorKind::NotFound
                {
                    return Err(Error::Io(rm_err));
                }
                remove_sqlite_sidecars(path);
                Self::open(path)
            }
            Err(err) => Err(err),
        }
    }

    /// Loads up to `MAX_LIBRARY_ENTRIES` cached track entries from `cache.db`.
    pub fn load_entries(&self) -> Result<Vec<LibraryEntry>, Error> {
        let mut stmt = self.conn.prepare_cached(
            "SELECT path_bytes, title, format, channels, duration_ms, size, mtime_secs
             FROM library_tracks
             LIMIT ?1",
        )?;
        let limit = i64::try_from(MAX_LIBRARY_ENTRIES).unwrap_or(i64::MAX);
        let mut rows = stmt.query([limit])?;
        let mut entries = Vec::new();
        while let Some(row) = rows.next()? {
            let path_bytes: Vec<u8> = row.get(0)?;
            let title: String = row.get(1)?;
            let format: String = row.get(2)?;
            let channels_raw: i64 = row.get(3)?;
            let duration_ms: Option<i64> = row.get(4)?;
            let size_raw: i64 = row.get(5)?;
            let mtime_raw: i64 = row.get(6)?;

            let Ok(path) = decode_host_path(&path_bytes) else {
                continue;
            };
            let Ok(channels) = u16::try_from(channels_raw) else {
                continue;
            };
            let duration = match duration_ms {
                Some(ms) => {
                    let Ok(ms_u64) = u64::try_from(ms) else {
                        continue;
                    };
                    Some(Duration::from_millis(ms_u64))
                }
                None => None,
            };
            let Ok(size) = u64::try_from(size_raw) else {
                continue;
            };
            let Ok(mtime_secs) = u64::try_from(mtime_raw) else {
                continue;
            };

            entries.push(LibraryEntry::new(
                path, title, format, channels, duration, size, mtime_secs,
            ));
        }
        Ok(entries)
    }

    /// Upserts a batch of scanned `LibraryEntry` rows in a single transaction.
    pub fn upsert_batch(&mut self, entries: &[LibraryEntry]) -> Result<(), Error> {
        if entries.is_empty() {
            return Ok(());
        }
        let tx = self.conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO library_tracks (path_bytes, title, format, channels, duration_ms, size, mtime_secs)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(path_bytes) DO UPDATE SET
                     title = excluded.title,
                     format = excluded.format,
                     channels = excluded.channels,
                     duration_ms = excluded.duration_ms,
                     size = excluded.size,
                     mtime_secs = excluded.mtime_secs",
            )?;
            for entry in entries {
                let path_bytes = encode_host_path(&entry.path);
                let channels = i64::from(entry.channels);
                let duration_ms = entry
                    .duration
                    .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
                let size = i64::try_from(entry.size).unwrap_or(i64::MAX);
                let mtime_secs = i64::try_from(entry.mtime_secs).unwrap_or(i64::MAX);
                stmt.execute(params![
                    path_bytes,
                    entry.title,
                    entry.format,
                    channels,
                    duration_ms,
                    size,
                    mtime_secs,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    /// Deletes cached tracks whose path is not in `keep`. Returns the number of rows deleted.
    pub fn prune_not_in(&mut self, keep: &HashSet<PathBuf>) -> Result<usize, Error> {
        let mut to_delete: Vec<Vec<u8>> = Vec::new();
        {
            let mut stmt = self
                .conn
                .prepare_cached("SELECT path_bytes FROM library_tracks")?;
            let mut rows = stmt.query([])?;
            while let Some(row) = rows.next()? {
                let path_bytes: Vec<u8> = row.get(0)?;
                let should_keep = decode_host_path(&path_bytes)
                    .ok()
                    .is_some_and(|path| keep.contains(&path));
                if !should_keep {
                    to_delete.push(path_bytes);
                }
            }
        }
        self.delete_raw_paths(&to_delete)
    }

    /// Deletes cached tracks not covered by any active `LibrarySource`. Returns the number deleted.
    pub fn prune_uncovered(&mut self, sources: &[LibrarySource]) -> Result<usize, Error> {
        if sources.is_empty() {
            return self.clear();
        }
        let mut entries = self.load_entries()?;
        if !prune_entries_for_sources(&mut entries, sources) {
            return Ok(0);
        }
        let keep: HashSet<PathBuf> = entries.into_iter().map(|e| e.path).collect();
        self.prune_not_in(&keep)
    }

    fn delete_raw_paths(&mut self, path_blobs: &[Vec<u8>]) -> Result<usize, Error> {
        if path_blobs.is_empty() {
            return Ok(0);
        }
        let tx = self.conn.transaction()?;
        let mut deleted = 0usize;
        {
            let mut stmt = tx.prepare_cached("DELETE FROM library_tracks WHERE path_bytes = ?1")?;
            for blob in path_blobs {
                deleted += stmt.execute([blob])?;
            }
        }
        tx.commit()?;
        Ok(deleted)
    }

    /// Deletes all cached library entries.
    pub fn clear(&mut self) -> Result<usize, Error> {
        let deleted = self.conn.execute("DELETE FROM library_tracks", [])?;
        Ok(deleted)
    }

    pub fn get_loudness(
        &self,
        path: &Path,
        size: u64,
        mtime_secs: u64,
    ) -> Result<Option<TrackLoudness>, Error> {
        let np = NativePath::from_path(path);
        let size_i64 = i64::try_from(size).map_err(|_| Error::Invalid("file size overflow"))?;
        let mtime_i64 = i64::try_from(mtime_secs).map_err(|_| Error::Invalid("mtime overflow"))?;
        let mut stmt = self.conn.prepare_cached(
            "SELECT integrated_lufs, true_peak_db, measured_at
             FROM track_loudness
             WHERE path_bytes = ?1 AND size = ?2 AND mtime_secs = ?3",
        )?;
        let mut rows = stmt.query(rusqlite::params![np.encoding_bytes(), size_i64, mtime_i64])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let integrated_lufs: f64 = row.get(0)?;
        let true_peak_db: f64 = row.get(1)?;
        let measured_at: i64 = row.get(2)?;
        if !integrated_lufs.is_finite() || !true_peak_db.is_finite() {
            return Ok(None);
        }
        Ok(Some(TrackLoudness {
            size,
            mtime_secs,
            integrated_lufs,
            true_peak_db,
            measured_at,
        }))
    }

    pub fn upsert_loudness(&mut self, path: &Path, loudness: &TrackLoudness) -> Result<(), Error> {
        if !loudness.integrated_lufs.is_finite() || !loudness.true_peak_db.is_finite() {
            return Err(Error::Invalid("non-finite loudness metrics"));
        }
        let np = NativePath::from_path(path);
        let size_i64 =
            i64::try_from(loudness.size).map_err(|_| Error::Invalid("file size overflow"))?;
        let mtime_i64 =
            i64::try_from(loudness.mtime_secs).map_err(|_| Error::Invalid("mtime overflow"))?;
        let measured_at = if loudness.measured_at > 0 {
            loudness.measured_at
        } else {
            unix_now_secs()
        };
        self.conn.execute(
            "INSERT INTO track_loudness (path_bytes, size, mtime_secs, integrated_lufs, true_peak_db, measured_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(path_bytes) DO UPDATE SET
               size = excluded.size,
               mtime_secs = excluded.mtime_secs,
               integrated_lufs = excluded.integrated_lufs,
               true_peak_db = excluded.true_peak_db,
               measured_at = excluded.measured_at",
            rusqlite::params![
                np.encoding_bytes(),
                size_i64,
                mtime_i64,
                loudness.integrated_lufs,
                loudness.true_peak_db,
                measured_at,
            ],
        )?;
        Ok(())
    }

    pub fn upsert_chip_info(&mut self, path: &Path, info: &CachedChipInfo) -> Result<(), Error> {
        let np = NativePath::from_path(path);
        let subsong_count = i64::try_from(info.subsong_count).unwrap_or(1);
        self.conn.execute(
            "INSERT INTO chip_info (path_bytes, chip_name, clock_mode, subsong_count, author, copyright)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(path_bytes) DO UPDATE SET
               chip_name = excluded.chip_name,
               clock_mode = excluded.clock_mode,
               subsong_count = excluded.subsong_count,
               author = excluded.author,
               copyright = excluded.copyright",
            rusqlite::params![
                np.encoding_bytes(),
                info.chip_name,
                info.clock_mode,
                subsong_count,
                info.author,
                info.copyright,
            ],
        )?;
        Ok(())
    }

    pub fn get_chip_info(&self, path: &Path) -> Result<Option<CachedChipInfo>, Error> {
        let np = NativePath::from_path(path);
        let mut stmt = self.conn.prepare_cached(
            "SELECT chip_name, clock_mode, subsong_count, author, copyright
             FROM chip_info
             WHERE path_bytes = ?1",
        )?;
        let mut rows = stmt.query([np.encoding_bytes()])?;
        let Some(row) = rows.next()? else {
            return Ok(None);
        };
        let subsong_count = usize::try_from(row.get::<_, i64>(2)?.max(1)).unwrap_or(1);
        Ok(Some(CachedChipInfo {
            chip_name: row.get(0)?,
            clock_mode: row.get(1)?,
            subsong_count,
            author: row.get(3)?,
            copyright: row.get(4)?,
        }))
    }

    pub fn upsert_subsongs(
        &mut self,
        path: &Path,
        subsongs: &[CachedSubsong],
    ) -> Result<(), Error> {
        let np = NativePath::from_path(path);
        let tx = self.conn.transaction()?;
        tx.execute(
            "DELETE FROM subsongs WHERE path_bytes = ?1",
            [np.encoding_bytes()],
        )?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT INTO subsongs (path_bytes, idx, title, duration_ms)
                 VALUES (?1, ?2, ?3, ?4)",
            )?;
            for sub in subsongs {
                let idx = i64::try_from(sub.idx).unwrap_or(0);
                let dur = sub.duration_ms.and_then(|d| i64::try_from(d).ok());
                stmt.execute(rusqlite::params![np.encoding_bytes(), idx, sub.title, dur])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_subsongs(&self, path: &Path) -> Result<Vec<CachedSubsong>, Error> {
        let np = NativePath::from_path(path);
        let mut stmt = self.conn.prepare_cached(
            "SELECT idx, title, duration_ms FROM subsongs WHERE path_bytes = ?1 ORDER BY idx ASC",
        )?;
        let mut rows = stmt.query([np.encoding_bytes()])?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            let idx = usize::try_from(row.get::<_, i64>(0)?.max(0)).unwrap_or(0);
            let title: String = row.get(1)?;
            let duration_ms: Option<i64> = row.get(2)?;
            out.push(CachedSubsong {
                idx,
                title,
                duration_ms: duration_ms.and_then(|d| u64::try_from(d).ok()),
            });
        }
        Ok(out)
    }
}

fn ensure_track_overrides_column(conn: &Connection) -> Result<(), Error> {
    let mut stmt = conn.prepare("PRAGMA table_info(track_user_data)")?;
    let mut rows = stmt.query([])?;
    let mut has_col = false;
    while let Some(row) = rows.next()? {
        let name: String = row.get(1)?;
        if name == "overrides_toml" {
            has_col = true;
            break;
        }
    }
    drop(rows);
    drop(stmt);
    if !has_col {
        conn.execute(
            "ALTER TABLE track_user_data ADD COLUMN overrides_toml TEXT",
            [],
        )?;
    }
    Ok(())
}
