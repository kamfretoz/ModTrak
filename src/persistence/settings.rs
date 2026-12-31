use super::{Error, path::NativePath};
use crate::{
    EntryId,
    audio::registry,
    queue::{Availability, Queue, Repeat},
};
use modtrak_audio_core::{MidiEngineChoice, TrackerEngineChoice};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RepeatChoice {
    #[default]
    Off,
    One,
    All,
}
impl From<Repeat> for RepeatChoice {
    fn from(value: Repeat) -> Self {
        match value {
            Repeat::Off => Self::Off,
            Repeat::One => Self::One,
            Repeat::All => Self::All,
        }
    }
}
impl From<RepeatChoice> for Repeat {
    fn from(value: RepeatChoice) -> Self {
        match value {
            RepeatChoice::Off => Self::Off,
            RepeatChoice::One => Self::One,
            RepeatChoice::All => Self::All,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeckCenterChoice {
    #[default]
    Spectrum,
    Instruments,
    PianoRoll,
    Clock,
    Off,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TrackerLayoutChoice {
    Compact,
    #[default]
    Standard,
    Detailed,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeckScopeMode {
    #[default]
    XyScope,
    TapeReel,
    ArcVu,
    CrtScope,
    RadialSpectrum,
    Vinyl,
    PolarWave,
    PhaseRadar,
    BeatRipples,
    RadarSweep,
    ChromaWheel,
}

impl DeckScopeMode {
    pub const ALL: [Self; 11] = [
        Self::XyScope,
        Self::TapeReel,
        Self::ArcVu,
        Self::CrtScope,
        Self::RadialSpectrum,
        Self::Vinyl,
        Self::PolarWave,
        Self::PhaseRadar,
        Self::BeatRipples,
        Self::RadarSweep,
        Self::ChromaWheel,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::XyScope => "XY Scope",
            Self::TapeReel => "Tape Reel",
            Self::ArcVu => "Arc VU",
            Self::CrtScope => "CRT Scope",
            Self::RadialSpectrum => "Radial EQ",
            Self::Vinyl => "Vinyl",
            Self::PolarWave => "Polar Wave",
            Self::PhaseRadar => "Phase Radar",
            Self::BeatRipples => "Beat Ripples",
            Self::RadarSweep => "Radar Sweep",
            Self::ChromaWheel => "Chroma Wheel",
        }
    }

    pub fn step(self, forward: bool) -> Self {
        let n = Self::ALL.len();
        let at = Self::ALL.iter().position(|m| *m == self).unwrap_or(0);
        Self::ALL[(at + if forward { 1 } else { n - 1 }) % n]
    }

    pub fn next(self) -> Self {
        self.step(true)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DeckPanelPolicy {
    #[default]
    KeyHints,
    Auto,
    MiniVisualizer,
    Telemetry,
    Off,
}

impl DeckPanelPolicy {
    const CYCLE: [Self; 5] = [
        Self::KeyHints,
        Self::Auto,
        Self::MiniVisualizer,
        Self::Telemetry,
        Self::Off,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::KeyHints => "Key Hints",
            Self::Auto => "Auto",
            Self::MiniVisualizer => "Visualizer",
            Self::Telemetry => "Telemetry",
            Self::Off => "Off",
        }
    }

    pub fn step(self, forward: bool) -> Self {
        let n = Self::CYCLE.len();
        let at = Self::CYCLE.iter().position(|p| *p == self).unwrap_or(0);
        Self::CYCLE[(at + if forward { 1 } else { n - 1 }) % n]
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VisualChoice {
    Vfd,
    #[default]
    #[serde(alias = "multi-scope")]
    Scope,
    Spectrum,
    OctaveRta,
    Spectrogram,
    Levels,
    Goniometer,
    #[serde(rename = "pitch-roll", alias = "note-dots")]
    NoteDots,
    Keyboard,
    Chromagram,
    AnalogVu,
    Demoscene,
    Dash,
}
impl From<crate::app::Visual> for VisualChoice {
    fn from(value: crate::app::Visual) -> Self {
        match value {
            crate::app::Visual::Vfd => Self::Vfd,
            crate::app::Visual::Scope => Self::Scope,
            crate::app::Visual::Spectrum => Self::Spectrum,
            crate::app::Visual::OctaveRta => Self::OctaveRta,
            crate::app::Visual::Spectrogram => Self::Spectrogram,
            crate::app::Visual::Levels => Self::Levels,
            crate::app::Visual::Goniometer => Self::Goniometer,
            crate::app::Visual::NoteDots => Self::NoteDots,
            crate::app::Visual::Keyboard => Self::Keyboard,
            crate::app::Visual::Chromagram => Self::Chromagram,
            crate::app::Visual::AnalogVu => Self::AnalogVu,
            crate::app::Visual::Demoscene => Self::Demoscene,
            crate::app::Visual::Dash => Self::Dash,
        }
    }
}
impl From<VisualChoice> for crate::app::Visual {
    fn from(value: VisualChoice) -> Self {
        match value {
            VisualChoice::Vfd => Self::Vfd,
            VisualChoice::Scope => Self::Scope,
            VisualChoice::Spectrum => Self::Spectrum,
            VisualChoice::OctaveRta => Self::OctaveRta,
            VisualChoice::Spectrogram => Self::Spectrogram,
            VisualChoice::Levels => Self::Levels,
            VisualChoice::Goniometer => Self::Goniometer,
            VisualChoice::NoteDots => Self::NoteDots,
            VisualChoice::Keyboard => Self::Keyboard,
            VisualChoice::Chromagram => Self::Chromagram,
            VisualChoice::AnalogVu => Self::AnalogVu,
            VisualChoice::Demoscene => Self::Demoscene,
            VisualChoice::Dash => Self::Dash,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VisualCycle {
    #[default]
    Off,
    #[serde(rename = "15s")]
    Sec15,
    #[serde(rename = "30s")]
    Sec30,
    #[serde(rename = "60s")]
    Sec60,
    #[serde(rename = "2m")]
    Min2,
    PerTrack,
}

impl VisualCycle {
    pub const ALL: [Self; 6] = [
        Self::Off,
        Self::Sec15,
        Self::Sec30,
        Self::Sec60,
        Self::Min2,
        Self::PerTrack,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Sec15 => "15s",
            Self::Sec30 => "30s",
            Self::Sec60 => "60s",
            Self::Min2 => "2m",
            Self::PerTrack => "Per track",
        }
    }

    pub const fn interval(self) -> Option<std::time::Duration> {
        match self {
            Self::Sec15 => Some(std::time::Duration::from_secs(15)),
            Self::Sec30 => Some(std::time::Duration::from_secs(30)),
            Self::Sec60 => Some(std::time::Duration::from_secs(60)),
            Self::Min2 => Some(std::time::Duration::from_secs(120)),
            Self::Off | Self::PerTrack => None,
        }
    }

    pub fn step(self, forward: bool) -> Self {
        let n = Self::ALL.len();
        let at = Self::ALL.iter().position(|&v| v == self).unwrap_or(0);
        Self::ALL[(at + if forward { 1 } else { n - 1 }) % n]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DashPane {
    Scope,
    Spectrum,
    OctaveRta,
    Spectrogram,
    Levels,
    Goniometer,
    PitchRoll,
}

impl DashPane {
    pub const ALL: [Self; 7] = [
        Self::Scope,
        Self::Spectrum,
        Self::OctaveRta,
        Self::Spectrogram,
        Self::Levels,
        Self::Goniometer,
        Self::PitchRoll,
    ];

    pub const DEFAULT_LAYOUT: [Self; 4] = [
        Self::Scope,
        Self::Spectrum,
        Self::Goniometer,
        Self::Spectrogram,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Scope => "Oscilloscope",
            Self::Spectrum => "Spectrum",
            Self::OctaveRta => "31-Band RTA",
            Self::Spectrogram => "Spectrogram",
            Self::Levels => "Levels",
            Self::Goniometer => "Goniometer",
            Self::PitchRoll => "Pitch Roll",
        }
    }

    pub fn step(self, forward: bool) -> Self {
        let n = Self::ALL.len();
        let at = Self::ALL.iter().position(|&v| v == self).unwrap_or(0);
        Self::ALL[(at + if forward { 1 } else { n - 1 }) % n]
    }
}

fn default_dash_panes() -> [DashPane; 4] {
    DashPane::DEFAULT_LAYOUT
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VisualCycleOrder {
    #[default]
    Sequential,
    Random,
}

impl VisualCycleOrder {
    pub const ALL: [Self; 2] = [Self::Sequential, Self::Random];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Sequential => "Sequential",
            Self::Random => "Random",
        }
    }

    pub const fn toggle(self) -> Self {
        match self {
            Self::Sequential => Self::Random,
            Self::Random => Self::Sequential,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GraphicsProtocol {
    #[default]
    Auto,
    Kitty,
    Sixel,
    #[serde(rename = "iterm2")]
    ITerm2,
    Off,
}

impl GraphicsProtocol {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Kitty => "Kitty",
            Self::Sixel => "Sixel",
            Self::ITerm2 => "iTerm2",
            Self::Off => "Off",
        }
    }

    pub const fn step(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Auto, true) | (Self::Off, false) => Self::Kitty,
            (Self::Kitty, true) | (Self::Auto, false) => Self::Sixel,
            (Self::Sixel, true) | (Self::Kitty, false) => Self::ITerm2,
            (Self::ITerm2, true) | (Self::Sixel, false) => Self::Off,
            (Self::Off, true) | (Self::ITerm2, false) => Self::Auto,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GraphicsQuality {
    #[default]
    Native,
    Balanced,
    Performance,
}

impl GraphicsQuality {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Native => "Native",
            Self::Balanced => "Balanced",
            Self::Performance => "Performance",
        }
    }

    pub const fn step(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Native, true) | (Self::Performance, false) => Self::Balanced,
            (Self::Balanced, true) | (Self::Native, false) => Self::Performance,
            (Self::Performance, true) | (Self::Balanced, false) => Self::Native,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub struct CustomPalette {
    #[serde(default)]
    pub surface: Option<ratatui::style::Color>,
    #[serde(default)]
    pub raised: Option<ratatui::style::Color>,
    #[serde(default)]
    pub text: Option<ratatui::style::Color>,
    #[serde(default)]
    pub muted: Option<ratatui::style::Color>,
    #[serde(default)]
    pub divider: Option<ratatui::style::Color>,
    #[serde(default)]
    pub focus: Option<ratatui::style::Color>,
    #[serde(default)]
    pub playing: Option<ratatui::style::Color>,
    #[serde(default)]
    pub signal_low: Option<ratatui::style::Color>,
    #[serde(default)]
    pub playing_row: Option<ratatui::style::Color>,
    #[serde(default)]
    pub warning: Option<ratatui::style::Color>,
    #[serde(default)]
    pub error: Option<ratatui::style::Color>,
    #[serde(default)]
    pub info: Option<ratatui::style::Color>,
}

impl CustomPalette {
    pub fn apply_to(
        &self,
        base: [ratatui::style::Color; 12],
    ) -> Result<[ratatui::style::Color; 12], &'static str> {
        let slots = [
            self.surface,
            self.raised,
            self.text,
            self.muted,
            self.divider,
            self.focus,
            self.playing,
            self.signal_low,
            self.playing_row,
            self.warning,
            self.error,
            self.info,
        ];
        let mut out = base;
        for (dst, opt) in out.iter_mut().zip(slots) {
            if let Some(color) = opt {
                if !matches!(color, ratatui::style::Color::Rgb(..)) {
                    return Err("custom theme colors must be #RRGGBB hex");
                }
                *dst = color;
            }
        }
        Ok(out)
    }

    pub fn validate(&self) -> Result<(), &'static str> {
        let dummy = [ratatui::style::Color::Rgb(0, 0, 0); 12];
        self.apply_to(dummy).map(|_| ())
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Theme {
    #[default]
    Classic,
    RetroWave,
    Vaporwave,
    Cyberpunk,
    VfdPhosphor,
}

impl Theme {
    pub const fn next(self) -> Self {
        match self {
            Self::Classic => Self::RetroWave,
            Self::RetroWave => Self::Vaporwave,
            Self::Vaporwave => Self::Cyberpunk,
            Self::Cyberpunk => Self::VfdPhosphor,
            Self::VfdPhosphor => Self::Classic,
        }
    }

    pub const fn step(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Classic, true) | (Self::Vaporwave, false) => Self::RetroWave,
            (Self::RetroWave, true) | (Self::Cyberpunk, false) => Self::Vaporwave,
            (Self::Vaporwave, true) | (Self::VfdPhosphor, false) => Self::Cyberpunk,
            (Self::Cyberpunk, true) | (Self::Classic, false) => Self::VfdPhosphor,
            (Self::VfdPhosphor, true) | (Self::RetroWave, false) => Self::Classic,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Classic => "Classic",
            Self::RetroWave => "RetroWave",
            Self::Vaporwave => "Vaporwave",
            Self::Cyberpunk => "Cyberpunk",
            Self::VfdPhosphor => "VFD Phosphor",
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StartupTabChoice {
    #[default]
    Library,
    Visualizer,
    Timeline,
}
impl From<StartupTabChoice> for crate::app::ActiveTab {
    fn from(value: StartupTabChoice) -> Self {
        match value {
            StartupTabChoice::Library => Self::Library,
            StartupTabChoice::Visualizer => Self::Visualizer,
            StartupTabChoice::Timeline => Self::Timeline,
        }
    }
}

impl StartupTabChoice {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Library => "Library",
            Self::Visualizer => "Visualizer",
            Self::Timeline => "Patterns",
        }
    }
    pub const fn step(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Library, true) | (Self::Timeline, false) => Self::Visualizer,
            (Self::Visualizer, true) | (Self::Library, false) => Self::Timeline,
            (Self::Timeline, true) | (Self::Visualizer, false) => Self::Library,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TransportSize {
    #[default]
    Auto,
    Compact,
    Standard,
}

impl TransportSize {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Compact => "Compact",
            Self::Standard => "Standard",
        }
    }
    pub const fn step(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Auto, true) | (Self::Standard, false) => Self::Compact,
            (Self::Compact, true) | (Self::Auto, false) => Self::Standard,
            (Self::Standard, true) | (Self::Compact, false) => Self::Auto,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum KeymapMode {
    #[default]
    Vim,
    Normal,
}

impl KeymapMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Vim => "Vim",
            Self::Normal => "Standard",
        }
    }
    pub const fn step(self) -> Self {
        match self {
            Self::Vim => Self::Normal,
            Self::Normal => Self::Vim,
        }
    }
    pub const fn is_vim(self) -> bool {
        matches!(self, Self::Vim)
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UiDensity {
    Compact,
    #[default]
    Normal,
    Relaxed,
}

impl UiDensity {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Compact => "Compact",
            Self::Normal => "Normal",
            Self::Relaxed => "Relaxed",
        }
    }
    pub const fn step(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Compact, true) | (Self::Relaxed, false) => Self::Normal,
            (Self::Normal, true) | (Self::Compact, false) => Self::Relaxed,
            (Self::Relaxed, true) | (Self::Normal, false) => Self::Compact,
        }
    }
}

const fn default_true() -> bool {
    true
}
const fn default_scrolloff() -> usize {
    3
}
const fn default_rows_per_beat() -> u8 {
    4
}
const fn default_rows_per_bar() -> u8 {
    16
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LibrarySource {
    pub path: NativePath,
    #[serde(default = "default_true")]
    pub recursive: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct FormatProfile {
    pub engine: Option<TrackerEngineChoice>,
    pub stereo_separation: Option<u16>,
    pub interpolation: Option<modtrak_audio_core::InterpolationMode>,
    pub amiga_filter: Option<modtrak_audio_core::AmigaFilterMode>,
    pub led_filter: Option<modtrak_audio_core::LedFilterMode>,
    pub timing: Option<modtrak_audio_core::TimingMode>,
    pub loop_policy: Option<modtrak_audio_core::LoopEndPolicy>,
}

impl FormatProfile {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(sep) = self.stereo_separation
            && sep > 200
        {
            return Err(format!(
                "format profile stereo_separation {sep} out of range 0..=200"
            ));
        }
        Ok(())
    }

    pub fn apply_to(&self, dsp: &mut modtrak_audio_core::TrackerDspConfig) {
        if let Some(sep) = self.stereo_separation {
            dsp.stereo_separation = sep;
        }
        if let Some(interp) = self.interpolation {
            dsp.interpolation = interp;
        }
        if let Some(amiga) = self.amiga_filter {
            dsp.amiga_filter = amiga;
        }
        if let Some(led) = self.led_filter {
            dsp.led_filter = led;
        }
        if let Some(timing) = self.timing {
            dsp.timing = timing;
        }
        if let Some(loop_policy) = self.loop_policy {
            dsp.loop_policy = loop_policy;
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TrackOverrides {
    pub tracker_engine: Option<TrackerEngineChoice>,
    pub tracker_dsp: Option<modtrak_audio_core::TrackerDspConfig>,
    pub midi_engine: Option<MidiEngineChoice>,
    pub soundfont: Option<NativePath>,
    #[serde(default)]
    pub extra_banks: Vec<NativePath>,
    pub opl_bank: Option<u16>,
    pub midi_loop_policy: Option<modtrak_audio_core::MidiLoopPolicy>,
    pub master_dsp: Option<modtrak_audio_core::MasterDspConfig>,
}

impl TrackOverrides {
    pub fn is_empty(&self) -> bool {
        self.tracker_engine.is_none()
            && self.tracker_dsp.is_none()
            && self.midi_engine.is_none()
            && self.soundfont.is_none()
            && self.opl_bank.is_none()
            && self.midi_loop_policy.is_none()
            && self.master_dsp.is_none()
    }

    pub fn to_toml(&self) -> Result<String, toml::ser::Error> {
        toml::to_string(self)
    }

    pub fn from_toml(raw: &str) -> Result<Self, toml::de::Error> {
        toml::from_str(raw)
    }
}

fn deserialize_enum_or_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de> + Default,
{
    let raw = String::deserialize(deserializer)?;
    Ok(
        T::deserialize(serde::de::value::StrDeserializer::<serde::de::value::Error>::new(&raw))
            .unwrap_or_default(),
    )
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub schema_version: u32,
    pub volume: f32,
    pub muted: bool,
    #[serde(deserialize_with = "deserialize_enum_or_default")]
    pub repeat: RepeatChoice,
    pub shuffle: bool,
    pub soundfont: Option<NativePath>,
    #[serde(default)]
    pub extra_banks: Vec<NativePath>,
    #[serde(deserialize_with = "deserialize_enum_or_default")]
    pub visual: VisualChoice,
    #[serde(default, deserialize_with = "deserialize_enum_or_default")]
    pub visual_cycle: VisualCycle,
    #[serde(default, deserialize_with = "deserialize_enum_or_default")]
    pub visual_cycle_order: VisualCycleOrder,
    #[serde(default)]
    pub hidden_visuals: Vec<VisualChoice>,
    #[serde(default = "default_dash_panes")]
    pub dash_panes: [DashPane; 4],
    #[serde(default, deserialize_with = "deserialize_enum_or_default")]
    pub theme: Theme,
    #[serde(default)]
    pub custom_theme: Option<String>,
    #[serde(default)]
    pub theme_overrides: Option<CustomPalette>,
    #[serde(default)]
    pub transparent_bg: bool,
    pub reduced_motion: bool,
    pub ascii_mode: bool,
    #[serde(default)]
    pub safe_glyphs: bool,
    #[serde(default, deserialize_with = "deserialize_enum_or_default")]
    pub graphics: GraphicsProtocol,
    #[serde(default, deserialize_with = "deserialize_enum_or_default")]
    pub graphics_quality: GraphicsQuality,
    pub last_directory: Option<NativePath>,
    #[serde(default = "default_true")]
    pub visual_deck: bool,
    #[serde(default, deserialize_with = "deserialize_enum_or_default")]
    pub deck_center_mode: DeckCenterChoice,
    #[serde(default, deserialize_with = "deserialize_enum_or_default")]
    pub deck_scope_mode: DeckScopeMode,
    #[serde(default, deserialize_with = "deserialize_enum_or_default")]
    pub tracker_layout: TrackerLayoutChoice,
    #[serde(default)]
    pub pattern_hex_rows: bool,
    #[serde(default = "default_rows_per_beat")]
    pub pattern_rows_per_beat: u8,
    #[serde(default = "default_rows_per_bar")]
    pub pattern_rows_per_bar: u8,
    #[serde(default, deserialize_with = "deserialize_enum_or_default")]
    pub deck_panel_policy: DeckPanelPolicy,
    #[serde(default)]
    pub info_panel: bool,
    #[serde(default = "default_true")]
    pub split_view: bool,
    #[serde(default)]
    pub show_hidden: bool,
    #[serde(default = "default_scrolloff")]
    pub scrolloff: usize,
    #[serde(default = "default_true")]
    pub mouse_enabled: bool,
    #[serde(default, deserialize_with = "deserialize_enum_or_default")]
    pub keymap_mode: KeymapMode,
    #[serde(default, deserialize_with = "deserialize_enum_or_default")]
    pub startup_tab: StartupTabChoice,
    #[serde(default, deserialize_with = "deserialize_enum_or_default")]
    pub transport_size: TransportSize,
    #[serde(default, deserialize_with = "deserialize_enum_or_default")]
    pub ui_density: UiDensity,
    #[serde(default)]
    pub buffer_frames: Option<u32>,
    #[serde(default)]
    pub output_device: Option<String>,
    #[serde(default = "default_true")]
    pub mpris_enabled: bool,
    #[serde(default)]
    pub desktop_alerts: bool,
    #[serde(default)]
    pub pause_when_unfocused: bool,
    #[serde(default = "default_true")]
    pub show_logo: bool,
    #[serde(default, deserialize_with = "deserialize_enum_or_default")]
    pub tracker_engine: TrackerEngineChoice,
    #[serde(default, deserialize_with = "deserialize_enum_or_default")]
    pub midi_engine: MidiEngineChoice,
    #[serde(default)]
    pub midi_out_port: Option<String>,
    #[serde(default)]
    pub midi_in_port: Option<String>,
    #[serde(default)]
    pub opl_bank: u16,
    #[serde(default)]
    pub custom_opl_bank: Option<NativePath>,
    #[serde(default, deserialize_with = "deserialize_enum_or_default")]
    pub midi_loop_policy: modtrak_audio_core::MidiLoopPolicy,
    #[serde(default)]
    pub tracker_dsp: modtrak_audio_core::TrackerDspConfig,
    #[serde(default)]
    pub master_dsp: modtrak_audio_core::MasterDspConfig,
    #[serde(default)]
    pub chip_dsp: modtrak_audio_core::ChipDspConfig,
    #[serde(default)]
    pub format_profiles: std::collections::BTreeMap<String, FormatProfile>,
    #[serde(default)]
    pub library_sources: Vec<LibrarySource>,
    #[serde(default)]
    pub sid_silence_timeout_secs: Option<u16>,
    #[serde(default)]
    pub hvsc_root: Option<NativePath>,
    #[serde(default)]
    pub library_show_filenames: bool,
    #[serde(default)]
    pub skip_short_subsongs: bool,
    #[serde(default)]
    pub allow_queue_duplicates: bool,
    #[serde(default)]
    pub keybindings: std::collections::BTreeMap<crate::keymap::Action, crokey::KeyCombination>,
    #[serde(default)]
    pub midi_cc_bindings: Vec<MidiCcBinding>,
    /// Optional Discord Rich Presence (disabled by default until opted in).
    #[serde(default)]
    pub discord_rpc_enabled: bool,
    /// Discord Application Client ID for Rich Presence (set in `settings.toml`).
    #[serde(default)]
    pub discord_client_id: Option<String>,
    /// Optional ListenBrainz / offline scrobble queue (disabled by default until opted in).
    #[serde(default)]
    pub scrobble_enabled: bool,
    #[serde(default)]
    pub listenbrainz_token: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MidiCcTarget {
    MasterVolume,
    EqBass,
    EqMid,
    EqTreble,
    Varispeed,
    StereoSep,
    PlayPause,
    NextTrack,
    PrevTrack,
    MuteChannel(u8),
}

impl MidiCcTarget {
    pub fn label(self) -> String {
        match self {
            Self::MasterVolume => "Master Volume".to_owned(),
            Self::EqBass => "EQ Bass".to_owned(),
            Self::EqMid => "EQ Mid".to_owned(),
            Self::EqTreble => "EQ Treble".to_owned(),
            Self::Varispeed => "Tape Varispeed".to_owned(),
            Self::StereoSep => "Stereo Separation".to_owned(),
            Self::PlayPause => "Play / Pause".to_owned(),
            Self::NextTrack => "Next Track".to_owned(),
            Self::PrevTrack => "Previous Track".to_owned(),
            Self::MuteChannel(ch) => format!("Mute Ch {}", ch + 1),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MidiCcBinding {
    #[serde(default)]
    pub channel: Option<u8>,
    pub cc: u8,
    pub target: MidiCcTarget,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: 1,
            volume: 0.7,
            muted: false,
            repeat: RepeatChoice::Off,
            shuffle: false,
            soundfont: None,
            extra_banks: Vec::new(),
            visual: VisualChoice::Scope,
            visual_cycle: VisualCycle::Off,
            visual_cycle_order: VisualCycleOrder::Sequential,
            hidden_visuals: Vec::new(),
            dash_panes: DashPane::DEFAULT_LAYOUT,
            theme: Theme::Classic,
            custom_theme: None,
            theme_overrides: None,
            transparent_bg: false,
            reduced_motion: false,
            ascii_mode: false,
            safe_glyphs: false,
            graphics: GraphicsProtocol::Auto,
            graphics_quality: GraphicsQuality::Native,
            last_directory: None,
            visual_deck: true,
            deck_center_mode: DeckCenterChoice::Spectrum,
            deck_scope_mode: DeckScopeMode::XyScope,
            tracker_layout: TrackerLayoutChoice::Standard,
            pattern_hex_rows: false,
            pattern_rows_per_beat: 4,
            pattern_rows_per_bar: 16,
            deck_panel_policy: DeckPanelPolicy::KeyHints,
            info_panel: false,
            split_view: true,
            show_hidden: false,
            scrolloff: 3,
            mouse_enabled: true,
            keymap_mode: KeymapMode::Vim,
            startup_tab: StartupTabChoice::Library,
            transport_size: TransportSize::Auto,
            ui_density: UiDensity::Normal,
            buffer_frames: None,
            output_device: None,
            mpris_enabled: true,
            desktop_alerts: false,
            pause_when_unfocused: false,
            show_logo: true,
            tracker_engine: TrackerEngineChoice::default(),
            midi_engine: MidiEngineChoice::default(),
            midi_out_port: None,
            midi_in_port: None,
            opl_bank: 0,
            custom_opl_bank: None,
            midi_loop_policy: modtrak_audio_core::MidiLoopPolicy::default(),
            tracker_dsp: modtrak_audio_core::TrackerDspConfig::default(),
            master_dsp: modtrak_audio_core::MasterDspConfig::default(),
            chip_dsp: modtrak_audio_core::ChipDspConfig::default(),
            format_profiles: std::collections::BTreeMap::new(),
            library_sources: Vec::new(),
            sid_silence_timeout_secs: None,
            hvsc_root: None,
            library_show_filenames: false,
            skip_short_subsongs: false,
            allow_queue_duplicates: false,
            keybindings: std::collections::BTreeMap::new(),
            midi_cc_bindings: Vec::new(),
            discord_rpc_enabled: false,
            discord_client_id: None,
            scrobble_enabled: false,
            listenbrainz_token: None,
        }
    }
}
impl Settings {
    pub fn validate(&mut self) -> Result<(), Error> {
        check_version(self.schema_version)?;
        if !self.volume.is_finite() {
            return Err(Error::Invalid("non-finite volume"));
        }
        self.volume = self.volume.clamp(0.0, 1.0);
        self.scrolloff = self.scrolloff.min(5);
        self.pattern_rows_per_beat = self.pattern_rows_per_beat.clamp(1, 16);
        self.pattern_rows_per_bar = self
            .pattern_rows_per_bar
            .clamp(self.pattern_rows_per_beat, 64);
        if let Some(secs) = self.sid_silence_timeout_secs {
            if secs == 0 {
                self.sid_silence_timeout_secs = None;
            } else if secs > 300 {
                return Err(Error::Invalid(
                    "sid_silence_timeout_secs must be between 0 and 300",
                ));
            }
        }
        let max_bank = registry::opl_bank_count();
        if max_bank > 0 {
            self.opl_bank = self.opl_bank.min(max_bank - 1);
        } else {
            self.opl_bank = 0;
        }
        if let Some(frames) = self.buffer_frames
            && !(64..=16384).contains(&frames)
        {
            return Err(Error::Invalid("buffer frames must be between 64 and 16384"));
        }
        for (label, opt) in [
            ("output_device", &mut self.output_device),
            ("midi_out_port", &mut self.midi_out_port),
            ("midi_in_port", &mut self.midi_in_port),
        ] {
            if let Some(device) = opt {
                let trimmed = device.trim();
                if trimmed.is_empty() {
                    *opt = None;
                } else if trimmed.chars().count() > 256 || trimmed.chars().any(char::is_control) {
                    return Err(Error::Invalid(match label {
                        "midi_out_port" => "invalid midi_out_port name",
                        "midi_in_port" => "invalid midi_in_port name",
                        _ => "invalid output_device name",
                    }));
                } else if trimmed.len() != device.len() {
                    *device = trimmed.to_owned();
                }
            }
        }
        for path in [&self.soundfont, &self.last_directory, &self.custom_opl_bank]
            .into_iter()
            .flatten()
        {
            if path.on_host(None)?.is_some_and(|p| !p.is_absolute()) {
                return Err(Error::Invalid("settings path must be absolute"));
            }
        }
        for source in &self.library_sources {
            if source.path.on_host(None)?.is_some_and(|p| !p.is_absolute()) {
                return Err(Error::Invalid("library source path must be absolute"));
            }
        }
        if self.tracker_dsp.validate().is_err() {
            return Err(Error::Invalid("invalid tracker_dsp setting"));
        }
        if self.master_dsp.validate().is_err() {
            return Err(Error::Invalid("invalid master_dsp setting"));
        }
        for profile in self.format_profiles.values() {
            if profile.validate().is_err() {
                return Err(Error::Invalid("invalid format_profiles entry"));
            }
        }
        if crate::keymap::Keymap::build(self.keymap_mode, &self.keybindings).is_err() {
            return Err(Error::Invalid("invalid or conflicting keybindings entry"));
        }
        if let Some(ref overrides) = self.theme_overrides
            && let Err(msg) = overrides.validate()
        {
            return Err(Error::Invalid(msg));
        }
        if let Some(ref name) = self.custom_theme {
            let trimmed = name.trim();
            if trimmed.is_empty()
                || trimmed.contains('/')
                || trimmed.contains('\\')
                || trimmed.contains("..")
                || trimmed.chars().any(char::is_control)
            {
                return Err(Error::Invalid("invalid custom_theme name"));
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct LoadedQueue {
    pub queue: Queue,
    // Foreign paths cannot be represented as host paths; retain identity keyed by stable entry ID.
    foreign: HashMap<EntryId, NativePath>,
    foreign_version: u64,
}
impl LoadedQueue {
    pub fn new(queue: Queue) -> Self {
        Self {
            queue,
            foreign: HashMap::new(),
            foreign_version: 0,
        }
    }

    pub(super) fn from_restored(queue: Queue, foreign: HashMap<EntryId, NativePath>) -> Self {
        Self {
            queue,
            foreign,
            foreign_version: 0,
        }
    }

    pub const fn version(&self) -> u64 {
        self.queue.version().wrapping_add(self.foreign_version)
    }

    pub fn take_foreign(&mut self, id: EntryId) -> Option<NativePath> {
        let removed = self.foreign.remove(&id);
        if removed.is_some() {
            self.foreign_version = self.foreign_version.wrapping_add(1);
        }
        removed
    }

    pub fn restore_foreign(&mut self, id: EntryId, path: NativePath) {
        self.foreign.insert(id, path);
        self.foreign_version = self.foreign_version.wrapping_add(1);
    }

    pub fn foreign_for(&self, id: EntryId) -> Option<NativePath> {
        self.foreign.get(&id).cloned()
    }

    pub fn append_from(
        &mut self,
        mut other: LoadedQueue,
    ) -> Result<usize, crate::queue::QueueError> {
        let mut added = 0;
        for entry in other.queue.entries() {
            let new_id =
                self.queue
                    .append(entry.path.clone(), entry.title.clone(), entry.duration)?;
            if !matches!(entry.availability, Availability::Available) {
                let _ = self
                    .queue
                    .set_availability(new_id, entry.availability.clone());
            }
            if let Some(native) = other.foreign.remove(&entry.id) {
                self.foreign.insert(new_id, native);
                self.foreign_version = self.foreign_version.wrapping_add(1);
            }
            added += 1;
        }
        Ok(added)
    }
}

impl std::ops::Deref for LoadedQueue {
    type Target = Queue;
    fn deref(&self) -> &Queue {
        &self.queue
    }
}
impl std::ops::DerefMut for LoadedQueue {
    fn deref_mut(&mut self) -> &mut Queue {
        &mut self.queue
    }
}

pub fn check_version(version: u32) -> Result<(), Error> {
    if version == 1 {
        Ok(())
    } else {
        Err(Error::UnsupportedVersion(version))
    }
}
