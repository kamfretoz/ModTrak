use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Cell, Paragraph, Row, Table, TableState},
};

use crate::ui::{
    DIVIDER, FOCUS, INFO, MUTED, PLAYING, TEXT, WARNING,
    chassis::ChassisLayout,
    chrome::{PanelChrome, render_panel_frame},
    filter_bar::{self, FilterBarSpec},
    hit_map::{FilterBarHit, FilterOwner, ListHit, SettingsHit},
    ink, safe_text, scroll,
    text::{clip_ellipsis, display_width, safe_tail_clip},
};
use crate::{
    app::{App, SettingsCategory, SettingsFocus},
    audio::MidiEngineChoice,
    files::matches_query,
    persistence::{
        DeckPanelPolicy, DeckScopeMode, GraphicsProtocol, GraphicsQuality, KeymapMode,
        StartupTabChoice, Theme, TransportSize, UiDensity,
    },
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingId {
    // Audio > Output
    OutputDevice,
    BufferFrames,
    // Audio > DSP
    LoudnessNorm,
    TargetLufs,
    MasterEq,
    MasterEqLow,
    MasterEqMid,
    MasterEqHigh,
    MasterReverb,
    MasterChorus,
    MasterStereoSwap,
    MasterBs2b,
    MasterColorProfile,
    MasterVarispeed,
    MasterVinylBrake,
    // Engines > Tracker
    TrackerEngine,
    StereoSeparation,
    Interpolation,
    DitherMode,
    AmigaFilter,
    LedFilter,
    TimingMode,
    VolumeRamping,
    ClearTrackOverride,
    // Engines > MIDI
    MidiEngine,
    Soundfont,
    OplBank,
    CustomOplBank,
    MidiOutPort,
    MidiInPort,
    MidiCcBindings,
    // Engines > Chiptune
    SidSilenceTimeout,
    SkipShortSubsongs,
    SidClock,
    SidFilter,
    SnesEchoMute,
    NesClock,
    HvscRoot,
    // Playback
    LoopPolicy,
    LoopCount,
    FadeoutSecs,
    CrossfadeSecs,
    MidiLoopPolicy,
    Repeat,
    Shuffle,
    AllowQueueDuplicates,
    SleepTimer,
    // Library & Browser
    LibraryFolders,
    ShowHidden,
    SplitView,
    InfoPanel,
    // Interface > Appearance
    Theme,
    TransparentBg,
    UiDensity,
    TransportSize,
    VisualDeck,
    DeckPanel,
    DeckScope,
    ShowLogo,
    VisualMode,
    VisualTabs,
    VisualCycle,
    VisualCycleOrder,
    PatternHexRows,
    PatternRowsPerBeat,
    PatternRowsPerBar,
    DashPane0,
    DashPane1,
    DashPane2,
    DashPane3,
    PauseWhenUnfocused,
    // Interface > Terminal
    Graphics,
    GraphicsQuality,
    AsciiMode,
    SafeGlyphs,
    ReducedMotion,
    // System
    StartupTab,
    KeymapMode,
    Scrolloff,
    MouseEnabled,
    MprisEnabled,
    DiscordRpcEnabled,
    DiscordClientId,
    ScrobbleEnabled,
    ListenBrainzToken,
    DesktopAlerts,
    About,
    ResetDefaults,
}

#[derive(Debug, Clone, Copy)]
pub struct SettingSpec {
    pub id: SettingId,
    pub category: SettingsCategory,
    pub subtab: usize,
    pub group: Option<&'static str>,
}

pub const SETTINGS_SPECS: &[SettingSpec] = &[
    // Audio > Output
    SettingSpec {
        id: SettingId::OutputDevice,
        category: SettingsCategory::Audio,
        subtab: 0,
        group: Some("Output"),
    },
    SettingSpec {
        id: SettingId::BufferFrames,
        category: SettingsCategory::Audio,
        subtab: 0,
        group: Some("Output"),
    },
    // Audio > DSP
    SettingSpec {
        id: SettingId::LoudnessNorm,
        category: SettingsCategory::Audio,
        subtab: 1,
        group: Some("Loudness"),
    },
    SettingSpec {
        id: SettingId::TargetLufs,
        category: SettingsCategory::Audio,
        subtab: 1,
        group: Some("Loudness"),
    },
    SettingSpec {
        id: SettingId::MasterEq,
        category: SettingsCategory::Audio,
        subtab: 1,
        group: Some("Equalizer"),
    },
    SettingSpec {
        id: SettingId::MasterEqLow,
        category: SettingsCategory::Audio,
        subtab: 1,
        group: Some("Equalizer"),
    },
    SettingSpec {
        id: SettingId::MasterEqMid,
        category: SettingsCategory::Audio,
        subtab: 1,
        group: Some("Equalizer"),
    },
    SettingSpec {
        id: SettingId::MasterEqHigh,
        category: SettingsCategory::Audio,
        subtab: 1,
        group: Some("Equalizer"),
    },
    SettingSpec {
        id: SettingId::MasterReverb,
        category: SettingsCategory::Audio,
        subtab: 1,
        group: Some("Effects"),
    },
    SettingSpec {
        id: SettingId::MasterChorus,
        category: SettingsCategory::Audio,
        subtab: 1,
        group: Some("Effects"),
    },
    SettingSpec {
        id: SettingId::MasterStereoSwap,
        category: SettingsCategory::Audio,
        subtab: 1,
        group: Some("Effects"),
    },
    SettingSpec {
        id: SettingId::MasterBs2b,
        category: SettingsCategory::Audio,
        subtab: 1,
        group: Some("Effects"),
    },
    SettingSpec {
        id: SettingId::MasterColorProfile,
        category: SettingsCategory::Audio,
        subtab: 1,
        group: Some("Effects"),
    },
    SettingSpec {
        id: SettingId::MasterVarispeed,
        category: SettingsCategory::Audio,
        subtab: 1,
        group: Some("Effects"),
    },
    SettingSpec {
        id: SettingId::MasterVinylBrake,
        category: SettingsCategory::Audio,
        subtab: 1,
        group: Some("Effects"),
    },
    // Engines > Tracker
    SettingSpec {
        id: SettingId::TrackerEngine,
        category: SettingsCategory::Engines,
        subtab: 0,
        group: Some("Tracker"),
    },
    SettingSpec {
        id: SettingId::StereoSeparation,
        category: SettingsCategory::Engines,
        subtab: 0,
        group: Some("Tracker"),
    },
    SettingSpec {
        id: SettingId::Interpolation,
        category: SettingsCategory::Engines,
        subtab: 0,
        group: Some("Tracker"),
    },
    SettingSpec {
        id: SettingId::DitherMode,
        category: SettingsCategory::Engines,
        subtab: 0,
        group: Some("Tracker"),
    },
    SettingSpec {
        id: SettingId::AmigaFilter,
        category: SettingsCategory::Engines,
        subtab: 0,
        group: Some("Tracker"),
    },
    SettingSpec {
        id: SettingId::LedFilter,
        category: SettingsCategory::Engines,
        subtab: 0,
        group: Some("Tracker"),
    },
    SettingSpec {
        id: SettingId::TimingMode,
        category: SettingsCategory::Engines,
        subtab: 0,
        group: Some("Tracker"),
    },
    SettingSpec {
        id: SettingId::VolumeRamping,
        category: SettingsCategory::Engines,
        subtab: 0,
        group: Some("Tracker"),
    },
    SettingSpec {
        id: SettingId::ClearTrackOverride,
        category: SettingsCategory::Engines,
        subtab: 0,
        group: Some("Tracker"),
    },
    // Engines > MIDI
    SettingSpec {
        id: SettingId::MidiEngine,
        category: SettingsCategory::Engines,
        subtab: 1,
        group: Some("MIDI"),
    },
    SettingSpec {
        id: SettingId::Soundfont,
        category: SettingsCategory::Engines,
        subtab: 1,
        group: Some("MIDI"),
    },
    SettingSpec {
        id: SettingId::OplBank,
        category: SettingsCategory::Engines,
        subtab: 1,
        group: Some("MIDI"),
    },
    SettingSpec {
        id: SettingId::CustomOplBank,
        category: SettingsCategory::Engines,
        subtab: 1,
        group: Some("MIDI"),
    },
    SettingSpec {
        id: SettingId::MidiOutPort,
        category: SettingsCategory::Engines,
        subtab: 1,
        group: Some("MIDI"),
    },
    SettingSpec {
        id: SettingId::MidiInPort,
        category: SettingsCategory::Engines,
        subtab: 1,
        group: Some("MIDI"),
    },
    SettingSpec {
        id: SettingId::MidiCcBindings,
        category: SettingsCategory::Engines,
        subtab: 1,
        group: Some("MIDI"),
    },
    // Engines > Chiptune
    SettingSpec {
        id: SettingId::SidSilenceTimeout,
        category: SettingsCategory::Engines,
        subtab: 2,
        group: Some("Chiptune"),
    },
    SettingSpec {
        id: SettingId::SkipShortSubsongs,
        category: SettingsCategory::Engines,
        subtab: 2,
        group: Some("Chiptune"),
    },
    SettingSpec {
        id: SettingId::SidClock,
        category: SettingsCategory::Engines,
        subtab: 2,
        group: Some("Chiptune"),
    },
    SettingSpec {
        id: SettingId::SidFilter,
        category: SettingsCategory::Engines,
        subtab: 2,
        group: Some("Chiptune"),
    },
    SettingSpec {
        id: SettingId::SnesEchoMute,
        category: SettingsCategory::Engines,
        subtab: 2,
        group: Some("Chiptune"),
    },
    SettingSpec {
        id: SettingId::NesClock,
        category: SettingsCategory::Engines,
        subtab: 2,
        group: Some("Chiptune"),
    },
    SettingSpec {
        id: SettingId::HvscRoot,
        category: SettingsCategory::Engines,
        subtab: 2,
        group: Some("Chiptune"),
    },
    // Playback
    SettingSpec {
        id: SettingId::LoopPolicy,
        category: SettingsCategory::Playback,
        subtab: 0,
        group: Some("Loop & Fade"),
    },
    SettingSpec {
        id: SettingId::LoopCount,
        category: SettingsCategory::Playback,
        subtab: 0,
        group: Some("Loop & Fade"),
    },
    SettingSpec {
        id: SettingId::FadeoutSecs,
        category: SettingsCategory::Playback,
        subtab: 0,
        group: Some("Loop & Fade"),
    },
    SettingSpec {
        id: SettingId::CrossfadeSecs,
        category: SettingsCategory::Playback,
        subtab: 0,
        group: Some("Loop & Fade"),
    },
    SettingSpec {
        id: SettingId::MidiLoopPolicy,
        category: SettingsCategory::Playback,
        subtab: 0,
        group: Some("Loop & Fade"),
    },
    SettingSpec {
        id: SettingId::Repeat,
        category: SettingsCategory::Playback,
        subtab: 0,
        group: Some("Queue & Timer"),
    },
    SettingSpec {
        id: SettingId::Shuffle,
        category: SettingsCategory::Playback,
        subtab: 0,
        group: Some("Queue & Timer"),
    },
    SettingSpec {
        id: SettingId::AllowQueueDuplicates,
        category: SettingsCategory::Playback,
        subtab: 0,
        group: Some("Queue & Timer"),
    },
    SettingSpec {
        id: SettingId::SleepTimer,
        category: SettingsCategory::Playback,
        subtab: 0,
        group: Some("Queue & Timer"),
    },
    // Library & Browser
    SettingSpec {
        id: SettingId::LibraryFolders,
        category: SettingsCategory::Library,
        subtab: 0,
        group: None,
    },
    SettingSpec {
        id: SettingId::ShowHidden,
        category: SettingsCategory::Library,
        subtab: 0,
        group: None,
    },
    SettingSpec {
        id: SettingId::SplitView,
        category: SettingsCategory::Library,
        subtab: 0,
        group: None,
    },
    SettingSpec {
        id: SettingId::InfoPanel,
        category: SettingsCategory::Library,
        subtab: 0,
        group: None,
    },
    // Interface > Appearance
    SettingSpec {
        id: SettingId::Theme,
        category: SettingsCategory::Interface,
        subtab: 0,
        group: Some("Appearance"),
    },
    SettingSpec {
        id: SettingId::TransparentBg,
        category: SettingsCategory::Interface,
        subtab: 0,
        group: Some("Appearance"),
    },
    SettingSpec {
        id: SettingId::UiDensity,
        category: SettingsCategory::Interface,
        subtab: 0,
        group: Some("Appearance"),
    },
    SettingSpec {
        id: SettingId::TransportSize,
        category: SettingsCategory::Interface,
        subtab: 0,
        group: Some("Appearance"),
    },
    SettingSpec {
        id: SettingId::VisualDeck,
        category: SettingsCategory::Interface,
        subtab: 0,
        group: Some("Appearance"),
    },
    SettingSpec {
        id: SettingId::DeckPanel,
        category: SettingsCategory::Interface,
        subtab: 0,
        group: Some("Appearance"),
    },
    SettingSpec {
        id: SettingId::DeckScope,
        category: SettingsCategory::Interface,
        subtab: 0,
        group: Some("Appearance"),
    },
    SettingSpec {
        id: SettingId::ShowLogo,
        category: SettingsCategory::Interface,
        subtab: 0,
        group: Some("Appearance"),
    },
    SettingSpec {
        id: SettingId::PatternHexRows,
        category: SettingsCategory::Interface,
        subtab: 0,
        group: Some("Patterns"),
    },
    SettingSpec {
        id: SettingId::PatternRowsPerBeat,
        category: SettingsCategory::Interface,
        subtab: 0,
        group: Some("Patterns"),
    },
    SettingSpec {
        id: SettingId::PatternRowsPerBar,
        category: SettingsCategory::Interface,
        subtab: 0,
        group: Some("Patterns"),
    },
    // Interface > Visualizer
    SettingSpec {
        id: SettingId::VisualMode,
        category: SettingsCategory::Interface,
        subtab: 1,
        group: Some("Visualizer"),
    },
    SettingSpec {
        id: SettingId::VisualTabs,
        category: SettingsCategory::Interface,
        subtab: 1,
        group: Some("Visualizer"),
    },
    SettingSpec {
        id: SettingId::VisualCycle,
        category: SettingsCategory::Interface,
        subtab: 1,
        group: Some("Visualizer"),
    },
    SettingSpec {
        id: SettingId::VisualCycleOrder,
        category: SettingsCategory::Interface,
        subtab: 1,
        group: Some("Visualizer"),
    },
    SettingSpec {
        id: SettingId::DashPane0,
        category: SettingsCategory::Interface,
        subtab: 1,
        group: Some("Visualizer"),
    },
    SettingSpec {
        id: SettingId::DashPane1,
        category: SettingsCategory::Interface,
        subtab: 1,
        group: Some("Visualizer"),
    },
    SettingSpec {
        id: SettingId::DashPane2,
        category: SettingsCategory::Interface,
        subtab: 1,
        group: Some("Visualizer"),
    },
    SettingSpec {
        id: SettingId::DashPane3,
        category: SettingsCategory::Interface,
        subtab: 1,
        group: Some("Visualizer"),
    },
    // Interface > Terminal
    SettingSpec {
        id: SettingId::Graphics,
        category: SettingsCategory::Interface,
        subtab: 2,
        group: Some("Terminal"),
    },
    SettingSpec {
        id: SettingId::GraphicsQuality,
        category: SettingsCategory::Interface,
        subtab: 2,
        group: Some("Terminal"),
    },
    SettingSpec {
        id: SettingId::AsciiMode,
        category: SettingsCategory::Interface,
        subtab: 2,
        group: Some("Terminal"),
    },
    SettingSpec {
        id: SettingId::SafeGlyphs,
        category: SettingsCategory::Interface,
        subtab: 2,
        group: Some("Terminal"),
    },
    SettingSpec {
        id: SettingId::ReducedMotion,
        category: SettingsCategory::Interface,
        subtab: 2,
        group: Some("Terminal"),
    },
    SettingSpec {
        id: SettingId::PauseWhenUnfocused,
        category: SettingsCategory::Interface,
        subtab: 2,
        group: Some("Terminal"),
    },
    // System
    SettingSpec {
        id: SettingId::StartupTab,
        category: SettingsCategory::System,
        subtab: 0,
        group: Some("General"),
    },
    SettingSpec {
        id: SettingId::KeymapMode,
        category: SettingsCategory::System,
        subtab: 0,
        group: Some("General"),
    },
    SettingSpec {
        id: SettingId::Scrolloff,
        category: SettingsCategory::System,
        subtab: 0,
        group: Some("General"),
    },
    SettingSpec {
        id: SettingId::MouseEnabled,
        category: SettingsCategory::System,
        subtab: 0,
        group: Some("General"),
    },
    #[cfg(any(target_os = "linux", target_os = "windows", target_os = "macos"))]
    SettingSpec {
        id: SettingId::MprisEnabled,
        category: SettingsCategory::System,
        subtab: 0,
        group: Some("Integrations"),
    },
    SettingSpec {
        id: SettingId::DiscordRpcEnabled,
        category: SettingsCategory::System,
        subtab: 0,
        group: Some("Integrations"),
    },
    SettingSpec {
        id: SettingId::DiscordClientId,
        category: SettingsCategory::System,
        subtab: 0,
        group: Some("Integrations"),
    },
    SettingSpec {
        id: SettingId::ScrobbleEnabled,
        category: SettingsCategory::System,
        subtab: 0,
        group: Some("Integrations"),
    },
    SettingSpec {
        id: SettingId::ListenBrainzToken,
        category: SettingsCategory::System,
        subtab: 0,
        group: Some("Integrations"),
    },
    SettingSpec {
        id: SettingId::DesktopAlerts,
        category: SettingsCategory::System,
        subtab: 0,
        group: Some("Integrations"),
    },
    SettingSpec {
        id: SettingId::About,
        category: SettingsCategory::System,
        subtab: 0,
        group: Some("Maintenance"),
    },
    SettingSpec {
        id: SettingId::ResetDefaults,
        category: SettingsCategory::System,
        subtab: 0,
        group: Some("Maintenance"),
    },
];

#[derive(Debug, Clone)]
pub enum SettingsRow {
    Section(String),
    Item(SettingId),
    Spacer,
}

const SETTINGS_HINTS: &[(&str, &str)] = &[
    ("/", "filter"),
    ("Tab", "focus"),
    ("[/]", "category"),
    ("←/→", "adjust"),
    ("Bksp", "reset"),
    ("Esc", "back"),
    ("?", "help"),
];

const SETTINGS_FILTER_HINTS: &[(&str, &str)] = &[
    ("↑/↓", "move"),
    ("Enter", "apply"),
    ("Esc", "cancel"),
    ("^U", "clear"),
];

const SETTINGS_FILTERED_HINTS: &[(&str, &str)] = &[
    ("←/→", "adjust"),
    ("Bksp", "reset"),
    ("Esc", "clear"),
    ("?", "help"),
];

const SETTINGS_RAIL_HINTS: &[(&str, &str)] = &[
    ("↑/↓", "category"),
    ("→/↵", "open"),
    ("/", "filter"),
    ("Tab", "focus"),
    ("Esc", "back"),
    ("?", "help"),
];

pub fn setting_at_row(idx: usize) -> Option<SettingId> {
    SETTINGS_SPECS.get(idx).map(|s| s.id)
}

pub fn setting_path(spec: &SettingSpec, ascii: bool) -> String {
    let sep = if ascii { " > " } else { " › " };
    let subtabs = spec.category.subtabs();
    if let Some(sub) = subtabs.get(spec.subtab) {
        format!("{}{sep}{sub}", spec.category.label())
    } else {
        spec.category.label().to_owned()
    }
}

pub fn setting_meta(id: SettingId) -> (&'static str, &'static str, Option<&'static str>) {
    match id {
        SettingId::OutputDevice => ("Output Device", "Playback sink", Some("Enter/F5")),
        SettingId::BufferFrames => (
            "Buffer Size",
            "Lower for less latency, higher to stop crackles",
            Some("R"),
        ),
        SettingId::LoudnessNorm => ("Loudness Normalization", "EBU R128 volume matching", None),
        SettingId::TargetLufs => ("Target Loudness", "Target level (-14 LUFS default)", None),
        SettingId::MasterEq => ("Equalizer", "3-band EQ (120 Hz, 1 kHz, 8 kHz)", None),
        SettingId::MasterEqLow => ("Low (120 Hz)", "Bass shelf (-12 to +12 dB)", None),
        SettingId::MasterEqMid => ("Mid (1 kHz)", "Mid peak (-12 to +12 dB)", None),
        SettingId::MasterEqHigh => ("High (8 kHz)", "Treble shelf (-12 to +12 dB)", None),
        SettingId::MasterReverb => ("Reverb", "Wet mix (0-100%)", None),
        SettingId::MasterChorus => ("Chorus", "Stereo wet mix (0-100%)", None),
        SettingId::MasterStereoSwap => ("Swap L/R", "Swap left and right stereo output channels", None),
        SettingId::MasterBs2b => ("Headphone Crossfeed", "Bauer BS2B crossfeed for hard-panned stereo", None),
        SettingId::MasterColorProfile => ("Retro Color", "Cassette, Sound Blaster 8-bit, CRT TV, or Game Boy", None),
        SettingId::MasterVarispeed => ("Tape Varispeed", "Coupled speed & pitch across all formats (0.5x-2.0x)", None),
        SettingId::MasterVinylBrake => ("Vinyl Brake", "Spin-down deceleration on pause/stop", None),
        SettingId::TrackerEngine => (
            "Engine",
            "Auto picks PT2, FT2, ST3, or IT2 by format",
            Some("Alt+E"),
        ),
        SettingId::StereoSeparation => (
            "Stereo Separation",
            "0% Mono, 50% Soft Amiga, 100% Std, 200% Hard Amiga",
            None,
        ),
        SettingId::Interpolation => (
            "Interpolation",
            "Resampling filter (None keeps aliasing)",
            None,
        ),
        SettingId::DitherMode => (
            "Output Dither",
            "Dithering for 16-bit OpenMPT playback & export",
            None,
        ),
        SettingId::AmigaFilter => (
            "Amiga Resampler",
            "Paula emulation for MOD (Unfiltered skips low-pass)",
            None,
        ),
        SettingId::LedFilter => (
            "LED Filter",
            "Amiga 3.1 kHz low-pass (Auto follows E0x)",
            None,
        ),
        SettingId::TimingMode => ("Timing", "50/60 Hz clock and CIA/VBlank timer", None),
        SettingId::VolumeRamping => (
            "Volume Ramping",
            "De-click abrupt volume jumps (1-10)",
            None,
        ),
        SettingId::ClearTrackOverride => (
            "Clear Track Override",
            "Drop saved engine/DSP overrides for this song",
            Some("Alt+Shift+W"),
        ),
        SettingId::MidiEngine => (
            "MIDI Synth",
            "Auto prefers SoundFont, falls back to OPL3",
            None,
        ),
        SettingId::Soundfont => (
            "SoundFont",
            ".sf2/.sf3 bank for SoundFont playback",
            Some("b"),
        ),
        SettingId::OplBank => ("OPL3 Bank", "Built-in FM patch bank for OPL3", None),
        SettingId::CustomOplBank => (
            "Custom OPL Bank",
            "External .wopl/.op2/.ad/.opl/.tmb path (Enter to edit)",
            None,
        ),
        SettingId::MidiOutPort => ("MIDI Out Port", "External MIDI destination", Some("F5")),
        SettingId::MidiInPort => ("MIDI In Port", "Live MIDI controller input", Some("F5")),
        SettingId::MidiCcBindings => (
            "MIDI CC Bindings",
            "Learned hardware controller CC mappings (Enter clears)",
            None,
        ),
        SettingId::SidSilenceTimeout => {
            ("SID Silence Timeout", "Stop SID track after silence", None)
        }
        SettingId::SkipShortSubsongs => {
            ("Skip Short Subsongs", "Skip subsongs under 4s (SFX)", None)
        }
        SettingId::SidClock => ("SID Clock", "Force PAL (50 Hz) or NTSC (60 Hz) SID timing", None),
        SettingId::SidFilter => ("SID Filter", "Enable MOS 6581/8580 analog filter routing", None),
        SettingId::SnesEchoMute => ("SNES Echo Mute", "Mute the S-DSP Echo/reverb bus independently", None),
        SettingId::NesClock => ("NES Clock", "Force NTSC (60 Hz) or PAL (50 Hz) NES APU timing", None),
        SettingId::HvscRoot => (
            "HVSC Root",
            "High Voltage SID Collection folder for Songlengths.md5 (Enter to edit)",
            None,
        ),
        SettingId::AllowQueueDuplicates => {
            ("Allow Duplicates", "Allow same track twice in queue", None)
        }
        SettingId::LoopPolicy => ("Song End", "What happens at module end/loop", None),
        SettingId::LoopCount => (
            "Loop Count",
            "Number of repeats before fadeout (1-10)",
            None,
        ),
        SettingId::FadeoutSecs => (
            "Fadeout Duration",
            "Default fadeout seconds on loop end / export",
            None,
        ),
        SettingId::CrossfadeSecs => (
            "Crossfade",
            "Equal-power crossfade seconds between tracks (0 = gapless)",
            None,
        ),
        SettingId::PatternHexRows => (
            "Hex Row Numbers",
            "Display pattern rows in hexadecimal (00-3F)",
            None,
        ),
        SettingId::PatternRowsPerBeat => (
            "Rows Per Beat",
            "Minor row highlight interval in pattern grid",
            None,
        ),
        SettingId::PatternRowsPerBar => (
            "Rows Per Bar",
            "Major bar highlight interval in pattern grid",
            None,
        ),
        SettingId::MidiLoopPolicy => (
            "MIDI Loop Markers",
            "CC#111, loopStart, and EMIDI loop tags",
            None,
        ),
        SettingId::Repeat => ("Repeat", "Track, queue, or off", Some("r")),
        SettingId::Shuffle => ("Shuffle", "Randomize queue order", Some("z")),
        SettingId::SleepTimer => (
            "Sleep Timer",
            "Fade out after timer, or 25m/5m cycle (session)",
            Some("Alt+T"),
        ),
        SettingId::LibraryFolders => ("Library Folders", "Folders scanned into Library", Some("o")),
        SettingId::ShowHidden => ("Show Hidden Files", "Include dotfiles in Files", Some(".")),
        SettingId::SplitView => ("Split View", "Library and Queue side by side", Some("w")),
        SettingId::InfoPanel => ("File Info Panel", "Inline file metadata drawer", Some("I")),
        SettingId::Theme => (
            "Theme",
            "Palette (custom themes load from config dir)",
            Some("T"),
        ),
        SettingId::TransparentBg => ("Transparent Background", "Keep terminal background", None),
        SettingId::UiDensity => ("UI Density", "Padding and bar height", None),
        SettingId::TransportSize => ("Now Playing Bar", "Bottom player bar height", None),
        SettingId::VisualDeck => (
            "Header Bar",
            "Top metadata and mini-visualizer bar",
            Some("d"),
        ),
        SettingId::DeckPanel => ("Header Panel", "Center widget in the header bar", None),
        SettingId::DeckScope => (
            "Deck Scope",
            "Left circular visualizer in the header deck (click to cycle)",
            None,
        ),
        SettingId::ShowLogo => ("Header Logo", "MODTRAK ASCII wordmark in header", None),
        SettingId::VisualMode => ("Visualizer", "Active visualizer mode", Some("v")),
        SettingId::VisualTabs => (
            "Visualizer Tabs",
            "Choose which tabs appear on the Visualizer bar",
            Some("Enter"),
        ),
        SettingId::VisualCycle => (
            "Auto-Cycle Visualizer",
            "Switch visualizers on timer or track change",
            None,
        ),
        SettingId::VisualCycleOrder => ("Auto-Cycle Order", "Sequential or random", None),
        SettingId::DashPane0 => (
            "Dashboard Top-Left",
            "Top-left quadrant (2-pane left)",
            None,
        ),
        SettingId::DashPane1 => (
            "Dashboard Top-Right",
            "Top-right quadrant (2-pane right)",
            None,
        ),
        SettingId::DashPane2 => ("Dashboard Bottom-Left", "Bottom-left quadrant", None),
        SettingId::DashPane3 => ("Dashboard Bottom-Right", "Bottom-right quadrant", None),
        SettingId::PauseWhenUnfocused => (
            "Pause When Unfocused",
            "Freeze animations while terminal is unfocused",
            None,
        ),
        SettingId::Graphics => (
            "Terminal Graphics",
            "Inline pixel protocol (Kitty, Sixel, iTerm2)",
            None,
        ),
        SettingId::GraphicsQuality => (
            "Graphics Quality",
            "Pixel resolution cap (Native = 1:1)",
            None,
        ),
        SettingId::AsciiMode => ("ASCII Mode", "7-bit ASCII borders and basic colors", None),
        SettingId::SafeGlyphs => (
            "Safe Glyphs",
            "Basic box/block glyphs only (no Braille)",
            None,
        ),
        SettingId::ReducedMotion => (
            "Reduce Motion",
            "Disable beat pulses and transitions",
            Some("Alt+M"),
        ),
        SettingId::StartupTab => ("Startup Tab", "Initial tab on launch", None),
        SettingId::KeymapMode => ("Keybindings", "Vim adds hjkl, G, Ctrl+U/D", None),
        SettingId::Scrolloff => ("Scroll Margin", "Context rows kept around cursor", None),
        SettingId::MouseEnabled => (
            "Mouse Support",
            "Clicks, wheel scroll, and queue drag",
            None,
        ),
        #[cfg(target_os = "windows")]
        SettingId::MprisEnabled => (
            "Windows Media Controls",
            "OS media keys and now-playing controls",
            None,
        ),
        #[cfg(not(target_os = "windows"))]
        SettingId::MprisEnabled => (
            "Media Controls (MPRIS)",
            "OS media keys and now-playing controls",
            None,
        ),
        SettingId::DesktopAlerts => (
            "Desktop Notifications",
            "Notify on track change or timer end when unfocused",
            None,
        ),
        SettingId::DiscordRpcEnabled => (
            "Discord Rich Presence",
            "Broadcast track over discord-ipc",
            None,
        ),
        SettingId::DiscordClientId => (
            "Discord Client ID",
            "Application Client ID for Rich Presence (Enter to edit)",
            None,
        ),
        SettingId::ScrobbleEnabled => (
            "Scrobbling (ListenBrainz)",
            "Queue plays offline and submit with a ListenBrainz token",
            None,
        ),
        SettingId::ListenBrainzToken => (
            "ListenBrainz Token",
            "User token for scrobble submissions (Enter to edit)",
            None,
        ),
        SettingId::About => (
            "About ModTrak",
            "Version, engines, config paths, license",
            Some("A"),
        ),
        SettingId::ResetDefaults => ("Reset All Settings", "Restore defaults (u to undo)", None),
    }
}

pub fn setting_label(id: SettingId) -> &'static str {
    setting_meta(id).0
}

