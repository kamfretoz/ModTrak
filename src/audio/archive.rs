use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};

use thiserror::Error;
use unarc_rs::unified::ArchiveFormat;

pub const ARCHIVE_SEP: &str = "::";
const MAX_ARCHIVE_ENTRIES: usize = 50_000;

const BROWSABLE_ARCHIVE_EXTS: &[&str] = &[
    "zip", "tar", "tgz", "tbz", "txz", "7z", "rar", "rsn", "lha", "lzh", "lzx", "arj", "zoo",
    "arc", "adf", "d64", "t64", "atr",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveMember {
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Error)]
pub enum ArchiveError {
    #[error("unsupported archive format: {0}")]
    Unsupported(PathBuf),
    #[error("unsafe archive member path: {0}")]
    UnsafeMember(String),
    #[error("archive entry not found: {0}")]
    NotFound(String),
    #[error("archive entry {name} exceeds {limit}-byte limit")]
    TooLarge { name: String, limit: u64 },
    #[error("archive has no playable entries")]
    Empty,
    #[error("archive error: {0}")]
    Backend(String),
}

pub fn is_browsable_archive(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    BROWSABLE_ARCHIVE_EXTS.contains(&lower.as_str())
}

pub fn split_virtual_path(path: &Path) -> Option<(PathBuf, String)> {
    let raw = path.to_str()?;
    let idx = raw.find(ARCHIVE_SEP)?;
    let archive = PathBuf::from(&raw[..idx]);
    let member = &raw[idx + ARCHIVE_SEP.len()..];
    if member.is_empty() || !is_browsable_archive(&archive) || !archive.is_file() {
        return None;
    }
    Some((archive, member.to_owned()))
}

fn is_safe_member_name(name: &str) -> bool {
    if name.is_empty() || name.starts_with('/') || name.starts_with('\\') || name.contains('\0') {
        return false;
    }
    if name.chars().any(|c| c.is_control()) {
        return false;
    }
    !name
        .split(['/', '\\'])
        .any(|seg| seg == ".." || seg.contains(':'))
}

struct BoundedWriter {
    buf: Vec<u8>,
    limit: u64,
}

impl BoundedWriter {
    fn new(limit: u64, hint: u64) -> Self {
        let cap = usize::try_from(hint.min(limit).min(4 * 1024 * 1024)).unwrap_or(0);
        Self {
            buf: Vec::with_capacity(cap),
            limit,
        }
    }
}

impl Write for BoundedWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let next = self.buf.len() as u64 + data.len() as u64;
        if next > self.limit {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                "archive member exceeds bounded limit",
            ));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn open_archive_path(
    archive_path: &Path,
) -> Result<unarc_rs::unified::UnifiedArchive<std::io::BufReader<std::fs::File>>, ArchiveError> {
    let is_rsn = archive_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("rsn"));
    if is_rsn {
        let file = std::fs::File::open(archive_path)
            .map_err(|err| ArchiveError::Backend(err.to_string()))?;
        return ArchiveFormat::Rar
            .open(std::io::BufReader::new(file))
            .map_err(|err| ArchiveError::Backend(err.to_string()));
    }
    ArchiveFormat::open_path(archive_path).map_err(|err| ArchiveError::Backend(err.to_string()))
}

