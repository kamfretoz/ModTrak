pub mod db;
pub mod path;
mod settings;

use crate::audio::read;

#[cfg(unix)]
use std::fs::File;
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

pub use db::{
    CACHE_SCHEMA_VERSION, CacheDb, CachedChipInfo, CachedSubsong, DATA_SCHEMA_VERSION, DataDb,
    SCHEMA_VERSION, TrackBookmark, TrackLoopRegion, TrackLoudness,
};
pub use path::{Encoding, NativePath, Platform};
pub use settings::{
    CustomPalette, DashPane, DeckCenterChoice, DeckPanelPolicy, DeckScopeMode, FormatProfile,
    GraphicsProtocol, GraphicsQuality, KeymapMode, LibrarySource, LoadedQueue, MidiCcBinding,
    MidiCcTarget, RepeatChoice, Settings, StartupTabChoice, Theme, TrackOverrides,
    TrackerLayoutChoice, TransportSize, UiDensity, VisualChoice, VisualCycle, VisualCycleOrder,
};

const MAX_BYTES: u64 = 4 * 1024 * 1024;
pub const MAX_SAVED_PLAYLISTS: usize = 500;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SavedPlaylistSummary {
    pub name: String,
    pub tracks: Option<usize>,
    pub duration: Option<std::time::Duration>,
    pub preview: Vec<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlaylistListing {
    pub entries: Vec<SavedPlaylistSummary>,
    pub truncated: bool,
}


#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("bounded file read: {0}")]
    File(#[from] read::FileError),
    #[error("TOML parse: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("TOML serialization: {0}")]
    Serialize(#[from] toml::ser::Error),
    #[error("SQLite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("queue: {0}")]
    Queue(#[from] crate::queue::QueueError),
    #[error("unsupported schema version {0}")]
    UnsupportedVersion(u32),
    #[error("invalid data: {0}")]
    Invalid(&'static str),
    #[error("playlist name is unsafe")]
    InvalidName,
    #[error("target already exists; explicit overwrite required")]
    Exists,
    #[error("target is a symlink or non-regular file")]
    UnsafeTarget,
    #[error("replacement succeeded but directory sync failed; durability uncertain: {0}")]
    DurabilityUncertain(std::io::Error),
}

pub fn locations() -> Option<(PathBuf, PathBuf)> {
    let config_override = std::env::var_os("MODTRAK_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    let data_override = std::env::var_os("MODTRAK_DATA_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from);
    if let (Some(config), Some(data)) = (&config_override, &data_override) {
        return Some((config.clone(), data.clone()));
    }
    let dirs = directories::ProjectDirs::from("", "", "ModTrak")?;
    Some((
        config_override.unwrap_or_else(|| dirs.config_dir().to_path_buf()),
        data_override.unwrap_or_else(|| dirs.data_dir().to_path_buf()),
    ))
}

pub fn cache_dir() -> Option<PathBuf> {
    if let Some(override_dir) = std::env::var_os("MODTRAK_CACHE_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
    {
        return Some(override_dir);
    }
    Some(
        directories::ProjectDirs::from("", "", "ModTrak")?
            .cache_dir()
            .to_path_buf(),
    )
}

pub fn data_db_path(data_dir: &Path) -> PathBuf {
    data_dir.join("data.db")
}

pub fn cache_db_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join("cache.db")
}

pub fn validate_playlist_name(name: &str) -> Result<(), Error> {
    if name.is_empty()
        || name.chars().count() > 100
        || name == "."
        || name.contains("..")
        || name.contains(['/', '\\', ':'])
        || name.chars().any(char::is_control)
        || name.ends_with(['.', ' '])
    {
        return Err(Error::InvalidName);
    }
    let basename = name
        .split('.')
        .next()
        .unwrap_or(name)
        .trim_end_matches(' ')
        .to_ascii_uppercase()
        .replace('¹', "1")
        .replace('²', "2")
        .replace('³', "3");
    if matches!(
        basename.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    ) {
        return Err(Error::InvalidName);
    }
    Ok(())
}

pub fn read_bounded(path: &Path) -> Result<String, Error> {
    if !fs::symlink_metadata(path)?.file_type().is_file() {
        return Err(Error::UnsafeTarget);
    }
    String::from_utf8(read::read_bounded_regular(path, MAX_BYTES)?)
        .map_err(|_| Error::Invalid("document is not UTF-8"))
}

pub fn load_settings(path: &Path) -> Result<Settings, Error> {
    let mut settings: Settings = toml::from_str(&read_bounded(path)?)?;
    settings.validate()?;
    Ok(settings)
}

pub fn load_session(db_path: &Path) -> Result<LoadedQueue, Error> {
    if !db::check_target_regular_or_missing(db_path)? {
        return Err(Error::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "session database not found",
        )));
    }
    let db = DataDb::open(db_path)?;
    db.load_session()?.ok_or_else(|| {
        Error::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "session not saved",
        ))
    })
}