pub fn setting_description(id: SettingId) -> (&'static str, Option<&'static str>) {
    let (_, desc, key) = setting_meta(id);
    (desc, key)
}

fn is_conditionally_visible(app: &App, id: SettingId) -> bool {
    match id {
        SettingId::TargetLufs => app.master_dsp.loudness_norm,
        SettingId::MasterEqLow | SettingId::MasterEqMid | SettingId::MasterEqHigh => {
            app.master_dsp.eq_enabled
        }
        SettingId::ClearTrackOverride => app.track_override_active,
        SettingId::Soundfont => matches!(
            app.midi_engine,
            MidiEngineChoice::Auto | MidiEngineChoice::SoundFont
        ),
        SettingId::OplBank | SettingId::CustomOplBank => matches!(
            app.midi_engine,
            MidiEngineChoice::Auto | MidiEngineChoice::YmfMidi
        ),
        SettingId::MidiOutPort => app.midi_engine == MidiEngineChoice::Hardware,
        SettingId::TransparentBg => !(app.ascii_mode || crate::ui::is_plain_color(app)),
        SettingId::DeckPanel | SettingId::DeckScope | SettingId::ShowLogo => app.visual_deck,
        SettingId::VisualCycleOrder => app.visual_cycle != crate::persistence::VisualCycle::Off,
        _ => true,
    }
}

