use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

use super::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Unix,
    Windows,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Encoding {
    Utf8 { value: String },
    UnixBytes { bytes: Vec<u8> },
    WindowsWide { wide: Vec<u16> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NativePath {
    pub platform: Platform,
    #[serde(flatten)]
    pub encoding: Encoding,
}

impl NativePath {
    pub fn from_path(path: &Path) -> Self {
        let platform = if cfg!(windows) {
            Platform::Windows
        } else {
            Platform::Unix
        };
        let encoding = if let Some(value) = path.to_str() {
            Encoding::Utf8 {
                value: value.to_owned(),
            }
        } else {
            #[cfg(unix)]
            {
                use std::os::unix::ffi::OsStrExt;
                Encoding::UnixBytes {
                    bytes: path.as_os_str().as_bytes().to_vec(),
                }
            }
            #[cfg(windows)]
            {
                use std::os::windows::ffi::OsStrExt;
                Encoding::WindowsWide {
                    wide: path.as_os_str().encode_wide().collect(),
                }
            }
        };
        Self { platform, encoding }
    }

    pub const fn platform_tag(&self) -> &'static str {
        match self.platform {
            Platform::Unix => "unix",
            Platform::Windows => "windows",
        }
    }

    pub const fn encoding_kind(&self) -> &'static str {
        match &self.encoding {
            Encoding::Utf8 { .. } => "utf8",
            Encoding::UnixBytes { .. } => "unix-bytes",
            Encoding::WindowsWide { .. } => "windows-wide",
        }
    }

    pub fn encoding_bytes(&self) -> Vec<u8> {
        match &self.encoding {
            Encoding::Utf8 { value } => value.as_bytes().to_vec(),
            Encoding::UnixBytes { bytes } => bytes.clone(),
            Encoding::WindowsWide { wide } => wide.iter().flat_map(|u| u.to_le_bytes()).collect(),
        }
    }

    pub fn from_parts(platform: &str, kind: &str, bytes: &[u8]) -> Result<Self, Error> {
        let platform = match platform {
            "unix" => Platform::Unix,
            "windows" => Platform::Windows,
            _ => return Err(Error::Invalid("unknown path platform")),
        };
        let encoding = match kind {
            "utf8" => {
                let value = std::str::from_utf8(bytes)
                    .map_err(|_| Error::Invalid("path utf8 encoding is not valid UTF-8"))?
                    .to_owned();
                Encoding::Utf8 { value }
            }
            "unix-bytes" => Encoding::UnixBytes {
                bytes: bytes.to_vec(),
            },
            "windows-wide" => {
                if !bytes.len().is_multiple_of(2) {
                    return Err(Error::Invalid("odd byte length for windows-wide path"));
                }
                let wide = bytes
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
                    .collect();
                Encoding::WindowsWide { wide }
            }
            _ => return Err(Error::Invalid("unknown path encoding kind")),
        };
        let native = Self { platform, encoding };
        native.validate()?;
        Ok(native)
    }

    pub fn validate(&self) -> Result<(), Error> {
        let valid = match (&self.platform, &self.encoding) {
            (Platform::Unix, Encoding::Utf8 { value })
            | (Platform::Windows, Encoding::Utf8 { value })
                if !value.is_empty() && !value.contains('\0') =>
            {
                true
            }
            (Platform::Unix, Encoding::UnixBytes { bytes })
                if !bytes.is_empty() && !bytes.contains(&0) =>
            {
                true
            }
            (Platform::Windows, Encoding::WindowsWide { wide })
                if !wide.is_empty() && !wide.contains(&0) =>
            {
                true
            }
            _ => false,
        };
        if valid {
            Ok(())
        } else {
            Err(Error::Invalid("invalid path encoding"))
        }
    }

    pub fn on_host(&self, parent: Option<&Path>) -> Result<Option<PathBuf>, Error> {
        self.validate()?;
        if (self.platform == Platform::Unix) != cfg!(unix) {
            let absolute = match (&self.platform, &self.encoding) {
                (Platform::Unix, Encoding::Utf8 { value }) => value.starts_with('/'),
                (Platform::Unix, Encoding::UnixBytes { bytes }) => bytes.starts_with(b"/"),
                (Platform::Windows, Encoding::Utf8 { value }) => {
                    windows_absolute(&value.encode_utf16().collect::<Vec<_>>())
                }
                (Platform::Windows, Encoding::WindowsWide { wide }) => windows_absolute(wide),
                _ => false,
            };
            if !absolute {
                return Err(Error::Invalid("foreign path must be absolute"));
            }
            return Ok(None);
        }
        let path = match &self.encoding {
            Encoding::Utf8 { value } => PathBuf::from(value),
            #[cfg(unix)]
            Encoding::UnixBytes { bytes } => {
                use std::os::unix::ffi::OsStringExt;
                PathBuf::from(OsString::from_vec(bytes.clone()))
            }
            #[cfg(windows)]
            Encoding::WindowsWide { wide } => {
                use std::os::windows::ffi::OsStringExt;
                PathBuf::from(OsString::from_wide(wide))
            }
            #[cfg(unix)]
            Encoding::WindowsWide { .. } => return Err(Error::Invalid("path encoding mismatch")),
            #[cfg(windows)]
            Encoding::UnixBytes { .. } => return Err(Error::Invalid("path encoding mismatch")),
        };
        if path.is_absolute() {
            return Ok(Some(path));
        }
        let Some(parent) = parent else {
            return Err(Error::Invalid("relative path without playlist parent"));
        };
        if !parent.is_absolute() {
            return Err(Error::Invalid("playlist parent must be absolute"));
        }
        Ok(Some(parent.join(path)))
    }
}

fn windows_absolute(value: &[u16]) -> bool {
    value.starts_with(&[b'\\' as u16, b'\\' as u16])
        || (value.len() >= 3
            && (value[0] >= b'A' as u16 && value[0] <= b'Z' as u16
                || value[0] >= b'a' as u16 && value[0] <= b'z' as u16)
            && value[1] == b':' as u16
            && (value[2] == b'\\' as u16 || value[2] == b'/' as u16))
}

/// Losslessly encodes a host-local [`Path`] into raw bytes for SQLite `BLOB` keys.
pub fn encode_host_path(path: &Path) -> Vec<u8> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        path.as_os_str().as_bytes().to_vec()
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        path.as_os_str()
            .encode_wide()
            .flat_map(|unit| unit.to_le_bytes())
            .collect()
    }
}

/// Decodes a host-local [`PathBuf`] from raw SQLite `BLOB` bytes, rejecting empty or NUL-containing paths.
pub fn decode_host_path(bytes: &[u8]) -> Result<PathBuf, Error> {
    if bytes.is_empty() {
        return Err(Error::Invalid("empty host path"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStringExt;
        if bytes.contains(&0) {
            return Err(Error::Invalid("host path contains NUL"));
        }
        Ok(PathBuf::from(OsString::from_vec(bytes.to_vec())))
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        if bytes.len() % 2 != 0 {
            return Err(Error::Invalid("odd byte length for host wide path"));
        }
        let mut wide = Vec::with_capacity(bytes.len() / 2);
        for pair in bytes.chunks_exact(2) {
            let unit = u16::from_le_bytes([pair[0], pair[1]]);
            if unit == 0 {
                return Err(Error::Invalid("host path contains NUL"));
            }
            wide.push(unit);
        }
        Ok(PathBuf::from(OsString::from_wide(&wide)))
    }
}
