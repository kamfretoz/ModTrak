use std::collections::{BTreeMap, HashMap};

use crokey::{KeyCombination, KeyCombinationFormat, key};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::persistence::KeymapMode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum KeyContext {
    Global,
    Playback,
    Visualizer,
    Patterns,
    Library,
    Queue,
    Playlists,
    Settings,
}

impl KeyContext {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Global => "Global",
            Self::Playback => "Playback",
            Self::Visualizer => "Visualizer",
            Self::Patterns => "Patterns",
            Self::Library => "Files / Library",
            Self::Queue => "Queue",
            Self::Playlists => "Playlists",
            Self::Settings => "Settings",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    // Global & Navigation
    QuitImmediately,
    Quit,
    ToggleHelp,
    OpenLogs,
    TabLibrary,
    TabVisualizer,
    TabPatterns,
    TabSettings,
    TogglePatterns,
    ToggleVisualizer,
    ToggleSplit,
    CycleFocusNext,
    CycleFocusPrev,
    Cancel,
    StartFilter,
    ToggleLibraryMode,
    ImportPaths,
    SavePlaylist,
    LoadPlaylist,
    OpenInfo,
    ToggleInfoPanel,
    VisualNext,
    VisualPrev,
    CycleDeckPanel,
    ToggleFreeze,
    ToggleZenMode,
    ToggleReducedMotion,
    CycleTimerPreset,
    CycleTheme,
    OpenSoundFont,
    OpenBookmarks,
    DumpFmPatch,
    ToggleGd3Language,
    OpenExport,
    GoToTime,
    RetryOutput,
    OpenCommandPalette,
    ToggleMiniMode,
    ExportVfdSnapshot,
    ToggleLiveRecording,
    PlayFeelingLucky,
    ToggleDiscoveryRadio,
    KeepDiscoveryTrack,
    OpenAbx,

    // Engine A/B & DSP shortcuts
    ToggleEngineAb,
    CycleEngineAbSlotB,
    PinPreferredEngine,
    SaveTrackOverride,
    ClearTrackOverride,
    ToggleOrderLoop,
    CycleTrackerEngine,

    // Playback / Transport
    PlayPause,
    NextTrack,
    PrevTrack,
    Stop,
    SeekBack,
    SeekForward,
    SetLoopA,
    SetLoopB,
    ClearAbLoop,
    PrevSubsong,
    NextSubsong,
    OpenSubsongs,
    VolumeDown,
    VolumeUp,
    ToggleMute,
    CycleRepeat,
    ToggleShuffle,
    MidiPanic,

    // Visualizer
    VisualizerPrev,
    VisualizerNext,
    ToggleDeck,
    VisualChannelNext,
    VisualChannelPrev,
    VisualChannelAll,
    ToggleScopeTrigger,
    CycleScopeScale,
    SpectrumRangeUp,
    SpectrumRangeDown,
    ToggleSpectrumSplit,
}

impl Action {
    pub const fn context(self) -> KeyContext {
        match self {
            Self::PlayPause
            | Self::NextTrack
            | Self::PrevTrack
            | Self::Stop
            | Self::SeekBack
            | Self::SeekForward
            | Self::SetLoopA
            | Self::SetLoopB
            | Self::ClearAbLoop
            | Self::PrevSubsong
            | Self::NextSubsong
            | Self::OpenSubsongs
            | Self::VolumeDown
            | Self::VolumeUp
            | Self::ToggleMute
            | Self::CycleRepeat
            | Self::ToggleShuffle => KeyContext::Playback,

            Self::VisualizerPrev
            | Self::VisualizerNext
            | Self::ToggleDeck
            | Self::VisualChannelNext
            | Self::VisualChannelPrev
            | Self::VisualChannelAll
            | Self::ToggleScopeTrigger
            | Self::CycleScopeScale
            | Self::SpectrumRangeUp
            | Self::SpectrumRangeDown
            | Self::ToggleSpectrumSplit => KeyContext::Visualizer,

            Self::DumpFmPatch => KeyContext::Patterns,

            _ => KeyContext::Global,
        }
    }

