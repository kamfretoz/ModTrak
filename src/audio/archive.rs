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
