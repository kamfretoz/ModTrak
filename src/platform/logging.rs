use std::{
    collections::VecDeque,
    sync::{
        LazyLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use modtrak_audio_core::sync::UnpoisonedMutex;

pub const MAX_LOG_ENTRIES: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogFilter {
    #[default]
    All,
    Info,
    Warn,
    Error,
}

impl LogFilter {
    pub const ALL: [Self; 4] = [Self::All, Self::Info, Self::Warn, Self::Error];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Info => "Info+",
            Self::Warn => "Warn+",
            Self::Error => "Error",
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Self::All => 0,
            Self::Info => 1,
            Self::Warn => 2,
            Self::Error => 3,
        }
    }

    pub const fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Info,
            2 => Self::Warn,
            3 => Self::Error,
            _ => Self::All,
        }
    }

    pub const fn next(self) -> Self {
        Self::from_index((self.index() + 1) % Self::ALL.len())
    }

    pub const fn prev(self) -> Self {
        Self::from_index((self.index() + Self::ALL.len() - 1) % Self::ALL.len())
    }

    pub const fn matches(self, level: log::Level) -> bool {
        match self {
            Self::All => true,
            Self::Info => matches!(
                level,
                log::Level::Error | log::Level::Warn | log::Level::Info
            ),
            Self::Warn => matches!(level, log::Level::Error | log::Level::Warn),
            Self::Error => matches!(level, log::Level::Error),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub seq: u64,
    pub elapsed: Duration,
    pub level: log::Level,
    pub target: String,
    pub message: String,
}

struct LogStore {
    start: Instant,
    revision: AtomicU64,
    next_seq: AtomicU64,
    entries: UnpoisonedMutex<VecDeque<LogEntry>>,
}

impl LogStore {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            revision: AtomicU64::new(0),
            next_seq: AtomicU64::new(1),
            entries: UnpoisonedMutex::new(VecDeque::with_capacity(MAX_LOG_ENTRIES)),
        }
    }
}

static STORE: LazyLock<LogStore> = LazyLock::new(LogStore::new);
static INITIALIZED: AtomicBool = AtomicBool::new(false);

fn store() -> &'static LogStore {
    &STORE
}

/// Initializes the global in-memory `fern` + `log` dispatcher idempotently.
///
/// Logs are kept exclusively in a bounded ring buffer for the in-TUI Logs modal;
/// nothing is written to stdout, stderr, or disk.
pub fn init() {
    let _ = store();
    if INITIALIZED
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }

    let _ = fern::Dispatch::new()
        .level(log::LevelFilter::Warn)
        .level_for("modtrak", log::LevelFilter::Debug)
        .level_for("modtrak_audio_core", log::LevelFilter::Debug)
        .level_for("modtrak_backend_openmpt", log::LevelFilter::Debug)
        .level_for("modtrak_backend_xmp", log::LevelFilter::Debug)
        .level_for("modtrak_backend_replayers", log::LevelFilter::Debug)
        .level_for("modtrak_backend_soundfont", log::LevelFilter::Debug)
        .level_for("modtrak_backend_ymfmidi", log::LevelFilter::Debug)
        .chain(fern::Output::call(|record| {
            push_entry(record.level(), record.target(), record.args().to_string());
        }))
        .apply();
}

pub fn revision() -> u64 {
    store().revision.load(Ordering::Relaxed)
}

pub fn push_entry(level: log::Level, target: &str, message: String) {
    let s = store();
    let seq = s.next_seq.fetch_add(1, Ordering::Relaxed);
    let elapsed = s.start.elapsed();
    let entry = LogEntry {
        seq,
        elapsed,
        level,
        target: target.to_owned(),
        message,
    };
    let mut guard = s.entries.lock();
    if guard.len() >= MAX_LOG_ENTRIES {
        guard.pop_front();
    }
    guard.push_back(entry);
    drop(guard);
    s.revision.fetch_add(1, Ordering::Release);
}

pub fn total_count() -> usize {
    store().entries.lock().len()
}

pub fn clear() {
    let s = store();
    let mut guard = s.entries.lock();
    guard.clear();
    drop(guard);
    s.revision.fetch_add(1, Ordering::Release);
}

pub fn snapshot_filtered(filter: LogFilter, query: &str) -> Vec<LogEntry> {
    let needle = query.trim().to_ascii_lowercase();
    let s = store();
    let guard = s.entries.lock();
    guard
        .iter()
        .filter(|entry| filter.matches(entry.level))
        .filter(|entry| {
            if needle.is_empty() {
                return true;
            }
            entry.target.to_ascii_lowercase().contains(&needle)
                || entry.message.to_ascii_lowercase().contains(&needle)
        })
        .cloned()
        .collect()
}

pub fn format_elapsed(elapsed: Duration) -> String {
    let total_secs = elapsed.as_secs();
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours:02}:{mins:02}:{secs:02}")
    } else {
        let tenths = elapsed.subsec_millis() / 100;
        format!("{mins:02}:{secs:02}.{tenths}")
    }
}
