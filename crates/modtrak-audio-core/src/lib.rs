#![cfg_attr(debug_assertions, deny(warnings))]

pub mod assets;
pub mod chip;
pub mod dsp;
pub mod effects;
pub mod format_info;
pub mod midi;
pub mod midi_export;
pub mod simd;
pub mod sync;
pub mod tracker;

pub use dsp::{
    AmigaFilterMode, Bs2bPreset, ChipClockOverride, ChipDspConfig, ColorProfile, DitherMode,
    EbuR128Meter, InterpolationMode, LedFilterMode, LinearResampler, LoopEndPolicy,
    MasterDspChain, MasterDspConfig, MidiLoopPolicy, TimingMode, TpdfDither, TrackerDspConfig,
    apply_stereo_separation,
};

pub use simd::{
    apply_stereo_crossfeed, deinterleave_i16_to_f32_stereo, resample_linear_stereo,
    sanitize_stereo_pcm, scale_clamp_stereo_pcm,
};

use serde::{Deserialize, Serialize};

pub const CHUNK_FRAMES: usize = 1024;
pub const MIN_TRACKER_RATE: u32 = 8_000;
pub const MIN_MIDI_RATE: u32 = 16_000;
pub const MAX_AUDIO_RATE: u32 = 192_000;

/// User-selectable tracker playback engine preference.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TrackerEngineChoice {
    #[default]
    Auto,
    ProTracker2,
    FastTracker2,
    ScreamTracker3,
    ImpulseTracker2,
    OpenMpt,
    LibXmp,
}

impl TrackerEngineChoice {
    pub const fn label(self) -> &'static str {
        match self {
            Self::OpenMpt => "OpenMPT",
            Self::LibXmp => "libxmp",
            Self::Auto => "Auto (Replayers)",
            Self::ProTracker2 => "ProTracker 2",
            Self::FastTracker2 => "FastTracker II",
            Self::ScreamTracker3 => "Scream Tracker 3",
            Self::ImpulseTracker2 => "Impulse Tracker 2",
        }
    }

    pub const fn slug(self) -> &'static str {
        match self {
            Self::OpenMpt => "openmpt",
            Self::LibXmp => "libxmp",
            Self::Auto => "auto",
            Self::ProTracker2 => "pt2",
            Self::FastTracker2 => "ft2",
            Self::ScreamTracker3 => "st3",
            Self::ImpulseTracker2 => "it2",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug.trim().to_ascii_lowercase().as_str() {
            "openmpt" => Some(Self::OpenMpt),
            "libxmp" | "xmp" => Some(Self::LibXmp),
            "auto" => Some(Self::Auto),
            "pt2" | "protracker2" => Some(Self::ProTracker2),
            "ft2" | "fasttracker2" => Some(Self::FastTracker2),
            "st3" | "screamtracker3" => Some(Self::ScreamTracker3),
            "it2" | "impulsetracker2" => Some(Self::ImpulseTracker2),
            _ => None,
        }
    }
}

/// Concrete resolved tracker backend actually playing a module.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TrackerBackendId {
    OpenMpt,
    LibXmp,
    ProTracker2,
    FastTracker2,
    ScreamTracker3,
    ImpulseTracker2,
}

impl TrackerBackendId {
    pub const fn label(self) -> &'static str {
        match self {
            Self::OpenMpt => "OpenMPT",
            Self::LibXmp => "libxmp",
            Self::ProTracker2 => "ProTracker 2",
            Self::FastTracker2 => "FastTracker II",
            Self::ScreamTracker3 => "Scream Tracker 3",
            Self::ImpulseTracker2 => "Impulse Tracker 2",
        }
    }
}

/// Detect the matching per-tracker replayer engine from raw module magic bytes.
///
/// Returns `None` when the module does not match an `.it`, `.xm`, `.s3m`, or
/// 4-channel Amiga `.mod` signature (so `Auto` mode falls back to a
/// general-purpose decoder).
pub fn detect_replayer_tracker_backend(bytes: &[u8]) -> Option<TrackerBackendId> {
    if bytes.starts_with(b"IMPM") {
        return Some(TrackerBackendId::ImpulseTracker2);
    }
    if bytes.starts_with(b"Extended Module: ") {
        return Some(TrackerBackendId::FastTracker2);
    }
    if bytes.len() >= 48 && &bytes[44..48] == b"SCRM" {
        return Some(TrackerBackendId::ScreamTracker3);
    }
    if bytes.len() >= 1084 {
        let tag = &bytes[1080..1084];
        if matches!(
            tag,
            b"M.K."
                | b"M!K!"
                | b"FLT4"
                | b"4CHN"
                | b"PATT"
                | b"N.T."
                | b"M&K!"
                | b"FEST"
                | b"NSMS"
                | b"LARD"
        ) {
            return Some(TrackerBackendId::ProTracker2);
        }
        if matches!(
            tag,
            b"6CHN" | b"8CHN" | b"OCTA" | b"OKTA" | b"CD81" | b"FLT8" | b"FA06" | b"FA08"
        ) || (tag[0].is_ascii_digit()
            && tag[1].is_ascii_digit()
            && tag[2] == b'C'
            && matches!(tag[3], b'H' | b'N'))
        {
            return Some(TrackerBackendId::FastTracker2);
        }
    }
    if bytes.len() >= 600
        && (1..=128).contains(&bytes[470])
        && bytes[472..600].iter().all(|&p| p < 64)
    {
        return Some(TrackerBackendId::ProTracker2);
    }
    None
}