/// Build the visible row list for the active category/sub-tab, or across all settings when filtering.
pub fn visible_rows_for_app(app: &App) -> Vec<(usize, SettingsRow)> {
    let query = app.settings_ui.query.as_str();
    let mut out = Vec::new();

    if !query.is_empty() {
        let mut last_path = String::new();
        for (idx, spec) in SETTINGS_SPECS.iter().enumerate() {
            let (label, desc, _) = setting_meta(spec.id);
            let path = setting_path(spec, app.ascii_mode);
            let haystack = format!("{path} {label} {desc}");
            if matches_query(&haystack, query) {
                if path != last_path {
                    if !out.is_empty() {
                        out.push((usize::MAX, SettingsRow::Spacer));
                    }
                    out.push((usize::MAX, SettingsRow::Section(path.clone())));
                    last_path = path;
                }
                out.push((idx, SettingsRow::Item(spec.id)));
            }
        }
        return out;
    }

    let category = app.settings_ui.category;
    let mut last_group: Option<&'static str> = None;
    let mut seen_any = false;

    for (idx, spec) in SETTINGS_SPECS.iter().enumerate() {
        if spec.category != category {
            continue;
        }
        if !is_conditionally_visible(app, spec.id) {
            continue;
        }
        if spec.group != last_group && seen_any {
            out.push((usize::MAX, SettingsRow::Spacer));
        }
        if let Some(group) = spec.group
            && spec.group != last_group
        {
            out.push((usize::MAX, SettingsRow::Section(group.to_owned())));
        }
        last_group = spec.group;
        out.push((idx, SettingsRow::Item(spec.id)));
        seen_any = true;
    }
    out
}

