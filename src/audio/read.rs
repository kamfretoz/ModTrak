use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use thiserror::Error;

#[derive(Debug, Error)]
pub enum FileError {
    #[error("cannot read {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{path} is not a regular file")]
    NotRegular { path: PathBuf },
    #[error("{path} exceeds the {limit}-byte file limit")]
    TooLarge { path: PathBuf, limit: u64 },
}

/// Reads no more than limit+1 bytes; Unix nonblocking open avoids a swapped FIFO stall.
pub fn read_bounded_regular(path: &Path, limit: u64) -> Result<Vec<u8>, FileError> {
    if let Some((archive_path, member)) = super::archive::split_virtual_path(path) {
        return super::archive::read_member_bounded(&archive_path, &member, limit).map_err(|err| {
            FileError::Io {
                path: path.to_path_buf(),
                source: std::io::Error::new(std::io::ErrorKind::InvalidData, err.to_string()),
            }
        });
    }
    let io_error = |source| FileError::Io {
        path: path.to_path_buf(),
        source,
    };
    let check = |info: &fs::Metadata| {
        if !info.is_file() {
            Err(FileError::NotRegular {
                path: path.to_path_buf(),
            })
        } else if info.len() > limit {
            Err(FileError::TooLarge {
                path: path.to_path_buf(),
                limit,
            })
        } else {
            Ok(())
        }
    };
    let meta = fs::metadata(path).map_err(io_error)?;
    check(&meta)?;
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
    }
    let file = options.open(path).map_err(io_error)?;
    let info = file.metadata().map_err(io_error)?;
    check(&info)?;
    let cap = usize::try_from(info.len().min(limit)).unwrap_or(0);
    let mut bytes = Vec::with_capacity(cap);
    file.take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(io_error)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > limit {
        return Err(FileError::TooLarge {
            path: path.to_path_buf(),
            limit,
        });
    }
    Ok(bytes)
}