    pub const fn is_protected(self) -> bool {
        matches!(self, Self::QuitImmediately | Self::Cancel)
    }

    pub const fn help_category(self) -> &'static str {
        match self {
            Self::TabLibrary
            | Self::TabVisualizer
            | Self::TabPatterns
            | Self::TabSettings
            | Self::TogglePatterns
            | Self::ToggleSplit
            | Self::Cancel
            | Self::CycleFocusNext
            | Self::CycleFocusPrev
            | Self::StartFilter
            | Self::ImportPaths
            | Self::ToggleLibraryMode
            | Self::OpenInfo
            | Self::ToggleInfoPanel => "Navigation",

            Self::PlayPause
            | Self::NextTrack
            | Self::PrevTrack
            | Self::Stop
            | Self::SeekBack
            | Self::SeekForward
            | Self::SetLoopA
            | Self::SetLoopB
            | Self::ClearAbLoop
            | Self::ToggleOrderLoop
            | Self::GoToTime
            | Self::VolumeDown
            | Self::VolumeUp
            | Self::ToggleMute
            | Self::CycleRepeat
            | Self::ToggleShuffle
            | Self::RetryOutput
            | Self::CycleTrackerEngine
            | Self::ToggleEngineAb
            | Self::CycleEngineAbSlotB
            | Self::PinPreferredEngine
            | Self::SaveTrackOverride
            | Self::ClearTrackOverride
            | Self::CycleTimerPreset
            | Self::PrevSubsong
            | Self::NextSubsong
            | Self::OpenSubsongs
            | Self::ToggleLiveRecording
            | Self::PlayFeelingLucky
            | Self::ToggleDiscoveryRadio
            | Self::KeepDiscoveryTrack
            | Self::OpenAbx
            | Self::MidiPanic => "Playback",

            Self::SavePlaylist | Self::LoadPlaylist => "Queue & Playlists",

            Self::VisualizerPrev
            | Self::VisualizerNext
            | Self::VisualChannelNext
            | Self::VisualChannelPrev
            | Self::VisualChannelAll
            | Self::ToggleScopeTrigger
            | Self::CycleScopeScale
            | Self::SpectrumRangeUp
            | Self::SpectrumRangeDown
            | Self::ToggleSpectrumSplit
            | Self::ToggleDeck
            | Self::CycleDeckPanel
            | Self::VisualNext
            | Self::VisualPrev
            | Self::ToggleVisualizer
            | Self::ToggleFreeze
            | Self::ToggleZenMode
            | Self::ToggleReducedMotion
            | Self::ToggleMiniMode
            | Self::ExportVfdSnapshot
            | Self::CycleTheme => "Visuals",

            Self::OpenBookmarks | Self::DumpFmPatch | Self::ToggleGd3Language => "Patterns",

            Self::ToggleHelp
            | Self::OpenCommandPalette
            | Self::OpenLogs
            | Self::OpenSoundFont
            | Self::OpenExport
            | Self::Quit
            | Self::QuitImmediately => "Session",
        }
    }

    pub const fn help_description(self) -> &'static str {
        match self {
            Self::QuitImmediately => "Quit immediately",
            Self::Quit => "Quit",
            Self::ToggleHelp => "Open Help & About",
            Self::OpenLogs => "Open Logs modal",
            Self::TabLibrary => "Switch to Library tab",
            Self::TabVisualizer => "Switch to Visualizer tab",
            Self::TabPatterns => "Switch to Patterns tab",
            Self::TabSettings => "Switch to Settings tab",
            Self::TogglePatterns => "Toggle Patterns",
            Self::ToggleVisualizer => "Toggle Visualizer",
            Self::ToggleSplit => "Toggle dual-list split",
            Self::CycleFocusNext => "Next pane / view",
            Self::CycleFocusPrev => "Previous pane / view",
            Self::Cancel => "Clear filter / return / close",
            Self::StartFilter => "Inline filter / jump bar",
            Self::ToggleLibraryMode => "Toggle Files / Library",
            Self::ImportPaths => "Add paths dialog",
            Self::SavePlaylist => "Save named playlist",
            Self::LoadPlaylist => "Load named playlist",
            Self::OpenInfo => "Open Song Info modal",
            Self::ToggleInfoPanel => "Dock / undock File Info",
            Self::VisualNext => "Next mode; open Visualizer",
            Self::VisualPrev => "Prev mode; open Visualizer",
            Self::CycleDeckPanel => "Cycle deck mini-panel",
            Self::ToggleFreeze => "Freeze / unfreeze display",
            Self::ToggleZenMode => "Toggle Zen mode (collapse header)",
            Self::ToggleReducedMotion => "Toggle reduced motion",
            Self::CycleTimerPreset => "Cycle sleep / focus timer",
            Self::CycleTheme => "Cycle built-in theme",
            Self::OpenSoundFont => "Choose SoundFont (.sf2/.sf3)",
            Self::OpenBookmarks => "Bookmarks & loop regions",
            Self::DumpFmPatch => "Dump selected FM voice patch (.sbi/.opm + .toml)",
            Self::ToggleGd3Language => "Toggle VGM GD3 EN/JP metadata",
            Self::OpenExport => "Export track to audio file",
            Self::GoToTime => "Go to time",
            Self::RetryOutput => "Retry output device",
            Self::OpenCommandPalette => "Open command palette",
            Self::ToggleMiniMode => "Toggle mini mode",
            Self::ExportVfdSnapshot => "Export VFD snapshot PNG",
            Self::ToggleLiveRecording => "Toggle live recording",
            Self::PlayFeelingLucky => "Play random track",
            Self::ToggleDiscoveryRadio => "Toggle Discovery radio",
            Self::KeepDiscoveryTrack => "Keep & star Discovery track",
            Self::OpenAbx => "Open ABX blind test",
            Self::ToggleEngineAb => "Toggle Engine A/B comparison",
            Self::CycleEngineAbSlotB => "Cycle Engine A/B Slot B",
            Self::PinPreferredEngine => "Pin preferred engine for track",
            Self::SaveTrackOverride => "Save per-track DSP/synth override",
            Self::ClearTrackOverride => "Clear per-track DSP/synth override",
            Self::ToggleOrderLoop => "Toggle pattern/order loop",
            Self::CycleTrackerEngine => "Hot-swap tracker engine",
            Self::PlayPause => "Play / pause / resume",
            Self::NextTrack => "Next track",
            Self::PrevTrack => "Previous track",
            Self::Stop => "Stop playback",
            Self::SeekBack => "Seek back 5s",
            Self::SeekForward => "Seek forward 5s",
            Self::SetLoopA => "Set A loop point",
            Self::SetLoopB => "Set B loop point",
            Self::ClearAbLoop => "Clear A-B loop",
            Self::PrevSubsong => "Previous subsong",
            Self::NextSubsong => "Next subsong",
            Self::OpenSubsongs => "Browse / filter subsongs",
            Self::VolumeDown => "Volume down",
            Self::VolumeUp => "Volume up",
            Self::ToggleMute => "Toggle mute",
            Self::CycleRepeat => "Cycle repeat Off / One / All",
            Self::ToggleShuffle => "Toggle shuffle On / Off",
            Self::MidiPanic => "MIDI panic (all notes/sound off)",
            Self::VisualizerPrev => "Previous visualizer mode",
            Self::VisualizerNext => "Next visualizer mode",
            Self::ToggleDeck => "Toggle pinned header deck",
            Self::VisualChannelNext => "Next isolated channel",
            Self::VisualChannelPrev => "Previous isolated channel",
            Self::VisualChannelAll => "Return to full mix",
            Self::ToggleScopeTrigger => "Toggle oscilloscope trigger",
            Self::CycleScopeScale => "Cycle scope scale 1x/2x/4x",
            Self::SpectrumRangeUp => "Increase spectrum frequency range",
            Self::SpectrumRangeDown => "Decrease spectrum frequency range",
            Self::ToggleSpectrumSplit => "Cycle visualizer sub-mode",
        }
    }

    pub const ALL: &'static [Action] = &[
        // Playback (most-used transport keys first so compact Help shows them immediately)
        Self::PlayPause,
        Self::NextTrack,
        Self::PrevTrack,
        Self::Stop,
        Self::SeekBack,
        Self::SeekForward,
        Self::SetLoopA,
        Self::SetLoopB,
        Self::ClearAbLoop,
        Self::VolumeDown,
        Self::VolumeUp,
        Self::ToggleMute,
        Self::CycleRepeat,
        Self::ToggleShuffle,
        Self::MidiPanic,
        Self::PrevSubsong,
        Self::NextSubsong,
        Self::OpenSubsongs,
        Self::QuitImmediately,
        Self::Quit,
        Self::ToggleHelp,
        Self::OpenLogs,
        Self::TabLibrary,
        Self::TabVisualizer,
        Self::TabPatterns,
        Self::TabSettings,
        Self::TogglePatterns,
        Self::ToggleVisualizer,
        Self::ToggleSplit,
        Self::CycleFocusNext,
        Self::CycleFocusPrev,
        Self::Cancel,
        Self::StartFilter,
        Self::ToggleLibraryMode,
        Self::ImportPaths,
        Self::SavePlaylist,
        Self::LoadPlaylist,
        Self::OpenInfo,
        Self::ToggleInfoPanel,
        Self::VisualNext,
        Self::VisualPrev,
        Self::CycleDeckPanel,
        Self::ToggleFreeze,
        Self::ToggleZenMode,
        Self::ToggleReducedMotion,
        Self::CycleTimerPreset,
        Self::CycleTheme,
        Self::OpenSoundFont,
        Self::OpenBookmarks,
        Self::DumpFmPatch,
        Self::ToggleGd3Language,
        Self::OpenExport,
        Self::GoToTime,
        Self::RetryOutput,
        Self::OpenCommandPalette,
        Self::ToggleMiniMode,
        Self::ExportVfdSnapshot,
        Self::ToggleLiveRecording,
        Self::PlayFeelingLucky,
        Self::ToggleDiscoveryRadio,
        Self::KeepDiscoveryTrack,
        Self::OpenAbx,
        Self::ToggleEngineAb,
        Self::CycleEngineAbSlotB,
        Self::PinPreferredEngine,
        Self::SaveTrackOverride,
        Self::ClearTrackOverride,
        Self::ToggleOrderLoop,
        Self::CycleTrackerEngine,
        Self::VisualizerPrev,
        Self::VisualizerNext,
        Self::ToggleDeck,
        Self::VisualChannelNext,
        Self::VisualChannelPrev,
        Self::VisualChannelAll,
        Self::ToggleScopeTrigger,
        Self::CycleScopeScale,
        Self::SpectrumRangeUp,
        Self::SpectrumRangeDown,
        Self::ToggleSpectrumSplit,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum KeymapError {
    #[error("protected action {0:?} cannot be rebound")]
    ProtectedAction(Action),
    #[error("key {key} is already bound to {existing:?} in {context:?}")]
    Conflict {
        context: KeyContext,
        key: String,
        existing: Action,
    },
    #[error("key {key} is reserved and cannot be used for {action:?}")]
    ReservedKey { key: String, action: Action },
}