pub fn visible_item_indices(app: &App) -> Vec<usize> {
    visible_rows_for_app(app)
        .into_iter()
        .filter_map(|(idx, r)| matches!(r, SettingsRow::Item(_)).then_some(idx))
        .collect()
}

pub fn is_item_visible(app: &App, idx: usize) -> bool {
    visible_item_indices(app).contains(&idx)
}

pub fn first_visible_item(app: &App) -> usize {
    visible_item_indices(app).first().copied().unwrap_or(0)
}

pub fn last_visible_item(app: &App) -> usize {
    visible_item_indices(app).last().copied().unwrap_or(0)
}

pub fn step_visible_item(app: &App, current: usize, up: bool) -> usize {
    let items = visible_item_indices(app);
    if items.is_empty() {
        return 0;
    }
    if up {
        items
            .iter()
            .copied()
            .rfind(|&idx| idx < current)
            .unwrap_or(items[0])
    } else {
        items
            .iter()
            .copied()
            .find(|&idx| idx > current)
            .unwrap_or(*items.last().unwrap_or(&items[0]))
    }
}

pub fn ensure_valid_selection(app: &mut App) {
    let items = visible_item_indices(app);
    if !items.is_empty() && !items.contains(&app.settings_ui.selected) {
        app.settings_ui.selected = items[0];
    }
}

fn format_on_off(b: bool, ascii: bool) -> String {
    match (b, ascii) {
        (true, true) => "[x] On".to_owned(),
        (false, true) => "[ ] Off".to_owned(),
        (true, false) => "● On".to_owned(),
        (false, false) => "○ Off".to_owned(),
    }
}

