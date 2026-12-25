use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::SystemTime;

static HVSC_ROOT: OnceLock<RwLock<Option<PathBuf>>> = OnceLock::new();
static SHARED_SONGLENGTHS: OnceLock<Mutex<SonglengthCache>> = OnceLock::new();

/// Sets an optional global HVSC root directory checked before walking parent directories.
pub fn set_hvsc_root(root: Option<PathBuf>) {
    let cell = HVSC_ROOT.get_or_init(|| RwLock::new(None));
    if let Ok(mut guard) = cell.write() {
        *guard = root;
    }
    if let Some(cache) = SHARED_SONGLENGTHS.get()
        && let Ok(mut guard) = cache.lock()
    {
        guard.by_dir.clear();
    }
}

/// Returns the configured global HVSC root directory, if any.
pub fn hvsc_root() -> Option<PathBuf> {
    HVSC_ROOT
        .get()
        .and_then(|cell| cell.read().ok())
        .and_then(|guard| guard.clone())
}

/// Computes lowercase hex MD5 digest (RFC 1321) for HVSC `Songlengths.md5` lookups.
pub fn md5_hex(data: &[u8]) -> String {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];

    let mut msg = data.to_vec();
    let bit_len = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let (mut a0, mut b0, mut c0, mut d0) = (0x6745_2301u32, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476);
    for chunk in msg.as_chunks::<64>().0 {
        let mut m = [0u32; 16];
        for (idx, word) in m.iter_mut().enumerate() {
            let off = idx * 4;
            *word =
                u32::from_le_bytes([chunk[off], chunk[off + 1], chunk[off + 2], chunk[off + 3]]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let temp = d;
            d = c;
            c = b;
            let sum = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
            a = temp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut out = String::with_capacity(32);
    for word in [a0, b0, c0, d0] {
        for byte in word.to_le_bytes() {
            use std::fmt::Write as _;
            let _ = write!(out, "{byte:02x}");
        }
    }
    out
}

fn hvsc_doc_in_dir(dir: &Path, filename: &str) -> Option<(PathBuf, PathBuf)> {
    let in_docs = dir.join("DOCUMENTS").join(filename);
    if in_docs.is_file() {
        return Some((dir.to_path_buf(), in_docs));
    }
    let direct = dir.join(filename);
    if direct.is_file() {
        return Some((dir.to_path_buf(), direct));
    }
    None
}

fn find_hvsc_doc(sid_path: &Path, filename: &str) -> Option<(PathBuf, PathBuf)> {
    if let Some(root) = hvsc_root()
        && let Some(found) = hvsc_doc_in_dir(&root, filename)
    {
        return Some(found);
    }
    let mut dir = sid_path.parent()?;
    for _ in 0..8 {
        if let Some(found) = hvsc_doc_in_dir(dir, filename) {
            return Some(found);
        }
        dir = dir.parent()?;
    }
    None
}

fn parse_hvsc_timestamp(tok: &str) -> Option<f64> {
    let clean = tok.trim_end_matches(|c: char| !c.is_ascii_digit() && c != ':');
    let (min_s, sec_s) = clean.split_once(':')?;
    let mins: f64 = min_s.parse().ok()?;
    let secs: f64 = sec_s.parse().ok()?;
    Some((mins * 60.0 + secs).max(0.0))
}

/// Parsed `Songlengths.md5` mapping lowercase MD5 hex digests to subsong durations (seconds).
pub type SonglengthIndex = HashMap<String, Vec<Option<f64>>>;

type FileStamp = (u64, Option<SystemTime>);

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()))
}

/// Cache of discovered `Songlengths.md5` files and their parsed MD5 tables.
#[derive(Default)]
pub struct SonglengthCache {
    by_dir: HashMap<PathBuf, Option<PathBuf>>,
    by_file: HashMap<PathBuf, (Option<FileStamp>, Option<Arc<SonglengthIndex>>)>,
}

impl SonglengthCache {
    /// Returns the parsed `Songlengths.md5` index for `sid_path`, reloading only if changed.
    pub fn index_for_path(&mut self, sid_path: &Path) -> Option<Arc<SonglengthIndex>> {
        let dir = sid_path.parent()?;
        let md5_path = if let Some(cached) = self.by_dir.get(dir) {
            cached.clone()?
        } else {
            let found = find_hvsc_doc(sid_path, "Songlengths.md5").map(|(_, path)| path);
            self.by_dir.insert(dir.to_path_buf(), found.clone());
            found?
        };
        let stamp = file_stamp(&md5_path);
        if let Some((cached_stamp, cached)) = self.by_file.get(&md5_path)
            && *cached_stamp == stamp
        {
            return cached.clone();
        }
        let parsed = fs::read_to_string(&md5_path)
            .ok()
            .map(|text| Arc::new(parse_songlengths_index(&text)));
        self.by_file.insert(md5_path, (stamp, parsed.clone()));
        parsed
    }
}

fn parse_songlengths_index(text: &str) -> SonglengthIndex {
    let mut map = HashMap::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with(';') || trimmed.starts_with('[') {
            continue;
        }
        if let Some((hash, rest)) = trimmed.split_once('=') {
            let durations: Vec<Option<f64>> =
                rest.split_whitespace().map(parse_hvsc_timestamp).collect();
            if !durations.is_empty() {
                map.insert(hash.trim().to_ascii_lowercase(), durations);
            }
        }
    }
    map
}

/// Looks up subsong durations (in seconds) in `Songlengths.md5` near `sid_path`,
/// reusing a shared process-wide cache.
pub fn lookup_songlengths_by_path(sid_path: &Path, sid_bytes: &[u8]) -> Option<Vec<Option<f64>>> {
    let cache = SHARED_SONGLENGTHS.get_or_init(|| Mutex::new(SonglengthCache::default()));
    let index = cache.lock().ok()?.index_for_path(sid_path)?;
    let digest = md5_hex(sid_bytes);
    index.get(&digest).cloned()
}

fn lookup_hvsc_text_entry(sid_path: &Path, filename: &str) -> Option<String> {
    let (root, doc_path) = find_hvsc_doc(sid_path, filename)?;
    let rel = sid_path.strip_prefix(&root).ok()?;
    let rel_unix = format!(
        "/{}",
        rel.components()
            .map(|c| c.as_os_str().to_string_lossy())
            .collect::<Vec<_>>()
            .join("/")
    );
    let text = fs::read_to_string(doc_path).ok()?;
    let mut capture = false;
    let mut block = Vec::new();
    for line in text.lines() {
        if line.starts_with('/') {
            if capture {
                break;
            }
            if line.trim().eq_ignore_ascii_case(&rel_unix) {
                capture = true;
            }
            continue;
        }
        if capture {
            if line.trim().is_empty() && !block.is_empty() {
                block.push(String::new());
            } else if !line.trim().is_empty() {
                block.push(line.to_owned());
            }
        }
    }
    let joined = block.join("\n").trim().to_owned();
    (!joined.is_empty()).then_some(joined)
}

/// Looks up HVSC `STIL.txt` trivia/liner notes for `sid_path`.
pub fn lookup_stil_by_path(sid_path: &Path) -> Option<String> {
    lookup_hvsc_text_entry(sid_path, "STIL.txt")
}

/// Looks up HVSC `BUGlist.txt` entries for `sid_path`.
pub fn lookup_buglist_by_path(sid_path: &Path) -> Option<String> {
    lookup_hvsc_text_entry(sid_path, "BUGlist.txt")
}
