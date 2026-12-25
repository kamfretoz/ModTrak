use std::{
    collections::BTreeMap,
    fmt::Write as _,
    path::{Component, Path, PathBuf},
    time::Duration,
};

use crate::{
    persistence::{self, LoadedQueue},
    queue::{Availability, MAX_ENTRIES, Queue},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalPlaylistFormat {
    M3u8,
    Pls,
}

impl ExternalPlaylistFormat {
    pub fn from_extension(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?;
        if ext.eq_ignore_ascii_case("m3u") || ext.eq_ignore_ascii_case("m3u8") {
            Some(Self::M3u8)
        } else if ext.eq_ignore_ascii_case("pls") {
            Some(Self::Pls)
        } else {
            None
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::M3u8 => "m3u8",
            Self::Pls => "pls",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::M3u8 => "M3U8",
            Self::Pls => "PLS",
        }
    }
}

pub fn is_playlist_extension(path: &Path) -> bool {
    ExternalPlaylistFormat::from_extension(path).is_some()
}

fn sanitize_title(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| !c.is_control() && !matches!(c, '\u{200E}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'))
        .collect();
    cleaned.trim().to_owned()
}

fn fallback_title(path: &Path) -> String {
    path.file_name()
        .map(|n| sanitize_title(&n.to_string_lossy()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Track".to_owned())
}

fn percent_decode(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

const fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(comp);
                }
            }
            _ => out.push(comp),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

fn absolute_base(base_dir: &Path) -> PathBuf {
    if base_dir.is_absolute() {
        normalize_lexical(base_dir)
    } else if let Ok(cwd) = std::env::current_dir() {
        normalize_lexical(&cwd.join(base_dir))
    } else {
        normalize_lexical(base_dir)
    }
}

fn resolve_entry_path(raw: &str, base_dir: &Path) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if let Some(rest) = trimmed.strip_prefix("file://") {
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        #[cfg(windows)]
        let rest = rest
            .strip_prefix('/')
            .filter(|s| s.as_bytes().get(1) == Some(&b':'))
            .unwrap_or(rest);
        let decoded = percent_decode(rest);
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            PathBuf::from(std::ffi::OsString::from_vec(decoded))
        }
        #[cfg(not(unix))]
        {
            PathBuf::from(String::from_utf8_lossy(&decoded).into_owned())
        }
    } else if trimmed.contains("://") {
        // Remote streams are not supported in local file playlists.
        return None;
    } else {
        PathBuf::from(trimmed)
    };

    let joined = if candidate.is_absolute() {
        candidate
    } else {
        absolute_base(base_dir).join(candidate)
    };
    Some(normalize_lexical(&joined))
}

fn push_resolved_entry(
    queue: &mut Queue,
    path: PathBuf,
    title: Option<String>,
    duration: Option<Duration>,
) -> Result<(), String> {
    if queue.entries().len() >= MAX_ENTRIES {
        return Err("playlist exceeds 10,000 entries".to_owned());
    }
    let clean_title = title
        .map(|t| sanitize_title(&t))
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| fallback_title(&path));
    let id = queue
        .append(path.clone(), clean_title, duration)
        .map_err(|e| e.to_string())?;
    let available = std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file());
    if !available {
        queue.set_availability(id, Availability::Unavailable("file not found".to_owned()));
    }
    Ok(())
}

pub fn parse_m3u(content: &str, base_dir: &Path) -> Result<LoadedQueue, String> {
    let text = content.strip_prefix('\u{FEFF}').unwrap_or(content);
    let mut queue = Queue::new();
    let mut pending_meta: Option<(Option<Duration>, Option<String>)> = None;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(info) = line.strip_prefix("#EXTINF:") {
            let (dur_str, title_part) = info.split_once(',').unwrap_or((info, ""));
            let dur_token = dur_str.split_whitespace().next().unwrap_or(dur_str);
            let duration = dur_token
                .parse::<f64>()
                .ok()
                .filter(|s| s.is_finite() && *s > 0.0 && *s < 1_000_000.0)
                .map(Duration::from_secs_f64);
            let title = (!title_part.trim().is_empty()).then(|| title_part.trim().to_owned());
            pending_meta = Some((duration, title));
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        let (duration, title) = pending_meta.take().unwrap_or((None, None));
        if let Some(path) = resolve_entry_path(line, base_dir) {
            push_resolved_entry(&mut queue, path, title, duration)?;
        }
    }

    Ok(LoadedQueue::new(queue))
}

#[derive(Default)]
struct PlsEntry {
    file: Option<String>,
    title: Option<String>,
    length_secs: Option<i64>,
}

