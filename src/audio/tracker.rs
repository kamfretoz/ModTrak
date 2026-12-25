//! Worker-owned tracker decoder wrapper delegating to `TrackerBackend` implementations.

use std::{marker::PhantomData, path::Path, rc::Rc, sync::Arc};

pub use modtrak_audio_core::{
    CHUNK_FRAMES, TrackerBackendId, TrackerEngineChoice,
    tracker::{
        CHANNEL_SCOPE_SAMPLES, ChannelMixOverride, ChannelTelemetry, LiveMixState,
        MAX_TRACKER_CHANNELS, OrderRef, OrderRow, RowTrigger, RowTriggerSummary, SampleDetail,
        TrackerBackend, TrackerBackendError, TrackerCursor, TrackerMetadata, TrackerPosition,
        TrackerRequest, TrackerViewport,
    },
};
use thiserror::Error;

use super::{read, registry};

const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum TrackerError {
    #[error(transparent)]
    File(#[from] read::FileError),
    #[error("tracker engine rejected tracker data")]
    InvalidModule,
    #[error("{engine} rejected module ({reason})")]
    Rejected {
        engine: &'static str,
        reason: &'static str,
    },
    #[error("tracker sample rate must be between 8000 and 192000 Hz")]
    InvalidRate,
    #[error("tracker seek target must be finite and nonnegative")]
    InvalidSeek,
    #[error("tracker engine rejected subsong {0}")]
    InvalidSubsong(usize),
    #[error("tracker engine could not configure one-pass playback")]
    RepeatConfiguration,
    #[error("tracker seek cancelled")]
    SeekCancelled,
    #[error("tracker backend unavailable: {0}")]
    Unavailable(&'static str),
    #[error("tracker engine is currently busy ({0})")]
    Busy(&'static str),
}

impl From<TrackerBackendError> for TrackerError {
    fn from(error: TrackerBackendError) -> Self {
        match error {
            TrackerBackendError::InvalidModule => Self::InvalidModule,
            TrackerBackendError::Rejected { engine, reason } => Self::Rejected { engine, reason },
            TrackerBackendError::InvalidRate => Self::InvalidRate,
            TrackerBackendError::InvalidSeek => Self::InvalidSeek,
            TrackerBackendError::InvalidSubsong(idx) => Self::InvalidSubsong(idx),
            TrackerBackendError::RepeatConfiguration => Self::RepeatConfiguration,
            TrackerBackendError::SeekCancelled => Self::SeekCancelled,
            TrackerBackendError::Unavailable(msg) => Self::Unavailable(msg),
            TrackerBackendError::Busy(msg) => Self::Busy(msg),
        }
    }
}

/// Construct, use and drop on the same playback worker thread.
pub struct Tracker {
    backend: Box<dyn TrackerBackend>,
    _owner_thread: PhantomData<Rc<()>>,
}

impl Tracker {
    /// Decode up to `max_frames` stereo frames from in-memory tracker bytes for CLI/test probing.
    pub fn probe_memory(
        bytes: &[u8],
        sample_rate: u32,
        max_frames: usize,
    ) -> Result<usize, TrackerError> {
        Self::probe_memory_with_engine(
            bytes,
            sample_rate,
            max_frames,
            TrackerEngineChoice::default(),
        )
    }

    pub fn probe_memory_with_engine(
        bytes: &[u8],
        sample_rate: u32,
        max_frames: usize,
        engine: TrackerEngineChoice,
    ) -> Result<usize, TrackerError> {
        registry::probe_tracker_bytes(bytes, sample_rate, max_frames, engine).map_err(Into::into)
    }

    pub fn load(path: &Path, sample_rate: u32) -> Result<Self, TrackerError> {
        Self::load_with_engine(path, sample_rate, TrackerEngineChoice::default())
    }

    pub fn read_module_bytes(path: &Path) -> Result<Arc<[u8]>, TrackerError> {
        let bytes = read::read_bounded_regular(path, MAX_FILE_BYTES)?;
        Ok(Arc::from(bytes))
    }

    pub fn load_with_engine(
        path: &Path,
        sample_rate: u32,
        engine: TrackerEngineChoice,
    ) -> Result<Self, TrackerError> {
        let bytes = Self::read_module_bytes(path)?;
        let fname = path.file_name().and_then(|s| s.to_str());
        Self::load_bytes_with_engine(&bytes, fname, sample_rate, engine)
    }

    pub fn load_bytes_with_engine(
        bytes: &[u8],
        file_name: Option<&str>,
        sample_rate: u32,
        engine: TrackerEngineChoice,
    ) -> Result<Self, TrackerError> {
        let backend = match registry::open_tracker_bytes_for_choice(bytes, sample_rate, engine) {
            Ok(b) => b,
            Err(first_err) => {
                if let Some(depacked) =
                    registry::depack_module_bytes(bytes, file_name, MAX_FILE_BYTES as usize)
                {
                    registry::open_tracker_bytes_for_choice(&depacked, sample_rate, engine)?
                } else {
                    return Err(first_err.into());
                }
            }
        };
        Ok(Self {
            backend,
            _owner_thread: PhantomData,
        })
    }

    pub fn from_bytes(
        bytes: &[u8],
        sample_rate: u32,
        backend_id: TrackerBackendId,
    ) -> Result<Self, TrackerError> {
        let backend = registry::open_tracker_bytes(bytes, sample_rate, backend_id)?;
        Ok(Self {
            backend,
            _owner_thread: PhantomData,
        })
    }

    pub fn backend_id(&self) -> TrackerBackendId {
        self.backend.backend_id()
    }

    pub fn metadata(&self) -> &TrackerMetadata {
        self.backend.metadata()
    }

    /// Render up to CHUNK_FRAMES; zero indicates EOF and remains zero until seek/subsong change.
    pub fn render(
        &mut self,
        left: &mut [f32; CHUNK_FRAMES],
        right: &mut [f32; CHUNK_FRAMES],
    ) -> usize {
        self.backend.render(left, right)
    }

    pub fn seek(&mut self, seconds: f64) -> Result<f64, TrackerError> {
        self.seek_cancellable(seconds, &mut |_, _| true)
    }

    pub fn seek_cancellable(
        &mut self,
        seconds: f64,
        progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Result<f64, TrackerError> {
        self.backend.seek(seconds, progress).map_err(Into::into)
    }

    /// Subsong selection is a transport replacement: discard queued PCM and restart at zero.
    pub fn select_subsong(&mut self, index: usize) -> Result<f64, TrackerError> {
        self.backend.select_subsong(index).map_err(Into::into)
    }

    pub fn duration_seconds(&mut self) -> Option<f64> {
        self.backend.duration_seconds()
    }

    pub fn position(&mut self) -> TrackerPosition {
        self.backend.position()
    }

    pub fn viewport(&mut self, request: TrackerRequest, generation: u64) -> TrackerViewport {
        self.backend.viewport(request, generation)
    }

    pub fn apply_live_mix(&mut self, mix: &LiveMixState) {
        self.backend.apply_live_mix(mix);
    }

    pub fn seek_order_row(&mut self, order: usize, row: usize) -> Result<f64, TrackerError> {
        self.backend.seek_order_row(order, row).map_err(Into::into)
    }

    pub fn set_repeat_count(&mut self, count: i32) -> Result<(), TrackerError> {
        self.backend.set_repeat_count(count).map_err(Into::into)
    }

    pub fn channel_telemetry(&mut self, out: &mut [ChannelTelemetry]) -> usize {
        self.backend.channel_telemetry(out)
    }

    pub fn copy_channel_scopes(&mut self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        self.backend.copy_channel_scopes(out)
    }

    pub fn audition_note(&mut self, instrument: usize, note: u8, volume: f32) -> Option<i32> {
        self.backend.audition_note(instrument, note, volume)
    }

    pub fn stop_audition(&mut self, voice: i32) {
        self.backend.stop_audition(voice);
    }

    pub fn row_triggers(&mut self, order: usize, row: usize) -> RowTriggerSummary {
        self.backend.row_triggers(order, row)
    }
}