fn format_count(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn setting_value_note(app: &App, id: SettingId) -> Option<String> {
    match id {
        SettingId::DeckPanel => {
            let note = match app.deck_panel_policy {
                DeckPanelPolicy::KeyHints => "Active tab shortcuts",
                DeckPanelPolicy::Auto => "Visualizer on Library/Settings only",
                DeckPanelPolicy::MiniVisualizer => "Always visualizer",
                DeckPanelPolicy::Telemetry => "Live engine/signal stats",
                DeckPanelPolicy::Off => "Empty",
            };
            Some(note.to_owned())
        }
        SettingId::DeckScope => {
            let note = match app.deck_scope_mode {
                DeckScopeMode::XyScope => "Stereo XY Lissajous goniometer",
                DeckScopeMode::TapeReel => "Spinning VFD reel & track progress ring",
                DeckScopeMode::ArcVu => "Concentric L/R VFD peak arc meter",
                DeckScopeMode::CrtScope => "Triggered circular CRT waveform",
                DeckScopeMode::RadialSpectrum => "24-band radial VFD spectrum ring",
                DeckScopeMode::Vinyl => "Spinning turntable disc & progress tonearm",
                DeckScopeMode::PolarWave => "360-degree closed circular waveform ring",
                DeckScopeMode::PhaseRadar => "Stereo balance vector & phase correlation dial",
                DeckScopeMode::BeatRipples => "BPM and transient VFD sonar ripples",
                DeckScopeMode::RadarSweep => "Rotating VFD radar sweep with spectrum blips",
                DeckScopeMode::ChromaWheel => "12-bin Circle of Fifths harmonic pitch wheel",
            };
            Some(note.to_owned())
        }
        SettingId::TransportSize => Some(
            match app.transport_size {
                TransportSize::Auto => "Follows UI Density",
                TransportSize::Compact => "2 rows",
                TransportSize::Standard => "4 rows",
            }
            .to_owned(),
        ),
        SettingId::MidiOutPort => Some(format!("{} found", app.midi_out_ports.len())),
        SettingId::MidiInPort => Some(format!("{} found", app.midi_in_ports.len())),
        SettingId::Graphics if app.graphics == GraphicsProtocol::Auto => {
            Some(format!("Detected: {}", app.kitty_support.label()))
        }
        SettingId::OutputDevice => {
            if let Some(name) = &app.output_device {
                let available = app.available_devices.iter().any(|d| d == name);
                if available {
                    Some(format!("{} available", app.available_devices.len()))
                } else {
                    Some(format!("'{}' unavailable, using default", safe_text(name)))
                }
            } else {
                Some(format!("{} available", app.available_devices.len()))
            }
        }
        _ => None,
    }
}

fn label_and_value(app: &App, id: SettingId) -> (&'static str, String, bool) {
    let label = setting_label(id);
    let ascii = app.ascii_mode;
    match id {
        SettingId::Theme => {
            let name = app
                .custom_theme
                .as_deref()
                .unwrap_or_else(|| app.theme.label());
            (label, format!("< {name} >"), false)
        }
        SettingId::TransparentBg => (
            label,
            format_on_off(app.transparent_bg, ascii),
            app.transparent_bg,
        ),
        SettingId::UiDensity => (label, format!("< {} >", app.ui_density.label()), false),
        SettingId::TransportSize => (label, format!("< {} >", app.transport_size.label()), false),
        SettingId::AsciiMode => (label, format_on_off(app.ascii_mode, ascii), app.ascii_mode),
        SettingId::SafeGlyphs => (
            label,
            format_on_off(app.safe_glyphs, ascii),
            app.safe_glyphs,
        ),
        SettingId::ReducedMotion => (
            label,
            format_on_off(app.visual_state.reduced_motion, ascii),
            app.visual_state.reduced_motion,
        ),
        SettingId::VisualDeck => (
            label,
            format_on_off(app.visual_deck, ascii),
            app.visual_deck,
        ),
        SettingId::DeckPanel => (
            label,
            format!("< {} >", app.deck_panel_policy.label()),
            false,
        ),
        SettingId::DeckScope => (label, format!("< {} >", app.deck_scope_mode.label()), false),
        SettingId::ShowLogo => (label, format_on_off(app.show_logo, ascii), app.show_logo),
        SettingId::InfoPanel => (label, format_on_off(app.info_panel, ascii), app.info_panel),
        SettingId::StartupTab => (label, format!("< {} >", app.startup_tab.label()), false),
        SettingId::SplitView => (label, format_on_off(app.split_view, ascii), app.split_view),
        SettingId::ShowHidden => {
            let hidden = app.browser.as_ref().is_some_and(|b| b.hidden);
            (label, format_on_off(hidden, ascii), hidden)
        }
        SettingId::Scrolloff => {
            let text = if app.scrolloff == 0 {
                "Off".to_owned()
            } else if app.scrolloff == 1 {
                "1 row".to_owned()
            } else {
                format!("{} rows", app.scrolloff)
            };
            (label, format!("< {text} >"), false)
        }
        SettingId::MouseEnabled => (
            label,
            format_on_off(app.mouse_enabled, ascii),
            app.mouse_enabled,
        ),
        SettingId::KeymapMode => (label, format!("< {} >", app.keymap_mode.label()), false),
        SettingId::Repeat => {
            let rep = match app.queue.repeat() {
                crate::queue::Repeat::Off => "Off",
                crate::queue::Repeat::One => "One",
                crate::queue::Repeat::All => "All",
            };
            (label, format!("< {rep} >"), false)
        }
        SettingId::Shuffle => (
            label,
            format_on_off(app.queue.shuffle(), ascii),
            app.queue.shuffle(),
        ),
        SettingId::MprisEnabled => (
            label,
            format_on_off(app.mpris_enabled, ascii),
            app.mpris_enabled,
        ),
        SettingId::DiscordRpcEnabled => (
            label,
            format_on_off(app.discord_rpc_enabled, ascii),
            app.discord_rpc_enabled,
        ),
        SettingId::DiscordClientId => {
            let text = match &app.discord_client_id {
                Some(id) if !id.trim().is_empty() => format!("{} [Edit]", safe_text(id.trim())),
                _ => "None [Edit]".to_owned(),
            };
            (label, text, app.discord_client_id.is_some())
        }
        SettingId::ScrobbleEnabled => (
            label,
            format_on_off(app.scrobble_enabled, ascii),
            app.scrobble_enabled,
        ),
        SettingId::ListenBrainzToken => {
            let set = app
                .listenbrainz_token
                .as_deref()
                .is_some_and(|t| !t.trim().is_empty());
            let text = if set { "Set [Edit]" } else { "None [Edit]" };
            (label, text.to_owned(), set)
        }
        SettingId::SleepTimer => (
            label,
            format!("< {} >", app.sleep_timer.preset.label()),
            false,
        ),
        SettingId::DesktopAlerts => (
            label,
            format_on_off(app.desktop_alerts, ascii),
            app.desktop_alerts,
        ),
        SettingId::PauseWhenUnfocused => (
            label,
            format_on_off(app.pause_when_unfocused, ascii),
            app.pause_when_unfocused,
        ),
        SettingId::OutputDevice => {
            let text = match &app.output_device {
                Some(name) => {
                    let clean = safe_text(name);
                    if app.available_devices.is_empty()
                        || app.available_devices.iter().any(|d| d == name)
                    {
                        clean.into_owned()
                    } else {
                        format!("{clean} (unavailable)")
                    }
                }
                None => "System Default".to_owned(),
            };
            (label, format!("{text} [Enter]"), false)
        }
        SettingId::BufferFrames => {
            let text = match app.buffer_frames {
                None => "Auto (1024)".to_owned(),
                Some(512) => "512 (~11 ms)".to_owned(),
                Some(1024) => "1024 (~21 ms)".to_owned(),
                Some(2048) => "2048 (~43 ms)".to_owned(),
                Some(4096) => "4096 (~85 ms)".to_owned(),
                Some(f) => format!("{f} frames"),
            };
            (label, format!("< {text} >"), false)
        }
        SettingId::TrackerEngine => (label, format!("< {} >", app.tracker_engine.label()), false),
        SettingId::StereoSeparation => {
            let preset = match app.tracker_dsp.stereo_separation {
                0 => "0% (Mono)".to_owned(),
                50 => "50% (Soft Amiga)".to_owned(),
                100 => "100% (Std)".to_owned(),
                200 => "200% (Hard Amiga)".to_owned(),
                v => format!("{v}%"),
            };
            (label, format!("< {preset} >"), false)
        }
        SettingId::Interpolation => (
            label,
            format!("< {} >", app.tracker_dsp.interpolation.label()),
            false,
        ),
        SettingId::DitherMode => (
            label,
            format!("< {} >", app.tracker_dsp.dither.label()),
            false,
        ),
        SettingId::AmigaFilter => (
            label,
            format!("< {} >", app.tracker_dsp.amiga_filter.label()),
            false,
        ),
        SettingId::LedFilter => (
            label,
            format!("< {} >", app.tracker_dsp.led_filter.label()),
            false,
        ),
        SettingId::TimingMode => (
            label,
            format!("< {} >", app.tracker_dsp.timing.label()),
            false,
        ),
        SettingId::VolumeRamping => {
            let text = if app.tracker_dsp.volume_ramping < 0 {
                "Auto".to_owned()
            } else if app.tracker_dsp.volume_ramping == 0 {
                "Off".to_owned()
            } else {
                format!("{}", app.tracker_dsp.volume_ramping)
            };
            (label, format!("< {text} >"), false)
        }
        SettingId::LoopPolicy => (
            label,
            format!("< {} >", app.tracker_dsp.loop_policy.label()),
            false,
        ),
        SettingId::LoopCount => (
            label,
            format!("< {}x >", app.tracker_dsp.loop_count),
            false,
        ),
        SettingId::FadeoutSecs => (
            label,
            format!("< {:.1}s >", app.tracker_dsp.fadeout_secs),
            false,
        ),
        SettingId::CrossfadeSecs => {
            let secs = app.master_dsp.crossfade_secs;
            let text = if secs <= 0.01 {
                "Off (Gapless)".to_owned()
            } else {
                format!("{secs:.1}s")
            };
            (label, format!("< {text} >"), false)
        }
        SettingId::PatternHexRows => (
            label,
            format_on_off(app.pattern_hex_rows, ascii),
            app.pattern_hex_rows,
        ),
        SettingId::PatternRowsPerBeat => (
            label,
            format!("< {} >", app.pattern_rows_per_beat),
            false,
        ),
        SettingId::PatternRowsPerBar => (
            label,
            format!("< {} >", app.pattern_rows_per_bar),
            false,
        ),
        SettingId::MidiLoopPolicy => (
            label,
            format!("< {} >", app.midi_loop_policy.label()),
            false,
        ),
        SettingId::SidSilenceTimeout => match app.sid_silence_timeout_secs {
            None => (label, "< Off >".to_owned(), false),
            Some(secs) => (label, format!("< {secs}s >"), false),
        },
        SettingId::SkipShortSubsongs => (
            label,
            format_on_off(app.skip_short_subsongs, ascii),
            app.skip_short_subsongs,
        ),
        SettingId::SidClock => (
            label,
            format!("< {} >", app.chip_dsp.sid_clock.label()),
            false,
        ),
        SettingId::SidFilter => (
            label,
            format_on_off(app.chip_dsp.sid_filter, ascii),
            app.chip_dsp.sid_filter,
        ),
        SettingId::SnesEchoMute => (
            label,
            format_on_off(app.chip_dsp.snes_echo_mute, ascii),
            app.chip_dsp.snes_echo_mute,
        ),
        SettingId::NesClock => (
            label,
            format!("< {} >", app.chip_dsp.nes_clock.label()),
            false,
        ),
        SettingId::HvscRoot => {
            let text = match &app.hvsc_root {
                Some(path) => {
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("HVSC");
                    format!("{} [Edit]", safe_text(name))
                }
                None => "None [Edit]".to_owned(),
            };
            (label, text, app.hvsc_root.is_some())
        }
        SettingId::AllowQueueDuplicates => (
            label,
            format_on_off(app.allow_queue_duplicates, ascii),
            app.allow_queue_duplicates,
        ),
        SettingId::LoudnessNorm => (
            label,
            format_on_off(app.master_dsp.loudness_norm, ascii),
            app.master_dsp.loudness_norm,
        ),
        SettingId::TargetLufs => (
            label,
            format!("< {:+.0} LUFS >", app.master_dsp.target_lufs),
            false,
        ),
        SettingId::MasterEq => (
            label,
            format_on_off(app.master_dsp.eq_enabled, ascii),
            app.master_dsp.eq_enabled,
        ),
        SettingId::MasterEqLow => (
            label,
            format!("< {:+.0} dB >", app.master_dsp.eq_low_db),
            false,
        ),
        SettingId::MasterEqMid => (
            label,
            format!("< {:+.0} dB >", app.master_dsp.eq_mid_db),
            false,
        ),
        SettingId::MasterEqHigh => (
            label,
            format!("< {:+.0} dB >", app.master_dsp.eq_high_db),
            false,
        ),
        SettingId::MasterReverb => {
            let pct = (app.master_dsp.reverb_mix * 100.0).round() as u8;
            (label, format!("< {pct}% >"), false)
        }
        SettingId::MasterChorus => {
            let pct = (app.master_dsp.chorus_mix * 100.0).round() as u8;
            (label, format!("< {pct}% >"), false)
        }
        SettingId::MasterStereoSwap => (
            label,
            format_on_off(app.master_dsp.stereo_swap, ascii),
            app.master_dsp.stereo_swap,
        ),
        SettingId::MasterBs2b => (
            label,
            format!("< {} >", app.master_dsp.bs2b.label()),
            false,
        ),
        SettingId::MasterColorProfile => (
            label,
            format!("< {} >", app.master_dsp.color_profile.label()),
            false,
        ),
        SettingId::MasterVarispeed => (
            label,
            format!("< {:.2}x >", app.master_dsp.varispeed),
            false,
        ),
        SettingId::MasterVinylBrake => (
            label,
            format_on_off(app.master_dsp.vinyl_brake, ascii),
            app.master_dsp.vinyl_brake,
        ),
        SettingId::MidiEngine => (label, format!("< {} >", app.midi_engine.label()), false),
        SettingId::MidiOutPort => {
            let text = match &app.midi_out_port {
                Some(name) => safe_text(name).into_owned(),
                None => "First Available".to_owned(),
            };
            (label, format!("< {text} >"), false)
        }
        SettingId::MidiInPort => {
            let text = match &app.midi_in_port {
                Some(name) => safe_text(name).into_owned(),
                None => "Off".to_owned(),
            };
            (label, format!("< {text} >"), false)
        }
        SettingId::MidiCcBindings => {
            let n = app.midi_cc_bindings.len();
            let text = if n == 0 {
                "None".to_owned()
            } else {
                format!("{n} bound [Clear]")
            };
            (label, text, n > 0)
        }
        SettingId::OplBank => {
            let bank_text = crate::audio::registry::opl_bank_name(app.opl_bank).map_or_else(
                || format!("Bank {}", app.opl_bank),
                |name| format!("{}: {name}", app.opl_bank),
            );
            (label, format!("< {bank_text} >"), false)
        }
        SettingId::CustomOplBank => {
            let text = match &app.custom_opl_bank {
                Some(path) => {
                    let name = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("custom bank");
                    format!("{} [Edit]", safe_text(name))
                }
                None => "None [Edit]".to_owned(),
            };
            (label, text, app.custom_opl_bank.is_some())
        }
        SettingId::LibraryFolders => {
            let n = app.library_sources.len();
            let tracks = format_count(app.library.len());
            let val = if n == 0 {
                "None [Add]".to_owned()
            } else if n == 1 {
                format!("1 folder ({tracks} tracks) [Manage]")
            } else {
                format!("{n} folders ({tracks} tracks) [Manage]")
            };
            (label, val, false)
        }
        SettingId::Soundfont => match app.bank.as_deref().and_then(|p| p.file_name()) {
            Some(name) => (
                label,
                format!("{} [Change]", safe_text(&name.to_string_lossy())),
                false,
            ),
            None => (label, "None [Select]".to_owned(), false),
        },
        SettingId::VisualMode => (label, format!("< {} >", app.visual.label()), false),
        SettingId::VisualTabs => {
            let total = crate::app::Visual::ALL
                .into_iter()
                .filter(|&v| v != crate::app::Visual::Vfd || app.vfd_available())
                .count();
            let shown = app.enabled_visuals().len();
            (label, format!("{shown}/{total} enabled [Enter]"), false)
        }
        SettingId::VisualCycle => (label, format!("< {} >", app.visual_cycle.label()), false),
        SettingId::VisualCycleOrder => (
            label,
            format!("< {} >", app.visual_cycle_order.label()),
            false,
        ),
        SettingId::DashPane0 => (label, format!("< {} >", app.dash_panes[0].label()), false),
        SettingId::DashPane1 => (label, format!("< {} >", app.dash_panes[1].label()), false),
        SettingId::DashPane2 => (label, format!("< {} >", app.dash_panes[2].label()), false),
        SettingId::DashPane3 => (label, format!("< {} >", app.dash_panes[3].label()), false),
        SettingId::Graphics => (label, format!("< {} >", app.graphics.label()), false),
        SettingId::GraphicsQuality => (
            label,
            format!("< {} >", app.graphics_quality.label()),
            false,
        ),
        SettingId::About => (label, "[Open]".to_owned(), false),
        SettingId::ClearTrackOverride => (label, "[Clear]".to_owned(), false),
        SettingId::ResetDefaults => (label, "[Reset]".to_owned(), false),
    }
}

fn dash_pane_options(
    current: crate::persistence::DashPane,
    slot: usize,
) -> Vec<(String, bool, bool)> {
    let default = crate::persistence::DashPane::DEFAULT_LAYOUT[slot];
    crate::persistence::DashPane::ALL
        .into_iter()
        .map(|p| (p.label().to_owned(), current == p, p == default))
        .collect()
}

pub fn enum_options(app: &App, id: SettingId) -> Option<Vec<(String, bool, bool)>> {
    // Returns (label, is_current, is_default)
    use modtrak_audio_core::{
        AmigaFilterMode, InterpolationMode, LedFilterMode, LoopEndPolicy, MidiLoopPolicy,
        TimingMode,
    };
    let opts = match id {
        SettingId::Theme => vec![
            (
                Theme::Classic.label().to_owned(),
                app.custom_theme.is_none() && app.theme == Theme::Classic,
                true,
            ),
            (
                Theme::RetroWave.label().to_owned(),
                app.custom_theme.is_none() && app.theme == Theme::RetroWave,
                false,
            ),
            (
                Theme::Vaporwave.label().to_owned(),
                app.custom_theme.is_none() && app.theme == Theme::Vaporwave,
                false,
            ),
            (
                Theme::Cyberpunk.label().to_owned(),
                app.custom_theme.is_none() && app.theme == Theme::Cyberpunk,
                false,
            ),
            (
                Theme::VfdPhosphor.label().to_owned(),
                app.custom_theme.is_none() && app.theme == Theme::VfdPhosphor,
                false,
            ),
        ],
        SettingId::UiDensity => [UiDensity::Compact, UiDensity::Normal, UiDensity::Relaxed]
            .into_iter()
            .map(|d| {
                (
                    d.label().to_owned(),
                    app.ui_density == d,
                    d == UiDensity::Normal,
                )
            })
            .collect(),
        SettingId::TransportSize => [
            TransportSize::Auto,
            TransportSize::Compact,
            TransportSize::Standard,
        ]
        .into_iter()
        .map(|s| {
            (
                s.label().to_owned(),
                app.transport_size == s,
                s == TransportSize::Auto,
            )
        })
        .collect(),
        SettingId::DeckPanel => [
            DeckPanelPolicy::KeyHints,
            DeckPanelPolicy::Auto,
            DeckPanelPolicy::MiniVisualizer,
            DeckPanelPolicy::Telemetry,
            DeckPanelPolicy::Off,
        ]
        .into_iter()
        .map(|p| {
            (
                p.label().to_owned(),
                app.deck_panel_policy == p,
                p == DeckPanelPolicy::KeyHints,
            )
        })
        .collect(),
        SettingId::DeckScope => DeckScopeMode::ALL
            .into_iter()
            .map(|m| {
                (
                    m.label().to_owned(),
                    app.deck_scope_mode == m,
                    m == DeckScopeMode::XyScope,
                )
            })
            .collect(),
        SettingId::VisualMode => app
            .enabled_visuals()
            .into_iter()
            .map(|v| {
                (
                    v.label().to_owned(),
                    app.visual == v,
                    v == crate::app::Visual::Scope,
                )
            })
            .collect(),
        SettingId::VisualTabs => crate::app::Visual::ALL
            .into_iter()
            .filter(|&v| v != crate::app::Visual::Vfd || app.vfd_available())
            .map(|v| (v.label().to_owned(), app.is_visual_enabled(v), false))
            .collect(),
        SettingId::VisualCycle => crate::persistence::VisualCycle::ALL
            .into_iter()
            .map(|c| {
                (
                    c.label().to_owned(),
                    app.visual_cycle == c,
                    c == crate::persistence::VisualCycle::Off,
                )
            })
            .collect(),
        SettingId::VisualCycleOrder => crate::persistence::VisualCycleOrder::ALL
            .into_iter()
            .map(|o| {
                (
                    o.label().to_owned(),
                    app.visual_cycle_order == o,
                    o == crate::persistence::VisualCycleOrder::Sequential,
                )
            })
            .collect(),
        SettingId::DashPane0 => dash_pane_options(app.dash_panes[0], 0),
        SettingId::DashPane1 => dash_pane_options(app.dash_panes[1], 1),
        SettingId::DashPane2 => dash_pane_options(app.dash_panes[2], 2),
        SettingId::DashPane3 => dash_pane_options(app.dash_panes[3], 3),
        SettingId::Graphics => [
            GraphicsProtocol::Auto,
            GraphicsProtocol::Kitty,
            GraphicsProtocol::Sixel,
            GraphicsProtocol::ITerm2,
            GraphicsProtocol::Off,
        ]
        .into_iter()
        .map(|g| {
            (
                g.label().to_owned(),
                app.graphics == g,
                g == GraphicsProtocol::Auto,
            )
        })
        .collect(),
        SettingId::GraphicsQuality => [
            GraphicsQuality::Native,
            GraphicsQuality::Balanced,
            GraphicsQuality::Performance,
        ]
        .into_iter()
        .map(|q| {
            (
                q.label().to_owned(),
                app.graphics_quality == q,
                q == GraphicsQuality::Native,
            )
        })
        .collect(),
        SettingId::StartupTab => [
            StartupTabChoice::Library,
            StartupTabChoice::Visualizer,
            StartupTabChoice::Timeline,
        ]
        .into_iter()
        .map(|t| {
            (
                t.label().to_owned(),
                app.startup_tab == t,
                t == StartupTabChoice::Library,
            )
        })
        .collect(),
        SettingId::KeymapMode => [KeymapMode::Vim, KeymapMode::Normal]
            .into_iter()
            .map(|k| {
                (
                    k.label().to_owned(),
                    app.keymap_mode == k,
                    k == KeymapMode::Vim,
                )
            })
            .collect(),
        SettingId::BufferFrames => [
            (None, "Auto (1024)", true),
            (Some(512), "512 (~11 ms)", false),
            (Some(1024), "1024 (~21 ms)", false),
            (Some(2048), "2048 (~43 ms)", false),
            (Some(4096), "4096 (~85 ms)", false),
        ]
        .into_iter()
        .map(|(v, lbl, def)| (lbl.to_owned(), app.buffer_frames == v, def))
        .collect(),
        SettingId::TrackerEngine => crate::audio::registry::available_tracker_engines()
            .iter()
            .map(|&e| {
                (
                    e.label().to_owned(),
                    app.tracker_engine == e,
                    e == modtrak_audio_core::TrackerEngineChoice::default(),
                )
            })
            .collect(),
        SettingId::Interpolation => [
            InterpolationMode::Auto,
            InterpolationMode::None,
            InterpolationMode::Linear,
            InterpolationMode::Cubic,
            InterpolationMode::Sinc8,
        ]
        .into_iter()
        .map(|m| {
            (
                m.label().to_owned(),
                app.tracker_dsp.interpolation == m,
                m == InterpolationMode::Auto,
            )
        })
        .collect(),
        SettingId::StereoSeparation => [
            (0_u16, "0% — Mono"),
            (50_u16, "50% — Soft Amiga"),
            (100_u16, "100% — Standard"),
            (150_u16, "150% — Wide"),
            (200_u16, "200% — Hard Amiga (LRRL)"),
        ]
        .into_iter()
        .map(|(val, name)| {
            (
                name.to_owned(),
                app.tracker_dsp.stereo_separation == val,
                val == 100,
            )
        })
        .collect(),
        SettingId::DitherMode => modtrak_audio_core::DitherMode::ALL
            .into_iter()
            .map(|m| {
                (
                    m.label().to_owned(),
                    app.tracker_dsp.dither == m,
                    m == modtrak_audio_core::DitherMode::Auto,
                )
            })
            .collect(),
        SettingId::MasterBs2b => modtrak_audio_core::Bs2bPreset::ALL
            .into_iter()
            .map(|m| {
                (
                    m.label().to_owned(),
                    app.master_dsp.bs2b == m,
                    m == modtrak_audio_core::Bs2bPreset::Off,
                )
            })
            .collect(),
        SettingId::MasterColorProfile => modtrak_audio_core::ColorProfile::ALL
            .into_iter()
            .map(|m| {
                (
                    m.label().to_owned(),
                    app.master_dsp.color_profile == m,
                    m == modtrak_audio_core::ColorProfile::Off,
                )
            })
            .collect(),
        SettingId::SidClock => modtrak_audio_core::ChipClockOverride::ALL
            .into_iter()
            .map(|m| {
                (
                    m.label().to_owned(),
                    app.chip_dsp.sid_clock == m,
                    m == modtrak_audio_core::ChipClockOverride::Auto,
                )
            })
            .collect(),
        SettingId::AmigaFilter => [
            AmigaFilterMode::Auto,
            AmigaFilterMode::Off,
            AmigaFilterMode::A500,
            AmigaFilterMode::A1200,
            AmigaFilterMode::Unfiltered,
        ]
        .into_iter()
        .map(|m| {
            (
                m.label().to_owned(),
                app.tracker_dsp.amiga_filter == m,
                m == AmigaFilterMode::Auto,
            )
        })
        .collect(),
        SettingId::LedFilter => [LedFilterMode::Auto, LedFilterMode::On, LedFilterMode::Off]
            .into_iter()
            .map(|m| {
                (
                    m.label().to_owned(),
                    app.tracker_dsp.led_filter == m,
                    m == LedFilterMode::Auto,
                )
            })
            .collect(),
        SettingId::TimingMode => [
            TimingMode::Auto,
            TimingMode::PalCia,
            TimingMode::PalVblank,
            TimingMode::NtscCia,
            TimingMode::NtscVblank,
        ]
        .into_iter()
        .map(|m| {
            (
                m.label().to_owned(),
                app.tracker_dsp.timing == m,
                m == TimingMode::Auto,
            )
        })
        .collect(),
        SettingId::LoopPolicy => [
            LoopEndPolicy::Stop,
            LoopEndPolicy::LoopOnceFade,
            LoopEndPolicy::LoopForever,
        ]
        .into_iter()
        .map(|m| {
            (
                m.label().to_owned(),
                app.tracker_dsp.loop_policy == m,
                m == LoopEndPolicy::Stop,
            )
        })
        .collect(),
        SettingId::MidiLoopPolicy => [
            MidiLoopPolicy::Off,
            MidiLoopPolicy::LoopTwiceFade,
            MidiLoopPolicy::Infinite,
        ]
        .into_iter()
        .map(|m| {
            (
                m.label().to_owned(),
                app.midi_loop_policy == m,
                m == MidiLoopPolicy::LoopTwiceFade,
            )
        })
        .collect(),
        SettingId::MidiEngine => crate::audio::registry::available_midi_engines()
            .iter()
            .map(|&e| {
                (
                    e.label().to_owned(),
                    app.midi_engine == e,
                    e == MidiEngineChoice::Auto,
                )
            })
            .collect(),
        SettingId::SidSilenceTimeout => [
            (None, "Off", true),
            (Some(5), "5s", false),
            (Some(10), "10s", false),
            (Some(15), "15s", false),
            (Some(30), "30s", false),
        ]
        .into_iter()
        .map(|(v, lbl, def)| (lbl.to_owned(), app.sid_silence_timeout_secs == v, def))
        .collect(),
        SettingId::Repeat => [
            (crate::queue::Repeat::Off, "Off", true),
            (crate::queue::Repeat::One, "One", false),
            (crate::queue::Repeat::All, "All", false),
        ]
        .into_iter()
        .map(|(v, lbl, def)| (lbl.to_owned(), app.queue.repeat() == v, def))
        .collect(),
        SettingId::SleepTimer => {
            use crate::app::timer::TimerPreset;
            [
                TimerPreset::Off,
                TimerPreset::Minutes15,
                TimerPreset::Minutes25,
                TimerPreset::Minutes45,
                TimerPreset::Minutes60,
                TimerPreset::EndOfTrack,
                TimerPreset::FocusCycle,
            ]
            .into_iter()
            .map(|p| {
                (
                    p.label().to_owned(),
                    app.sleep_timer.preset == p,
                    p == TimerPreset::Off,
                )
            })
            .collect()
        }
        SettingId::OutputDevice => {
            let saved_missing = app
                .output_device
                .as_deref()
                .is_some_and(|name| !app.available_devices.iter().any(|d| d == name));
            let mut list = Vec::with_capacity(app.available_devices.len() + 1);
            list.push((
                "System Default".to_owned(),
                app.output_device.is_none() || saved_missing,
                true,
            ));
            for dev in &app.available_devices {
                list.push((
                    safe_text(dev).into_owned(),
                    app.output_device.as_deref() == Some(dev.as_str()),
                    false,
                ));
            }
            list
        }
        SettingId::MidiOutPort => {
            let mut list = Vec::with_capacity(app.midi_out_ports.len() + 1);
            list.push((
                "First Available".to_owned(),
                app.midi_out_port.is_none(),
                true,
            ));
            for port in &app.midi_out_ports {
                list.push((
                    safe_text(port).into_owned(),
                    app.midi_out_port.as_deref() == Some(port.as_str()),
                    false,
                ));
            }
            list
        }
        SettingId::MidiInPort => {
            let mut list = Vec::with_capacity(app.midi_in_ports.len() + 1);
            list.push(("Disabled".to_owned(), app.midi_in_port.is_none(), true));
            for port in &app.midi_in_ports {
                list.push((
                    safe_text(port).into_owned(),
                    app.midi_in_port.as_deref() == Some(port.as_str()),
                    false,
                ));
            }
            list
        }
        SettingId::OplBank => {
            let count = crate::audio::registry::opl_bank_count();
            (0..count)
                .map(|i| {
                    let name = crate::audio::registry::opl_bank_name(i).unwrap_or("OPL3 Bank");
                    (format!("{i}: {name}"), app.opl_bank == i, i == 0)
                })
                .collect()
        }
        _ => return None,
    };
    Some(opts)
}

pub(in crate::ui) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    chassis: Option<ChassisLayout>,
    app: &App,
    windowed: bool,
    left_bottom: Option<(&str, Color)>,
) -> (Option<ListHit>, Option<FilterBarHit>, Option<SettingsHit>) {
    if area.width == 0 || area.height == 0 {
        return (None, None, None);
    }

    let query = app.settings_ui.query.as_str();
    let category = app.settings_ui.category;

    let sep = if app.ascii_mode { " > " } else { " › " };
    let body_title = if !query.is_empty() {
        format!("Settings{sep}Filter")
    } else {
        format!("Settings{sep}{}", category.label())
    };

    let hints = if app.settings_ui.filter_active {
        SETTINGS_FILTER_HINTS
    } else if !query.is_empty() {
        SETTINGS_FILTERED_HINTS
    } else if app.settings_ui.focus == SettingsFocus::Categories {
        SETTINGS_RAIL_HINTS
    } else {
        SETTINGS_HINTS
    };

    let inner = render_panel_frame(
        frame,
        area,
        chassis,
        app.ascii_mode,
        windowed,
        &PanelChrome {
            chassis_title: "Settings",
            top_left: &body_title,
            top_right: None,
            left_bottom,
            center_bottom: None,
            frozen: app.visual_state.frozen,
            focused: true,
            density: app.ui_density,
            hints,
        },
    );

    let inner = crate::ui::density_inner(inner, app.ui_density);
    if inner.width == 0 || inner.height == 0 {
        return (None, None, None);
    }

    let visible = visible_rows_for_app(app);
    let total_items = SETTINGS_SPECS.len();
    let matched_items = visible
        .iter()
        .filter(|(_, row)| matches!(row, SettingsRow::Item(_)))
        .count();

    let plain = crate::ui::is_plain_color(app);
    let (filter_hit, mut body_area) = filter_bar::render_if_visible(
        frame,
        inner,
        &FilterBarSpec {
            query,
            active: app.settings_ui.filter_active,
            matched: matched_items,
            total: total_items,
            match_index: None,
            owner: FilterOwner::Settings,
            ascii: app.ascii_mode,
            plain,
            placeholder: None,
        },
        3,
    );
    if filter_hit.is_some() {
        let gap = crate::ui::density::strip_gap(app.ui_density, body_area.height);
        body_area = Rect {
            y: body_area.y + gap,
            height: body_area.height.saturating_sub(gap),
            ..body_area
        };
    }

    if app.track_override_active && body_area.height >= 2 {
        let banner_area = Rect {
            height: 1,
            ..body_area
        };
        let style = Style::default()
            .fg(ink(app, WARNING))
            .add_modifier(Modifier::BOLD);
        let dot = if app.ascii_mode { "-" } else { "·" };
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                safe_text(&format!("Track override active {dot} Shift+W to save")).into_owned(),
                style,
            ))),
            banner_area,
        );
        body_area = Rect {
            y: body_area.y + 1,
            height: body_area.height.saturating_sub(1),
            ..body_area
        };
    }

    if body_area.height == 0 {
        return (None, filter_hit, None);
    }

    let mut settings_hit = SettingsHit::default();
    let narrow = body_area.width < 76;
    let wide = body_area.width >= 116 && body_area.height >= 6;
    let show_rail = !narrow && query.is_empty();
    let narrow_categories = narrow && !app.settings_ui.drill_in && query.is_empty();
    settings_hit.narrow_drill = narrow && app.settings_ui.drill_in && query.is_empty();

    if narrow_categories {
        render_category_rail(frame, body_area, app, true, true, &mut settings_hit);
        return (None, filter_hit, Some(settings_hit));
    }

    let (rail_area, rail_div, rest_area) = if show_rail {
        let rail_w: u16 = if wide { 20 } else { 14 };
        let r_area = Rect {
            width: rail_w,
            ..body_area
        };
        let r_div = Rect {
            x: r_area.right(),
            width: 1,
            ..body_area
        };
        let rem = Rect {
            x: r_div.right(),
            width: body_area.width.saturating_sub(rail_w + 1),
            ..body_area
        };
        (Some(r_area), Some(r_div), rem)
    } else {
        (None, None, body_area)
    };

    if let (Some(r_area), Some(r_div)) = (rail_area, rail_div) {
        render_category_rail(
            frame,
            r_area,
            app,
            app.settings_ui.focus == SettingsFocus::Categories,
            wide,
            &mut settings_hit,
        );
        let vbar = if app.ascii_mode { "|" } else { "│" };
        let lines: Vec<Line<'static>> = (0..r_div.height).map(|_| Line::from(vbar)).collect();
        frame.render_widget(
            Paragraph::new(lines).style(Style::default().fg(ink(app, DIVIDER))),
            r_div,
        );
    }

    let show_inline_desc = rest_area.width >= 76;
    let (table_area, footer_area) = if show_inline_desc {
        let pad_x = u16::from(show_rail);
        (
            Rect {
                x: rest_area.x.saturating_add(pad_x),
                width: rest_area.width.saturating_sub(pad_x),
                ..rest_area
            },
            Rect::default(),
        )
    } else {
        let footer_h: u16 = if rest_area.height >= 10 {
            3
        } else if rest_area.height >= 6 {
            2
        } else {
            0
        };
        let c_area = Rect {
            height: rest_area.height.saturating_sub(footer_h),
            ..rest_area
        };
        let f_area = Rect {
            y: c_area.bottom(),
            height: footer_h,
            ..rest_area
        };
        (c_area, f_area)
    };

    if visible.is_empty() {
        let msg = filter_bar::no_matches_message(query, table_area.width, app.ascii_mode);
        crate::ui::chrome::render_centered_message(
            frame,
            table_area,
            &msg,
            app.ascii_mode,
            Style::default().fg(ink(app, MUTED)),
        );
        app.settings_ui.page_size.set(1);
        let empty_hit = ListHit {
            area: table_area,
            rows_area: table_area,
            offset: 0,
            len: 0,
        };
        settings_hit.list = Some(empty_hit);
        return (Some(empty_hit), filter_hit, Some(settings_hit));
    }

    let items_focused = app.settings_ui.focus == SettingsFocus::Items || !show_rail;
    let selected_canon = if visible
        .iter()
        .any(|(idx, row)| *idx == app.settings_ui.selected && matches!(row, SettingsRow::Item(_)))
    {
        app.settings_ui.selected
    } else {
        visible
            .iter()
            .find_map(|(idx, row)| matches!(row, SettingsRow::Item(_)).then_some(*idx))
            .unwrap_or(0)
    };
    let selected_id = setting_at_row(selected_canon);
    let selected_pos = visible
        .iter()
        .position(|(canon_idx, _)| *canon_idx == selected_canon)
        .unwrap_or(0);

    let highlight_style = if plain {
        Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
    } else {
        Style::default()
            .fg(ink(app, WARNING))
            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
    };

    let max_label_w = table_area.width.saturating_sub(22).clamp(16, 26);
    let val_w: u16 = if show_inline_desc {
        let longest_val = visible
            .iter()
            .filter_map(|(_, entry)| match entry {
                SettingsRow::Item(id) => Some(display_width(&label_and_value(app, *id).1)),
                _ => None,
            })
            .max()
            .unwrap_or(18);
        let max_val = usize::from(table_area.width)
            .saturating_sub(usize::from(max_label_w) + 2 + 6 + 24)
            .clamp(18, 40);
        u16::try_from(longest_val.clamp(18, max_val)).unwrap_or(22)
    } else {
        14
    };
    let desc_budget = usize::from(table_area.width)
        .saturating_sub(usize::from(max_label_w) + usize::from(val_w) + 2 + 6 + 2);

    let rows: Vec<Row<'static>> = visible
        .iter()
        .map(|(canon_idx, entry)| match entry {
            SettingsRow::Spacer => {
                let mut cells = vec![Cell::from(""), Cell::from(""), Cell::from("")];
                if show_inline_desc {
                    cells.push(Cell::from(""));
                }
                Row::new(cells)
            }
            SettingsRow::Section(title) => {
                let heading = if app.ascii_mode {
                    format!("-- {title} --")
                } else {
                    title.clone()
                };
                let mut cells = vec![
                    Cell::from(""),
                    Cell::from(heading).style(
                        Style::default()
                            .fg(ink(app, INFO))
                            .add_modifier(Modifier::BOLD),
                    ),
                    Cell::from(""),
                ];
                if show_inline_desc {
                    cells.push(Cell::from(""));
                }
                Row::new(cells)
            }
            SettingsRow::Item(id) => {
                let is_sel = *canon_idx == selected_canon;
                let (label, value, is_on_toggle) = label_and_value(app, *id);
                let mark = match (is_sel, items_focused, plain, app.ascii_mode) {
                    (true, true, true, _) | (true, true, false, true) => "> ",
                    (true, true, false, false) => "│ ",
                    (true, false, _, true) => "* ",
                    (true, false, _, false) => "· ",
                    (false, _, _, _) => "  ",
                };
                let mark_color = if is_sel && items_focused {
                    FOCUS
                } else if is_sel {
                    MUTED
                } else {
                    DIVIDER
                };
                let label_style = if is_sel && items_focused {
                    if plain {
                        Style::default()
                            .fg(ink(app, FOCUS))
                            .add_modifier(Modifier::REVERSED | Modifier::BOLD)
                    } else {
                        Style::default()
                            .fg(ink(app, FOCUS))
                            .add_modifier(Modifier::BOLD)
                    }
                } else if is_sel {
                    Style::default()
                        .fg(ink(app, TEXT))
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(ink(app, TEXT))
                };
                let label_cell = if query.is_empty() {
                    Cell::from(label).style(label_style)
                } else {
                    Cell::from(filter_bar::highlight_matches(
                        label,
                        query,
                        label_style,
                        highlight_style,
                    ))
                };
                let val_color = if is_sel && items_focused {
                    FOCUS
                } else if is_on_toggle {
                    PLAYING
                } else {
                    TEXT
                };
                let mut cells = vec![
                    Cell::from(mark).style(Style::default().fg(ink(app, mark_color))),
                    label_cell,
                    Cell::from(value).style(Style::default().fg(ink(app, val_color)).add_modifier(
                        if is_sel && items_focused {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        },
                    )),
                ];
                if show_inline_desc {
                    let (desc, shortcut) = setting_description(*id);
                    let dot = if app.ascii_mode { " | " } else { " · " };
                    let mut text = if let Some(k) = shortcut {
                        format!("{desc} [{k}]")
                    } else {
                        desc.to_owned()
                    };
                    if is_sel && let Some(note) = setting_value_note(app, *id) {
                        text.push_str(dot);
                        text.push_str(&note);
                    }
                    let clipped = clip_ellipsis(&text, desc_budget.max(12), app.ascii_mode);
                    let desc_color = if is_sel && items_focused { TEXT } else { MUTED };
                    cells.push(
                        Cell::from(clipped.into_owned())
                            .style(Style::default().fg(ink(app, desc_color))),
                    );
                }
                Row::new(cells)
            }
        })
        .collect();

    let body_rows = usize::from(table_area.height);
    app.settings_ui.page_size.set(body_rows.max(1));
    let offset = scroll::compute_offset_with(
        app.settings_ui.scroll_offset.get(),
        selected_pos,
        visible.len(),
        body_rows,
        false,
        app.scrolloff,
    );
    app.settings_ui.scroll_offset.set(offset);

    let widths: Vec<Constraint> = if show_inline_desc {
        vec![
            Constraint::Length(2),
            Constraint::Length(max_label_w),
            Constraint::Length(val_w),
            Constraint::Min(20),
        ]
    } else {
        vec![
            Constraint::Length(2),
            Constraint::Length(max_label_w),
            Constraint::Min(14),
        ]
    };
    let table = Table::new(rows, widths).column_spacing(2);
    let mut state = TableState::default()
        .with_selected(Some(selected_pos))
        .with_offset(offset);
    let render_area = scroll::content_area(table_area, visible.len(), body_rows);
    frame.render_stateful_widget(table, render_area, &mut state);
    scroll::render_scrollbar(
        frame,
        table_area,
        visible.len(),
        body_rows,
        state.offset(),
        app.ascii_mode,
    );

    if footer_area.height >= 2
        && let Some(id) = selected_id
    {
        render_description_footer(frame, app, footer_area, id);
    }

    let list_hit = ListHit {
        area: table_area,
        rows_area: table_area,
        offset: state.offset(),
        len: visible.len(),
    };
    settings_hit.list = Some(list_hit);
    (Some(list_hit), filter_hit, Some(settings_hit))
}

