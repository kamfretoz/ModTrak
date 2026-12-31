use std::path::Path;

use thiserror::Error;

use modtrak_audio_core::{
    CHUNK_FRAMES, ChipBackendId,
    chip::{ChipBackendError, ChipMetadata, ChipTelemetry, MAX_CHIP_VOICES},
    tracker::CHANNEL_SCOPE_SAMPLES,
};

#[cfg(feature = "backend-chip")]
const CHIP_LIMIT: u64 = 32 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum ChipError {
    #[error("cannot read chiptune file: {0}")]
    Io(#[from] super::read::FileError),
    #[error(transparent)]
    Backend(#[from] ChipBackendError),
}

/// Configures the optional global HVSC root used for `Songlengths.md5`, `STIL.txt`, and `BUGlist.txt`.
pub fn set_hvsc_root(root: Option<std::path::PathBuf>) {
    #[cfg(feature = "backend-chip")]
    modtrak_backend_chip::hvsc::set_hvsc_root(root);
    #[cfg(not(feature = "backend-chip"))]
    let _ = root;
}

/// Per-scan cache used by the library scanner to avoid re-reading `Songlengths.md5`.
#[derive(Default)]
pub struct ChipScanCache {
    #[cfg(feature = "backend-chip")]
    hvsc: std::sync::Mutex<modtrak_backend_chip::hvsc::SonglengthCache>,
}

impl ChipScanCache {
    /// Returns whether `path` is inside an HVSC tree with a discoverable `Songlengths.md5`.
    pub fn has_songlengths(&self, path: &Path) -> bool {
        #[cfg(feature = "backend-chip")]
        {
            self.hvsc
                .lock()
                .ok()
                .and_then(|mut guard| guard.index_for_path(path))
                .is_some()
        }
        #[cfg(not(feature = "backend-chip"))]
        {
            let _ = path;
            false
        }
    }
}

pub struct ChipPlayback {
    #[cfg(feature = "backend-chip")]
    inner: Box<dyn modtrak_audio_core::chip::ChipBackend + Send>,
    #[cfg(not(feature = "backend-chip"))]
    _disabled: (),
}

impl ChipPlayback {
    pub fn open_file(
        path: &Path,
        sample_rate: u32,
        duration_override: Option<f64>,
        sid_silence_timeout_secs: Option<f64>,
    ) -> Result<Self, ChipError> {
        #[cfg(feature = "backend-chip")]
        {
            let bytes = super::read::read_bounded_regular(path, CHIP_LIMIT)?;
            let inner = modtrak_backend_chip::open_chip_bytes(
                Some(path),
                &bytes,
                sample_rate,
                duration_override,
                sid_silence_timeout_secs,
            )?;
            Ok(Self { inner })
        }
        #[cfg(not(feature = "backend-chip"))]
        {
            let _ = (
                path,
                sample_rate,
                duration_override,
                sid_silence_timeout_secs,
            );
            Err(ChipBackendError::Unavailable("chiptune backend not compiled").into())
        }
    }

    pub fn inspect_file(path: &Path) -> Result<ChipMetadata, ChipError> {
        #[cfg(feature = "backend-chip")]
        {
            let bytes = super::read::read_bounded_regular(path, CHIP_LIMIT)?;
            Ok(modtrak_backend_chip::probe_chip_bytes(Some(path), &bytes)?)
        }
        #[cfg(not(feature = "backend-chip"))]
        {
            let _ = path;
            Err(ChipBackendError::Unavailable("chiptune backend not compiled").into())
        }
    }

    pub fn inspect_file_cached(
        path: &Path,
        cache: &ChipScanCache,
    ) -> Result<ChipMetadata, ChipError> {
        #[cfg(feature = "backend-chip")]
        {
            let bytes = super::read::read_bounded_regular(path, CHIP_LIMIT)?;
            let mut meta = modtrak_backend_chip::probe_chip_bytes(Some(path), &bytes)?;
            if bytes.len() >= 4 && matches!(&bytes[0..4], b"PSID" | b"RSID") {
                let index = cache
                    .hvsc
                    .lock()
                    .ok()
                    .and_then(|mut guard| guard.index_for_path(path));
                if let Some(index) = index {
                    let digest = modtrak_backend_chip::hvsc::md5_hex(&bytes);
                    if let Some(durations) = index.get(&digest) {
                        meta.subsong_durations = durations.clone();
                        meta.duration_seconds =
                            durations.get(meta.default_subsong).copied().flatten();
                    }
                }
            }
            Ok(meta)
        }
        #[cfg(not(feature = "backend-chip"))]
        {
            let _ = (path, cache);
            Err(ChipBackendError::Unavailable("chiptune backend not compiled").into())
        }
    }

    pub fn inspect_file_with_hvsc(
        path: &Path,
    ) -> Result<(ChipMetadata, Option<String>, Option<String>), ChipError> {
        #[cfg(feature = "backend-chip")]
        {
            let bytes = super::read::read_bounded_regular(path, CHIP_LIMIT)?;
            let mut meta = modtrak_backend_chip::probe_chip_bytes(Some(path), &bytes)?;
            if bytes.len() >= 4 && matches!(&bytes[0..4], b"PSID" | b"RSID") {
                if let Some(durations) =
                    modtrak_backend_chip::hvsc::lookup_songlengths_by_path(path, &bytes)
                {
                    meta.subsong_durations = durations.clone();
                    meta.duration_seconds = durations.get(meta.default_subsong).copied().flatten();
                }
                let stil = modtrak_backend_chip::hvsc::lookup_stil_by_path(path);
                let buglist = modtrak_backend_chip::hvsc::lookup_buglist_by_path(path);
                return Ok((meta, stil, buglist));
            }
            Ok((meta, None, None))
        }
        #[cfg(not(feature = "backend-chip"))]
        {
            let _ = path;
            Err(ChipBackendError::Unavailable("chiptune backend not compiled").into())
        }
    }

    pub fn backend_id(&self) -> ChipBackendId {
        #[cfg(feature = "backend-chip")]
        {
            self.inner.backend_id()
        }
        #[cfg(not(feature = "backend-chip"))]
        {
            unreachable!("ChipPlayback cannot be constructed without backend-chip")
        }
    }

    pub fn metadata(&self) -> &ChipMetadata {
        #[cfg(feature = "backend-chip")]
        {
            self.inner.metadata()
        }
        #[cfg(not(feature = "backend-chip"))]
        {
            unreachable!("ChipPlayback cannot be constructed without backend-chip")
        }
    }

    pub fn render(
        &mut self,
        left: &mut [f32; CHUNK_FRAMES],
        right: &mut [f32; CHUNK_FRAMES],
    ) -> usize {
        #[cfg(feature = "backend-chip")]
        {
            self.inner.render(left, right)
        }
        #[cfg(not(feature = "backend-chip"))]
        {
            let _ = (left, right);
            0
        }
    }

    pub fn seek(&mut self, seconds: f64) -> Result<f64, ChipError> {
        #[cfg(feature = "backend-chip")]
        {
            Ok(self.inner.seek(seconds)?)
        }
        #[cfg(not(feature = "backend-chip"))]
        {
            let _ = seconds;
            Err(ChipBackendError::Unavailable("chiptune backend not compiled").into())
        }
    }

    pub fn select_subsong(&mut self, index: usize) -> Result<f64, ChipError> {
        #[cfg(feature = "backend-chip")]
        {
            Ok(self.inner.select_subsong(index)?)
        }
        #[cfg(not(feature = "backend-chip"))]
        {
            let _ = index;
            Err(ChipBackendError::Unavailable("chiptune backend not compiled").into())
        }
    }

    pub fn position_seconds(&self) -> f64 {
        #[cfg(feature = "backend-chip")]
        {
            self.inner.position_seconds()
        }
        #[cfg(not(feature = "backend-chip"))]
        {
            0.0
        }
    }

    pub fn duration_seconds(&self) -> Option<f64> {
        #[cfg(feature = "backend-chip")]
        {
            self.inner.duration_seconds()
        }
        #[cfg(not(feature = "backend-chip"))]
        {
            None
        }
    }

    pub fn set_voice_mute(&mut self, voice: usize, muted: bool) {
        #[cfg(feature = "backend-chip")]
        {
            self.inner.set_voice_mute(voice, muted);
        }
        #[cfg(not(feature = "backend-chip"))]
        {
            let _ = (voice, muted);
        }
    }

    pub fn apply_channel_mutes(&mut self, channel_muted: &[bool]) {
        let limit = self.metadata().voice_count.min(MAX_CHIP_VOICES);
        for voice in 0..limit {
            let muted = channel_muted.get(voice).copied().unwrap_or(false);
            self.set_voice_mute(voice, muted);
        }
    }

    pub fn apply_chip_dsp(&mut self, config: &modtrak_audio_core::ChipDspConfig) {
        #[cfg(feature = "backend-chip")]
        {
            self.inner.apply_chip_dsp(config);
        }
        #[cfg(not(feature = "backend-chip"))]
        {
            let _ = config;
        }
    }

    pub fn telemetry(&self) -> ChipTelemetry {
        #[cfg(feature = "backend-chip")]
        {
            self.inner.telemetry()
        }
        #[cfg(not(feature = "backend-chip"))]
        {
            ChipTelemetry::default()
        }
    }

    pub fn copy_voice_scopes(&self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        #[cfg(feature = "backend-chip")]
        {
            self.inner.copy_voice_scopes(out)
        }
        #[cfg(not(feature = "backend-chip"))]
        {
            let _ = out;
            0
        }
    }
}
