use std::time::{Duration, Instant};

use animate::{Animation, Clock, Spring, SpringSpec, Time};
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier},
};
use tachyonfx::{
    Duration as FxDuration, Effect, EffectRenderer, Interpolation, color_from_hsl, color_to_hsl, fx,
};

use crate::ui::{
    ColorDepth,
    text::{format_midi_note, parse_tracker_note},
    theme::{ERROR, FOCUS, PLAYING, RAISED, SURFACE, TEXT, WARNING},
};
use crate::{analysis::analyzer::Levels, app::ActiveTab, persistence::Theme};

const MAX_DT: Duration = Duration::from_millis(100);
const THEME_WIPE_SECS: f32 = 0.25;
const LOGO_GLINT_SECS: f32 = 0.28;
const ORDER_PULSE_DECAY_SECS: f32 = 0.22;
const HIT_DECAY_SECS: f32 = 0.18;
const BEAT_DECAY_SECS: f32 = 0.16;
const PEAK_FALL_PER_SEC: f32 = 0.55;
const EIGHTHS: [char; 9] = [' ', '▏', '▎', '▍', '▌', '▋', '▊', '▉', '█'];

const NAV_PILL_EPSILON: f32 = 0.25;

fn slide_spring(initial: f32, epsilon: f32) -> Spring<f32> {
    Spring::from_spec(SpringSpec::new(580.0, 48.0, 1.0).epsilon(epsilon), initial)
}

#[derive(Default)]
struct RetainedRegion {
    rect: Rect,
    buf: Buffer,
    valid: bool,
}

impl RetainedRegion {
    fn invalidate(&mut self) {
        self.valid = false;
    }

    fn capture(&mut self, src: &Buffer, area: Rect) {
        if area.width == 0 || area.height == 0 {
            self.valid = false;
            return;
        }
        copy_region_into(src, area, &mut self.buf);
        self.rect = area;
        self.valid = true;
    }
}

