use std::path::{Path, PathBuf};

use walkdir::WalkDir;

pub const MAX_TEXT: usize = 1024 * 1024;
pub const MAX_PATHS: usize = 10_000;
const MAX_FILE: u64 = 64 * 1024 * 1024;

const TRACKER_EXTENSIONS: &[&str] = &[
    "mod", "m15", "stk", "st26", "ice", "wow", "xm", "oxm", "s3m", "it", "mptm", "stm", "stx",
    "mtm", "med", "okt", "669", "667", "far", "ult", "ptm", "amf", "ams", "dbm", "dmf", "dsm",
    "dsym", "dtm", "emod", "fnk", "gdm", "imf", "j2b", "liq", "mdl", "mo3", "mt2", "mtn", "musx",
    "nst", "plm", "psm", "pt36", "rtm", "sfx", "sfx2", "st", "stp", "symmod", "umx", "xmf", "c67",
    "digi", "fmt", "gmc", "hmn", "itp", "kris", "mgt", "no", "puma", "rt", "tcb", "unic", "wn",
    "zen", "zip", "gz", "bz2", "xz", "lha", "lzh", "mdz", "xmz", "s3z", "itz", "pp",
];

const MIDI_EXTENSIONS: &[&str] = &[
    "mid", "midi", "rmi", "smf", "kar", "mus", "xmi", "hmi", "hmp",
];

const CHIP_EXTENSIONS: &[&str] = &[
    "sid", "psid", "rsid", "ym", "sndh", "ahx", "hvl", "dro", "cmf", "hsc", "rad", "wlf", "vgm",
    "vgz", "nsf", "nsfe", "spc", "gbs", "psg", "vtx", "ay", "pt3", "sap", "hes", "fur", "zsm",
    "tfx", "mdat", "fc", "fc13", "fc14",
];

const AMIGA_PREFIXES: &[&str] = &[
    "mod.", "xm.", "s3m.", "it.", "med.", "okt.", "fc.", "fc13.", "fc14.",
];

pub fn is_midi_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            MIDI_EXTENSIONS
                .iter()
                .any(|kind| ext.eq_ignore_ascii_case(kind))
        })
}

pub fn is_chip_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            CHIP_EXTENSIONS
                .iter()
                .any(|kind| ext.eq_ignore_ascii_case(kind))
        })
}

pub fn is_tracker_extension(path: &Path) -> bool {
    if let Some(ext) = path.extension().and_then(|ext| ext.to_str())
        && TRACKER_EXTENSIONS
            .iter()
            .any(|kind| ext.eq_ignore_ascii_case(kind))
    {
        return true;
    }
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            let lower = name.to_ascii_lowercase();
            AMIGA_PREFIXES
                .iter()
                .any(|prefix| lower.starts_with(prefix) && lower.len() > prefix.len())
        })
}

pub fn is_supported_extension(path: &Path) -> bool {
    is_midi_extension(path) || is_tracker_extension(path) || is_chip_extension(path)
}

pub fn is_browsable_file(path: &Path) -> bool {
    is_supported_extension(path)
        || crate::queue::m3u_pls::is_playlist_extension(path)
        || crate::audio::archive::is_browsable_archive(path)
}

/// Recursively collects supported audio files in `dir` up to `MAX_PATHS` without following symlinks.
pub fn collect_directory(dir: &Path, hidden: bool) -> Result<Vec<PathBuf>, String> {
    let is_hidden_entry = |entry: &walkdir::DirEntry| -> bool {
        let dot = entry.file_name().to_string_lossy().starts_with('.');
        #[cfg(windows)]
        {
            if dot {
                return true;
            }
            use std::os::windows::fs::MetadataExt;
            const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
            entry
                .metadata()
                .is_ok_and(|meta| (meta.file_attributes() & FILE_ATTRIBUTE_HIDDEN) != 0)
        }
        #[cfg(not(windows))]
        {
            dot
        }
    };
    let mut paths = Vec::new();
    let walker = WalkDir::new(dir)
        .follow_links(false)
        .sort_by_file_name()
        .into_iter()
        .filter_entry(|entry| hidden || entry.depth() == 0 || !is_hidden_entry(entry));
    for entry in walker {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) if error.depth() == 0 => return Err(error.to_string()),
            Err(_) => continue,
        };
        if !entry.file_type().is_file() || !is_supported_extension(entry.path()) {
            continue;
        }
        if entry.metadata().is_ok_and(|meta| meta.len() <= MAX_FILE) {
            if paths.len() >= MAX_PATHS {
                return Err("more than 10,000 supported files in directory".to_owned());
            }
            paths.push(entry.into_path());
        }
    }
    Ok(paths)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Auto,
    Exact,
    Lines,
    Quoted,
}

