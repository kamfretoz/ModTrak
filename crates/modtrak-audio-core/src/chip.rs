//! Shared chiptune / 8-bit computer / VGM backend trait and telemetry types.

use thiserror::Error;

use crate::{
    CHUNK_FRAMES, ChipBackendId, MAX_AUDIO_RATE, MIN_TRACKER_RATE, tracker::CHANNEL_SCOPE_SAMPLES,
};

pub const MAX_CHIP_VOICES: usize = 16;

pub const VOICE_FLAG_SYNC: u8 = 1 << 0;
pub const VOICE_FLAG_RING: u8 = 1 << 1;
pub const VOICE_FLAG_FILTER: u8 = 1 << 2;

#[derive(Debug, Error)]
pub enum ChipBackendError {
    #[error("invalid chiptune or VGM file")]
    InvalidFile,
    #[error("unsupported chiptune format")]
    UnsupportedFormat,
    #[error("unsupported chiptune sample rate {0} Hz; expected 8000..=192000")]
    InvalidSampleRate(u32),
    #[error("invalid subsong index {0}")]
    InvalidSubsong(usize),
    #[error("invalid chiptune seek target")]
    InvalidSeek,
    #[error("chip decode error: {0}")]
    Decode(String),
    #[error("chip backend unavailable: {0}")]
    Unavailable(&'static str),
}

pub fn validate_chip_sample_rate(sample_rate: u32) -> Result<(), ChipBackendError> {
    if !(MIN_TRACKER_RATE..=MAX_AUDIO_RATE).contains(&sample_rate) {
        return Err(ChipBackendError::InvalidSampleRate(sample_rate));
    }
    Ok(())
}

/// Convert a voice frequency in Hz into a clamped MIDI note (`0` = silent/unpitched).
pub fn hz_to_midi_note(hz: f32) -> u8 {
    if !hz.is_finite() || hz <= 10.0 {
        return 0;
    }
    let midi = 69.0 + 12.0 * (hz / 440.0).log2();
    if !midi.is_finite() {
        return 0;
    }
    midi.round().clamp(1.0, 127.0) as u8
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NesExpansion {
    Vrc6,
    Vrc7,
    Fds,
    Mmc5,
    Namco163,
    Sunsoft5B,
}

impl NesExpansion {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Vrc6 => "VRC6",
            Self::Vrc7 => "VRC7",
            Self::Fds => "FDS",
            Self::Mmc5 => "MMC5",
            Self::Namco163 => "N163",
            Self::Sunsoft5B => "5B",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChipVoiceVariant {
    #[default]
    Generic,
    Sid {
        pulse_width: u16,
        adsr: u16,
        flags: u8,
    },
    Pulse {
        sweep: bool,
    },
    Triangle,
    Noise,
    Dpcm,
    Wave,
    Sawtooth,
    Fm {
        operators: u8,
        algorithm: u8,
        feedback: u8,
    },
    Pcm {
        left: u8,
        right: u8,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ChipSystemTelemetry {
    #[default]
    Generic,
    Sid {
        filter_cutoff: u16,
        filter_resonance: u8,
        filter_mode_bits: u8,
    },
    Nes {
        expansion: Option<NesExpansion>,
        discrete_voices: u8,
    },
    GameBoy {
        wave_active: bool,
    },
    Snes {
        echo_enabled: bool,
        stereo_spread: u8,
        echo_delay: u8,
        echo_feedback: i8,
        echo_on_mask: u8,
        fir_taps: [i8; 8],
        brr_sources: [u8; 8],
        brr_start_addrs: [u16; 8],
        brr_loop_addrs: [u16; 8],
    },
    Ym2149 {
        noise_period: u8,
    },
    Opl {
        ops_per_voice: u8,
    },
    Hvl {
        speed_mult: u8,
    },
    Vgm {
        has_ym2612: bool,
        has_psg: bool,
        has_ym2413: bool,
        dac_active: bool,
        gd3_has_jp: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChipVoiceTelemetry {
    pub name: [u8; 16],
    pub name_len: u8,
    pub freq_hz: f32,
    pub midi_note: u8,
    pub volume: u8,
    pub waveform: [u8; 12],
    pub waveform_len: u8,
    pub gate: bool,
    pub muted: bool,
    pub variant: ChipVoiceVariant,
}

impl Default for ChipVoiceTelemetry {
    fn default() -> Self {
        Self {
            name: [0; 16],
            name_len: 0,
            freq_hz: 0.0,
            midi_note: 0,
            volume: 0,
            waveform: [0; 12],
            waveform_len: 0,
            gate: false,
            muted: false,
            variant: ChipVoiceVariant::Generic,
        }
    }
}

impl ChipVoiceTelemetry {
    pub fn set_name(&mut self, s: &str) {
        let bytes = s.as_bytes();
        let len = bytes.len().min(self.name.len());
        self.name = [0; 16];
        self.name[..len].copy_from_slice(&bytes[..len]);
        self.name_len = len as u8;
    }

    pub fn name_str(&self) -> &str {
        let len = usize::from(self.name_len).min(self.name.len());
        std::str::from_utf8(&self.name[..len]).unwrap_or("")
    }

    pub fn set_waveform(&mut self, s: &str) {
        let bytes = s.as_bytes();
        let len = bytes.len().min(self.waveform.len());
        self.waveform = [0; 12];
        self.waveform[..len].copy_from_slice(&bytes[..len]);
        self.waveform_len = len as u8;
    }

    pub fn waveform_str(&self) -> &str {
        let len = usize::from(self.waveform_len).min(self.waveform.len());
        std::str::from_utf8(&self.waveform[..len]).unwrap_or("")
    }

    pub const fn sid_params(&self) -> Option<(u16, u16, u8)> {
        match self.variant {
            ChipVoiceVariant::Sid {
                pulse_width,
                adsr,
                flags,
            } => Some((pulse_width, adsr, flags)),
            _ => None,
        }
    }

    pub const fn stereo_levels(&self) -> Option<(u8, u8)> {
        match self.variant {
            ChipVoiceVariant::Pcm { left, right } => Some((left, right)),
            _ => None,
        }
    }

    pub const fn role_badge(&self) -> &'static str {
        match self.variant {
            ChipVoiceVariant::Generic => "CH",
            ChipVoiceVariant::Sid { .. } => "SID",
            ChipVoiceVariant::Pulse { sweep: true } => "PLS+S",
            ChipVoiceVariant::Pulse { sweep: false } => "PULSE",
            ChipVoiceVariant::Triangle => "TRI",
            ChipVoiceVariant::Noise => "NOISE",
            ChipVoiceVariant::Dpcm => "DPCM",
            ChipVoiceVariant::Wave => "WAVE",
            ChipVoiceVariant::Sawtooth => "SAW",
            ChipVoiceVariant::Fm { .. } => "FM",
            ChipVoiceVariant::Pcm { .. } => "PCM",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FmOpParams {
    pub mult: u8,
    pub tl: u8,
    pub ar: u8,
    pub dr: u8,
    pub sl: u8,
    pub rr: u8,
    pub waveform: u8,
    pub am: bool,
    pub vib: bool,
    pub eg_typ: bool,
    pub ksr: bool,
    pub ksl: u8,
    pub dt: u8,
    /// OPL: `[char(0x20), ksl_tl(0x40), ar_dr(0x60), sl_rr(0x80), ws(0xE0), 0]`;
    /// OPN2: `[dt_mul(0x30), tl(0x40), rs_ar(0x50), am_d1r(0x60), d2r(0x70), sl_rr(0x80)]`.
    pub raw_regs: [u8; 6],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FmVoiceDetail {
    pub op_count: u8,
    pub algorithm: u8,
    pub feedback: u8,
    /// `0..=3`: 0=none, 1=L, 2=R, 3=L+R.
    pub pan: u8,
    pub ops: [FmOpParams; 4],
}

/// Serialize a 2-op OPL FM voice into the standard 52-byte Sound Blaster Instrument (`.sbi`) format.
pub fn encode_sbi_patch(name: &str, voice: &FmVoiceDetail) -> [u8; 52] {
    let mut out = [0u8; 52];
    out[0..4].copy_from_slice(b"SBI\x1a");
    let clean = name.as_bytes();
    let copy_len = clean.len().min(31);
    out[4..4 + copy_len].copy_from_slice(&clean[..copy_len]);
    let mod_op = voice.ops[0];
    let car_op = voice.ops[1];
    out[36] = mod_op.raw_regs[0]; // Modulator 0x20
    out[37] = car_op.raw_regs[0]; // Carrier 0x20
    out[38] = mod_op.raw_regs[1]; // Modulator 0x40 (KSL/TL)
    out[39] = car_op.raw_regs[1]; // Carrier 0x40 (KSL/TL)
    out[40] = mod_op.raw_regs[2]; // Modulator 0x60 (AR/DR)
    out[41] = car_op.raw_regs[2]; // Carrier 0x60 (AR/DR)
    out[42] = mod_op.raw_regs[3]; // Modulator 0x80 (SL/RR)
    out[43] = car_op.raw_regs[3]; // Carrier 0x80 (SL/RR)
    out[44] = mod_op.raw_regs[4] & 0x07; // Modulator 0xE0 (Wave)
    out[45] = car_op.raw_regs[4] & 0x07; // Carrier 0xE0 (Wave)
    out[46] = ((voice.feedback & 0x07) << 1) | (voice.algorithm & 0x01);
    out
}

/// Serialize a 4-op OPN2/OPM FM voice in standard VOPM (`.opm`) text format.
pub fn encode_opm_patch(name: &str, idx: usize, voice: &FmVoiceDetail) -> String {
    let safe_name: String = name
        .chars()
        .filter(|c| c.is_ascii_graphic() || *c == ' ')
        .take(32)
        .collect();
    let mut s = format!(
        "@:{idx} {safe_name}\nLFO:  0  0  0  0  0\nCH: 64 {:2} {:2}  0  0 {:3}  0\n",
        voice.feedback & 7,
        voice.algorithm & 7,
        (voice.pan & 3) << 6
    );
    const OP_NAMES: [&str; 4] = ["M1", "C1", "M2", "C2"];
    for (op_i, op) in voice.ops.iter().enumerate() {
        let label = OP_NAMES[op_i];
        let ks = usize::from((op.raw_regs[2] >> 6) & 3);
        let am_en = u8::from(op.am);
        s.push_str(&format!(
            "{label}: {:2} {:2} {:2} {:2} {:2} {:3} {:2} {:2} {:2} {:2} {:2}\n",
            op.ar,
            op.dr,
            op.raw_regs[4] & 0x1F,
            op.rr,
            op.sl,
            op.tl,
            ks,
            op.mult,
            op.dt,
            0,
            am_en
        ));
    }
    s
}

/// Serialize an FM voice into a human-readable `.toml` register & operator dump.
pub fn encode_fm_toml(
    name: &str,
    voice_idx: usize,
    chip_name: &str,
    voice: &FmVoiceDetail,
) -> String {
    let esc = |s: &str| {
        s.chars()
            .filter(|c| !c.is_control())
            .collect::<String>()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    };
    let mut out = format!(
        "chip = \"{}\"\nvoice = {}\nname = \"{}\"\noperators = {}\nalgorithm = {}\nfeedback = {}\npan = {}\n",
        esc(chip_name),
        voice_idx + 1,
        esc(name),
        voice.op_count,
        voice.algorithm,
        voice.feedback,
        voice.pan
    );
    let count = usize::from(voice.op_count).clamp(1, 4);
    for (i, op) in voice.ops.iter().take(count).enumerate() {
        out.push_str(&format!(
            "\n[[operator]]\nindex = {}\nmult = {}\ntl = {}\nar = {}\ndr = {}\nsl = {}\nrr = {}\nwaveform = {}\ndt = {}\nksl = {}\nam = {}\nvib = {}\neg_typ = {}\nksr = {}\nraw_regs = [\"0x{:02X}\", \"0x{:02X}\", \"0x{:02X}\", \"0x{:02X}\", \"0x{:02X}\", \"0x{:02X}\"]\n",
            i + 1,
            op.mult,
            op.tl,
            op.ar,
            op.dr,
            op.sl,
            op.rr,
            op.waveform,
            op.dt,
            op.ksl,
            op.am,
            op.vib,
            op.eg_typ,
            op.ksr,
            op.raw_regs[0],
            op.raw_regs[1],
            op.raw_regs[2],
            op.raw_regs[3],
            op.raw_regs[4],
            op.raw_regs[5],
        ));
    }
    out
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChipTelemetry {
    pub chip_name: String,
    pub clock_label: String,
    pub filter_summary: String,
    pub subsong: usize,
    pub subsong_count: usize,
    pub voice_count: usize,
    pub voices: [ChipVoiceTelemetry; MAX_CHIP_VOICES],
    pub system: ChipSystemTelemetry,
    pub fm_details: Vec<FmVoiceDetail>,
}

impl ChipTelemetry {
    pub const fn sid_filter(&self) -> Option<(u16, u8, u8)> {
        match self.system {
            ChipSystemTelemetry::Sid {
                filter_cutoff,
                filter_resonance,
                filter_mode_bits,
            } => Some((filter_cutoff, filter_resonance, filter_mode_bits)),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChipMetadata {
    pub title: String,
    pub author: String,
    pub title_jp: Option<String>,
    pub author_jp: Option<String>,
    pub copyright: String,
    pub format: String,
    pub chip_name: String,
    pub subsongs: Vec<String>,
    pub subsong_durations: Vec<Option<f64>>,
    pub default_subsong: usize,
    pub duration_seconds: Option<f64>,
    pub voice_count: usize,
}

impl ChipMetadata {
    /// Returns the known duration in seconds for a 0-based subsong index, if available.
    pub fn subsong_duration(&self, index: usize) -> Option<f64> {
        self.subsong_durations.get(index).copied().flatten()
    }
}

/// Worker-thread-owned chiptune / 8-bit computer / VGM decoder backend.
pub trait ChipBackend {
    fn backend_id(&self) -> ChipBackendId;
    fn metadata(&self) -> &ChipMetadata;
    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize;
    fn seek(&mut self, seconds: f64) -> Result<f64, ChipBackendError>;
    fn select_subsong(&mut self, index: usize) -> Result<f64, ChipBackendError>;
    fn position_seconds(&self) -> f64;
    fn duration_seconds(&self) -> Option<f64>;
    fn set_voice_mute(&mut self, voice: usize, muted: bool);
    fn telemetry(&self) -> ChipTelemetry;
    fn copy_voice_scopes(&self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize;
    fn apply_chip_dsp(&mut self, _config: &crate::dsp::ChipDspConfig) {}
}