fn layout_spring(initial: f32) -> Spring<f32> {
    Spring::from_spec(SpringSpec::new(280.0, 26.0, 1.0), initial)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeckCenterMode {
    #[default]
    Spectrum,
    Instruments,
    PianoRoll,
    Clock,
    Off,
}

impl DeckCenterMode {
    pub const fn next(self) -> Self {
        match self {
            Self::Spectrum => Self::Instruments,
            Self::Instruments => Self::PianoRoll,
            Self::PianoRoll => Self::Clock,
            Self::Clock => Self::Off,
            Self::Off => Self::Spectrum,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Spectrum => "Spectrum",
            Self::Instruments => "Instruments",
            Self::PianoRoll => "Piano Roll",
            Self::Clock => "Clock",
            Self::Off => "Off",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentInstrument {
    pub inst: String,
    pub note: String,
    pub name: String,
    pub channel: usize,
}

const fn tab_index(tab: ActiveTab) -> usize {
    match tab {
        ActiveTab::Library => 0,
        ActiveTab::Visualizer => 1,
        ActiveTab::Timeline => 2,
        ActiveTab::Settings => 3,
    }
}

/// Central UI animation coordinator combining `animate` springs/tweens
/// (pre-render state) with scoped `tachyonfx` shaders (post-render buffer pass).
pub struct UiFx {
    clock: Clock,
    last_tick: Option<Instant>,
    last_delta: Duration,
    reduced_motion: bool,
    ascii_mode: bool,
    interactive_springs: bool,

    startup_fx: Option<Effect>,
    post_fx_redraw: bool,

    // Phase 2: Spatial transitions
    pub deck_open: Spring<f32>,
    pub split_open: Spring<f32>,
    pub mini_viz_open: Spring<f32>,
    mini_viz_wanted: bool,
    last_center_mode: DeckCenterMode,

    last_tab: Option<ActiveTab>,
    prev_tab_body: RetainedRegion,
    prev_tab_capture_at: Option<Instant>,
    outgoing_tab: RetainedRegion,
    tab_slide: Spring<f32>,
    tab_slide_just_started: bool,
    last_body_width: u16,

    nav_pill_init: bool,
    nav_pill_x: Spring<f32>,
    nav_pill_w: Spring<f32>,

    last_order: Option<usize>,
    outgoing_order: RetainedRegion,
    order_scratch: Buffer,
    order_slide: Spring<f32>,
    pub order_pill_pulse: f32,

    last_theme: Option<Theme>,
    prev_theme: Option<Theme>,
    theme_wipe_t: f32,

    was_overlay: bool,
    modal_fx: Option<(Rect, Effect)>,

    // Phase 3: Music-reactive state & logo shaders
    pub channel_hit: [f32; 64],
    pub channel_peak: [f32; 64],
    pub lr_smooth: [f32; 2],
    pub lr_peak: [f32; 2],
    pub beat_pulse: f32,
    pub logo_energy: f32,
    pub queue_pulse: f32,
    pub shimmer_phase: f32,
    pub marquee_secs: f32,
    last_audible_row: Option<(usize, usize)>,
    last_track_gen: Option<u64>,
    was_playing: bool,
    logo_glint_t: f32,
    metadata_fx: Option<Effect>,
    scope_fx: Option<Effect>,

    // Phase 4: Top-center deck mini-panel state
    pub recent_instruments: Vec<RecentInstrument>,
    pub active_channel_notes: [Option<u8>; 64],
}

impl Default for UiFx {
    fn default() -> Self {
        Self {
            clock: Clock::new(),
            last_tick: None,
            last_delta: Duration::ZERO,
            reduced_motion: false,
            ascii_mode: false,
            interactive_springs: false,
            startup_fx: None,
            post_fx_redraw: false,

            deck_open: layout_spring(1.0),
            split_open: layout_spring(0.0),
            mini_viz_open: layout_spring(1.0),
            mini_viz_wanted: true,
            last_center_mode: DeckCenterMode::Spectrum,

            last_tab: None,
            prev_tab_body: RetainedRegion::default(),
            prev_tab_capture_at: None,
            outgoing_tab: RetainedRegion::default(),
            tab_slide: slide_spring(0.0, 0.005),
            tab_slide_just_started: false,
            last_body_width: 80,

            nav_pill_init: false,
            nav_pill_x: slide_spring(0.0, NAV_PILL_EPSILON),
            nav_pill_w: slide_spring(0.0, NAV_PILL_EPSILON),

            last_order: None,
            outgoing_order: RetainedRegion::default(),
            order_scratch: Buffer::default(),
            order_slide: slide_spring(0.0, 0.005),
            order_pill_pulse: 0.0,

            last_theme: None,
            prev_theme: None,
            theme_wipe_t: 1.0,

            was_overlay: false,
            modal_fx: None,

            channel_hit: [0.0; 64],
            channel_peak: [0.0; 64],
            lr_smooth: [0.0; 2],
            lr_peak: [0.0; 2],
            beat_pulse: 0.0,
            logo_energy: 0.0,
            queue_pulse: 0.0,
            shimmer_phase: 0.0,
            marquee_secs: 0.0,
            last_audible_row: None,
            last_track_gen: None,
            was_playing: false,
            logo_glint_t: 1.0,
            metadata_fx: None,
            scope_fx: None,

            recent_instruments: Vec::with_capacity(4),
            active_channel_notes: [None; 64],
        }
    }
}

impl UiFx {
    /// Triggers the startup boot reveal effect. Called explicitly from `main.rs`
    /// so `App::default()` stays deterministic for frame-0 snapshot tests.
    pub fn trigger_startup(&mut self) {
        self.interactive_springs = true;
        if self.reduced_motion || self.ascii_mode {
            return;
        }
        self.startup_fx = Some(fx::fade_from_fg(SURFACE, (260, Interpolation::CubicOut)));
    }

    /// Advances springs and timers using the caller's deterministic clock.
    pub fn tick(
        &mut self,
        now: Instant,
        reduced_motion: bool,
        ascii_mode: bool,
        visual_deck: bool,
        split_view: bool,
    ) -> Duration {
        let dt = self
            .last_tick
            .map_or(Duration::ZERO, |prev| now.saturating_duration_since(prev))
            .min(MAX_DT);
        self.last_tick = Some(now);
        self.last_delta = dt;
        self.reduced_motion = reduced_motion;
        self.ascii_mode = ascii_mode;

        self.deck_open.to(if visual_deck { 1.0 } else { 0.0 });
        self.split_open.to(if split_view { 1.0 } else { 0.0 });

        if reduced_motion || ascii_mode {
            self.snap_all();
            return Duration::ZERO;
        }
        if !self.interactive_springs || dt < Duration::from_millis(4) {
            self.deck_open.finish();
            self.split_open.finish();
            self.mini_viz_open.finish();
        }

        let time = self.clock.advance(dt);
        self.deck_open.advance(time);
        self.split_open.advance(time);
        self.mini_viz_open.advance(time);
        if self.tab_slide_just_started && self.interactive_springs && dt < Duration::from_millis(8)
        {
            self.tab_slide
                .advance(Time::new(time.elapsed, Duration::from_millis(16)));
        } else {
            self.tab_slide.advance(time);
        }
        self.tab_slide_just_started = false;
        self.nav_pill_x.advance(time);
        self.nav_pill_w.advance(time);
        self.order_slide.advance(time);

        if !self.tab_slide.is_running() {
            self.outgoing_tab.invalidate();
        }
        if !self.order_slide.is_running() {
            self.outgoing_order.invalidate();
        }

        let dt_secs = dt.as_secs_f32();
        if self.theme_wipe_t < 1.0 {
            self.theme_wipe_t = (self.theme_wipe_t + dt_secs / THEME_WIPE_SECS).min(1.0);
            if self.theme_wipe_t >= 1.0 {
                self.prev_theme = None;
            }
        }
        if self.logo_glint_t < 1.0 {
            self.logo_glint_t = (self.logo_glint_t + dt_secs / LOGO_GLINT_SECS).min(1.0);
        }
        if self.order_pill_pulse > 0.0 {
            self.order_pill_pulse =
                (self.order_pill_pulse - dt_secs / ORDER_PULSE_DECAY_SECS).max(0.0);
        }
        if self.beat_pulse > 0.0 {
            self.beat_pulse = (self.beat_pulse - dt_secs / BEAT_DECAY_SECS).max(0.0);
        }
        if self.queue_pulse > 0.0 {
            self.queue_pulse = (self.queue_pulse - dt_secs / 0.25).max(0.0);
        }
        let hit_decay = dt_secs / HIT_DECAY_SECS;
        for hit in &mut self.channel_hit {
            if *hit > 0.0 {
                *hit = (*hit - hit_decay).max(0.0);
            }
        }
        let peak_fall = dt_secs * PEAK_FALL_PER_SEC;
        for peak in &mut self.channel_peak {
            if *peak > 0.0 {
                *peak = (*peak - peak_fall).max(0.0);
            }
        }
        for peak in &mut self.lr_peak {
            if *peak > 0.0 {
                *peak = (*peak - peak_fall).max(0.0);
            }
        }
        self.shimmer_phase = (self.shimmer_phase + dt_secs * 1.4) % std::f32::consts::TAU;
        if !self.reduced_motion && !self.ascii_mode {
            self.marquee_secs = (self.marquee_secs + dt_secs) % 3600.0;
        }

        dt
    }

    fn slide_epsilon(&self) -> f32 {
        let travel = self.last_body_width.clamp(16, 28);
        (0.5 / f32::from(travel)).max(0.003)
    }

    /// Synchronizes active tab changes to launch a directional body slide.
    pub fn sync_tab(&mut self, tab: ActiveTab) {
        if let Some(prev) = self.last_tab {
            if prev != tab && !self.reduced_motion && !self.ascii_mode {
                let dir = if tab_index(tab) > tab_index(prev) {
                    1.0
                } else {
                    -1.0
                };
                std::mem::swap(&mut self.outgoing_tab, &mut self.prev_tab_body);
                self.prev_tab_body.invalidate();
                self.prev_tab_capture_at = None;
                self.tab_slide = slide_spring(dir, self.slide_epsilon());
                self.tab_slide.to(0.0);
                self.tab_slide_just_started = true;
            } else if prev != tab {
                self.outgoing_tab.invalidate();
                self.tab_slide_just_started = false;
            }
        }
        self.last_tab = Some(tab);
    }

    /// Synchronizes the gliding nav pill to the active tab's rendered `Rect`.
    pub fn sync_nav_pill(&mut self, target: Option<Rect>) {
        let Some(rect) = target else { return };
        let tx = f32::from(rect.x);
        let tw = f32::from(rect.width);
        if !self.nav_pill_init || self.reduced_motion || self.ascii_mode {
            self.nav_pill_x = slide_spring(tx, NAV_PILL_EPSILON);
            self.nav_pill_w = slide_spring(tw, NAV_PILL_EPSILON);
            self.nav_pill_init = true;
        } else {
            self.nav_pill_x.to(tx);
            self.nav_pill_w.to(tw);
        }
    }

    /// Draws a subtle gliding highlight underline while the nav pill is in motion.
    pub fn render_nav_pill(&self, frame: &mut Frame<'_>, nav_y: u16) {
        if self.reduced_motion
            || self.ascii_mode
            || (!self.nav_pill_x.is_running() && !self.nav_pill_w.is_running())
        {
            return;
        }
        let area = frame.area();
        if nav_y >= area.bottom() {
            return;
        }
        let x0 = (*self.nav_pill_x.value()).round().max(0.0) as u16;
        let w = (*self.nav_pill_w.value()).round().max(1.0) as u16;
        let x1 = x0.saturating_add(w).min(area.right());
        let buf = frame.buffer_mut();
        for x in x0..x1 {
            if let Some(cell) = buf.cell_mut((x, nav_y)) {
                cell.set_fg(FOCUS);
            }
        }
    }

    /// Synchronizes order changes on the Patterns screen.
    pub fn notify_order(&mut self, order: usize, grid_area: Rect, live_rollover: bool) {
        if let Some(prev) = self.last_order
            && prev != order
            && !self.reduced_motion
            && !self.ascii_mode
        {
            if live_rollover {
                self.order_pill_pulse = 1.0;
                self.outgoing_order.invalidate();
            } else {
                let dir = if order > prev { 1.0 } else { -1.0 };
                if self.prev_tab_body.valid
                    && grid_area.width > 0
                    && grid_area.height > 0
                    && grid_area.x >= self.prev_tab_body.rect.x
                    && grid_area.y >= self.prev_tab_body.rect.y
                {
                    let rel = Rect::new(
                        grid_area.x - self.prev_tab_body.rect.x,
                        grid_area.y - self.prev_tab_body.rect.y,
                        grid_area.width,
                        grid_area.height,
                    );
                    copy_region_into(&self.prev_tab_body.buf, rel, &mut self.outgoing_order.buf);
                    self.outgoing_order.rect = grid_area;
                    self.outgoing_order.valid = true;
                } else {
                    self.outgoing_order.invalidate();
                }
                self.order_slide = slide_spring(dir, self.slide_epsilon());
                self.order_slide.to(0.0);
                self.order_pill_pulse = 0.65;
            }
        }
        self.last_order = Some(order);
    }

    /// Synchronizes theme switches to launch a 250 ms diagonal palette wipe.
    pub fn sync_theme(&mut self, theme: Theme) {
        if let Some(prev) = self.last_theme
            && prev != theme
        {
            if self.reduced_motion || self.ascii_mode {
                self.prev_theme = None;
                self.theme_wipe_t = 1.0;
            } else {
                self.prev_theme = Some(prev);
                self.theme_wipe_t = 0.0;
            }
        }
        self.last_theme = Some(theme);
    }

    /// Returns `(previous_theme, eased_progress)` for `palette::apply_theme_wiped`.
    pub fn theme_wipe(&self) -> (Option<Theme>, f32) {
        if !self.interactive_springs {
            return (None, 1.0);
        }
        let t = self.theme_wipe_t.clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - t).powi(3);
        (self.prev_theme, eased)
    }

    /// Synchronizes modal open/close transitions.
    pub fn sync_overlay(&mut self, open: bool, box_rect: Option<Rect>) {
        if open
            && !self.was_overlay
            && !self.reduced_motion
            && !self.ascii_mode
            && self.last_delta > Duration::ZERO
        {
            if let Some(rect) = box_rect {
                self.modal_fx = Some((
                    rect,
                    fx::fade_from_fg(RAISED, (140, Interpolation::CubicOut)),
                ));
            }
        } else if !open {
            self.modal_fx = None;
        }
        self.was_overlay = open;
    }

    pub fn deck_scale(&self) -> f32 {
        (*self.deck_open.value()).clamp(0.0, 1.0)
    }

    pub fn split_scale(&self) -> f32 {
        (*self.split_open.value()).clamp(0.0, 1.0)
    }

    /// Synchronizes the deck mini-visualizer open/close spring across tabs and `Shift+D`.
    pub fn sync_mini_viz(&mut self, wanted: bool, mode: DeckCenterMode) {
        self.mini_viz_wanted = wanted;
        if mode != DeckCenterMode::Off {
            self.last_center_mode = mode;
        }
        self.mini_viz_open.to(if wanted { 1.0 } else { 0.0 });
    }

    pub fn mini_viz_scale(&self) -> f32 {
        (*self.mini_viz_open.value()).clamp(0.0, 1.0)
    }

    pub fn mini_viz_mode(&self) -> DeckCenterMode {
        self.last_center_mode
    }

    /// Synchronizes live audio levels, bass/RMS energy, and track-change logo/metadata shaders.
    pub fn sync_audio(
        &mut self,
        playing: bool,
        generation: Option<u64>,
        levels: Option<Levels>,
        mini_eq: Option<[f32; 5]>,
    ) {
        let mut trigger_scope = !self.was_playing && playing;
        self.was_playing = playing;

        if let Some(track_gen) = generation {
            if self.last_track_gen.is_some_and(|prev| prev != track_gen) {
                self.recent_instruments.clear();
                self.active_channel_notes = [None; 64];
                self.marquee_secs = 0.0;
                trigger_scope = true;
                if !self.reduced_motion && !self.ascii_mode {
                    self.logo_glint_t = 0.0;
                    self.metadata_fx = Some(fx::coalesce((220, Interpolation::CubicOut)));
                }
            }
            self.last_track_gen = Some(track_gen);
        }

        if trigger_scope && !self.reduced_motion && !self.ascii_mode {
            self.scope_fx = Some(fx::coalesce((180, Interpolation::CubicOut)));
        }

        if !playing || self.reduced_motion || self.ascii_mode {
            self.logo_energy *= 0.85;
            if self.logo_energy < 0.01 {
                self.logo_energy = 0.0;
            }
            return;
        }

        let target_lr = levels.map_or([0.0, 0.0], |v| {
            [v.peak[0].clamp(0.0, 1.0), v.peak[1].clamp(0.0, 1.0)]
        });
        for (ch, &t) in target_lr.iter().enumerate() {
            self.lr_smooth[ch] = if t > self.lr_smooth[ch] {
                t
            } else {
                self.lr_smooth[ch] * 0.72 + t * 0.28
            };
            if t > self.lr_peak[ch] {
                self.lr_peak[ch] = t;
            }
        }

        let bass = mini_eq.map_or(0.0, |eq| (eq[0] * 0.65 + eq[1] * 0.35).clamp(0.0, 1.0));
        let rms = levels.map_or(0.0, |v| ((v.rms[0] + v.rms[1]) * 0.5).clamp(0.0, 1.0));
        let target_energy = (bass * 0.65 + rms * 0.55).clamp(0.0, 1.0);
        self.logo_energy = self.logo_energy * 0.65 + target_energy * 0.35;
    }

    /// Updates per-channel peak hold, note-hit flashes, active notes, recent instruments,
    /// and `row % 4 == 0` beat pulses.
    #[allow(clippy::too_many_arguments)]
    pub fn notify_tracker_row(
        &mut self,
        order: usize,
        row: usize,
        cells: Option<&[String]>,
        first_channel: usize,
        chan_vu: &[u8],
        inst_names: &[String],
        sample_names: &[String],
        hex_instruments: bool,
    ) {
        for (ch, &vu) in chan_vu.iter().enumerate().take(64) {
            let norm = f32::from(vu) / 255.0;
            if norm > self.channel_peak[ch] {
                self.channel_peak[ch] = norm;
            }
        }
        let key = (order, row);
        if self.last_audible_row == Some(key) {
            return;
        }
        self.last_audible_row = Some(key);
        if row.is_multiple_of(4) && !self.reduced_motion && !self.ascii_mode {
            self.beat_pulse = 1.0;
        }
        if let Some(row_cells) = cells {
            for (offset, cell) in row_cells.iter().enumerate() {
                let ch = first_channel + offset;
                if ch >= 64 {
                    break;
                }
                let mut parts = cell.split_whitespace();
                let note = parts.next().unwrap_or("");
                let inst = parts.next().unwrap_or("");
                if note.starts_with("===") || note.starts_with("^^^") {
                    self.active_channel_notes[ch] = None;
                    continue;
                }
                let is_trigger = !note.is_empty() && !note.chars().all(|c| c == '.');
                if is_trigger {
                    if !self.reduced_motion && !self.ascii_mode {
                        self.channel_hit[ch] = 1.0;
                    }
                    if let Some(midi_pitch) = parse_tracker_note(note) {
                        self.active_channel_notes[ch] = Some(midi_pitch);
                    }
                    let inst_clean = inst.trim_matches('.');
                    if !inst_clean.is_empty() {
                        let radix = if hex_instruments { 16 } else { 10 };
                        let name = usize::from_str_radix(inst_clean, radix)
                            .ok()
                            .and_then(|id| id.checked_sub(1))
                            .and_then(|idx| {
                                inst_names
                                    .get(idx)
                                    .filter(|s| !s.trim().is_empty())
                                    .or_else(|| {
                                        sample_names.get(idx).filter(|s| !s.trim().is_empty())
                                    })
                            })
                            .map(|s| s.trim().to_owned())
                            .unwrap_or_else(|| format!("Inst {inst_clean}"));
                        self.recent_instruments.retain(|item| item.channel != ch);
                        self.recent_instruments.insert(
                            0,
                            RecentInstrument {
                                inst: inst_clean.to_owned(),
                                note: note.to_owned(),
                                name,
                                channel: ch,
                            },
                        );
                        self.recent_instruments.truncate(4);
                    }
                }
            }
        }
    }

    /// Lightweight path updating channel peaks, beat pulse, active notes, and recent instruments
    /// directly from decoder `RowTriggerSummary` without per-frame `Command::Viewport` IPC.
    #[allow(clippy::too_many_arguments)]
    pub fn notify_tracker_triggers(
        &mut self,
        order: usize,
        row: usize,
        triggers: Option<crate::audio::RowTriggerSummary>,
        chan_vu: &[u8],
        inst_names: &[String],
        sample_names: &[String],
        hex_instruments: bool,
    ) {
        for (ch, &vu) in chan_vu.iter().enumerate().take(64) {
            let norm = f32::from(vu) / 255.0;
            if norm > self.channel_peak[ch] {
                self.channel_peak[ch] = norm;
            }
        }
        let key = (order, row);
        if self.last_audible_row == Some(key) {
            return;
        }
        self.last_audible_row = Some(key);
        if row.is_multiple_of(4) && !self.reduced_motion && !self.ascii_mode {
            self.beat_pulse = 1.0;
        }
        if let Some(summary) = triggers {
            for item in &summary.items[..usize::from(summary.count).min(summary.items.len())] {
                let ch = usize::from(item.channel);
                if ch >= 64 {
                    continue;
                }
                if item.midi_pitch == 255 {
                    self.active_channel_notes[ch] = None;
                    continue;
                }
                if item.midi_pitch > 0 {
                    if !self.reduced_motion && !self.ascii_mode {
                        self.channel_hit[ch] = 1.0;
                    }
                    let pitch = item.midi_pitch - 1;
                    self.active_channel_notes[ch] = Some(pitch);
                    if item.inst_id > 0 {
                        let inst_str = if hex_instruments {
                            format!("{:02X}", item.inst_id)
                        } else {
                            format!("{:02}", item.inst_id)
                        };
                        let name = usize::from(item.inst_id)
                            .checked_sub(1)
                            .and_then(|idx| {
                                inst_names
                                    .get(idx)
                                    .filter(|s| !s.trim().is_empty())
                                    .or_else(|| {
                                        sample_names.get(idx).filter(|s| !s.trim().is_empty())
                                    })
                            })
                            .map(|s| s.trim().to_owned())
                            .unwrap_or_else(|| format!("Inst {inst_str}"));
                        self.recent_instruments.retain(|entry| entry.channel != ch);
                        self.recent_instruments.insert(
                            0,
                            RecentInstrument {
                                inst: inst_str,
                                note: format_midi_note(pitch),
                                name,
                                channel: ch,
                            },
                        );
                        self.recent_instruments.truncate(4);
                    }
                }
            }
        }
    }

    pub fn notify_enqueue(&mut self) {
        if !self.reduced_motion && !self.ascii_mode {
            self.queue_pulse = 1.0;
        }
    }

    /// Applies spatial buffer slides (tab & order), modal backdrop dimming, and
    /// scoped `tachyonfx` shaders. Must run after `palette::apply_theme` and
    /// before `ColorDepth::apply`.
    #[allow(clippy::too_many_arguments)]
    pub fn apply_post_fx(
        &mut self,
        frame: &mut Frame<'_>,
        color_depth: ColorDepth,
        body_rect: Rect,
        order_grid_rect: Option<Rect>,
        overlay_open: bool,
        overlay_box: Option<Rect>,
        logo_rect: Option<Rect>,
        meta_rect: Option<Rect>,
        scope_rect: Option<Rect>,
        playing: bool,
        transparent_bg: bool,
    ) {
        self.post_fx_redraw = false;
        let fx_enabled = !self.reduced_motion
            && !self.ascii_mode
            && matches!(color_depth, ColorDepth::TrueColor | ColorDepth::Ansi256);

        if !fx_enabled {
            let had_startup = self.startup_fx.is_some();
            self.snap_all();
            self.post_fx_redraw = had_startup;
            return;
        }

        // 1. Order grid horizontal slide (manual browse)
        if let Some(grid_rect) = order_grid_rect {
            if self.order_slide.is_running()
                && self.outgoing_order.valid
                && self.outgoing_order.rect.width > 0
                && self.outgoing_order.rect.height > 0
                && grid_rect.width > 0
                && grid_rect.height > 0
            {
                copy_region_into(frame.buffer_mut(), grid_rect, &mut self.order_scratch);
                composite_slide_from_scratch(
                    frame.buffer_mut(),
                    grid_rect,
                    &self.outgoing_order.buf,
                    &self.order_scratch,
                    *self.order_slide.value(),
                );
            }
        } else {
            self.outgoing_order.invalidate();
        }

        // 2. Tab body horizontal slide (throttled steady-state snapshot during playback)
        if body_rect.width > 0 {
            self.last_body_width = body_rect.width;
        }
        if self.interactive_springs
            && self.tab_slide.is_running()
            && self.outgoing_tab.valid
            && self.outgoing_tab.rect.width > 0
            && self.outgoing_tab.rect.height > 0
            && body_rect.width > 0
            && body_rect.height > 0
        {
            // Capture clean incoming body into `prev_tab_body.buf` before compositing,
            // so rapid tab switches always slide out a clean frame with zero extra copies.
            self.prev_tab_body.capture(frame.buffer_mut(), body_rect);
            self.prev_tab_capture_at = self.last_tick;
            composite_slide_from_scratch(
                frame.buffer_mut(),
                body_rect,
                &self.outgoing_tab.buf,
                &self.prev_tab_body.buf,
                *self.tab_slide.value(),
            );
        } else {
            let need_capture = !self.prev_tab_body.valid
                || self.prev_tab_body.rect != body_rect
                || !playing
                || self.order_slide.is_running()
                || self.last_tick.is_none_or(|now| {
                    self.prev_tab_capture_at.is_none_or(|at| {
                        now.saturating_duration_since(at) >= Duration::from_millis(80)
                    })
                });
            if need_capture {
                self.prev_tab_body.capture(frame.buffer_mut(), body_rect);
                self.prev_tab_capture_at = self.last_tick;
            }
        }

        // 3. Modal backdrop dim
        if overlay_open {
            dim_backdrop(frame.buffer_mut(), overlay_box, transparent_bg);
        }

        // 4. Scoped tachyonfx passes
        let fx_dt = to_fx_duration(self.last_delta);
        if let Some((rect, ref mut effect)) = self.modal_fx {
            let target = overlay_box.unwrap_or(rect);
            frame.render_effect(effect, target, fx_dt);
            if effect.done() {
                self.modal_fx = None;
            }
        }
        let area = frame.area();
        // Post effects rewrite cell symbols, so never run them underneath an open modal.
        let covered =
            |rect: Rect| overlay_open && overlay_box.is_none_or(|boxed| boxed.intersects(rect));
        let logo_rect = logo_rect.filter(|r| !covered(*r));
        let meta_rect = meta_rect.filter(|r| !covered(*r));
        let scope_rect = scope_rect.filter(|r| !covered(*r));
        if let Some(l_rect) = logo_rect {
            if self.interactive_springs && playing {
                apply_logo_shimmer(
                    frame.buffer_mut(),
                    l_rect,
                    self.shimmer_phase,
                    self.logo_energy,
                );
            }
            if self.logo_glint_t < 1.0 {
                apply_logo_glint(frame.buffer_mut(), l_rect, self.logo_glint_t);
            }
        }
        if let Some(m_rect) = meta_rect
            && let Some(effect) = self.metadata_fx.as_mut()
        {
            frame.render_effect(effect, m_rect, fx_dt);
            if effect.done() {
                self.metadata_fx = None;
            }
        }
        if let Some(s_rect) = scope_rect
            && let Some(effect) = self.scope_fx.as_mut()
        {
            frame.render_effect(effect, s_rect, fx_dt);
            if effect.done() {
                self.scope_fx = None;
            }
        }
        if transparent_bg {
            if self.startup_fx.take().is_some() {
                self.post_fx_redraw = true;
            }
        } else if let Some(effect) = self.startup_fx.as_mut() {
            frame.render_effect(effect, area, fx_dt);
            if effect.done() {
                self.startup_fx = None;
                self.post_fx_redraw = true;
            }
        }
    }

    /// Returns `true` when deck-slot pixel graphics should be suppressed.
    pub fn is_deck_graphics_suppressed(&self) -> bool {
        if self.reduced_motion || self.ascii_mode {
            return false;
        }
        self.deck_open.is_running()
            || self.mini_viz_open.is_running()
            || self.startup_fx.as_ref().is_some_and(|e| !e.done())
    }

    /// Returns `true` when body-area pixel graphics should be suppressed.
    pub fn is_body_graphics_suppressed(&self) -> bool {
        if self.reduced_motion || self.ascii_mode {
            return false;
        }
        self.tab_slide.is_running()
            || self.order_slide.is_running()
            || self.deck_open.is_running()
            || self.startup_fx.as_ref().is_some_and(|e| !e.done())
    }

    /// Returns `true` while any spring, wipe, or post-effect still needs frame updates.
    pub fn is_animating(&self) -> bool {
        if self.reduced_motion || self.ascii_mode {
            return false;
        }
        self.deck_open.is_running()
            || self.split_open.is_running()
            || self.mini_viz_open.is_running()
            || self.tab_slide.is_running()
            || self.nav_pill_x.is_running()
            || self.nav_pill_w.is_running()
            || self.order_slide.is_running()
            || self.theme_wipe_t < 1.0
            || self.order_pill_pulse > 0.0
            || self.beat_pulse > 0.0
            || self.queue_pulse > 0.0
            || self.channel_hit.iter().any(|&h| h > 0.0)
            || self.channel_peak.iter().any(|&p| p > 0.0)
            || self.lr_peak.iter().any(|&p| p > 0.0)
            || self.modal_fx.as_ref().is_some_and(|(_, e)| !e.done())
            || self.logo_glint_t < 1.0
            || self.metadata_fx.as_ref().is_some_and(|e| !e.done())
            || self.scope_fx.as_ref().is_some_and(|e| !e.done())
            || self.startup_fx.as_ref().is_some_and(|e| !e.done())
            || self.post_fx_redraw
    }

    fn snap_all(&mut self) {
        self.deck_open.finish();
        self.split_open.finish();
        self.mini_viz_open.finish();
        self.tab_slide.finish();
        self.tab_slide_just_started = false;
        self.nav_pill_x.finish();
        self.nav_pill_w.finish();
        self.order_slide.finish();
        self.outgoing_tab.invalidate();
        self.outgoing_order.invalidate();
        self.order_pill_pulse = 0.0;
        self.beat_pulse = 0.0;
        self.queue_pulse = 0.0;
        self.logo_energy = 0.0;
        self.marquee_secs = 0.0;
        self.channel_hit = [0.0; 64];
        self.channel_peak = [0.0; 64];
        self.lr_smooth = [0.0; 2];
        self.lr_peak = [0.0; 2];
        self.prev_theme = None;
        self.theme_wipe_t = 1.0;
        self.modal_fx = None;
        self.logo_glint_t = 1.0;
        self.metadata_fx = None;
        self.scope_fx = None;
        self.startup_fx = None;
        self.post_fx_redraw = false;
    }
}

/// Perceptually blends two colors in HSL space (`t = 0.0` → `a`, `t = 1.0` → `b`),
/// preserving chromatic hue when blending against neutral whites or grays.
pub fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return a;
    }
    if t >= 1.0 {
        return b;
    }
    match (a, b) {
        (Color::Rgb(..), Color::Rgb(..)) => {
            let (h1, s1, l1) = color_to_hsl(&a);
            let (h2, s2, l2) = color_to_hsl(&b);
            let h = if s1 < 1.0 {
                h2
            } else if s2 < 1.0 {
                h1
            } else {
                let mut diff = h2 - h1;
                if diff > 180.0 {
                    diff -= 360.0;
                } else if diff < -180.0 {
                    diff += 360.0;
                }
                (h1 + diff * t).rem_euclid(360.0)
            };
            let s = s1 + (s2 - s1) * t;
            let l = l1 + (l2 - l1) * t;
            color_from_hsl(h, s, l)
        }
        _ => {
            if t >= 0.5 {
                b
            } else {
                a
            }
        }
    }
}

/// Smooth HSL meter ramp across `FOCUS -> PLAYING -> WARNING -> ERROR`.
pub fn meter_gradient_color(ratio: f32) -> Color {
    let r = ratio.clamp(0.0, 1.0);
    if r < 0.45 {
        lerp_color(FOCUS, PLAYING, r / 0.45)
    } else if r < 0.80 {
        lerp_color(PLAYING, WARNING, (r - 0.45) / 0.35)
    } else {
        lerp_color(WARNING, ERROR, (r - 0.80) / 0.20)
    }
}

/// Renders a sub-cell eighth-block meter bar (`▏▎▍▌▋▊▉█`) with an optional
/// floating white peak-hold tick and hot-level color shift.
pub fn render_subcell_bar(
    buf: &mut Buffer,
    x: u16,
    y: u16,
    width: u16,
    level: f32,
    peak: Option<f32>,
    ascii: bool,
) {
    if width == 0 {
        return;
    }
    let level = level.clamp(0.0, 1.0);
    let total_eighths = (level * f32::from(width) * 8.0).round() as u16;
    let peak_col = (total_eighths > 0)
        .then_some(peak)
        .flatten()
        .filter(|&p| p > 0.01)
        .map(|p| {
            ((p.clamp(0.0, 1.0) * f32::from(width.saturating_sub(1))).round() as u16)
                .min(width.saturating_sub(1))
        });

    let track_color = if ascii {
        Color::Reset
    } else {
        // 55% along SURFACE -> DIVIDER so themed_scalar preserves the DIVIDER axis.
        Color::Rgb(66, 75, 79)
    };
    let lut = crate::ui::theme::meter_lut();
    let mut sym_buf = [0u8; 4];
    for col in 0..width {
        let cell_x = x.saturating_add(col);
        let Some(cell) = buf.cell_mut((cell_x, y)) else {
            break;
        };
        let ratio = f32::from(col + 1) / f32::from(width);
        let base_color = if ascii {
            Color::Reset
        } else {
            lut[(ratio * 255.0).round().clamp(0.0, 255.0) as usize]
        };
        let eighths = total_eighths.saturating_sub(col * 8).min(8);
        if peak_col == Some(col) && eighths < 8 {
            cell.set_symbol(if ascii { "|" } else { "▏" });
            cell.set_fg(if ascii { Color::Reset } else { TEXT });
        } else if eighths > 0 {
            let ch = if ascii {
                if eighths >= 4 { '=' } else { '-' }
            } else {
                EIGHTHS[usize::from(eighths)]
            };
            cell.set_symbol(ch.encode_utf8(&mut sym_buf));
            cell.set_fg(base_color);
        } else {
            cell.set_symbol(if ascii { "." } else { "·" });
            cell.set_fg(track_color);
        }
    }
}

fn apply_logo_shimmer(buf: &mut Buffer, logo_rect: Rect, _phase: f32, energy: f32) {
    if energy <= 0.02 {
        return;
    }
    let boost = (energy * 0.28).clamp(0.0, 0.28);
    let mut last = (Color::Reset, Color::Reset);
    for y in logo_rect.y..logo_rect.bottom() {
        for x in logo_rect.x..logo_rect.right() {
            let Some(cell) = buf.cell_mut((x, y)) else {
                continue;
            };
            if cell.symbol() == " " {
                continue;
            }
            cell.fg = if cell.fg == last.0 {
                last.1
            } else {
                let out = lerp_color(cell.fg, TEXT, boost);
                last = (cell.fg, out);
                out
            };
        }
    }
}

/// Sweeps a color-only highlight band diagonally across `logo_rect` without altering glyphs.
fn apply_logo_glint(buf: &mut Buffer, logo_rect: Rect, progress: f32) {
    if progress >= 1.0 || logo_rect.width == 0 || logo_rect.height == 0 {
        return;
    }
    let w = f32::from(logo_rect.width);
    let h = f32::from(logo_rect.height);
    let max_diag = (w - 1.0) + (h - 1.0) * 0.8;
    let center = -0.25 + progress.clamp(0.0, 1.0) * 1.5;
    let band = 0.24;

    for dy in 0..logo_rect.height {
        for dx in 0..logo_rect.width {
            let Some(cell) = buf.cell_mut((logo_rect.x + dx, logo_rect.y + dy)) else {
                continue;
            };
            if cell.symbol() == " " {
                continue;
            }
            let u = if max_diag > 0.0 {
                (f32::from(dx) + f32::from(dy) * 0.8) / max_diag
            } else {
                0.5
            };
            let dist = (u - center).abs();
            if dist >= band {
                continue;
            }
            let falloff = 1.0 - dist / band;
            let boost = falloff * falloff * 0.72;
            cell.fg = lerp_color(cell.fg, TEXT, boost);
        }
    }
}

fn copy_region_into(src: &Buffer, area: Rect, dst: &mut Buffer) {
    let target_rect = Rect::new(0, 0, area.width, area.height);
    if dst.area != target_rect {
        dst.resize(target_rect);
    }
    if area.width == 0 || area.height == 0 {
        return;
    }
    let Some(clamped) = area.intersection(src.area).into() else {
        return;
    };
    let clamped: Rect = clamped;
    if clamped == area {
        let src_w = usize::from(src.area.width);
        let dst_w = usize::from(area.width);
        let x0 = usize::from(area.x - src.area.x);
        let y0 = usize::from(area.y - src.area.y);
        for dy in 0..usize::from(area.height) {
            let s0 = (y0 + dy) * src_w + x0;
            let d0 = dy * dst_w;
            dst.content[d0..d0 + dst_w].clone_from_slice(&src.content[s0..s0 + dst_w]);
        }
        return;
    }
    for dy in 0..area.height {
        for dx in 0..area.width {
            if let (Some(s), Some(d)) =
                (src.cell((area.x + dx, area.y + dy)), dst.cell_mut((dx, dy)))
            {
                *d = s.clone();
            }
        }
    }
}

fn composite_slide_from_scratch(
    buf: &mut Buffer,
    area: Rect,
    outgoing: &Buffer,
    incoming: &Buffer,
    progress: f32,
) {
    if area.width == 0
        || area.height == 0
        || outgoing.area.width == 0
        || outgoing.area.height == 0
        || incoming.area.width != area.width
        || incoming.area.height != area.height
    {
        return;
    }
    let travel = area.width.min(28);
    let shift = (progress * f32::from(travel)).round() as i32;
    if shift == 0 {
        return;
    }
    let w = i32::from(area.width);
    let out_w = i32::from(outgoing.area.width);
    let out_h = outgoing.area.height;
    let out_offset = if shift >= 0 { shift - w } else { shift + w };

    if buf
        .area
        .contains(ratatui::layout::Position::new(area.x, area.y))
        && area.right() <= buf.area.right()
        && area.bottom() <= buf.area.bottom()
    {
        let buf_w = usize::from(buf.area.width);
        let in_w = usize::from(incoming.area.width);
        let out_stride = usize::from(outgoing.area.width);
        let bx0 = usize::from(area.x - buf.area.x);
        let by0 = usize::from(area.y - buf.area.y);

        // Compute horizontal spans for incoming [in_dst_s..in_dst_e] and outgoing [out_dst_s..out_dst_e].
        let in_dst_s = shift.max(0).min(w) as usize;
        let in_dst_e = (shift + w).max(0).min(w) as usize;
        let in_src_s = (in_dst_s as i32 - shift) as usize;

        let out_dst_s = out_offset.max(0).min(w) as usize;
        let out_dst_e = (out_offset + out_w).max(0).min(w) as usize;
        let out_src_s = (out_dst_s as i32 - out_offset) as usize;

        for dy in 0..usize::from(area.height) {
            let dst_row =
                &mut buf.content[(by0 + dy) * buf_w + bx0..(by0 + dy) * buf_w + bx0 + in_w];
            if out_dst_e > out_dst_s && dy < usize::from(out_h) {
                let len = out_dst_e - out_dst_s;
                let o0 = dy * out_stride + out_src_s;
                dst_row[out_dst_s..out_dst_e].clone_from_slice(&outgoing.content[o0..o0 + len]);
            }
            if in_dst_e > in_dst_s {
                let len = in_dst_e - in_dst_s;
                let i0 = dy * in_w + in_src_s;
                dst_row[in_dst_s..in_dst_e].clone_from_slice(&incoming.content[i0..i0 + len]);
            }
        }
        return;
    }

    for dy in 0..area.height {
        for dx in 0..area.width {
            let x = i32::from(dx);
            let out_src_x = x - out_offset;
            let in_src_x = x - shift;
            let chosen = if in_src_x >= 0 && in_src_x < w {
                incoming.cell((in_src_x as u16, dy))
            } else if dy < out_h && out_src_x >= 0 && out_src_x < out_w {
                outgoing.cell((out_src_x as u16, dy))
            } else {
                None
            };
            if let (Some(src), Some(dst)) = (chosen, buf.cell_mut((area.x + dx, area.y + dy))) {
                *dst = src.clone();
            }
        }
    }
}

fn dim_backdrop(buf: &mut Buffer, exclude: Option<Rect>, transparent_bg: bool) {
    let area = buf.area;
    let scale = |c: Color| -> Color {
        match c {
            Color::Rgb(r, g, b) => Color::Rgb(
                (f32::from(r) * 0.55) as u8,
                (f32::from(g) * 0.55) as u8,
                (f32::from(b) * 0.55) as u8,
            ),
            other => other,
        }
    };
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            if let Some(ex) = exclude
                && x >= ex.x
                && x < ex.right()
                && y >= ex.y
                && y < ex.bottom()
            {
                continue;
            }
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.fg = scale(cell.fg);
                if transparent_bg {
                    cell.modifier.insert(Modifier::DIM);
                } else {
                    cell.bg = scale(cell.bg);
                }
            }
        }
    }
}

