#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Browser,
    Queue,
}

impl Focus {
    pub const fn next(self) -> Self {
        match self {
            Self::Browser => Self::Queue,
            Self::Queue => Self::Browser,
        }
    }

    pub const fn prev(self) -> Self {
        match self {
            Self::Browser => Self::Queue,
            Self::Queue => Self::Browser,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveTab {
    Library,
    Visualizer,
    Timeline,
    Settings,
}

impl ActiveTab {
    pub const fn next(self) -> Self {
        match self {
            Self::Library => Self::Visualizer,
            Self::Visualizer => Self::Timeline,
            Self::Timeline => Self::Settings,
            Self::Settings => Self::Library,
        }
    }

    pub const fn prev(self) -> Self {
        match self {
            Self::Library => Self::Settings,
            Self::Visualizer => Self::Library,
            Self::Timeline => Self::Visualizer,
            Self::Settings => Self::Timeline,
        }
    }

    pub const fn is_library(self) -> bool {
        matches!(self, Self::Library)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransportDrag {
    Seek,
    Volume,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollbarDrag {
    Browser,
    Queue,
    Playlists,
}

#[derive(Debug, Clone)]
pub struct RemovedQueueEntry {
    pub index: usize,
    pub entry: crate::queue::Entry,
    pub foreign: Option<crate::persistence::NativePath>,
}

#[derive(Debug, Clone)]
pub struct QueueUndo {
    pub entries: Vec<RemovedQueueEntry>,
    pub label: String,
}

#[derive(Debug)]
pub struct QueueUi {
    pub query: String,
    pub search_active: bool,
    search_snapshot: Option<(String, Option<EntryId>)>,
    pub page_size: std::cell::Cell<usize>,
    pub center_on_next_draw: std::cell::Cell<bool>,
    pub dragging: Option<EntryId>,
    undo_stack: Vec<QueueUndo>,
}

impl Default for QueueUi {
    fn default() -> Self {
        Self {
            query: String::new(),
            search_active: false,
            search_snapshot: None,
            page_size: std::cell::Cell::new(12),
            center_on_next_draw: std::cell::Cell::new(false),
            dragging: None,
            undo_stack: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsCategory {
    #[default]
    Audio,
    Engines,
    Playback,
    Library,
    Interface,
    System,
}

impl SettingsCategory {
    pub const ALL: [Self; 6] = [
        Self::Audio,
        Self::Engines,
        Self::Playback,
        Self::Library,
        Self::Interface,
        Self::System,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Audio => "Audio",
            Self::Engines => "Engines",
            Self::Playback => "Playback",
            Self::Library => "Library & Browser",
            Self::Interface => "Interface",
            Self::System => "System",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Audio => "Audio",
            Self::Engines => "Engines",
            Self::Playback => "Playback",
            Self::Library => "Library",
            Self::Interface => "Interface",
            Self::System => "System",
        }
    }

    pub const fn subtabs(self) -> &'static [&'static str] {
        match self {
            Self::Audio => &["Output", "DSP"],
            Self::Engines => &["Tracker", "MIDI", "Chiptune"],
            Self::Interface => &["Appearance", "Visualizer", "Terminal"],
            Self::Playback | Self::Library | Self::System => &[],
        }
    }

    pub const fn step(self, forward: bool) -> Self {
        let len = Self::ALL.len();
        let idx = self.index();
        let next = if forward {
            (idx + 1) % len
        } else {
            (idx + len - 1) % len
        };
        Self::ALL[next]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsFocus {
    Categories,
    #[default]
    Items,
}

#[derive(Debug)]
pub struct SettingsUi {
    pub category: SettingsCategory,
    pub subtab: [usize; 6],
    pub focus: SettingsFocus,
    pub drill_in: bool,
    pub selected: usize,
    pub scroll_offset: std::cell::Cell<usize>,
    pub page_size: std::cell::Cell<usize>,
    pub query: String,
    pub filter_active: bool,
    filter_snapshot: Option<String>,
    pub prev_settings: Option<crate::persistence::Settings>,
}

impl Default for SettingsUi {
    fn default() -> Self {
        Self {
            category: SettingsCategory::default(),
            subtab: [0; 6],
            focus: SettingsFocus::Items,
            drill_in: false,
            selected: 0,
            scroll_offset: std::cell::Cell::new(0),
            page_size: std::cell::Cell::new(8),
            query: String::new(),
            filter_active: false,
            filter_snapshot: None,
            prev_settings: None,
        }
    }
}

impl SettingsUi {
    pub fn active_subtab(&self) -> usize {
        let count = self.category.subtabs().len();
        if count == 0 {
            0
        } else {
            self.subtab[self.category.index()].min(count - 1)
        }
    }

    pub fn set_category(&mut self, category: SettingsCategory) {
        if self.category != category {
            self.category = category;
            self.scroll_offset.set(0);
        }
    }

    pub fn set_subtab(&mut self, idx: usize) {
        let count = self.category.subtabs().len();
        if count > 0 {
            self.subtab[self.category.index()] = idx.min(count - 1);
            self.scroll_offset.set(0);
        }
    }

    pub fn step_subtab(&mut self, forward: bool) {
        let count = self.category.subtabs().len();
        if count == 0 {
            return;
        }
        let cur = self.active_subtab();
        let next = if forward {
            (cur + 1) % count
        } else {
            (cur + count - 1) % count
        };
        self.set_subtab(next);
    }

    pub fn start_filter(&mut self) {
        if !self.filter_active {
            self.filter_snapshot = Some(self.query.clone());
            self.filter_active = true;
            self.focus = SettingsFocus::Items;
        }
    }

    pub fn commit_filter(&mut self) {
        self.filter_snapshot = None;
        self.filter_active = false;
    }

    pub fn cancel_filter(&mut self) {
        let prev = self.filter_snapshot.take().unwrap_or_default();
        self.filter_active = false;
        self.set_query(prev);
    }

    pub fn clear_filter(&mut self) {
        self.filter_snapshot = None;
        self.filter_active = false;
        self.set_query(String::new());
    }

    pub fn set_query(&mut self, query: String) {
        self.query = query;
        self.scroll_offset.set(0);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitSource {
    Files,
    Playlists,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PlaylistSort {
    #[default]
    Name,
    Tracks,
    Duration,
}

impl PlaylistSort {
    pub const fn next(self) -> Self {
        match self {
            Self::Name => Self::Tracks,
            Self::Tracks => Self::Duration,
            Self::Duration => Self::Name,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Name => "name",
            Self::Tracks => "tracks",
            Self::Duration => "duration",
        }
    }
}

#[derive(Debug)]
pub struct PlaylistsUi {
    pub entries: Vec<crate::persistence::SavedPlaylistSummary>,
    pub selected: Option<String>,
    pub active: Option<String>,
    pub sort: PlaylistSort,
    pub query: String,
    pub filter_active: bool,
    filter_snapshot: Option<String>,
    pub loading: bool,
    pub truncated: bool,
    pub error: Option<String>,
    pub request_id: u64,
    pub scroll_offset: std::cell::Cell<usize>,
    pub page_size: std::cell::Cell<usize>,
}

impl Default for PlaylistsUi {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            selected: None,
            active: None,
            sort: PlaylistSort::default(),
            query: String::new(),
            filter_active: false,
            filter_snapshot: None,
            loading: false,
            truncated: false,
            error: None,
            request_id: 0,
            scroll_offset: std::cell::Cell::new(0),
            page_size: std::cell::Cell::new(12),
        }
    }
}

impl PlaylistsUi {
    pub fn apply_sort(&mut self) {
        let cmp_name = |a: &crate::persistence::SavedPlaylistSummary,
                        b: &crate::persistence::SavedPlaylistSummary| {
            a.name
                .to_ascii_lowercase()
                .cmp(&b.name.to_ascii_lowercase())
                .then_with(|| a.name.cmp(&b.name))
        };
        match self.sort {
            PlaylistSort::Name => self.entries.sort_by(cmp_name),
            PlaylistSort::Tracks => self.entries.sort_by(|a, b| {
                b.tracks
                    .unwrap_or(0)
                    .cmp(&a.tracks.unwrap_or(0))
                    .then_with(|| cmp_name(a, b))
            }),
            PlaylistSort::Duration => self.entries.sort_by(|a, b| {
                b.duration
                    .unwrap_or_default()
                    .cmp(&a.duration.unwrap_or_default())
                    .then_with(|| cmp_name(a, b))
            }),
        }
    }

    pub fn cycle_sort(&mut self) {
        self.sort = self.sort.next();
        self.apply_sort();
    }
    pub fn filtered_entries(
        &self,
    ) -> impl Iterator<Item = &crate::persistence::SavedPlaylistSummary> {
        let query = self.query.as_str();
        self.entries
            .iter()
            .filter(move |entry| crate::files::matches_query(&entry.name, query))
    }

    pub fn counts(&self) -> (usize, usize) {
        let total = self.entries.len();
        if self.query.is_empty() {
            (total, total)
        } else {
            (self.filtered_entries().count(), total)
        }
    }

    pub fn start_filter(&mut self) {
        if !self.filter_active {
            self.filter_snapshot = Some(self.query.clone());
            self.filter_active = true;
        }
    }

    pub fn commit_filter(&mut self) {
        self.filter_snapshot = None;
        self.filter_active = false;
    }

    pub fn cancel_filter(&mut self) {
        let prev = self.filter_snapshot.take().unwrap_or_default();
        self.filter_active = false;
        self.set_query(prev);
    }

    pub fn clear_filter(&mut self) {
        self.filter_snapshot = None;
        self.filter_active = false;
        self.set_query(String::new());
    }

    pub fn set_query(&mut self, query: String) {
        self.query = query;
        let current_valid = self
            .selected
            .as_deref()
            .is_some_and(|sel| self.filtered_entries().any(|e| e.name == sel));
        if !current_valid {
            let first = self.filtered_entries().next().map(|e| e.name.clone());
            self.selected = first;
        }
    }

    pub fn resolved_selection(&self) -> Option<String> {
        self.selected
            .as_ref()
            .filter(|sel| self.filtered_entries().any(|e| &e.name == *sel))
            .cloned()
            .or_else(|| self.filtered_entries().next().map(|e| e.name.clone()))
    }

    pub fn move_selection(&mut self, movement: crate::files::Movement) {
        let filtered: Vec<String> = self.filtered_entries().map(|e| e.name.clone()).collect();
        if filtered.is_empty() {
            return;
        }
        let current = self
            .selected
            .as_ref()
            .and_then(|sel| filtered.iter().position(|name| name == sel))
            .unwrap_or(0);
        let page = self.page_size.get().max(1);
        let index = movement.apply(current, filtered.len(), page);
        if let Some(name) = filtered.get(index) {
            self.selected = Some(name.clone());
        }
    }
}

/// Upper frequency the Spectrum draws. Crops rendered bins only; the FFT is unchanged.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpectrumRange {
    #[default]
    Full,
    Wide,
    Mid,
    Low,
}

impl SpectrumRange {
    pub const fn next(self) -> Self {
        match self {
            Self::Full => Self::Wide,
            Self::Wide => Self::Mid,
            Self::Mid => Self::Low,
            Self::Low => Self::Full,
        }
    }

    pub const fn prev(self) -> Self {
        match self {
            Self::Full => Self::Low,
            Self::Wide => Self::Full,
            Self::Mid => Self::Wide,
            Self::Low => Self::Mid,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Full => "Full",
            Self::Wide => "0-8k",
            Self::Mid => "0-2k",
            Self::Low => "0-500",
        }
    }

    const fn upper_hz(self) -> Option<f32> {
        match self {
            Self::Full => None,
            Self::Wide => Some(8_000.0),
            Self::Mid => Some(2_000.0),
            Self::Low => Some(500.0),
        }
    }

    /// Number of analyzer bands below the cutoff; `BANDS` when the whole range is shown.
    pub fn bands(self, rate: u32) -> usize {
        use crate::analysis::analyzer::BANDS;
        let Some(hz) = self.upper_hz() else {
            return BANDS;
        };
        let high = (rate as f32 / 2.0).clamp(20.0, 20_000.0);
        if hz >= high {
            return BANDS;
        }
        ((hz / 20.0).ln() / (high / 20.0).ln() * BANDS as f32)
            .ceil()
            .clamp(1.0, BANDS as f32) as usize
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SpectrumMode {
    #[default]
    Combined,
    StereoSplit,
}

impl SpectrumMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Combined => Self::StereoSplit,
            Self::StereoSplit => Self::Combined,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Combined => "Combined",
            Self::StereoSplit => "Stereo L/R",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VfdMode {
    #[default]
    Console,
    ScopeDeck,
    Perspective,
    PeakMonitor,
    ArcVu,
}

impl VfdMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Console => Self::ScopeDeck,
            Self::ScopeDeck => Self::Perspective,
            Self::Perspective => Self::PeakMonitor,
            Self::PeakMonitor => Self::ArcVu,
            Self::ArcVu => Self::Console,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Console => "Console",
            Self::ScopeDeck => "Scope Deck",
            Self::Perspective => "Perspective",
            Self::PeakMonitor => "Peak Monitor",
            Self::ArcVu => "Arc VU",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LevelsMode {
    #[default]
    Combined,
    Meters,
    History,
}

impl LevelsMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Combined => Self::Meters,
            Self::Meters => Self::History,
            Self::History => Self::Combined,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Combined => "Combined",
            Self::Meters => "Meters",
            Self::History => "History",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScopeMode {
    #[default]
    Stereo,
    MultiScope,
}

impl ScopeMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Stereo => Self::MultiScope,
            Self::MultiScope => Self::Stereo,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Stereo => "Stereo",
            Self::MultiScope => "Multi-Scope",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Visual {
    Vfd,
    Scope,
    Spectrum,
    OctaveRta,
    Spectrogram,
    Levels,
    Goniometer,
    NoteDots,
    Keyboard,
    Chromagram,
    AnalogVu,
    Demoscene,
    Dash,
}

impl Visual {
    pub const ALL: [Self; 13] = [
        Self::Vfd,
        Self::Dash,
        Self::Scope,
        Self::Levels,
        Self::AnalogVu,
        Self::Goniometer,
        Self::Spectrum,
        Self::OctaveRta,
        Self::Spectrogram,
        Self::Chromagram,
        Self::NoteDots,
        Self::Keyboard,
        Self::Demoscene,
    ];

    pub const fn next(self) -> Self {
        let mut i = 0;
        while i < Self::ALL.len() {
            if matches!(
                (self, Self::ALL[i]),
                (Self::Vfd, Self::Vfd)
                    | (Self::Scope, Self::Scope)
                    | (Self::Spectrum, Self::Spectrum)
                    | (Self::OctaveRta, Self::OctaveRta)
                    | (Self::Spectrogram, Self::Spectrogram)
                    | (Self::Levels, Self::Levels)
                    | (Self::Goniometer, Self::Goniometer)
                    | (Self::NoteDots, Self::NoteDots)
                    | (Self::Keyboard, Self::Keyboard)
                    | (Self::Chromagram, Self::Chromagram)
                    | (Self::AnalogVu, Self::AnalogVu)
                    | (Self::Demoscene, Self::Demoscene)
                    | (Self::Dash, Self::Dash)
            ) {
                return Self::ALL[(i + 1) % Self::ALL.len()];
            }
            i += 1;
        }
        Self::Scope
    }

    pub const fn prev(self) -> Self {
        let mut i = 0;
        while i < Self::ALL.len() {
            if matches!(
                (self, Self::ALL[i]),
                (Self::Vfd, Self::Vfd)
                    | (Self::Scope, Self::Scope)
                    | (Self::Spectrum, Self::Spectrum)
                    | (Self::OctaveRta, Self::OctaveRta)
                    | (Self::Spectrogram, Self::Spectrogram)
                    | (Self::Levels, Self::Levels)
                    | (Self::Goniometer, Self::Goniometer)
                    | (Self::NoteDots, Self::NoteDots)
                    | (Self::Keyboard, Self::Keyboard)
                    | (Self::Chromagram, Self::Chromagram)
                    | (Self::AnalogVu, Self::AnalogVu)
                    | (Self::Demoscene, Self::Demoscene)
                    | (Self::Dash, Self::Dash)
            ) {
                return Self::ALL[(i + Self::ALL.len() - 1) % Self::ALL.len()];
            }
            i += 1;
        }
        Self::Scope
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Vfd => "VFD",
            Self::Scope => "Oscilloscope",
            Self::Spectrum => "Spectrum",
            Self::OctaveRta => "31-Band RTA",
            Self::Spectrogram => "Spectrogram",
            Self::Levels => "Levels",
            Self::Goniometer => "Goniometer",
            Self::NoteDots => "Pitch Roll",
            Self::Keyboard => "88-Key Piano",
            Self::Chromagram => "Chromagram",
            Self::AnalogVu => "Analog VU",
            Self::Demoscene => "Demoscene",
            Self::Dash => "Dashboard",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Vfd => "VFD",
            Self::Scope => "Scope",
            Self::Spectrum => "Spec",
            Self::OctaveRta => "RTA",
            Self::Spectrogram => "Spectro",
            Self::Levels => "Lvl",
            Self::Goniometer => "Gonio",
            Self::NoteDots => "Pitch",
            Self::Keyboard => "Keys",
            Self::Chromagram => "Chroma",
            Self::AnalogVu => "VU",
            Self::Demoscene => "Demo",
            Self::Dash => "Dash",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EngineAbState {
    pub enabled: bool,
    pub slot_a: crate::audio::TrackerEngineChoice,
    pub slot_b: crate::audio::TrackerEngineChoice,
    pub active_b: bool,
}

impl Default for EngineAbState {
    fn default() -> Self {
        Self {
            enabled: false,
            slot_a: crate::audio::TrackerEngineChoice::OpenMpt,
            slot_b: crate::audio::TrackerEngineChoice::LibXmp,
            active_b: false,
        }
    }
}

#[derive(Debug, Default)]
pub enum Overlay {
    #[default]
    None,
    Help {
        scroll: u16,
    },
    Info {
        horizontal: u16,
        vertical: u16,
    },
    Seek {
        text: String,
    },
    Bank(soundfont::Dialog),
    Export(export::Dialog),
    Import(crate::library::import::Dialog),
    Clear,
    Playlist {
        text: String,
        save: bool,
    },
    RenamePlaylist {
        from: String,
        text: String,
    },
    DeletePlaylist {
        name: String,
    },
    Overwrite {
        name: String,
    },
    Recovery {
        settings: bool,
    },
    OutputRecovery,
    Error(ErrorDialog),
    LibrarySources(library::LibrarySourcesDialog),
    Logs(LogsUi),
    Bookmarks {
        selected: usize,
    },
    SettingPicker {
        setting: crate::ui::settings::SettingId,
        selected: usize,
    },
    SettingText {
        setting: crate::ui::settings::SettingId,
        text: String,
        masked: bool,
    },
    Subsongs(SubsongsUi),
    CommandPalette {
        query: String,
        selected: usize,
    },
    Abx(AbxState),
    Stats,
}

#[derive(Debug, Clone, Default)]
pub struct DiscoveryRadioState {
    pub enabled: bool,
    pub clip_secs: u16,
    pub skip_intro_secs: u16,
    pub track_started_at: Option<Instant>,
    pub skipped_intro_for_gen: Option<u64>,
    pub kept_current: bool,
    pub kept_count: usize,
}

#[derive(Debug, Clone)]
pub struct AbxState {
    pub label_a: String,
    pub label_b: String,
    pub is_midi: bool,
    pub tracker_a: crate::audio::TrackerEngineChoice,
    pub tracker_b: crate::audio::TrackerEngineChoice,
    pub x_is_b: bool,
    /// 0 = A, 1 = B, 2 = X
    pub active_slot: u8,
    pub trials: u32,
    pub correct: u32,
    pub last_result: Option<bool>,
}

/// Exact one-tailed binomial p-value for getting at least `correct` out of `trials`
/// at chance probability 0.5.
pub fn binomial_p_value(trials: u32, correct: u32) -> f64 {
    if trials == 0 || correct == 0 {
        return 1.0;
    }
    if correct > trials {
        return 0.0;
    }
    let mut sum = 0.0_f64;
    let mut comb = 1.0_f64;
    let n = trials as f64;
    for k in 0..=trials {
        if k > 0 {
            comb *= (n - (k as f64 - 1.0)) / (k as f64);
        }
        if k >= correct {
            sum += comb;
        }
    }
    (sum * 0.5_f64.powi(trials as i32)).clamp(0.0, 1.0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaletteAction {
    PlayPause,
    Stop,
    NextTrack,
    PrevTrack,
    FeelingLucky,
    ToggleRepeat,
    ToggleShuffle,
    ToggleLiveRec,
    SnapshotVfdPng,
    ToggleMiniMode,
    TabLibrary,
    TabVisualizer,
    TabPatterns,
    TabSettings,
    CycleTheme,
    CycleVisual,
    CycleTrackerEngine,
    ToggleEngineAb,
    ToggleBs2b,
    CycleColorProfile,
    ToggleStereoSwap,
    ToggleMasterEq,
    ToggleLoudnessNorm,
    CycleCrossfade,
    OpenSoundfont,
    OpenExport,
    OpenBookmarks,
    OpenInfo,
    OpenLogs,
    OpenHelp,
    ToggleDiscoveryRadio,
    KeepDiscoveryTrack,
    OpenAbxTest,
    OpenStats,
    ToggleDiscordRpc,
    ToggleScrobbling,
    MidiLearn(crate::persistence::MidiCcTarget),
    ClearMidiBindings,
    LoadPlaylist(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorDialog {
    pub title: String,
    pub context: Option<(String, String)>,
    pub detail: String,
    pub hint: Option<String>,
}

impl ErrorDialog {
    pub fn new(title: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            context: None,
            detail: detail.into(),
            hint: None,
        }
    }

    pub fn with_context(mut self, label: impl Into<String>, value: impl Into<String>) -> Self {
        self.context = Some((label.into(), value.into()));
        self
    }

    pub fn with_optional_context(
        mut self,
        label: impl Into<String>,
        value: Option<String>,
    ) -> Self {
        if let Some(value) = value {
            self.context = Some((label.into(), value));
        }
        self
    }

    pub fn with_hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SubsongsUi {
    pub query: String,
    pub cursor: usize,
    pub filtering: bool,
    pub selected: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogsUi {
    pub filter: crate::platform::logging::LogFilter,
    pub scroll: usize,
    pub follow: bool,
    pub query: String,
    pub search_active: bool,
    pub search_snapshot: Option<String>,
    pub last_seen_rev: u64,
}

impl Default for LogsUi {
    fn default() -> Self {
        Self {
            filter: crate::platform::logging::LogFilter::All,
            scroll: 0,
            follow: true,
            query: String::new(),
            search_active: false,
            search_snapshot: None,
            last_seen_rev: crate::platform::logging::revision(),
        }
    }
}

pub struct App {
    pub browser: Option<crate::files::Browser>,
    pub library_mode: bool,
    pub library: crate::library::LibraryIndex,
    pub library_scanner: Option<crate::library::scanner::LibraryScanner>,
    pub library_watcher: Option<crate::library::scanner::LibraryWatcher>,
    pub library_sources: Vec<crate::persistence::LibrarySource>,
    pub focus: Focus,
    pub active_tab: ActiveTab,
    pub split_view: bool,
    pub split_source: SplitSource,
    pub last_library_tab: ActiveTab,
    pub visual_deck: bool,
    pub visual_cycle: crate::persistence::VisualCycle,
    pub visual_cycle_order: crate::persistence::VisualCycleOrder,
    pub hidden_visuals: Vec<Visual>,
    pub dash_panes: [crate::persistence::DashPane; 4],
    pub(crate) visual_cycle_last: Option<std::time::Instant>,
    pub(crate) visual_cycle_generation: Option<Generation>,
    pub deck_center_mode: crate::ui::fx::DeckCenterMode,
    pub deck_scope_mode: crate::persistence::DeckScopeMode,
    pub deck_panel_policy: crate::persistence::DeckPanelPolicy,
    pub ab_loop: (Option<f64>, Option<f64>),
    pub order_loop: Option<(usize, f64)>,
    pub ab_loop_seek_gen: Option<crate::Generation>,
    pub show_logo: bool,
    pub info_panel: bool,
    pub zen_mode: bool,
    pub info_sample_art: bool,
    pub playlists: PlaylistsUi,
    pub queue_ui: QueueUi,
    pub overlay: Overlay,
    pub modal_cursor: usize,
    pub visual: Visual,
    /// Visualizer channel isolation: `None` analyses the master mix.
    pub visual_channel: Option<usize>,
    /// Stabilise the oscilloscope on a rising edge instead of the newest window.
    pub visual_trigger: bool,
    /// Vertical scope gain: `1` is the recorded amplitude, `4` is a 4x zoom.
    pub visual_scale: u8,
    pub visual_range: SpectrumRange,
    /// Render separate L/R spectra inside the Spectrum view.
    pub visual_scope_mode: ScopeMode,
    pub visual_spectrum_mode: SpectrumMode,
    pub visual_vfd_mode: VfdMode,
    pub visual_levels_mode: LevelsMode,
    pub frozen: bool,
    pub ascii_mode: bool,
    pub safe_glyphs: bool,
    pub low_bandwidth_console: bool,
    pub transparent_bg: bool,
    pub color_depth: crate::ui::ColorDepth,
    pub graphics: crate::persistence::GraphicsProtocol,
    pub graphics_quality: crate::persistence::GraphicsQuality,
    pub kitty_support: crate::ui::KittySupport,
    pub cell_px: crate::ui::CellPixelSize,
    pub graphics_frame: crate::ui::GraphicsFrame,
    pub theme: crate::persistence::Theme,
    pub custom_theme: Option<String>,
    pub theme_overrides: Option<crate::persistence::CustomPalette>,
    pub message: String,
    pub message_until: Option<Instant>,
    pub queue: crate::persistence::LoadedQueue,
    pub storage: persistence::Storage,
    pub add_highlight: Option<(EntryId, Instant)>,
    pub controller: Option<Controller>,
    pub analyzer: Option<Analyzer>,
    pub dsp: Option<crate::analysis::worker::DspWorker>,
    pub dsp_levels: crate::analysis::analyzer::Levels,
    pub visual_state: VisualState,
    pub border_motion: crate::ui::motion::BorderMotion,
    pub ui_fx: crate::ui::fx::UiFx,
    pub bank: Option<PathBuf>,
    pub extra_banks: Vec<PathBuf>,
    pub pending_bank: Option<PathBuf>,
    pub bank_validation: Option<(u64, PathBuf)>,
    pub bank_request_id: u64,
    pub soundfont_info: Option<modtrak_audio_core::midi::SoundFontInfo>,
    pub export_job: Option<export::ExportJob>,
    pub pending_entry: Option<EntryId>,
    pub waiting_bank: bool,
    pub manual_load: bool,
    pub failed_loads: usize,
    pub generation: Option<Generation>,
    pub last_tap: usize,
    pub last_tick: Instant,
    pub quitting: bool,
    pub cli_import: Option<u64>,
    pub folder_import: Option<u64>,
    pub timeline: patterns::TimelineUi,
    pub track_bookmarks: Vec<crate::persistence::TrackBookmark>,
    pub track_loop_regions: Vec<crate::persistence::TrackLoopRegion>,
    pub track_preferred_engine: Option<String>,
    pub track_markers_path: Option<PathBuf>,
    pub track_markers_req: Option<(u64, PathBuf)>,
    track_markers_seq: u64,
    pub subsong_index: usize,
    pub scrolloff: usize,
    pub mouse_enabled: bool,
    pub keymap_mode: crate::persistence::KeymapMode,
    pub keybindings: std::collections::BTreeMap<crate::keymap::Action, crokey::KeyCombination>,
    pub keymap: crate::keymap::Keymap,
    pub startup_tab: crate::persistence::StartupTabChoice,
    pub transport_size: crate::persistence::TransportSize,
    pub ui_density: crate::persistence::UiDensity,
    pub buffer_frames: Option<u32>,
    pub output_device: Option<String>,
    pub available_devices: Vec<String>,
    pub tracker_engine: crate::audio::TrackerEngineChoice,
    pub engine_ab: EngineAbState,
    pub preferred_engine_applied_path: Option<PathBuf>,
    pub overrides_applied_path: Option<PathBuf>,
    pub track_override_active: bool,
    pub track_override_path: Option<PathBuf>,
    pub track_saved_overrides: Option<crate::persistence::TrackOverrides>,
    pub global_baseline: GlobalSynthDspBaseline,
    pub midi_engine: crate::audio::MidiEngineChoice,
    pub midi_out_port: Option<String>,
    pub midi_in_port: Option<String>,
    pub midi_out_ports: Vec<String>,
    pub midi_in_ports: Vec<String>,
    pub midi_in: crate::audio::midi::hardware::MidiInputBridge,
    pub opl_bank: u16,
    pub custom_opl_bank: Option<PathBuf>,
    pub midi_loop_policy: modtrak_audio_core::MidiLoopPolicy,
    pub mpris_enabled: bool,
    pub mpris_active: bool,
    pub mpris: Option<crate::platform::media_controls::MprisBridge>,
    pub ipc: Option<crate::platform::ipc::Server>,
    pub settings_ui: SettingsUi,
    pub queue_scroll: std::cell::Cell<usize>,
    pub transport_remaining: bool,
    pub transport_drag: Option<TransportDrag>,
    pub scrollbar_drag: Option<ScrollbarDrag>,
    pub hit_map: crate::ui::hit_map::UiHitMap,
    pub file_info_cache:
        std::collections::HashMap<PathBuf, Result<crate::audio::InspectedFileInfo, String>>,
    pub file_info_pending: Option<(u64, PathBuf)>,
    pub info_panel_scroll: std::cell::Cell<usize>,
    pub info_panel_target: std::cell::RefCell<Option<PathBuf>>,
    pub tracker_dsp: modtrak_audio_core::TrackerDspConfig,
    pub master_dsp: modtrak_audio_core::MasterDspConfig,
    pub chip_dsp: modtrak_audio_core::ChipDspConfig,
    pub pattern_hex_rows: bool,
    pub pattern_rows_per_beat: u8,
    pub pattern_rows_per_bar: u8,
    pub recording_path: Option<PathBuf>,
    pub mini_mode: bool,
    pub discovery_radio: DiscoveryRadioState,
    pub midi_cc_bindings: Vec<crate::persistence::MidiCcBinding>,
    pub midi_learn_target: Option<crate::persistence::MidiCcTarget>,
    pub midi_channel_programs: [u8; 16],
    pub mute_presets: [Option<u64>; 4],
    /// Live 128-bucket peak envelope (`0..=255`) for the transport Waveform Scrubber bar.
    pub scrubber_envelope: [u8; 128],
    pub scrubber_gen: Option<u64>,
    pub discord_rpc_enabled: bool,
    pub discord_client_id: Option<String>,
    pub scrobble_enabled: bool,
    pub listenbrainz_token: Option<String>,
    pub integrations: crate::platform::integrations::IntegrationsClient,
    pub format_profiles: std::collections::BTreeMap<String, crate::persistence::FormatProfile>,
    pub live_mix: crate::audio::tracker::LiveMixState,
    pub sleep_timer: timer::SleepTimer,
    pub sid_silence_timeout_secs: Option<u16>,
    pub hvsc_root: Option<PathBuf>,
    pub skip_short_subsongs: bool,
    pub allow_queue_duplicates: bool,
    pub desktop_alerts: bool,
    pub terminal_focused: bool,
    /// If true, animations/DSP throttle when the terminal loses focus.
    pub pause_when_unfocused: bool,
    pub gfx_scale_pct: u8,
    pub load_degraded: bool,
    pub dsp_interval_ms: u32,
    pub last_rendered_second: Option<u64>,
    pub dispatch_os_alerts: bool,
    pub pending_track_alert: Option<(Instant, String, String, String)>,
    last_notified_track: Option<String>,
    last_mpris_sync: Option<Instant>,
    alerts: crate::platform::notify::AlertDispatcher,
}

impl Default for App {
    fn default() -> Self {
        Self {
            browser: None,
            library_mode: false,
            library: crate::library::LibraryIndex::new(),
            library_scanner: None,
            library_watcher: None,
            library_sources: Vec::new(),
            focus: Focus::Browser,
            active_tab: ActiveTab::Library,
            split_view: true,
            split_source: SplitSource::Files,
            last_library_tab: ActiveTab::Library,
            visual_deck: true,
            visual_cycle: crate::persistence::VisualCycle::Off,
            visual_cycle_order: crate::persistence::VisualCycleOrder::Sequential,
            hidden_visuals: Vec::new(),
            dash_panes: crate::persistence::DashPane::DEFAULT_LAYOUT,
            visual_cycle_last: None,
            visual_cycle_generation: None,
            visual_channel: None,
            visual_trigger: true,
            visual_scale: 1,
            visual_range: SpectrumRange::Full,
            visual_scope_mode: ScopeMode::Stereo,
            visual_spectrum_mode: SpectrumMode::Combined,
            visual_vfd_mode: VfdMode::Console,
            visual_levels_mode: LevelsMode::Combined,
            deck_center_mode: crate::ui::fx::DeckCenterMode::Spectrum,
            deck_scope_mode: crate::persistence::DeckScopeMode::XyScope,
            deck_panel_policy: crate::persistence::DeckPanelPolicy::KeyHints,
            ab_loop: (None, None),
            order_loop: None,
            ab_loop_seek_gen: None,
            show_logo: true,
            info_panel: false,
            zen_mode: false,
            info_sample_art: false,
            playlists: PlaylistsUi::default(),
            queue_ui: QueueUi::default(),
            overlay: Overlay::None,
            modal_cursor: usize::MAX,
            visual: Visual::Scope,
            frozen: false,
            ascii_mode: false,
            safe_glyphs: false,
            low_bandwidth_console: false,
            transparent_bg: false,
            color_depth: crate::ui::ColorDepth::TrueColor,
            graphics: crate::persistence::GraphicsProtocol::Auto,
            graphics_quality: crate::persistence::GraphicsQuality::Native,
            kitty_support: crate::ui::KittySupport::None,
            cell_px: crate::ui::CellPixelSize::default(),
            graphics_frame: Vec::new(),
            theme: crate::persistence::Theme::Classic,
            custom_theme: None,
            theme_overrides: None,
            message: String::new(),
            message_until: None,
            queue: crate::persistence::LoadedQueue::new(Queue::new()),
            storage: persistence::Storage::default(),
            add_highlight: None,
            controller: None,
            analyzer: None,
            dsp: None,
            dsp_levels: crate::analysis::analyzer::Levels::default(),
            visual_state: VisualState::new(Visual::Scope),
            border_motion: crate::ui::motion::BorderMotion::default(),
            ui_fx: crate::ui::fx::UiFx::default(),
            bank: None,
            extra_banks: Vec::new(),
            pending_bank: None,
            bank_validation: None,
            bank_request_id: 0,
            soundfont_info: None,
            export_job: None,
            pending_entry: None,
            waiting_bank: false,
            manual_load: false,
            failed_loads: 0,
            generation: None,
            last_tap: 0,
            last_tick: Instant::now(),
            quitting: false,
            cli_import: None,
            folder_import: None,
            timeline: patterns::TimelineUi::default(),
            track_bookmarks: Vec::new(),
            track_loop_regions: Vec::new(),
            track_preferred_engine: None,
            track_markers_path: None,
            track_markers_req: None,
            track_markers_seq: 0,
            subsong_index: 0,
            scrolloff: 3,
            mouse_enabled: true,
            keymap_mode: crate::persistence::KeymapMode::Vim,
            keybindings: std::collections::BTreeMap::new(),
            keymap: crate::keymap::Keymap::default(),
            startup_tab: crate::persistence::StartupTabChoice::Library,
            transport_size: crate::persistence::TransportSize::Auto,
            ui_density: crate::persistence::UiDensity::Normal,
            buffer_frames: None,
            output_device: None,
            available_devices: Vec::new(),
            tracker_engine: crate::audio::TrackerEngineChoice::default(),
            engine_ab: EngineAbState::default(),
            preferred_engine_applied_path: None,
            overrides_applied_path: None,
            track_override_active: false,
            track_override_path: None,
            track_saved_overrides: None,
            global_baseline: GlobalSynthDspBaseline::default(),
            midi_engine: crate::audio::MidiEngineChoice::default(),
            midi_out_port: None,
            midi_in_port: None,
            midi_out_ports: Vec::new(),
            midi_in_ports: Vec::new(),
            midi_in: crate::audio::midi::hardware::MidiInputBridge::disabled(),
            opl_bank: 0,
            custom_opl_bank: None,
            midi_loop_policy: modtrak_audio_core::MidiLoopPolicy::default(),
            mpris_enabled: true,
            mpris_active: false,
            mpris: None,
            ipc: None,
            settings_ui: SettingsUi::default(),
            queue_scroll: std::cell::Cell::new(0),
            transport_remaining: false,
            transport_drag: None,
            scrollbar_drag: None,
            hit_map: crate::ui::hit_map::UiHitMap::default(),
            file_info_cache: std::collections::HashMap::new(),
            file_info_pending: None,
            info_panel_scroll: std::cell::Cell::new(0),
            info_panel_target: std::cell::RefCell::new(None),
            tracker_dsp: modtrak_audio_core::TrackerDspConfig::default(),
            master_dsp: modtrak_audio_core::MasterDspConfig::default(),
            chip_dsp: modtrak_audio_core::ChipDspConfig::default(),
            pattern_hex_rows: false,
            pattern_rows_per_beat: 4,
            pattern_rows_per_bar: 16,
            recording_path: None,
            mini_mode: false,
            discovery_radio: DiscoveryRadioState {
                enabled: false,
                clip_secs: 30,
                skip_intro_secs: 15,
                track_started_at: None,
                skipped_intro_for_gen: None,
                kept_current: false,
                kept_count: 0,
            },
            midi_cc_bindings: Vec::new(),
            midi_learn_target: None,
            midi_channel_programs: [0; 16],
            mute_presets: [None; 4],
            scrubber_envelope: [0; 128],
            scrubber_gen: None,
            discord_rpc_enabled: false,
            discord_client_id: None,
            scrobble_enabled: false,
            listenbrainz_token: None,
            integrations: crate::platform::integrations::IntegrationsClient::default(),
            format_profiles: std::collections::BTreeMap::new(),
            live_mix: crate::audio::tracker::LiveMixState::default(),
            sleep_timer: timer::SleepTimer::default(),
            sid_silence_timeout_secs: None,
            hvsc_root: None,
            skip_short_subsongs: false,
            allow_queue_duplicates: false,
            desktop_alerts: false,
            terminal_focused: true,
            pause_when_unfocused: std::env::var_os("MODTRAK_PAUSE_UNFOCUSED")
                .is_some_and(|v| v != "0"),
            gfx_scale_pct: 100,
            load_degraded: false,
            dsp_interval_ms: 12,
            last_rendered_second: None,
            dispatch_os_alerts: false,
            pending_track_alert: None,
            last_notified_track: None,
            last_mpris_sync: None,
            alerts: crate::platform::notify::AlertDispatcher::default(),
        }
    }
}

impl App {
    pub fn set_notice(&mut self, msg: impl Into<String>) {
        self.message = msg.into();
        self.message_until = Some(Instant::now() + std::time::Duration::from_secs(3));
    }

    /// Record a fatal or user-blocking error and present the reusable error
    /// modal when no higher-priority interactive modal is already open.
    pub fn report_error(&mut self, dialog: ErrorDialog) {
        self.message = format!("! ERROR {}", dialog.detail);
        self.message_until = None;
        if matches!(self.overlay, Overlay::None | Overlay::Error(_)) {
            self.overlay = Overlay::Error(dialog);
        }
    }
    pub const fn vim_keys(&self) -> bool {
        self.keymap_mode.is_vim()
    }

    pub fn rebuild_keymap(&mut self) {
        match crate::keymap::Keymap::build(self.keymap_mode, &self.keybindings) {
            Ok(km) => self.keymap = km,
            Err(err) => {
                self.keymap = crate::keymap::Keymap::from_mode(self.keymap_mode);
                self.message = format!("Keymap error: {err}");
            }
        }
    }

    pub fn kitty_graphics_active(&self) -> bool {
        if self.ascii_mode
            || self.safe_glyphs
            || self.low_bandwidth_console
            || self.color_depth != crate::ui::ColorDepth::TrueColor
            || !self.cell_px.is_valid()
        {
            return false;
        }
        match self.graphics {
            crate::persistence::GraphicsProtocol::Auto => self.kitty_support.is_available(),
            crate::persistence::GraphicsProtocol::Kitty
            | crate::persistence::GraphicsProtocol::Sixel
            | crate::persistence::GraphicsProtocol::ITerm2 => true,
            crate::persistence::GraphicsProtocol::Off => false,
        }
    }

    pub fn effective_kitty_support(&self) -> crate::ui::KittySupport {
        if !self.kitty_graphics_active() {
            return crate::ui::KittySupport::None;
        }
        match self.graphics {
            crate::persistence::GraphicsProtocol::Auto => self.kitty_support,
            crate::persistence::GraphicsProtocol::Kitty => {
                if self.kitty_support.is_kitty() {
                    self.kitty_support
                } else {
                    crate::ui::KittySupport::DirectCompressed
                }
            }
            crate::persistence::GraphicsProtocol::Sixel => crate::ui::KittySupport::Sixel,
            crate::persistence::GraphicsProtocol::ITerm2 => crate::ui::KittySupport::ITerm2,
            crate::persistence::GraphicsProtocol::Off => crate::ui::KittySupport::None,
        }
    }

    pub fn vfd_available(&self) -> bool {
        self.effective_kitty_support().is_available() && !self.ascii_mode
    }

    pub fn is_visual_enabled(&self, mode: Visual) -> bool {
        (mode != Visual::Vfd || self.vfd_available()) && !self.hidden_visuals.contains(&mode)
    }

    pub fn enabled_visuals(&self) -> Vec<Visual> {
        let mut enabled: Vec<Visual> = Visual::ALL
            .into_iter()
            .filter(|&v| self.is_visual_enabled(v))
            .collect();
        if enabled.is_empty() {
            enabled.push(Visual::Spectrum);
        }
        enabled
    }

    pub fn toggle_visual_visible(&mut self, mode: Visual) -> bool {
        if let Some(pos) = self.hidden_visuals.iter().position(|&v| v == mode) {
            self.hidden_visuals.remove(pos);
            return true;
        }
        let enabled = self.enabled_visuals();
        if enabled.len() <= 1 && enabled.contains(&mode) {
            self.message = "At least one visualizer tab must stay enabled".to_owned();
            return false;
        }
        self.hidden_visuals.push(mode);
        if self.visual == mode
            && let Some(first) = self.enabled_visuals().first().copied()
        {
            self.set_visual(first);
        }
        true
    }

    pub fn step_visual(&mut self, forward: bool) {
        let enabled = self.enabled_visuals();
        if enabled.len() <= 1 {
            if let Some(&only) = enabled.first()
                && self.visual != only
            {
                self.set_visual(only);
            }
            return;
        }
        let pos = enabled.iter().position(|&v| v == self.visual);
        let next = match pos {
            Some(idx) => {
                if forward {
                    enabled[(idx + 1) % enabled.len()]
                } else {
                    enabled[(idx + enabled.len() - 1) % enabled.len()]
                }
            }
            None => enabled[0],
        };
        self.set_visual(next);
    }

    pub fn sync_live_mix(&self) {
        if let Some(controller) = &self.controller {
            controller.set_live_mix(self.live_mix.clone());
        }
    }

    pub fn sync_loop_live_mix(&mut self) {
        let user_ab = matches!(self.ab_loop, (Some(_), Some(_))) || self.order_loop.is_some();
        if self.live_mix.midi_loop_policy != self.midi_loop_policy
            || self.live_mix.user_ab_loop != user_ab
        {
            self.live_mix.midi_loop_policy = self.midi_loop_policy;
            self.live_mix.user_ab_loop = user_ab;
            self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
            self.sync_live_mix();
        }
    }

    pub fn sync_repeat_one(&self) {
        if let Some(controller) = &self.controller {
            let enabled = self.queue.repeat() == crate::queue::Repeat::One
                && !self.sleep_timer.is_end_of_track();
            controller.set_repeat_one(enabled);
        }
    }

    pub fn toggle_channel_mute(&mut self, ch: usize) {
        self.live_mix.toggle_mute(ch);
        self.sync_live_mix();
    }

    pub fn toggle_channel_solo(&mut self, ch: usize) {
        self.live_mix.toggle_solo(ch);
        self.sync_live_mix();
    }

    pub fn unmute_all_channels(&mut self) {
        self.live_mix.unmute_all();
        self.sync_live_mix();
    }

    pub const fn timeline_visible(&self) -> bool {
        matches!(self.active_tab, ActiveTab::Timeline)
    }

    /// True when the UI should run at full animation rate.
    pub const fn animating_allowed(&self) -> bool {
        self.terminal_focused || !self.pause_when_unfocused
    }

    pub const fn is_playlists_focused(&self) -> bool {
        matches!(self.active_tab, ActiveTab::Library)
            && matches!(self.split_source, SplitSource::Playlists)
            && matches!(self.focus, Focus::Browser)
    }

    pub const fn is_files_focused(&self) -> bool {
        matches!(self.active_tab, ActiveTab::Library)
            && matches!(self.split_source, SplitSource::Files)
            && matches!(self.focus, Focus::Browser)
    }

    pub const fn is_queue_focused(&self) -> bool {
        self.active_tab.is_library() && matches!(self.focus, Focus::Queue)
    }

    pub fn open_command_palette(&mut self) {
        self.overlay = Overlay::CommandPalette {
            query: String::new(),
            selected: 0,
        };
    }

    /// Picks a random track from the indexed library (preferring unplayed tracks) or current queue.
    pub fn play_feeling_lucky(&mut self) {
        use rand::Rng as _;
        let mut rng = rand::rng();
        let lib_entries = self.library.entries();
        if !lib_entries.is_empty() {
            let unplayed: Vec<usize> = lib_entries
                .iter()
                .enumerate()
                .filter(|(_, e)| e.last_played_secs == 0)
                .map(|(i, _)| i)
                .collect();
            let chosen_idx = if !unplayed.is_empty() {
                unplayed[rng.random_range(0..unplayed.len())]
            } else {
                rng.random_range(0..lib_entries.len())
            };
            let entry = &lib_entries[chosen_idx];
            let path = entry.path.clone();
            let title = entry.title.clone();
            let dur = entry.duration;
            if let Ok(id) = self.queue.append(path, title.clone(), dur) {
                self.play_entry(id);
                self.message = format!("Lucky pick: {title}");
                return;
            }
        }
        let entries = self.queue.entries();
        if !entries.is_empty() {
            let idx = rng.random_range(0..entries.len());
            let id = entries[idx].id;
            let title = entries[idx].title.clone();
            self.play_entry(id);
            self.message = format!("Lucky pick: {title}");
        } else {
            self.message = "No tracks in library or queue for Lucky pick".to_owned();
        }
    }

    pub fn palette_items(&self, query: &str) -> Vec<(String, &'static str, PaletteAction)> {
        let mut all: Vec<(String, &'static str, PaletteAction)> = vec![
            ("Play / Pause".to_owned(), "Playback", PaletteAction::PlayPause),
            ("Stop Playback".to_owned(), "Playback", PaletteAction::Stop),
            ("Next Track".to_owned(), "Playback", PaletteAction::NextTrack),
            ("Previous Track".to_owned(), "Playback", PaletteAction::PrevTrack),
            ("I'm Feeling Lucky (Random Track)".to_owned(), "Playback", PaletteAction::FeelingLucky),
            ("Toggle Discovery Radio (30s Sampler)".to_owned(), "Playback", PaletteAction::ToggleDiscoveryRadio),
            ("Discovery Radio: Keep & Star Track".to_owned(), "Playback", PaletteAction::KeepDiscoveryTrack),
            ("Blind ABX Engine Test".to_owned(), "Engine", PaletteAction::OpenAbxTest),
            ("Listening Stats & Duplicate Finder".to_owned(), "Library", PaletteAction::OpenStats),
            ("Toggle Discord Rich Presence (Opt-in)".to_owned(), "System", PaletteAction::ToggleDiscordRpc),
            ("Toggle ListenBrainz / Offline Scrobbling (Opt-in)".to_owned(), "System", PaletteAction::ToggleScrobbling),
            ("MIDI Learn: Master Volume".to_owned(), "MIDI", PaletteAction::MidiLearn(crate::persistence::MidiCcTarget::MasterVolume)),
            ("MIDI Learn: Play / Pause".to_owned(), "MIDI", PaletteAction::MidiLearn(crate::persistence::MidiCcTarget::PlayPause)),
            ("MIDI Learn: Next Track".to_owned(), "MIDI", PaletteAction::MidiLearn(crate::persistence::MidiCcTarget::NextTrack)),
            ("MIDI Learn: Tape Varispeed".to_owned(), "MIDI", PaletteAction::MidiLearn(crate::persistence::MidiCcTarget::Varispeed)),
            ("MIDI Learn: EQ Bass".to_owned(), "MIDI", PaletteAction::MidiLearn(crate::persistence::MidiCcTarget::EqBass)),
            ("MIDI Learn: EQ Treble".to_owned(), "MIDI", PaletteAction::MidiLearn(crate::persistence::MidiCcTarget::EqTreble)),
            ("Clear All MIDI CC Bindings".to_owned(), "MIDI", PaletteAction::ClearMidiBindings),
            ("Cycle Repeat Mode".to_owned(), "Playback", PaletteAction::ToggleRepeat),
            ("Toggle Shuffle".to_owned(), "Playback", PaletteAction::ToggleShuffle),
            ("Toggle Live Mixdown Recording (REC)".to_owned(), "Export", PaletteAction::ToggleLiveRec),
            ("Snapshot VFD Track Card PNG".to_owned(), "Export", PaletteAction::SnapshotVfdPng),
            ("Toggle Mini-Player Mode".to_owned(), "View", PaletteAction::ToggleMiniMode),
            ("Go to Library".to_owned(), "Tab", PaletteAction::TabLibrary),
            ("Go to Visualizer".to_owned(), "Tab", PaletteAction::TabVisualizer),
            ("Go to Patterns".to_owned(), "Tab", PaletteAction::TabPatterns),
            ("Go to Settings".to_owned(), "Tab", PaletteAction::TabSettings),
            ("Cycle Color Theme".to_owned(), "View", PaletteAction::CycleTheme),
            ("Cycle Visualizer Mode".to_owned(), "View", PaletteAction::CycleVisual),
            ("Cycle Tracker Engine".to_owned(), "Engine", PaletteAction::CycleTrackerEngine),
            ("Toggle Tracker Engine A/B Compare".to_owned(), "Engine", PaletteAction::ToggleEngineAb),
            ("Cycle BS2B Headphone Crossfeed".to_owned(), "DSP", PaletteAction::ToggleBs2b),
            ("Cycle Retro Output Color Profile".to_owned(), "DSP", PaletteAction::CycleColorProfile),
            ("Toggle Swap Stereo L/R".to_owned(), "DSP", PaletteAction::ToggleStereoSwap),
            ("Toggle 3-Band Master EQ".to_owned(), "DSP", PaletteAction::ToggleMasterEq),
            ("Toggle Loudness Normalization".to_owned(), "DSP", PaletteAction::ToggleLoudnessNorm),
            ("Cycle Track Crossfade (Gapless / 2s / 4s / 6s)".to_owned(), "Playback", PaletteAction::CycleCrossfade),
            ("Choose SoundFont (.sf2/.sf3)".to_owned(), "MIDI", PaletteAction::OpenSoundfont),
            ("Export Track to Audio".to_owned(), "Export", PaletteAction::OpenExport),
            ("Bookmarks & Loop Regions".to_owned(), "Patterns", PaletteAction::OpenBookmarks),
            ("Track Info & Release Notes".to_owned(), "View", PaletteAction::OpenInfo),
            ("Open Logs".to_owned(), "System", PaletteAction::OpenLogs),
            ("Open Help & Keybindings".to_owned(), "System", PaletteAction::OpenHelp),
        ];
        for pl in &self.playlists.entries {
            all.push((
                format!("Load Playlist: {}", pl.name),
                "Playlist",
                PaletteAction::LoadPlaylist(pl.name.clone()),
            ));
        }
        let needle = query.trim().to_ascii_lowercase();
        if needle.is_empty() {
            return all;
        }
        let mut scored: Vec<(u32, (String, &'static str, PaletteAction))> = all
            .into_iter()
            .filter_map(|item| {
                let hay = format!("{} {}", item.0, item.1).to_ascii_lowercase();
                fuzzy_subsequence_score(&hay, &needle).map(|s| (s, item))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.0.cmp(&b.1.0)));
        scored.into_iter().map(|(_, item)| item).collect()
    }

    pub fn execute_palette_action(&mut self, action: PaletteAction) {
        self.overlay = Overlay::None;
        match action {
            PaletteAction::PlayPause => self.play_pause(),
            PaletteAction::Stop => self.stop(),
            PaletteAction::NextTrack => self.next_track(),
            PaletteAction::PrevTrack => self.previous_track(),
            PaletteAction::FeelingLucky => self.play_feeling_lucky(),
            PaletteAction::ToggleRepeat => {
                self.queue.cycle_repeat();
                self.commit_state();
            }
            PaletteAction::ToggleShuffle => {
                self.queue.toggle_shuffle();
                self.commit_state();
            }
            PaletteAction::ToggleLiveRec => self.toggle_live_recording(),
            PaletteAction::SnapshotVfdPng => self.export_vfd_snapshot(),
            PaletteAction::ToggleMiniMode => {
                self.mini_mode = !self.mini_mode;
            }
            PaletteAction::TabLibrary => self.set_tab(ActiveTab::Library),
            PaletteAction::TabVisualizer => self.set_tab(ActiveTab::Visualizer),
            PaletteAction::TabPatterns => self.set_tab(ActiveTab::Timeline),
            PaletteAction::TabSettings => self.set_tab(ActiveTab::Settings),
            PaletteAction::CycleTheme => {
                self.theme = self.theme.next();
                self.commit_state();
            }
            PaletteAction::CycleVisual => {
                self.step_visual(true);
            }
            PaletteAction::CycleTrackerEngine => {
                self.cycle_tracker_engine_hot();
            }
            PaletteAction::ToggleEngineAb => {
                self.toggle_engine_ab();
            }
            PaletteAction::ToggleBs2b => {
                self.master_dsp.bs2b = self.master_dsp.bs2b.step(true);
                self.live_mix.master_dsp = self.master_dsp.clone();
                self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
                self.sync_live_mix();
                self.message = format!("Headphone crossfeed: {}", self.master_dsp.bs2b.label());
            }
            PaletteAction::CycleColorProfile => {
                self.master_dsp.color_profile = self.master_dsp.color_profile.step(true);
                self.live_mix.master_dsp = self.master_dsp.clone();
                self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
                self.sync_live_mix();
                self.message = format!("Retro color: {}", self.master_dsp.color_profile.label());
            }
            PaletteAction::ToggleStereoSwap => {
                self.master_dsp.stereo_swap = !self.master_dsp.stereo_swap;
                self.live_mix.master_dsp = self.master_dsp.clone();
                self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
                self.sync_live_mix();
                self.message = format!(
                    "Stereo L/R swap: {}",
                    if self.master_dsp.stereo_swap { "On" } else { "Off" }
                );
            }
            PaletteAction::ToggleMasterEq => {
                self.master_dsp.eq_enabled = !self.master_dsp.eq_enabled;
                self.live_mix.master_dsp = self.master_dsp.clone();
                self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
                self.sync_live_mix();
                self.message = format!(
                    "Master EQ: {}",
                    if self.master_dsp.eq_enabled { "On" } else { "Off" }
                );
            }
            PaletteAction::ToggleLoudnessNorm => {
                self.master_dsp.loudness_norm = !self.master_dsp.loudness_norm;
                self.live_mix.master_dsp = self.master_dsp.clone();
                self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
                self.sync_live_mix();
                self.message = format!(
                    "Loudness norm: {}",
                    if self.master_dsp.loudness_norm { "On" } else { "Off" }
                );
            }
            PaletteAction::CycleCrossfade => {
                let next = if self.master_dsp.crossfade_secs < 1.0 {
                    2.0
                } else if self.master_dsp.crossfade_secs < 3.0 {
                    4.0
                } else if self.master_dsp.crossfade_secs < 5.0 {
                    6.0
                } else {
                    0.0
                };
                self.master_dsp.crossfade_secs = next;
                self.live_mix.master_dsp = self.master_dsp.clone();
                self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
                self.sync_live_mix();
                self.commit_state();
                self.message = if next == 0.0 {
                    "Crossfade: Off (Gapless)".to_owned()
                } else {
                    format!("Crossfade: {next:.0}s (Equal-Power)")
                };
            }
            PaletteAction::OpenSoundfont => self.open_bank(),
            PaletteAction::OpenExport => self.open_export(),
            PaletteAction::OpenBookmarks => self.open_bookmarks_overlay(),
            PaletteAction::OpenInfo => {
                self.overlay = Overlay::Info {
                    vertical: 0,
                    horizontal: 0,
                };
            }
            PaletteAction::OpenLogs => {
                self.overlay = Overlay::Logs(LogsUi::default());
            }
            PaletteAction::OpenHelp => {
                self.overlay = Overlay::Help { scroll: 0 };
            }
            PaletteAction::ToggleDiscoveryRadio => self.toggle_discovery_radio(),
            PaletteAction::KeepDiscoveryTrack => self.keep_discovery_track(),
            PaletteAction::OpenAbxTest => self.open_abx_overlay(),
            PaletteAction::OpenStats => {
                self.overlay = Overlay::Stats;
            }
            PaletteAction::ToggleDiscordRpc => {
                self.discord_rpc_enabled = !self.discord_rpc_enabled;
                self.integrations.configure(
                    self.discord_rpc_enabled,
                    self.discord_client_id.clone(),
                    self.scrobble_enabled,
                    None,
                );
                self.commit_state();
                self.message = format!(
                    "Discord Rich Presence: {}",
                    if self.discord_rpc_enabled { "Enabled" } else { "Disabled" }
                );
            }
            PaletteAction::ToggleScrobbling => {
                self.scrobble_enabled = !self.scrobble_enabled;
                self.integrations.configure(
                    self.discord_rpc_enabled,
                    self.discord_client_id.clone(),
                    self.scrobble_enabled,
                    None,
                );
                self.commit_state();
                self.message = format!(
                    "Scrobbling: {}",
                    if self.scrobble_enabled { "Enabled" } else { "Disabled" }
                );
            }
            PaletteAction::MidiLearn(target) => {
                self.midi_learn_target = Some(target);
                self.message = format!(
                    "MIDI Learn armed for {}: move a knob/fader on your USB MIDI controller",
                    target.label()
                );
            }
            PaletteAction::ClearMidiBindings => {
                self.midi_cc_bindings.clear();
                self.midi_learn_target = None;
                self.commit_state();
                self.message = "Cleared all MIDI CC controller bindings".to_owned();
            }
            PaletteAction::LoadPlaylist(name) => {
                self.playlist_action(name, PlaylistOp::Load(LoadMode::Replace), false);
            }
        }
    }

    pub fn toggle_discovery_radio(&mut self) {
        self.discovery_radio.enabled = !self.discovery_radio.enabled;
        self.discovery_radio.track_started_at = Some(Instant::now());
        self.discovery_radio.skipped_intro_for_gen = None;
        self.discovery_radio.kept_current = false;
        if self.discovery_radio.enabled {
            self.message = format!(
                "Discovery Radio ON ({}s clips, Alt+K to keep/star)",
                self.discovery_radio.clip_secs
            );
            let playing = self
                .controller
                .as_ref()
                .is_some_and(|c| matches!(c.current().state, crate::audio::State::Playing));
            if !playing {
                self.play_feeling_lucky();
            }
        } else {
            self.message = format!(
                "Discovery Radio OFF ({} tracks kept)",
                self.discovery_radio.kept_count
            );
        }
    }

    pub fn keep_discovery_track(&mut self) {
        self.discovery_radio.kept_current = true;
        self.discovery_radio.kept_count = self.discovery_radio.kept_count.saturating_add(1);
        if let Some(path) = self.active_marker_path() {
            self.library.set_favorite(&path, true);
            self.storage
                .track_user_data
                .entry(path.clone())
                .and_modify(|e| e.0 = true)
                .or_insert((true, 0));
            if !self.storage.startup_options.no_save
                && let Some(browser) = &self.browser
            {
                browser.set_track_favorite(path, true);
            }
        }
        self.message = format!(
            "Kept & starred track! (Discovery kept: {})",
            self.discovery_radio.kept_count
        );
    }

    pub fn open_abx_overlay(&mut self) {
        use rand::Rng as _;
        let is_midi = self
            .controller
            .as_ref()
            .is_some_and(|c| matches!(c.current().track, Some(crate::audio::Track::Midi { .. })));
        let (label_a, label_b, tracker_a, tracker_b) = if is_midi {
            (
                "SoundFont".to_owned(),
                "OPL3 FM".to_owned(),
                self.tracker_engine,
                self.tracker_engine,
            )
        } else {
            let engines = crate::audio::registry::available_tracker_engines();
            if engines.len() < 2 {
                self.message = "ABX test requires at least 2 tracker engines".to_owned();
                return;
            }
            let a = if engines.contains(&self.tracker_engine) {
                self.tracker_engine
            } else {
                engines[0]
            };
            let b = engines
                .iter()
                .copied()
                .find(|&e| e != a)
                .unwrap_or(engines[0]);
            (a.label().to_owned(), b.label().to_owned(), a, b)
        };
        let x_is_b = rand::rng().random_bool(0.5);
        self.overlay = Overlay::Abx(AbxState {
            label_a,
            label_b,
            is_midi,
            tracker_a,
            tracker_b,
            x_is_b,
            active_slot: 0,
            trials: 0,
            correct: 0,
            last_result: None,
        });
    }

    pub fn abx_listen(&mut self, slot: u8) {
        let Some((is_midi, use_b, tracker_a, tracker_b)) = (match &mut self.overlay {
            Overlay::Abx(st) => {
                st.active_slot = slot;
                let use_b = match slot {
                    0 => false,
                    1 => true,
                    _ => st.x_is_b,
                };
                Some((st.is_midi, use_b, st.tracker_a, st.tracker_b))
            }
            _ => None,
        }) else {
            return;
        };
        if is_midi {
            self.midi_engine = if use_b {
                crate::audio::MidiEngineChoice::YmfMidi
            } else {
                crate::audio::MidiEngineChoice::SoundFont
            };
            let _ = self.reload_current_for_engine_change(false);
        } else {
            self.tracker_engine = if use_b { tracker_b } else { tracker_a };
            let _ = self.reload_current_for_engine_change(true);
        }
    }

    pub fn abx_guess(&mut self, guess_b: bool) {
        use rand::Rng as _;
        if let Overlay::Abx(st) = &mut self.overlay {
            let hit = st.x_is_b == guess_b;
            st.trials = st.trials.saturating_add(1);
            if hit {
                st.correct = st.correct.saturating_add(1);
            }
            st.last_result = Some(hit);
            st.x_is_b = rand::rng().random_bool(0.5);
            st.active_slot = 2;
        }
        self.abx_listen(2);
    }

    pub fn apply_midi_cc(&mut self, channel: u8, cc: u8, value: u8) -> bool {
        use crate::persistence::{MidiCcBinding, MidiCcTarget};
        if let Some(target) = self.midi_learn_target.take() {
            self.midi_cc_bindings.retain(|b| b.target != target);
            self.midi_cc_bindings.push(MidiCcBinding {
                channel: Some(channel),
                cc,
                target,
            });
            self.commit_state();
            self.message = format!(
                "MIDI Learned: Ch {} CC {cc} -> {}",
                channel + 1,
                target.label()
            );
            return true;
        }
        let Some(binding) = self
            .midi_cc_bindings
            .iter()
            .copied()
            .find(|b| b.cc == cc && b.channel.is_none_or(|c| c == channel))
        else {
            return false;
        };
        let norm = f32::from(value) / 127.0;
        match binding.target {
            MidiCcTarget::MasterVolume => {
                if let Some(controller) = &mut self.controller {
                    controller.set_gain(norm);
                }
            }
            MidiCcTarget::EqBass => {
                self.master_dsp.eq_enabled = true;
                self.master_dsp.eq_low_db = (norm * 24.0 - 12.0).clamp(-12.0, 12.0);
                self.live_mix.master_dsp = self.master_dsp.clone();
                self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
                self.sync_live_mix();
            }
            MidiCcTarget::EqMid => {
                self.master_dsp.eq_enabled = true;
                self.master_dsp.eq_mid_db = (norm * 24.0 - 12.0).clamp(-12.0, 12.0);
                self.live_mix.master_dsp = self.master_dsp.clone();
                self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
                self.sync_live_mix();
            }
            MidiCcTarget::EqTreble => {
                self.master_dsp.eq_enabled = true;
                self.master_dsp.eq_high_db = (norm * 24.0 - 12.0).clamp(-12.0, 12.0);
                self.live_mix.master_dsp = self.master_dsp.clone();
                self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
                self.sync_live_mix();
            }
            MidiCcTarget::Varispeed => {
                self.master_dsp.varispeed = (0.5 + norm * 1.5).clamp(0.5, 2.0);
                self.live_mix.master_dsp = self.master_dsp.clone();
                self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
                self.sync_live_mix();
            }
            MidiCcTarget::StereoSep => {
                self.tracker_dsp.stereo_separation = (norm * 200.0).round() as u16;
                self.live_mix.dsp = self.tracker_dsp.clone();
                self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
                self.sync_live_mix();
            }
            MidiCcTarget::PlayPause if value >= 64 => self.play_pause(),
            MidiCcTarget::NextTrack if value >= 64 => self.next_track(),
            MidiCcTarget::PrevTrack if value >= 64 => self.previous_track(),
            MidiCcTarget::MuteChannel(ch) if value >= 64 => {
                self.toggle_channel_mute(usize::from(ch));
            }
            _ => {}
        }
        true
    }

    pub fn save_mute_preset(&mut self, slot: usize) {
        if slot >= self.mute_presets.len() {
            return;
        }
        let mut mask = 0u64;
        for (ch, cfg) in self.live_mix.channels.iter().enumerate().take(64) {
            if cfg.muted {
                mask |= 1u64 << ch;
            }
        }
        self.mute_presets[slot] = Some(mask);
        self.message = format!("Saved mute preset [{}]", slot + 1);
    }

    pub fn recall_mute_preset(&mut self, slot: usize) {
        let Some(Some(mask)) = self.mute_presets.get(slot).copied() else {
            self.message = format!("Mute preset [{}] is empty (Shift+{} to save)", slot + 1, slot + 1);
            return;
        };
        for (ch, cfg) in self.live_mix.channels.iter_mut().enumerate().take(64) {
            cfg.muted = (mask & (1u64 << ch)) != 0;
        }
        self.live_mix.solo_mask = 0;
        self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
        self.sync_live_mix();
        self.message = format!("Recalled mute preset [{}]", slot + 1);
    }

    pub fn is_filter_editing(&self) -> bool {
        if self.active_tab == ActiveTab::Settings {
            return self.settings_ui.filter_active;
        }
        if !self.active_tab.is_library() {
            return false;
        }
        if self.is_playlists_focused() {
            self.playlists.filter_active
        } else if self.focus == Focus::Queue {
            self.queue_ui.search_active
        } else if self.is_files_focused() {
            if self.library_mode {
                self.library.filter_active
            } else {
                self.browser.as_ref().is_some_and(|b| b.filter_active)
            }
        } else {
            false
        }
    }

    pub fn commit_active_filters(&mut self) {
        if self.library.filter_active {
            self.library.apply_filter();
        }
        if let Some(browser) = &mut self.browser
            && browser.filter_active
        {
            browser.commit_filter();
        }
        if self.playlists.filter_active {
            self.playlists.commit_filter();
        }
        if self.queue_ui.search_active {
            self.commit_queue_search();
        }
        if self.settings_ui.filter_active {
            self.settings_ui.commit_filter();
        }
    }

    pub fn queue_matching_ids(&self) -> Vec<EntryId> {
        if self.queue_ui.query.is_empty() {
            return Vec::new();
        }
        self.queue
            .entries()
            .iter()
            .filter(|entry| crate::files::matches_query(&entry.title, &self.queue_ui.query))
            .map(|entry| entry.id)
            .collect()
    }

    pub fn start_queue_search(&mut self) {
        if !self.queue_ui.search_active {
            self.queue_ui.search_snapshot =
                Some((self.queue_ui.query.clone(), self.queue.selected()));
            self.queue_ui.search_active = true;
        }
    }

    pub fn update_queue_search(&mut self, query: String) {
        self.queue_ui.query = query;
        if !self.queue_ui.query.is_empty() {
            let matches = self.queue_matching_ids();
            if let Some(&first) = matches.first() {
                let on_match = self
                    .queue
                    .selected()
                    .is_some_and(|sel| matches.contains(&sel));
                if !on_match {
                    self.queue.select(first);
                }
                self.queue_ui.center_on_next_draw.set(true);
            }
        }
    }

    pub fn step_queue_match(&mut self, forward: bool) -> bool {
        let matches = self.queue_matching_ids();
        let (Some(&first), Some(&last)) = (matches.first(), matches.last()) else {
            if !self.queue_ui.query.is_empty() {
                self.message = format!("No queue matches for \"{}\"", self.queue_ui.query);
            }
            return false;
        };
        let entries = self.queue.entries();
        let selected_idx = self
            .queue
            .selected()
            .and_then(|sel| entries.iter().position(|e| e.id == sel));
        let next_id = if forward {
            selected_idx
                .and_then(|pos| {
                    entries
                        .iter()
                        .skip(pos + 1)
                        .find(|e| matches.contains(&e.id))
                        .map(|e| e.id)
                })
                .unwrap_or(first)
        } else {
            selected_idx
                .and_then(|pos| {
                    entries
                        .iter()
                        .take(pos)
                        .rfind(|e| matches.contains(&e.id))
                        .map(|e| e.id)
                })
                .unwrap_or(last)
        };
        self.queue.select(next_id);
        self.queue_ui.center_on_next_draw.set(true);
        true
    }

    pub fn commit_queue_search(&mut self) {
        self.queue_ui.search_snapshot = None;
        self.queue_ui.search_active = false;
        if !self.queue_ui.query.is_empty() && self.queue_matching_ids().is_empty() {
            self.message = format!("No queue matches for \"{}\"", self.queue_ui.query);
        }
    }

    pub fn cancel_queue_search(&mut self) {
        let (prev_q, prev_sel) = self.queue_ui.search_snapshot.take().unwrap_or_default();
        self.queue_ui.search_active = false;
        self.queue_ui.query = prev_q;
        if let Some(id) = prev_sel {
            self.queue.select(id);
            self.queue_ui.center_on_next_draw.set(true);
        }
    }

    pub fn clear_queue_search(&mut self) {
        self.queue_ui.search_snapshot = None;
        self.queue_ui.search_active = false;
        self.queue_ui.query.clear();
    }

    fn push_queue_undo(&mut self, undo: QueueUndo) {
        if self.queue_ui.undo_stack.len() >= 20 {
            self.queue_ui.undo_stack.remove(0);
        }
        self.queue_ui.undo_stack.push(undo);
    }

    pub fn remove_selected_from_queue(&mut self) {
        let Some(id) = self.queue.selected() else {
            return;
        };
        let Some((index, entry)) = self
            .queue
            .entries()
            .iter()
            .enumerate()
            .find(|(_, e)| e.id == id)
            .map(|(i, e)| (i, e.clone()))
        else {
            return;
        };
        let foreign = self.queue.take_foreign(id);
        let title = entry.title.clone();
        self.push_queue_undo(QueueUndo {
            entries: vec![RemovedQueueEntry {
                index,
                entry,
                foreign,
            }],
            label: title.clone(),
        });
        let action = self.queue.remove(id);
        self.execute(action, true);
        self.message = format!("Removed \"{title}\" (u undo)");
    }

    pub fn set_frozen(&mut self, frozen: bool) {
        self.frozen = frozen;
        self.visual_state.set_frozen(frozen);
        if !frozen && let Some(analyzer) = &mut self.analyzer {
            analyzer.set_frequency_enabled(false);
        }
        self.frequency_mode();
    }

    pub fn apply_custom_theme(&mut self) {
        let base = crate::ui::builtin_palette(self.theme);
        let mut pal = base;
        let mut active = false;
        if let Some(ref name) = self.custom_theme
            && let Some((config_dir, _)) = crate::persistence::locations()
        {
            match crate::persistence::load_custom_theme(&config_dir, name) {
                Ok(custom) => match custom.apply_to(pal) {
                    Ok(next) => {
                        pal = next;
                        active = true;
                    }
                    Err(msg) => {
                        self.message = format!("Theme '{name}' error: {msg}");
                    }
                },
                Err(err) => {
                    self.message = format!("Theme '{name}' load error: {err}");
                }
            }
        }
        if let Some(ref overrides) = self.theme_overrides {
            match overrides.apply_to(pal) {
                Ok(next) => {
                    pal = next;
                    active = true;
                }
                Err(msg) => {
                    self.message = format!("Theme override error: {msg}");
                }
            }
        }
        crate::ui::set_custom_palette(active.then_some(pal));
    }

    pub fn step_theme(&mut self, forward: bool) {
        self.theme = self.theme.step(forward);
        self.custom_theme = None;
        self.apply_custom_theme();
        self.commit_state();
    }

    pub fn load_playlist_replace(&mut self, name: String) {
        self.playlist_action(name, PlaylistOp::Load(LoadMode::Replace), false);
        if !self.split_view {
            self.set_tab(ActiveTab::Library);
            self.focus = Focus::Queue;
        }
    }

    pub fn clear_queue_with_undo(&mut self) {
        let entries: Vec<RemovedQueueEntry> = self
            .queue
            .entries()
            .iter()
            .enumerate()
            .map(|(index, entry)| RemovedQueueEntry {
                index,
                entry: entry.clone(),
                foreign: self.queue.foreign_for(entry.id),
            })
            .collect();
        let count = entries.len();
        if count > 0 {
            self.push_queue_undo(QueueUndo {
                entries,
                label: format!("{count} tracks"),
            });
        }
        let action = self.queue.clear();
        self.execute(action, true);
        if count > 0 {
            self.message = format!("Cleared {count} tracks (u undo)");
        }
    }

    pub fn prune_unavailable_from_queue(&mut self) {
        let (removed, action) = self.queue.remove_unavailable();
        if removed.is_empty() {
            self.message = "No missing tracks in queue".to_owned();
            return;
        }
        let count = removed.len();
        let entries = removed
            .into_iter()
            .map(|(index, entry)| {
                let foreign = self.queue.take_foreign(entry.id);
                RemovedQueueEntry {
                    index,
                    entry,
                    foreign,
                }
            })
            .collect();
        self.push_queue_undo(QueueUndo {
            entries,
            label: format!("{count} missing"),
        });
        self.execute(action, true);
        if !self.message.starts_with('!') {
            self.message = format!("Pruned {count} missing (u undo)");
        }
    }

    pub fn undo_queue(&mut self) {
        let Some(mut undo) = self.queue_ui.undo_stack.pop() else {
            if !self.message.starts_with('!') {
                self.message = "Nothing to undo".to_owned();
            }
            return;
        };
        undo.entries.sort_by_key(|item| item.index);
        let mut first_restored = None;
        let mut restored_count = 0usize;
        for item in undo.entries {
            match self.queue.insert_entry(item.index, item.entry) {
                Ok(id) => {
                    if first_restored.is_none() {
                        first_restored = Some(id);
                    }
                    if let Some(native) = item.foreign {
                        self.queue.restore_foreign(id, native);
                    }
                    restored_count += 1;
                }
                Err(error) => {
                    self.message = format!("! ERROR {error}");
                    break;
                }
            }
        }
        if let Some(id) = first_restored {
            self.queue.select(id);
            self.queue_ui.center_on_next_draw.set(true);
        }
        if restored_count > 0 {
            self.message = format!("Restored {}", undo.label);
        }
    }

    pub fn play_next_selected(&mut self) {
        let Some(id) = self.queue.selected() else {
            return;
        };
        if self.queue.current() == Some(id) {
            if !self.message.starts_with('!') {
                self.message = "Already playing".to_owned();
            }
            return;
        }
        match self.queue.move_after_current(id) {
            Some(pos) => {
                self.queue_ui.center_on_next_draw.set(true);
                if !self.message.starts_with('!') {
                    self.message = format!("Moved to #{} (play next)", pos + 1);
                }
            }
            None => {
                if !self.message.starts_with('!') {
                    self.message = "Already queued next".to_owned();
                }
            }
        }
    }

    pub fn jump_to_playing(&mut self) {
        if let Some(id) = self.queue.current() {
            self.queue.select(id);
            self.queue_ui.center_on_next_draw.set(true);
        } else if !self.message.starts_with('!') {
            self.message = "Nothing currently playing".to_owned();
        }
    }

    pub fn sync_tab_from_focus(&mut self) {
        if !self.active_tab.is_library() {
            self.active_tab = ActiveTab::Library;
        }
        self.last_library_tab = self.active_tab;
    }

    pub fn set_tab(&mut self, tab: ActiveTab) {
        self.commit_active_filters();
        if tab.is_library() {
            self.last_library_tab = tab;
        }
        if self.active_tab == ActiveTab::Timeline && tab != ActiveTab::Timeline {
            self.timeline.preview_path = None;
        }
        self.active_tab = tab;
        if tab == ActiveTab::Timeline {
            self.refresh_timeline();
        } else if tab == ActiveTab::Settings {
            self.refresh_output_devices();
        }
    }

    pub fn toggle_split(&mut self) {
        self.split_view = !self.split_view;
        if self.split_view && !self.active_tab.is_library() {
            self.set_tab(self.last_library_tab);
        }
    }

    pub fn cycle_focus(&mut self, reverse: bool) {
        self.commit_active_filters();
        match self.active_tab {
            ActiveTab::Library => {
                self.focus = if reverse {
                    self.focus.prev()
                } else {
                    self.focus.next()
                };
                self.sync_tab_from_focus();
            }
            ActiveTab::Visualizer => {
                self.step_visual(!reverse);
            }
            ActiveTab::Timeline => {
                let midi = self
                    .timeline
                    .target
                    .as_ref()
                    .is_some_and(|(path, _)| crate::library::import::is_midi_extension(path));
                if midi {
                    self.timeline.state.toggle_notes_table();
                } else {
                    let next = if reverse {
                        self.timeline.state.subview.prev()
                    } else {
                        self.timeline.state.subview.next()
                    };
                    self.timeline.state.subview = next;
                    if matches!(
                        next,
                        crate::ui::timeline::TrackerSubView::Samples
                            | crate::ui::timeline::TrackerSubView::Instruments
                            | crate::ui::timeline::TrackerSubView::Message
                    ) {
                        self.ensure_module_assets();
                    }
                }
            }
            ActiveTab::Settings => {
                self.settings_ui.focus = match self.settings_ui.focus {
                    SettingsFocus::Categories => SettingsFocus::Items,
                    SettingsFocus::Items => SettingsFocus::Categories,
                };
            }
        }
    }
}
pub mod export;
mod import;
mod ipc;
pub mod library;
mod media_controls;
mod patterns;
mod persistence;
mod playback;
mod playback_tick;
pub mod soundfont;
pub mod timer;
pub use patterns::{SubsongEntry, filter_subsong_entries};
pub use persistence::{LoadMode, PlaylistOp};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct GlobalSynthDspBaseline {
    pub tracker_engine: crate::audio::TrackerEngineChoice,
    pub tracker_dsp: modtrak_audio_core::TrackerDspConfig,
    pub midi_engine: crate::audio::MidiEngineChoice,
    pub bank: Option<PathBuf>,
    pub opl_bank: u16,
    pub midi_loop_policy: modtrak_audio_core::MidiLoopPolicy,
    pub master_dsp: modtrak_audio_core::MasterDspConfig,
}

use crate::{
    EntryId, Generation, analysis::analyzer::Analyzer, audio::Controller, queue::Queue,
    ui::player::VisualState,
};
use std::{path::PathBuf, time::Instant};

/// Subsequence fuzzy scorer used by the Command Palette (`Ctrl+P` / `:`).
/// Returns `Some(score)` when every character in `needle` appears in order in `hay`
/// (case-insensitive), rewarding contiguous runs and word-boundary matches.
pub(crate) fn fuzzy_subsequence_score(hay: &str, needle: &str) -> Option<u32> {
    if needle.is_empty() {
        return Some(1);
    }
    let hay_chars: Vec<char> = hay.chars().flat_map(char::to_lowercase).collect();
    let needle_chars: Vec<char> = needle.chars().flat_map(char::to_lowercase).collect();
    let mut hi = 0usize;
    let mut score = 0u32;
    let mut streak = 0u32;
    for &nc in &needle_chars {
        let mut found = None;
        while hi < hay_chars.len() {
            if hay_chars[hi] == nc {
                found = Some(hi);
                hi += 1;
                break;
            }
            hi += 1;
            streak = 0;
        }
        let pos = found?;
        streak = streak.saturating_add(1);
        score = score.saturating_add(10).saturating_add(streak.saturating_mul(6));
        if pos == 0 || matches!(hay_chars[pos - 1], ' ' | ':' | '/' | '-' | '_') {
            score = score.saturating_add(15);
        }
    }
    Some(score)
}

#[cfg(test)]
mod palette_tests {
    use super::fuzzy_subsequence_score;

    #[test]
    fn fuzzy_subsequence_ranks_word_starts_higher() {
        let exact = fuzzy_subsequence_score("Live Record Mixdown", "rec");
        let scattered = fuzzy_subsequence_score("Order Restart Check", "rec");
        assert!(exact.is_some());
        assert!(scattered.is_some());
        assert!(exact > scattered);
        assert!(fuzzy_subsequence_score("Visualizer", "xyz").is_none());
    }

    #[test]
    fn binomial_p_value_matches_exact_tail() {
        let p_half = super::binomial_p_value(4, 2);
        // P(X >= 2 | n=4, p=0.5) = (6 + 4 + 1) / 16 = 11/16 = 0.6875
        assert!((p_half - 0.6875).abs() < 1e-9);
        let p_sig = super::binomial_p_value(8, 7);
        // (8 + 1) / 256 = 9/256 = 0.03515625
        assert!((p_sig - 9.0 / 256.0).abs() < 1e-9);
        assert!(p_sig < 0.05);
    }
}