#[derive(Debug, Clone)]
pub struct HelpEntry {
    pub key: String,
    pub action: &'static str,
    pub context: &'static str,
}

#[derive(Debug, Clone)]
pub struct Keymap {
    bindings: Vec<(KeyContext, KeyCombination, Action)>,
    primary: HashMap<Action, KeyCombination>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self::from_mode(KeymapMode::Vim)
    }
}

fn normalize_event(event: KeyEvent) -> KeyCombination {
    let mut mods = event.modifiers;
    // Strip SHIFT when crossterm reports an already-shifted printable character.
    if let KeyCode::Char(c) = event.code
        && !c.is_ascii_alphabetic()
    {
        mods.remove(KeyModifiers::SHIFT);
    }
    KeyCombination::new(event.code, mods).normalized()
}

fn default_bindings(mode: KeymapMode) -> Vec<(KeyContext, KeyCombination, Action)> {
    let mut b = vec![
        // Global
        (KeyContext::Global, key!(ctrl - c), Action::QuitImmediately),
        (KeyContext::Global, key!(q), Action::Quit),
        (KeyContext::Global, key!('?'), Action::ToggleHelp),
        (KeyContext::Global, key!(ctrl - p), Action::OpenCommandPalette),
        (KeyContext::Global, key!(':'), Action::OpenCommandPalette),
        (KeyContext::Global, key!(ctrl - m), Action::ToggleMiniMode),
        (KeyContext::Global, key!(f12), Action::OpenLogs),
        (KeyContext::Global, key!('`'), Action::OpenLogs),
        (KeyContext::Global, key!('1'), Action::TabLibrary),
        (KeyContext::Global, key!('2'), Action::TabVisualizer),
        (KeyContext::Global, key!('3'), Action::TabPatterns),
        (KeyContext::Global, key!('4'), Action::TabSettings),
        (KeyContext::Global, key!(f2), Action::TogglePatterns),
        (KeyContext::Global, key!(f), Action::ToggleVisualizer),
        (KeyContext::Global, key!(w), Action::ToggleSplit),
        (KeyContext::Global, key!(tab), Action::CycleFocusNext),
        (KeyContext::Global, key!(backtab), Action::CycleFocusPrev),
        (KeyContext::Global, key!(esc), Action::Cancel),
        (KeyContext::Global, key!('/'), Action::StartFilter),
        (
            KeyContext::Global,
            key!(shift - l),
            Action::ToggleLibraryMode,
        ),
        (KeyContext::Global, key!(o), Action::ImportPaths),
        (KeyContext::Global, key!(ctrl - s), Action::SavePlaylist),
        (KeyContext::Global, key!(ctrl - o), Action::LoadPlaylist),
        (KeyContext::Global, key!(i), Action::OpenInfo),
        (KeyContext::Global, key!(shift - i), Action::ToggleInfoPanel),
        (KeyContext::Global, key!(v), Action::VisualNext),
        (KeyContext::Global, key!(shift - v), Action::VisualPrev),
        (KeyContext::Global, key!(shift - d), Action::CycleDeckPanel),
        (KeyContext::Global, key!(x), Action::ToggleFreeze),
        (KeyContext::Global, key!(alt - z), Action::ToggleZenMode),
        (
            KeyContext::Global,
            key!(alt - m),
            Action::ToggleReducedMotion,
        ),
        (KeyContext::Global, key!(alt - t), Action::CycleTimerPreset),
        (KeyContext::Global, key!(shift - t), Action::CycleTheme),
        (KeyContext::Global, key!(b), Action::OpenSoundFont),
        (KeyContext::Global, key!(alt - s), Action::ExportVfdSnapshot),
        (KeyContext::Global, key!(alt - r), Action::ToggleLiveRecording),
        (KeyContext::Global, key!(alt - l), Action::PlayFeelingLucky),
        (KeyContext::Global, key!(alt - d), Action::ToggleDiscoveryRadio),
        (KeyContext::Global, key!(alt - y), Action::KeepDiscoveryTrack),
        (KeyContext::Global, key!(alt - x), Action::OpenAbx),
        (KeyContext::Global, key!(shift - b), Action::OpenBookmarks),
        (KeyContext::Playback, key!(alt - u), Action::OpenSubsongs),
        (KeyContext::Patterns, key!(d), Action::DumpFmPatch),
        (KeyContext::Global, key!(alt - g), Action::ToggleGd3Language),
        (KeyContext::Global, key!(shift - e), Action::OpenExport),
        (KeyContext::Global, key!(g), Action::GoToTime),
        (KeyContext::Global, key!(shift - r), Action::RetryOutput),
        (KeyContext::Global, key!(alt - a), Action::ToggleEngineAb),
        (
            KeyContext::Global,
            key!(alt - shift - a),
            Action::CycleEngineAbSlotB,
        ),
        (
            KeyContext::Global,
            key!(alt - k),
            Action::PinPreferredEngine,
        ),
        (
            KeyContext::Global,
            key!(shift - w),
            Action::SaveTrackOverride,
        ),
        (
            KeyContext::Global,
            key!(alt - shift - w),
            Action::ClearTrackOverride,
        ),
        (KeyContext::Global, key!(alt - l), Action::ToggleOrderLoop),
        (KeyContext::Global, key!('!'), Action::MidiPanic),
        (
            KeyContext::Global,
            key!(alt - e),
            Action::CycleTrackerEngine,
        ),
        // Playback
        (KeyContext::Playback, key!(space), Action::PlayPause),
        (KeyContext::Playback, key!(n), Action::NextTrack),
        (KeyContext::Playback, key!(p), Action::PrevTrack),
        (KeyContext::Playback, key!(s), Action::Stop),
        (KeyContext::Playback, key!('['), Action::SeekBack),
        (KeyContext::Playback, key!(']'), Action::SeekForward),
        (KeyContext::Playback, key!('{'), Action::SetLoopA),
        (KeyContext::Playback, key!('}'), Action::SetLoopB),
        (KeyContext::Playback, key!('\\'), Action::ClearAbLoop),
        (KeyContext::Playback, key!(','), Action::PrevSubsong),
        (KeyContext::Playback, key!('.'), Action::NextSubsong),
        (KeyContext::Playback, key!('-'), Action::VolumeDown),
        (KeyContext::Playback, key!('+'), Action::VolumeUp),
        (KeyContext::Playback, key!('='), Action::VolumeUp),
        (KeyContext::Playback, key!(m), Action::ToggleMute),
        (KeyContext::Playback, key!(r), Action::CycleRepeat),
        (KeyContext::Playback, key!(z), Action::ToggleShuffle),
        // Visualizer
        (KeyContext::Visualizer, key!(left), Action::VisualizerPrev),
        (KeyContext::Visualizer, key!(right), Action::VisualizerNext),
        (KeyContext::Visualizer, key!(d), Action::ToggleDeck),
        (KeyContext::Visualizer, key!(c), Action::VisualChannelNext),
        (
            KeyContext::Visualizer,
            key!(shift - c),
            Action::VisualChannelPrev,
        ),
        (KeyContext::Visualizer, key!('0'), Action::VisualChannelAll),
        (KeyContext::Visualizer, key!(t), Action::ToggleScopeTrigger),
        (
            KeyContext::Visualizer,
            key!(shift - s),
            Action::CycleScopeScale,
        ),
        (KeyContext::Visualizer, key!(up), Action::SpectrumRangeUp),
        (
            KeyContext::Visualizer,
            key!(down),
            Action::SpectrumRangeDown,
        ),
        (
            KeyContext::Visualizer,
            key!(shift - l),
            Action::ToggleSpectrumSplit,
        ),
    ];
    if mode.is_vim() {
        b.push((KeyContext::Visualizer, key!(h), Action::VisualizerPrev));
        b.push((KeyContext::Visualizer, key!(l), Action::VisualizerNext));
    }
    b
}