fn render_category_rail(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    focused: bool,
    full_labels: bool,
    hit: &mut SettingsHit,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    hit.categories_area = Some(area);
    let plain = crate::ui::is_plain_color(app);
    let mut y = area.y;
    let max_y = area.bottom();

    if area.height >= 8 {
        let header = "Categories";
        let clipped = clip_ellipsis(
            header,
            usize::from(area.width.saturating_sub(1)),
            app.ascii_mode,
        );
        frame.buffer_mut().set_stringn(
            area.x + u16::from(area.width > 1),
            y,
            &clipped,
            usize::from(area.width),
            Style::default()
                .fg(ink(app, MUTED))
                .add_modifier(Modifier::BOLD),
        );
        y += 1;
        if y < max_y {
            let rule_ch = if app.ascii_mode { "-" } else { "─" };
            let rule = rule_ch.repeat(usize::from(area.width.saturating_sub(1)));
            frame.buffer_mut().set_stringn(
                area.x,
                y,
                &rule,
                usize::from(area.width),
                Style::default().fg(ink(app, DIVIDER)),
            );
            y += 1;
        }
    }

    for &cat in &SettingsCategory::ALL {
        if y >= max_y {
            break;
        }
        let is_active = app.settings_ui.category == cat;
        let mark = match (is_active, focused, plain, app.ascii_mode) {
            (true, true, true, _) | (true, true, false, true) => "> ",
            (true, true, false, false) => "│ ",
            (true, false, _, true) => "* ",
            (true, false, _, false) => "· ",
            (false, _, _, _) => "  ",
        };
        let label = if full_labels {
            cat.label()
        } else {
            cat.short_label()
        };
        let avail = usize::from(area.width.saturating_sub(2));
        let clipped = clip_ellipsis(label, avail, app.ascii_mode);
        let text = format!("{mark}{clipped}");
        let style = if is_active && focused {
            if plain {
                Style::default()
                    .fg(ink(app, FOCUS))
                    .add_modifier(Modifier::REVERSED | Modifier::BOLD)
            } else {
                Style::default()
                    .fg(ink(app, FOCUS))
                    .add_modifier(Modifier::BOLD)
            }
        } else if is_active {
            Style::default()
                .fg(ink(app, TEXT))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(ink(app, MUTED))
        };
        frame
            .buffer_mut()
            .set_stringn(area.x, y, &text, usize::from(area.width), style);
        hit.categories.push((
            Rect {
                x: area.x,
                y,
                width: area.width,
                height: 1,
            },
            cat,
        ));
        y += 1;
    }
}

