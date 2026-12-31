use thiserror::Error;

use crate::{CHUNK_FRAMES, MAX_AUDIO_RATE, MIN_TRACKER_RATE, TrackerBackendId, TrackerDspConfig};

#[derive(Debug, Error)]
pub enum TrackerBackendError {
    #[error("tracker engine rejected module data")]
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

pub fn validate_tracker_sample_rate(sample_rate: u32) -> Result<i32, TrackerBackendError> {
    let rate = i32::try_from(sample_rate).map_err(|_| TrackerBackendError::InvalidRate)?;
    if !(MIN_TRACKER_RATE as i32..=MAX_AUDIO_RATE as i32).contains(&rate) {
        return Err(TrackerBackendError::InvalidRate);
    }
    Ok(rate)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SampleDetail {
    pub name: String,
    pub length_bytes: Option<u32>,
    pub bits: Option<u8>,
    pub channels: Option<u8>,
    pub looped: bool,
    pub sustain_loop: bool,
    pub volume: Option<u8>,
    pub finetune: Option<i8>,
    pub c5_speed: Option<u32>,
    pub compressed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct TrackerExtraMetadata {
    pub format_short: String,
    pub original_format: String,
    pub container: String,
    pub tracker: String,
    pub artist: String,
    pub date: String,
    pub message: String,
    pub warnings: String,
    pub duration_seconds: Option<f64>,
    pub initial_speed: Option<u16>,
    pub initial_tempo: Option<u16>,
    pub global_volume: Option<u16>,
    pub mix_volume: Option<u16>,
    pub pan_separation: Option<u8>,
    pub restart_position: Option<u16>,
    pub format_specific: Vec<(String, String)>,
    pub sample_details: Vec<SampleDetail>,
}

#[derive(Debug, Clone)]
pub struct TrackerMetadata {
    pub engine: TrackerBackendId,
    pub title: String,
    pub format: String,
    pub channels: usize,
    pub samples: Vec<String>,
    pub instruments: Vec<String>,
    pub subsongs: Vec<String>,
    pub channel_names: Vec<String>,
    pub pattern_names: Vec<String>,
    pub patterns: usize,
    pub orders: usize,
    pub extra: TrackerExtraMetadata,
}

#[derive(Debug, Clone, Copy)]
pub struct TrackerPosition {
    /// Decoder cursor, not the audible position of queued PCM.
    pub seconds: f64,
    pub order: i32,
    pub pattern: i32,
    pub row: i32,
    pub speed: i32,
    pub tempo: i32,
    pub playing_channels: i32,
    pub global_volume: Option<u16>,
    pub channel_vu: [u8; 64],
    pub channel_vu_left: [u8; 64],
    pub channel_vu_right: [u8; 64],
    pub has_stereo_vu: bool,
    pub channel_vu_len: u8,
}

#[derive(Clone, Copy, Debug)]
pub struct OrderRef {
    pub index: usize,
    pub pattern: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct OrderRow {
    pub order: usize,
    pub row: usize,
    pub cells: Vec<String>,
    /// Row-wide commands from every channel (not just the requested window), space separated.
    pub globals: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrackerCursor {
    pub generation: u64,
    pub song_frame: u64,
    pub order: usize,
    pub pattern: usize,
    pub row: usize,
}

#[derive(Clone, Debug)]
pub struct TrackerViewport {
    pub generation: u64,
    pub request: TrackerRequest,
    pub orders: Vec<OrderRef>,
    pub order_count: usize,
    pub row_count: Option<usize>,
    pub rows: Vec<OrderRow>,
    pub audible: Option<TrackerCursor>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TrackerRequest {
    pub order: usize,
    /// When `Some(pat)`, fetch rows directly from raw pattern `pat` (including unused/hidden
    /// patterns not referenced by the order list) instead of resolving `order -> pattern`.
    pub raw_pattern: Option<usize>,
    pub order_start: usize,
    pub order_len: usize,
    pub first_row: usize,
    pub rows: usize,
    pub first_channel: usize,
    pub channels: usize,
    /// Also fill `OrderRow::globals` by scanning every channel of each row.
    pub globals: bool,
}

pub const MAX_TRACKER_CHANNELS: usize = 64;
/// Per-channel tap length. Sized for a 2048-point spectrum of one channel; the
/// oscilloscope uses the trailing 256 samples of it.
pub const CHANNEL_SCOPE_SAMPLES: usize = 2048;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RowTrigger {
    pub channel: u8,
    /// `0` = none, `1..=128` = MIDI pitch + 1, `255` = note off (`===` / `^^^`).
    pub midi_pitch: u8,
    /// `0` = none, else 1-based instrument/sample index.
    pub inst_id: u16,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RowTriggerSummary {
    pub count: u8,
    pub items: [RowTrigger; 16],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChannelMixOverride {
    pub muted: bool,
    /// Relative volume multiplier in `0.0..=1.0` (`1.0` = unmodified).
    pub volume: f32,
    /// Optional pan override in `-1.0..=1.0` (`None` = track default).
    pub pan: Option<f32>,
}

impl Default for ChannelMixOverride {
    fn default() -> Self {
        Self {
            muted: false,
            volume: 1.0,
            pan: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LiveMixState {
    pub channels: [ChannelMixOverride; MAX_TRACKER_CHANNELS],
    /// Bitmask of soloed channels (`1 << ch`). When non-zero, only soloed channels are audible.
    pub solo_mask: u64,
    /// Per-instrument (or sample) mute flags.
    pub muted_instruments: Vec<bool>,
    /// Hardware / resampler DSP parameters.
    pub dsp: TrackerDspConfig,
    /// Master EQ / Reverb / Chorus / BS2B / Retro Color / Loudness normalization config.
    pub master_dsp: crate::dsp::MasterDspConfig,
    /// Per-chip hardware overrides (SID clock/filter, SNES echo mute, NES clock).
    pub chip_dsp: crate::dsp::ChipDspConfig,
    /// Optional measured integrated loudness (LUFS) for active track.
    pub track_loudness_lufs: Option<f32>,
    /// Playback tempo multiplier (`0.25..=2.0`, `1.0` = normal).
    pub tempo_factor: f64,
    /// Playback pitch multiplier (`0.5..=2.0`, `1.0` = normal).
    pub pitch_factor: f64,
    /// Embedded MIDI loop behavior (`Off` / `2x + Fade` / `Infinite`).
    pub midi_loop_policy: crate::dsp::MidiLoopPolicy,
    /// User-set A-B or order loop is active and overrides embedded MIDI loop tags.
    pub user_ab_loop: bool,
    /// Monotonic revision bumped on every UI/CLI change so the worker applies deltas once.
    pub revision: u64,
}

impl Default for LiveMixState {
    fn default() -> Self {
        Self {
            channels: [ChannelMixOverride::default(); MAX_TRACKER_CHANNELS],
            solo_mask: 0,
            muted_instruments: Vec::new(),
            dsp: TrackerDspConfig::default(),
            master_dsp: crate::dsp::MasterDspConfig::default(),
            chip_dsp: crate::dsp::ChipDspConfig::default(),
            track_loudness_lufs: None,
            tempo_factor: 1.0,
            pitch_factor: 1.0,
            midi_loop_policy: crate::dsp::MidiLoopPolicy::default(),
            user_ab_loop: false,
            revision: 0,
        }
    }
}

impl LiveMixState {
    pub fn is_channel_muted(&self, ch: usize) -> bool {
        if ch >= MAX_TRACKER_CHANNELS {
            return false;
        }
        if self.solo_mask != 0 {
            (self.solo_mask & (1_u64 << ch)) == 0
        } else {
            self.channels[ch].muted
        }
    }

    pub fn is_channel_soloed(&self, ch: usize) -> bool {
        ch < MAX_TRACKER_CHANNELS && (self.solo_mask & (1_u64 << ch)) != 0
    }

    pub fn toggle_mute(&mut self, ch: usize) {
        if ch < MAX_TRACKER_CHANNELS {
            self.channels[ch].muted = !self.channels[ch].muted;
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn toggle_solo(&mut self, ch: usize) {
        if ch < MAX_TRACKER_CHANNELS {
            let bit = 1_u64 << ch;
            if (self.solo_mask & bit) != 0 {
                self.solo_mask &= !bit;
            } else {
                self.solo_mask |= bit;
            }
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn unmute_all(&mut self) {
        for ch in &mut self.channels {
            ch.muted = false;
        }
        self.solo_mask = 0;
        self.muted_instruments.fill(false);
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn reset_channel_mix(&mut self) {
        self.channels = [ChannelMixOverride::default(); MAX_TRACKER_CHANNELS];
        self.solo_mask = 0;
        self.muted_instruments.fill(false);
        self.revision = self.revision.wrapping_add(1);
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ChannelTelemetry {
    pub active: bool,
    pub note: Option<u8>,
    pub instrument: Option<u16>,
    pub sample: Option<u16>,
    pub volume: u8,
    pub pan: u8,
    pub frequency_hz: Option<u32>,
    pub effect_cmd: u8,
    pub effect_param: u8,
    pub nna_voices: u8,
}

/// Worker-thread-owned tracker decoder. Always constructed from in-memory bytes.
pub trait TrackerBackend {
    fn backend_id(&self) -> TrackerBackendId;
    fn metadata(&self) -> &TrackerMetadata;
    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize;
    fn seek(
        &mut self,
        seconds: f64,
        progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Result<f64, TrackerBackendError>;
    fn select_subsong(&mut self, index: usize) -> Result<f64, TrackerBackendError>;
    fn duration_seconds(&mut self) -> Option<f64>;
    fn position(&mut self) -> TrackerPosition;
    fn viewport(&mut self, request: TrackerRequest, generation: u64) -> TrackerViewport;

    fn apply_live_mix(&mut self, _mix: &LiveMixState) {}
    fn seek_order_row(&mut self, _order: usize, _row: usize) -> Result<f64, TrackerBackendError> {
        Err(TrackerBackendError::Unavailable("order/row seek"))
    }
    fn set_repeat_count(&mut self, _count: i32) -> Result<(), TrackerBackendError> {
        Err(TrackerBackendError::Unavailable("repeat count"))
    }
    fn channel_telemetry(&mut self, _out: &mut [ChannelTelemetry]) -> usize {
        0
    }
    fn copy_channel_scopes(&mut self, _out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        0
    }
    fn audition_note(&mut self, _instrument: usize, _note: u8, _volume: f32) -> Option<i32> {
        None
    }
    fn stop_audition(&mut self, _voice: i32) {}
    fn row_triggers(&mut self, _order: usize, _row: usize) -> RowTriggerSummary {
        RowTriggerSummary::default()
    }
}