fn to_fx_duration(dt: Duration) -> FxDuration {
    let millis = u32::try_from(dt.as_millis()).unwrap_or(u32::MAX);
    FxDuration::from_millis(millis)
}


pub(crate) mod motion {
    use std::time::{Duration, Instant};

    use crate::ui::palette;
    use crate::{
        app::{ActiveTab, Focus, SplitSource},
        persistence::Theme,
    };
    use ratatui::{
        Frame,
        style::{Color, Modifier},
    };

    pub struct BorderMotion {
        target: Option<(ActiveTab, bool, SplitSource, Focus)>,
        from: f32,
        since: Option<Instant>,
    }

    impl Default for BorderMotion {
        fn default() -> Self {
            Self {
                target: None,
                from: 1.0,
                since: None,
            }
        }
    }

    impl BorderMotion {
        fn strength(&self, now: Instant) -> f32 {
            let progress = self
                .since
                .map_or(1.0, |since| {
                    now.saturating_duration_since(since).as_secs_f32() / 0.150
                })
                .clamp(0.0, 1.0);
            self.from + (1.0 - self.from) * progress
        }

        pub fn advance(
            &mut self,
            tab: ActiveTab,
            split_view: bool,
            split_source: SplitSource,
            focus: Focus,
            now: Instant,
            immediate: bool,
        ) -> f32 {
            let target = (tab, split_view, split_source, focus);
            if immediate {
                self.target = Some(target);
                self.from = 1.0;
                self.since = None;
                return 1.0;
            }
            if self.target != Some(target) {
                self.from = if self.since.is_some_and(|since| {
                    now.saturating_duration_since(since) < Duration::from_millis(150)
                }) {
                    self.strength(now)
                } else {
                    0.0
                };
                self.target = Some(target);
                self.since = Some(now);
            }
            if self.since.is_some_and(|since| {
                now.saturating_duration_since(since) >= Duration::from_millis(150)
            }) {
                self.since = None;
                self.from = 1.0;
            }
            self.strength(now)
        }
    }

    pub fn paint(frame: &mut Frame<'_>, strength: f32, theme: Theme) {
        if strength >= 1.0 {
            return;
        }
        let (Color::Rgb(fr, fg, fb), focus @ Color::Rgb(r, g, b)) = palette::border_colors(theme)
        else {
            return;
        };
        let blend = |start: u8, end: u8| {
            (f32::from(start) * (1.0 - strength) + f32::from(end) * strength).round() as u8
        };
        let color = Color::Rgb(blend(fr, r), blend(fg, g), blend(fb, b));
        let area = frame.area();
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                if let Some(cell) = frame.buffer_mut().cell_mut((x, y))
                    && cell.fg == focus
                    && cell.modifier.contains(Modifier::BOLD)
                    && matches!(
                        cell.symbol(),
                        "┌" | "┐"
                            | "└"
                            | "┘"
                            | "╭"
                            | "╮"
                            | "╰"
                            | "╯"
                            | "│"
                            | "─"
                            | "├"
                            | "┤"
                            | "┬"
                            | "┴"
                            | "┼"
                    )
                {
                    cell.set_fg(color);
                }
            }
        }
    }
}