fn contexts_conflict(a: KeyContext, b: KeyContext) -> bool {
    a == b || matches!((a, b), (KeyContext::Global, _) | (_, KeyContext::Global))
}

impl Keymap {
    pub fn from_mode(mode: KeymapMode) -> Self {
        let bindings = default_bindings(mode);
        let mut primary = HashMap::new();
        for &(_, combo, action) in &bindings {
            primary.entry(action).or_insert(combo);
        }
        Self { bindings, primary }
    }

    pub fn build(
        mode: KeymapMode,
        overrides: &BTreeMap<Action, KeyCombination>,
    ) -> Result<Self, KeymapError> {
        let mut map = Self::from_mode(mode);
        let fmt = KeyCombinationFormat::default();
        for (&action, &raw_combo) in overrides {
            if action.is_protected() {
                return Err(KeymapError::ProtectedAction(action));
            }
            let combo = raw_combo.normalized();
            if combo == key!(ctrl - c) || combo == key!(esc) {
                return Err(KeymapError::ReservedKey {
                    key: fmt.to_string(combo),
                    action,
                });
            }
            let ctx = action.context();
            if let Some(&(_, _, existing)) = map
                .bindings
                .iter()
                .find(|&&(c, k, a)| a != action && k == combo && contexts_conflict(c, ctx))
            {
                return Err(KeymapError::Conflict {
                    context: ctx,
                    key: fmt.to_string(combo),
                    existing,
                });
            }
            map.bindings.retain(|&(_, _, a)| a != action);
            map.bindings.push((ctx, combo, action));
            map.primary.insert(action, combo);
        }
        Ok(map)
    }