pub fn parse_pls(content: &str, base_dir: &Path) -> Result<LoadedQueue, String> {
    let text = content.strip_prefix('\u{FEFF}').unwrap_or(content);
    let mut in_playlist = false;
    let mut saw_header = false;
    let mut entries: BTreeMap<usize, PlsEntry> = BTreeMap::new();

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_playlist = line.eq_ignore_ascii_case("[playlist]");
            if in_playlist {
                saw_header = true;
            }
            continue;
        }
        if saw_header && !in_playlist {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        let lower = key.to_ascii_lowercase();
        if let Some(idx_str) = lower.strip_prefix("file") {
            if let Ok(idx) = idx_str.parse::<usize>() {
                entries.entry(idx).or_default().file = Some(value.to_owned());
            }
        } else if let Some(idx_str) = lower.strip_prefix("title") {
            if let Ok(idx) = idx_str.parse::<usize>() {
                entries.entry(idx).or_default().title = Some(value.to_owned());
            }
        } else if let Some(idx_str) = lower.strip_prefix("length")
            && let Ok(idx) = idx_str.parse::<usize>()
            && let Ok(secs) = value.parse::<i64>()
        {
            entries.entry(idx).or_default().length_secs = Some(secs);
        }
    }

    if !saw_header && entries.is_empty() {
        return Err("missing [playlist] section".to_owned());
    }

    let mut queue = Queue::new();
    for (_, item) in entries {
        let Some(raw_path) = item.file else {
            continue;
        };
        let Some(path) = resolve_entry_path(&raw_path, base_dir) else {
            continue;
        };
        let duration = item
            .length_secs
            .filter(|&s| s > 0 && s < 1_000_000)
            .map(|s| Duration::from_secs(s as u64));
        push_resolved_entry(&mut queue, path, item.title, duration)?;
    }

    Ok(LoadedQueue::new(queue))
}

fn entry_path_string(loaded: &LoadedQueue, entry: &crate::queue::Entry) -> Option<String> {
    if !entry.path.as_os_str().is_empty() {
        return Some(entry.path.to_string_lossy().into_owned());
    }
    match loaded.foreign_for(entry.id)?.encoding {
        persistence::Encoding::Utf8 { value } => Some(value),
        persistence::Encoding::UnixBytes { .. } | persistence::Encoding::WindowsWide { .. } => None,
    }
}

pub fn write_m3u8(loaded: &LoadedQueue) -> String {
    let mut out = String::from("#EXTM3U\n");
    for entry in loaded.queue.entries() {
        let Some(path_str) = entry_path_string(loaded, entry) else {
            continue;
        };
        let secs = entry
            .duration
            .map_or(-1_i64, |d| d.as_secs().min(i64::MAX as u64) as i64);
        let title = sanitize_title(&entry.title);
        let display_title = if title.is_empty() {
            fallback_title(&entry.path)
        } else {
            title
        };
        let _ = writeln!(out, "#EXTINF:{secs},{display_title}");
        let _ = writeln!(out, "{path_str}");
    }
    out
}

pub fn write_pls(loaded: &LoadedQueue) -> String {
    let mut out = String::from("[playlist]\n");
    let mut count = 0_usize;
    for entry in loaded.queue.entries() {
        let Some(path_str) = entry_path_string(loaded, entry) else {
            continue;
        };
        count += 1;
        let title = sanitize_title(&entry.title);
        let display_title = if title.is_empty() {
            fallback_title(&entry.path)
        } else {
            title
        };
        let secs = entry
            .duration
            .map_or(-1_i64, |d| d.as_secs().min(i64::MAX as u64) as i64);
        let _ = writeln!(out, "File{count}={path_str}");
        let _ = writeln!(out, "Title{count}={display_title}");
        let _ = writeln!(out, "Length{count}={secs}");
    }
    let _ = writeln!(out, "NumberOfEntries={count}");
    let _ = writeln!(out, "Version=2");
    out
}

pub fn read_external_playlist(path: &Path) -> Result<LoadedQueue, persistence::Error> {
    let format = ExternalPlaylistFormat::from_extension(path).ok_or(
        persistence::Error::Invalid("unsupported playlist file extension"),
    )?;
    let content = persistence::read_bounded(path)?;
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
    let parsed = match format {
        ExternalPlaylistFormat::M3u8 => parse_m3u(&content, base_dir),
        ExternalPlaylistFormat::Pls => parse_pls(&content, base_dir),
    };
    parsed.map_err(|msg| {
        persistence::Error::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, msg))
    })
}

pub fn write_external_playlist(
    path: &Path,
    loaded: &LoadedQueue,
    format: ExternalPlaylistFormat,
    overwrite: bool,
) -> Result<(), persistence::Error> {
    let text = match format {
        ExternalPlaylistFormat::M3u8 => write_m3u8(loaded),
        ExternalPlaylistFormat::Pls => write_pls(loaded),
    };
    persistence::save_document(path, &text, overwrite)
}