pub fn list_playable_members(archive_path: &Path) -> Result<Vec<ArchiveMember>, ArchiveError> {
    if !is_browsable_archive(archive_path) {
        return Err(ArchiveError::Unsupported(archive_path.to_path_buf()));
    }
    let mut archive = open_archive_path(archive_path)?;
    let mut out = Vec::new();
    let mut count = 0usize;
    while let Some(entry) = archive
        .next_entry()
        .map_err(|err| ArchiveError::Backend(err.to_string()))?
    {
        count += 1;
        if count > MAX_ARCHIVE_ENTRIES {
            break;
        }
        if entry.is_directory() || entry.is_encrypted() || entry.link_target().is_some() {
            continue;
        }
        let name = entry.name().to_owned();
        if !is_safe_member_name(&name) {
            continue;
        }
        if crate::library::import::is_supported_extension(Path::new(&name)) {
            out.push(ArchiveMember {
                name,
                size: entry.original_size(),
            });
        }
    }
    if out.is_empty() {
        return Err(ArchiveError::Empty);
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(out)
}

pub fn read_member_bounded(
    archive_path: &Path,
    member: &str,
    limit: u64,
) -> Result<Vec<u8>, ArchiveError> {
    if !is_safe_member_name(member) {
        return Err(ArchiveError::UnsafeMember(member.to_owned()));
    }
    let mut archive = open_archive_path(archive_path)?;
    let mut count = 0usize;
    while let Some(entry) = archive
        .next_entry()
        .map_err(|err| ArchiveError::Backend(err.to_string()))?
    {
        count += 1;
        if count > MAX_ARCHIVE_ENTRIES {
            break;
        }
        if entry.is_directory() || entry.is_encrypted() || entry.link_target().is_some() {
            continue;
        }
        if entry.name() == member {
            if entry.original_size() > limit {
                return Err(ArchiveError::TooLarge {
                    name: member.to_owned(),
                    limit,
                });
            }
            let mut writer = BoundedWriter::new(limit, entry.original_size());
            archive
                .read_to(&entry, &mut writer)
                .map_err(|err| ArchiveError::Backend(err.to_string()))?;
            return Ok(writer.buf);
        }
    }
    Err(ArchiveError::NotFound(member.to_owned()))
}

const MAX_NFO_BYTES: u64 = 256 * 1024;

/// Decodes raw `.nfo` / `file_id.diz` bytes using CP437 for bytes `0x80..=0xFF`, preserving newlines.
pub fn decode_cp437_multiline(bytes: &[u8]) -> String {
    const CP437_HIGH: [char; 128] = [
        'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å',
        'É', 'æ', 'Æ', 'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ',
        'á', 'í', 'ó', 'ú', 'ñ', 'Ñ', 'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»',
        '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐',
        '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧',
        '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐', '▀',
        'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩',
        '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²', '■', ' ',
    ];
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'\r' => {
                if bytes.get(i + 1) == Some(&b'\n') {
                    i += 1;
                }
                out.push('\n');
            }
            b'\n' => out.push('\n'),
            b'\t' => out.push_str("    "),
            0x20..=0x7E => out.push(char::from(b)),
            0x80..=0xFF => out.push(CP437_HIGH[usize::from(b - 0x80)]),
            _ => {}
        }
        i += 1;
    }
    out.trim_end().to_owned()
}

fn nfo_candidate_priority(candidate_name: &str, track_stem_lower: &str) -> Option<u8> {
    let base = candidate_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(candidate_name)
        .to_ascii_lowercase();
    if base == format!("{track_stem_lower}.nfo") {
        return Some(0);
    }
    if base == "file_id.diz" {
        return Some(1);
    }
    if base.ends_with(".nfo") {
        return Some(2);
    }
    if base == format!("{track_stem_lower}.txt") {
        return Some(3);
    }
    None
}

/// Looks up a matching `.nfo`, `file_id.diz`, or same-stem `.txt` next to `track_path`
/// (or inside its parent archive for `archive::member` virtual paths).
/// Returns `(display_filename, decoded_cp437_text)`.
pub fn find_companion_nfo(track_path: &Path) -> Option<(String, String)> {
    if let Some((archive_path, member)) = split_virtual_path(track_path) {
        let stem_lower = Path::new(&member)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut archive = open_archive_path(&archive_path).ok()?;
        let mut best: Option<(u8, String, Vec<u8>)> = None;
        let mut count = 0usize;
        while let Ok(Some(entry)) = archive.next_entry() {
            count += 1;
            if count > MAX_ARCHIVE_ENTRIES {
                break;
            }
            if entry.is_directory()
                || entry.is_encrypted()
                || entry.link_target().is_some()
                || entry.original_size() > MAX_NFO_BYTES
            {
                continue;
            }
            let name = entry.name().to_owned();
            if !is_safe_member_name(&name) {
                continue;
            }
            let Some(prio) = nfo_candidate_priority(&name, &stem_lower) else {
                continue;
            };
            if best.as_ref().is_some_and(|(bp, _, _)| *bp <= prio) {
                continue;
            }
            let mut writer = BoundedWriter::new(MAX_NFO_BYTES, entry.original_size());
            if archive.read_to(&entry, &mut writer).is_ok() && !writer.buf.is_empty() {
                best = Some((prio, name, writer.buf));
                if prio == 0 {
                    break;
                }
            }
        }
        return best.map(|(_, name, bytes)| (name, decode_cp437_multiline(&bytes)));
    }

    let parent = track_path.parent()?;
    let stem_lower = track_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let entries = std::fs::read_dir(parent).ok()?;
    let mut best: Option<(u8, String, PathBuf)> = None;
    for entry in entries.flatten().take(512) {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(prio) = nfo_candidate_priority(&name, &stem_lower) else {
            continue;
        };
        if best.as_ref().is_none_or(|(bp, _, _)| prio < *bp) {
            best = Some((prio, name, entry.path()));
            if prio == 0 {
                break;
            }
        }
    }
    let (_, name, path) = best?;
    let bytes = crate::audio::read::read_bounded_regular(&path, MAX_NFO_BYTES).ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some((name, decode_cp437_multiline(&bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cp437_multiline_decodes_box_art_and_crlf() {
        let raw = b"\xC9\xCD\xBB\r\n\xBAHI\xBA\n";
        assert_eq!(decode_cp437_multiline(raw), "╔═╗\n║HI║");
    }
}