    /// Resolves a key press for a specific context, falling back to Global / Playback.
    pub fn resolve(&self, ctx: KeyContext, event: KeyEvent) -> Option<Action> {
        let combo = normalize_event(event);
        if let Some(&(_, _, action)) = self
            .bindings
            .iter()
            .find(|&&(c, k, _)| c == ctx && k == combo)
        {
            return Some(action);
        }
        if ctx != KeyContext::Global
            && let Some(&(_, _, action)) = self
                .bindings
                .iter()
                .find(|&&(c, k, _)| c == KeyContext::Global && k == combo)
        {
            return Some(action);
        }
        if ctx != KeyContext::Playback
            && let Some(&(_, _, action)) = self
                .bindings
                .iter()
                .find(|&&(c, k, _)| c == KeyContext::Playback && k == combo)
        {
            return Some(action);
        }
        None
    }

    pub fn resolve_in(&self, ctx: KeyContext, event: KeyEvent) -> Option<Action> {
        let combo = normalize_event(event);
        self.bindings
            .iter()
            .find(|&&(c, k, _)| c == ctx && k == combo)
            .map(|&(_, _, a)| a)
    }

    pub fn label(&self, action: Action) -> String {
        let fmt = KeyCombinationFormat::default();
        self.primary
            .get(&action)
            .map(|&c| format_combo(&fmt, c))
            .unwrap_or_default()
    }