fn render_description_footer(frame: &mut Frame<'_>, app: &App, area: Rect, id: SettingId) {
    let chunks = if area.height >= 3 {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Length(1),
                Constraint::Length(1),
            ])
            .split(area)
    } else {
        Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(1), Constraint::Length(1)])
            .split(area)
    };

    let (desc_rect, status_rect) = if area.height >= 3 {
        let rule_ch = if app.ascii_mode { "-" } else { "─" };
        let rule = rule_ch.repeat(usize::from(chunks[0].width));
        frame.render_widget(
            Paragraph::new(rule).style(Style::default().fg(ink(app, DIVIDER))),
            chunks[0],
        );
        (chunks[1], chunks[2])
    } else {
        (chunks[0], chunks[1])
    };

    let (desc, shortcut) = setting_description(id);
    let width = usize::from(desc_rect.width);
    let mut desc_spans = Vec::new();
    if let Some(key_hint) = shortcut {
        let badge = format!(" [{key_hint}]");
        let bw = display_width(&badge);
        let main_desc = clip_ellipsis(desc, width.saturating_sub(bw), app.ascii_mode);
        desc_spans.push(Span::styled(main_desc, Style::default().fg(ink(app, TEXT))));
        desc_spans.push(Span::styled(badge, Style::default().fg(ink(app, INFO))));
    } else {
        desc_spans.push(Span::styled(
            clip_ellipsis(desc, width, app.ascii_mode),
            Style::default().fg(ink(app, TEXT)),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(desc_spans)), desc_rect);

    let sep = if app.ascii_mode { "-" } else { "·" };
    let (status_text, status_color) = match id {
        SettingId::Soundfont => match &app.bank {
            Some(path) => {
                let prefix = "Path: ";
                let max_path = usize::from(status_rect.width).saturating_sub(prefix.len());
                let raw_path = path.to_string_lossy();
                let clipped = safe_tail_clip(&raw_path, max_path, app.ascii_mode);
                (format!("{prefix}{clipped}"), TEXT)
            }
            None => setting_value_note(app, id).map_or((String::new(), MUTED), |n| (n, INFO)),
        },
        SettingId::ResetDefaults => (
            if app.settings_ui.prev_settings.is_some() {
                format!("Enter resets all {sep} u restores previous settings")
            } else {
                "Undoable with u".to_owned()
            },
            MUTED,
        ),
        _ => setting_value_note(app, id).map_or((String::new(), MUTED), |n| (n, INFO)),
    };
    frame.render_widget(
        Paragraph::new(clip_ellipsis(
            &status_text,
            usize::from(status_rect.width),
            app.ascii_mode,
        ))
        .style(Style::default().fg(ink(app, status_color))),
        status_rect,
    );
}