pub fn load_playlist(data_dir: &Path, name: &str) -> Result<LoadedQueue, Error> {
    validate_playlist_name(name)?;
    let db_path = data_db_path(data_dir);
    if !db::check_target_regular_or_missing(&db_path)? {
        return Err(Error::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("playlist '{name}' not found"),
        )));
    }
    let db = DataDb::open(&db_path)?;
    db.load_playlist(name)
}

pub fn save_settings(path: &Path, settings: &Settings) -> Result<(), Error> {
    let mut settings = settings.clone();
    settings.validate()?;
    if path.exists() {
        load_settings(path)?;
    }
    save_document(path, &toml::to_string(&settings)?, true)
}

pub fn save_session(db_path: &Path, queue: &LoadedQueue) -> Result<(), Error> {
    let validated = db::ValidatedQueue::from_loaded(queue)?;
    let mut db = DataDb::open(db_path)?;
    db.save_validated_session(&validated)
}

pub fn save_playlist(
    data_dir: &Path,
    name: &str,
    queue: &LoadedQueue,
    overwrite: bool,
) -> Result<(), Error> {
    validate_playlist_name(name)?;
    let validated = db::ValidatedQueue::from_loaded(queue)?;
    let mut db = DataDb::open(&data_db_path(data_dir))?;
    db.save_validated_playlist(name, &validated, overwrite)
}

pub fn list_playlists(data_dir: &Path) -> Result<PlaylistListing, Error> {
    let db_path = data_db_path(data_dir);
    if !db::check_target_regular_or_missing(&db_path)? {
        return Ok(PlaylistListing::default());
    }
    let db = DataDb::open(&db_path)?;
    db.list_playlists()
}

pub fn rename_playlist(data_dir: &Path, from: &str, to: &str) -> Result<(), Error> {
    validate_playlist_name(from)?;
    validate_playlist_name(to)?;
    let db_path = data_db_path(data_dir);
    if !db::check_target_regular_or_missing(&db_path)? {
        return Err(Error::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("playlist '{from}' not found"),
        )));
    }
    let mut db = DataDb::open(&db_path)?;
    db.rename_playlist(from, to)
}

pub fn delete_playlist(data_dir: &Path, name: &str) -> Result<(), Error> {
    validate_playlist_name(name)?;
    let db_path = data_db_path(data_dir);
    if !db::check_target_regular_or_missing(&db_path)? {
        return Err(Error::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("playlist '{name}' not found"),
        )));
    }
    let mut db = DataDb::open(&db_path)?;
    db.delete_playlist(name)
}

pub(crate) fn save_document(path: &Path, text: &str, overwrite: bool) -> Result<(), Error> {
    if text.len() as u64 > MAX_BYTES {
        return Err(Error::Invalid("document exceeds 4 MiB"));
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.file_type().is_file() => return Err(Error::UnsafeTarget),
        Ok(_) if !overwrite => return Err(Error::Exists),
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(Error::Io(error)),
    }
    let parent = path
        .parent()
        .ok_or(Error::Invalid("target has no parent"))?;
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(text.as_bytes())?;
    temp.flush()?;
    temp.as_file().sync_all()?;
    if overwrite {
        temp.persist(path).map_err(|e| Error::Io(e.error))?;
    } else {
        temp.persist_noclobber(path).map_err(|e| {
            if e.error.kind() == std::io::ErrorKind::AlreadyExists {
                Error::Exists
            } else {
                Error::Io(e.error)
            }
        })?;
    }
    #[cfg(unix)]
    {
        File::open(parent)
            .and_then(|directory| directory.sync_all())
            .map_err(Error::DurabilityUncertain)?;
    }
    Ok(())
}

pub fn load_custom_theme(config_dir: &Path, name: &str) -> Result<CustomPalette, Error> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.chars().any(char::is_control)
    {
        return Err(Error::Invalid("invalid custom_theme name"));
    }
    let file_name = if trimmed.ends_with(".toml") {
        trimmed.to_owned()
    } else {
        format!("{trimmed}.toml")
    };
    let path = config_dir.join("themes").join(file_name);
    let text = read_bounded(&path)?;
    let pal: CustomPalette = toml::from_str(&text)?;
    if let Err(msg) = pal.validate() {
        return Err(Error::Invalid(msg));
    }
    Ok(pal)
}