    pub fn all_labels(&self, action: Action) -> String {
        let fmt = KeyCombinationFormat::default();
        let mut keys: Vec<String> = Vec::new();
        for &(_, c, a) in &self.bindings {
            if a == action {
                let s = format_combo(&fmt, c);
                if !keys.contains(&s) {
                    keys.push(s);
                }
            }
        }
        keys.join(" / ")
    }

    pub fn help_entries_for(&self, category: &str) -> Vec<HelpEntry> {
        let mut out = Vec::new();
        for &action in Action::ALL {
            if action.help_category() != category {
                continue;
            }
            if matches!(
                action,
                Action::VolumeUp | Action::SetLoopB | Action::ClearAbLoop
            ) {
                continue;
            }
            if action == Action::SetLoopA {
                let a = self.label(Action::SetLoopA);
                let b = self.label(Action::SetLoopB);
                let c = self.label(Action::ClearAbLoop);
                let key = [a, b, c]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" / ");
                if !key.is_empty() {
                    out.push(HelpEntry {
                        key,
                        action: "Set A / B loop / clear",
                        context: action.context().label(),
                    });
                }
                continue;
            }
            if action == Action::VolumeDown {
                let down = self.all_labels(Action::VolumeDown);
                let up = self.all_labels(Action::VolumeUp);
                let key = match (down.is_empty(), up.is_empty()) {
                    (false, false) => format!("{down} / {up}"),
                    (false, true) => down,
                    (true, false) => up,
                    (true, true) => String::new(),
                };
                if !key.is_empty() {
                    out.push(HelpEntry {
                        key,
                        action: "Volume down / up",
                        context: action.context().label(),
                    });
                }
                continue;
            }
            let key = self.label(action);
            if !key.is_empty() {
                out.push(HelpEntry {
                    key,
                    action: action.help_description(),
                    context: action.context().label(),
                });
            }
        }
        out
    }
}

fn format_combo(fmt: &KeyCombinationFormat, c: KeyCombination) -> String {
    let s = fmt.to_string(c);
    if s == "Hyphen" {
        "-".to_owned()
    } else {
        s.replace("Hyphen", "-")
    }
}