/// User-selectable MIDI playback engine preference.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MidiEngineChoice {
    /// Use SoundFont when a SoundFont (.sf2/.sf3) is configured; otherwise OPL3 FM (`ymfmidi`).
    #[default]
    Auto,
    SoundFont,
    YmfMidi,
    Hardware,
}

impl MidiEngineChoice {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::SoundFont => "SoundFont",
            Self::YmfMidi => "OPL3 FM",
            Self::Hardware => "Hardware Out",
        }
    }

    pub const fn step(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Auto, true) | (Self::YmfMidi, false) => Self::SoundFont,
            (Self::SoundFont, true) | (Self::Hardware, false) => Self::YmfMidi,
            (Self::YmfMidi, true) | (Self::Auto, false) => Self::Hardware,
            (Self::Hardware, true) | (Self::SoundFont, false) => Self::Auto,
        }
    }
}

/// Concrete resolved MIDI backend actually synthesizing audio.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MidiBackendId {
    SoundFont,
    YmfMidi,
    Hardware,
}

impl MidiBackendId {
    pub const fn label(self) -> &'static str {
        match self {
            Self::SoundFont => "SoundFont",
            Self::YmfMidi => "ymfmidi (OPL3)",
            Self::Hardware => "Hardware MIDI",
        }
    }
}

/// Concrete resolved chiptune / retro computer audio backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChipBackendId {
    SidPlay,
    Ym2149,
    Sndh,
    AdLibOpl,
    HivelyTracker,
    Vgm,
    Nsf,
    Spc,
    Gbs,
    AyPsg,
    PokeySap,
    PcEngineHes,
    Furnace,
    AmigaCustom,
    CommanderX16Zsm,
}

impl ChipBackendId {
    pub const fn label(self) -> &'static str {
        match self {
            Self::SidPlay => "SID (6581/8580)",
            Self::Ym2149 => "YM2149 PSG",
            Self::Sndh => "Atari ST SNDH",
            Self::AdLibOpl => "AdLib OPL2/OPL3",
            Self::HivelyTracker => "HivelyTracker (AHX/HVL)",
            Self::Vgm => "VGM (Genesis/SMS)",
            Self::Nsf => "NES APU (NSF/NSFe)",
            Self::Spc => "SNES S-SMP/DSP (SPC)",
            Self::Gbs => "Game Boy DMG (GBS)",
            Self::AyPsg => "AY-3-8910 (PSG/VTX/AY)",
            Self::PokeySap => "Atari POKEY (SAP)",
            Self::PcEngineHes => "PC Engine PSG (HES)",
            Self::Furnace => "Furnace Tracker (.fur)",
            Self::AmigaCustom => "Amiga Custom / UADE",
            Self::CommanderX16Zsm => "Commander X16 (YM2151 + VERA)",
        }
    }
}

/// Unified concrete audio engine identifier reported in snapshots and UI.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ActiveEngine {
    Tracker(TrackerBackendId),
    Midi(MidiBackendId),
    Chip(ChipBackendId),
}

impl ActiveEngine {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Tracker(id) => id.label(),
            Self::Midi(id) => id.label(),
            Self::Chip(id) => id.label(),
        }
    }
}

/// Static capabilities advertised by an audio backend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackendCapabilities {
    pub display_name: &'static str,
    pub supports_subsongs: bool,
    pub supports_pattern_view: bool,
    pub supports_instant_seek: bool,
    pub needs_soundfont: bool,
    pub supports_channel_mute: bool,
    pub supports_channel_vol_pan: bool,
    pub supports_instrument_mute: bool,
    pub supports_dsp_controls: bool,
    pub supports_amiga_filter: bool,
    pub supports_pal_ntsc: bool,
    pub supports_order_row_seek: bool,
    pub supports_tempo_pitch: bool,
    pub supports_per_channel_pcm: bool,
    pub supports_rich_telemetry: bool,
    pub supports_native_audition: bool,
}