impl Mode {
    pub const fn next(self) -> Self {
        match self {
            Self::Auto => Self::Exact,
            Self::Exact => Self::Lines,
            Self::Lines => Self::Quoted,
            Self::Quoted => Self::Auto,
        }
    }
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Exact => "Exact",
            Self::Lines => "Lines",
            Self::Quoted => "POSIX quotes",
        }
    }
}

#[derive(Debug)]
pub enum Kind {
    File,
    Directory,
    Error(String),
}

#[derive(Debug)]
pub struct Candidate {
    pub path: PathBuf,
    pub kind: Kind,
}

fn strip_outer_quotes(text: &str) -> Option<&str> {
    if text.len() < 2 {
        return None;
    }
    text.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| text.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
}

fn unquote_windows_line(line: &str) -> PathBuf {
    if Path::new(line).exists() {
        return PathBuf::from(line);
    }
    let trimmed = line.trim();
    if let Some(unquoted) = strip_outer_quotes(trimmed)
        && !unquoted.is_empty()
        && (Path::new(unquoted).exists() || unquoted.contains('\\'))
    {
        return PathBuf::from(unquoted);
    }
    PathBuf::from(line)
}

pub fn parse(text: &str, mode: Mode) -> Result<Vec<PathBuf>, String> {
    if text.len() > MAX_TEXT {
        return Err("paste exceeds 1 MiB".to_owned());
    }
    if mode == Mode::Auto && !Path::new(text).exists() && !text.contains('\n') {
        let trimmed = text.trim();
        if let Some(unquoted) = strip_outer_quotes(trimmed)
            && !unquoted.is_empty()
            && !unquoted.contains('"')
            && (Path::new(unquoted).exists() || unquoted.contains('\\'))
        {
            return Ok(vec![PathBuf::from(unquoted)]);
        }
    }
    let is_auto = mode == Mode::Auto;
    let mode = match mode {
        Mode::Auto if Path::new(text).exists() => Mode::Exact,
        Mode::Auto if text.contains('\n') => Mode::Lines,
        // A backslash may be part of a native Windows or Unix filename, not a POSIX escape.
        Mode::Auto if text.contains('\\') => Mode::Exact,
        Mode::Auto => Mode::Quoted,
        other => other,
    };
    let paths: Vec<PathBuf> = match mode {
        Mode::Exact => vec![PathBuf::from(text)],
        Mode::Lines => text
            .lines()
            .filter(|line| !line.is_empty())
            .map(|line| {
                if is_auto {
                    unquote_windows_line(line)
                } else {
                    PathBuf::from(line)
                }
            })
            .collect(),
        Mode::Quoted => shlex::split(text)
            .ok_or("malformed POSIX quoting")?
            .into_iter()
            .map(PathBuf::from)
            .collect(),
        Mode::Auto => unreachable!(),
    };
    if paths.len() > MAX_PATHS {
        return Err("more than 10,000 paths".to_owned());
    }
    if paths.is_empty() || paths.iter().any(|path| path.as_os_str().is_empty()) {
        return Err("enter at least one path".to_owned());
    }
    Ok(paths)
}

pub fn validate(paths: Vec<PathBuf>) -> Vec<Candidate> {
    paths
        .into_iter()
        .map(|path| {
            let kind = match std::fs::metadata(&path) {
                Ok(meta) if meta.is_dir() => Kind::Directory,
                Ok(meta) if !meta.is_file() => Kind::Error("not a regular file".to_owned()),
                Ok(meta) if meta.len() > MAX_FILE => Kind::Error("exceeds 64 MiB".to_owned()),
                Ok(_) if !is_browsable_file(&path) => Kind::Error("unsupported format".to_owned()),
                Ok(_) => Kind::File,
                Err(error) => Kind::Error(error.to_string()),
            };
            Candidate { path, kind }
        })
        .collect()
}

#[derive(Debug)]
pub enum Phase {
    Edit,
    Waiting(u64),
    Preview,
}

#[derive(Debug)]
pub struct Dialog {
    pub text: String,
    pub mode: Mode,
    pub phase: Phase,
    pub candidates: Vec<Candidate>,
    pub selected: usize,
    pub error: Option<String>,
}

impl Dialog {
    pub fn new(text: String) -> Self {
        Self {
            text,
            mode: Mode::Auto,
            phase: Phase::Edit,
            candidates: Vec::new(),
            selected: 0,
            error: None,
        }
    }
}
