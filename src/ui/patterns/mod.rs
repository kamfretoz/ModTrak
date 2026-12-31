#[path = "chip.rs"]
mod chip_view;
pub(super) mod frame;
pub(super) mod inspector;
mod midi_matrix;
pub(super) mod mixer;
#[path = "midi.rs"]
mod midi_view;
#[path = "midi_notes.rs"]
mod note_table;
#[path = "tracker.rs"]
mod tracker_view;

use std::time::Instant;

use modtrak_audio_core::chip::ChipTelemetry;

use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
    symbols,
    widgets::{Block, Borders},
};

use super::{
    ASCII_BORDER,
    palette::{DIVIDER, FOCUS, INFO, MUTED, PLAYING, PLAYING_ROW, SURFACE, TEXT, WARNING},
};
use crate::audio::midi::score::midi::MidiTimeline;
use crate::audio::tracker::CHANNEL_SCOPE_SAMPLES;
pub use crate::audio::tracker::{
    OrderRef, OrderRow, TrackerCursor, TrackerRequest, TrackerViewport,
};

pub(super) const PITCHES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

pub(crate) struct TrackerExtras<'a> {
    pub tempo: i32,
    pub speed: i32,
    pub total_channels: usize,
    pub pattern_count: usize,
    pub subsong_index: usize,
    pub subsong_count: usize,
    pub channel_vu: &'a [u8],
    pub channel_vu_left: &'a [u8],
    pub channel_vu_right: &'a [u8],
    pub has_stereo_vu: bool,
    pub muted_mask: u64,
    pub solo_mask: u64,
    pub format_short: &'a str,
    pub channel_scopes: &'a [[f32; CHANNEL_SCOPE_SAMPLES]],
    pub channel_telemetry: &'a [crate::audio::tracker::ChannelTelemetry],
    pub instrument_names: &'a [String],
    pub sample_names: &'a [String],
    pub channel_names: &'a [String],
    pub pattern_names: &'a [String],
    pub bookmarks: &'a [crate::persistence::TrackBookmark],
    pub dsp: Option<&'a modtrak_audio_core::dsp::TrackerDspConfig>,
    pub global_volume: Option<u16>,
    pub midi_backend: Option<modtrak_audio_core::MidiBackendId>,
    pub soundfont_info: Option<&'a modtrak_audio_core::midi::SoundFontInfo>,
    pub cached_viewports: &'a [std::sync::Arc<TrackerViewport>],
    pub audible_cursor: Option<TrackerCursor>,
}

const WINDOWS: [f64; 5] = [4.0, 8.0, 16.0, 32.0, 64.0];

/// Tracker pattern density. Field indices match `OrderRow::cells` (note, inst, volume, effect).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrackerLayout {
    Compact,
    #[default]
    Standard,
    Detailed,
}

impl TrackerLayout {
    pub fn next(self) -> Self {
        match self {
            Self::Compact => Self::Standard,
            Self::Standard => Self::Detailed,
            Self::Detailed => Self::Compact,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Compact => "Compact",
            Self::Standard => "Standard",
            Self::Detailed => "Detailed",
        }
    }

    /// Cell field indices rendered by this layout.
    pub const fn fields(self) -> &'static [usize] {
        match self {
            Self::Compact => &[0, 3],
            Self::Standard => &[0, 1, 3],
            Self::Detailed => &[0, 1, 2, 3],
        }
    }

    /// Minimum column width that fits the layout's fields without clipping.
    pub const fn min_width(self) -> u16 {
        match self {
            Self::Compact => 9,
            Self::Standard => 13,
            Self::Detailed => 17,
        }
    }
}

/// Generation-matched, callback-consumed next song frame (never decoder lookahead).
#[derive(Clone, Copy, Debug)]
pub struct AudiblePosition {
    pub generation: u64,
    pub song_frame: u64,
    pub sample_rate: u32,
}

impl AudiblePosition {
    pub fn seconds(self) -> Option<f64> {
        (self.sample_rate != 0).then(|| self.song_frame as f64 / f64::from(self.sample_rate))
    }
}

#[derive(Clone, Copy)]
pub enum TimelineSource<'a> {
    Midi {
        notes: &'a MidiTimeline,
        generation: u64,
    },
    Tracker(&'a TrackerViewport),
    Chip(&'a ChipTelemetry),
    Unavailable,
}

#[derive(Clone, Copy)]
pub struct TimelineStyle {
    pub ascii: bool,
    pub focused: bool,
    pub reduced_motion: bool,
    pub density: crate::persistence::UiDensity,
    pub hex_rows: bool,
    pub rows_per_beat: u8,
    pub rows_per_bar: u8,
}

impl Default for TimelineStyle {
    fn default() -> Self {
        Self {
            ascii: false,
            focused: false,
            reduced_motion: false,
            density: crate::persistence::UiDensity::Normal,
            hex_rows: false,
            rows_per_beat: 4,
            rows_per_bar: 16,
        }
    }
}

/// View state only: navigation never invokes transport seek, file writes or decoder methods.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrackerSubView {
    #[default]
    Pattern,
    Mixer,
    Channels,
    Pitch,
    Samples,
    Instruments,
    Message,
}

impl TrackerSubView {
    pub fn next(self) -> Self {
        match self {
            Self::Pattern => Self::Mixer,
            Self::Mixer => Self::Channels,
            Self::Channels => Self::Pitch,
            Self::Pitch => Self::Samples,
            Self::Samples => Self::Instruments,
            Self::Instruments => Self::Message,
            Self::Message => Self::Pattern,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Pattern => Self::Message,
            Self::Mixer => Self::Pattern,
            Self::Channels => Self::Mixer,
            Self::Pitch => Self::Channels,
            Self::Samples => Self::Pitch,
            Self::Instruments => Self::Samples,
            Self::Message => Self::Instruments,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Pattern => "Pattern",
            Self::Mixer => "Mixer",
            Self::Channels => "Channels",
            Self::Pitch => "Pitch",
            Self::Samples => "Samples",
            Self::Instruments => "Instruments",
            Self::Message => "Message",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MidiSubView {
    #[default]
    Roll,
    Notes,
    Matrix,
}

impl MidiSubView {
    pub const fn next(self) -> Self {
        match self {
            Self::Roll => Self::Notes,
            Self::Notes => Self::Matrix,
            Self::Matrix => Self::Roll,
        }
    }

    pub const fn title(self) -> &'static str {
        match self {
            Self::Roll => " MIDI ROLL (key-held) ",
            Self::Notes => " MIDI NOTES (key-held) ",
            Self::Matrix => " MIDI CC & BANK MATRIX ",
        }
    }
}

pub struct TimelineState {
    pub follow: bool,
    pub start_seconds: f64,
    pub top_pitch: u8,
    pub pitch_manual: bool,
    pub channel: Option<u8>,
    pub order: usize,
    pub raw_pattern: Option<usize>,
    pub queued_order: Option<usize>,
    pub search_active: bool,
    pub search_query: String,
    pub search_cursor: usize,
    pub search_matches: Vec<(usize, usize, usize)>,
    pub search_index: usize,
    pub row: usize,
    pub first_channel: usize,
    pub selected_channel: usize,
    pub total_channels_hint: std::cell::Cell<usize>,
    pub visible_channels_hint: std::cell::Cell<usize>,
    pub midi_subview: MidiSubView,
    pub compact_pitch: bool,
    pub show_scopes: bool,
    pub channel_fold: bool,
    pub layout: TrackerLayout,
    pub subview: TrackerSubView,
    pub selected_sample: usize,
    pub selected_instrument: usize,
    pub env_tab: usize,
    pub message_scroll: usize,
    pub last_audition_note: Option<u8>,
    pub note_scroll: usize,
    pub note_offset: std::cell::Cell<usize>,
    pub note_page_size: std::cell::Cell<usize>,
    pub(crate) last_order_hits: Vec<(Rect, usize)>,
    pub(crate) last_channel_hits: Vec<(Rect, usize)>,
    zoom: usize,
    vu_smoothed: [f32; 64],
    vu_last_tick: Option<Instant>,
    vu_initialized: bool,
    pub last_order_grid: Option<Rect>,
    pub last_order_selected: Option<usize>,
    pub last_order_live_rollover: bool,
    pub channel_hit: [f32; 64],
    pub channel_peak: [f32; 64],
    pub beat_pulse: f32,
    pub(crate) chip_history: std::collections::VecDeque<chip_view::ChipHistoryRow>,
    pub(crate) chip_history_tick: u64,
    pub(crate) chip_history_last: Option<Instant>,
    pub(crate) chip_history_chip: String,
    pub(crate) last_chip_tele: Option<modtrak_audio_core::chip::ChipTelemetry>,
    pub(crate) chip_tele_live: bool,
    pub(crate) gd3_prefer_jp: bool,
    pub(crate) prev_fm_detail: Option<(usize, modtrak_audio_core::chip::FmVoiceDetail)>,
    pub(crate) fm_op_changed: [bool; 4],
}

impl TimelineState {
    pub fn notes_table(&self) -> bool {
        self.midi_subview == MidiSubView::Notes
    }

    pub fn midi_scrollable(&self) -> bool {
        matches!(self.midi_subview, MidiSubView::Notes | MidiSubView::Matrix)
    }

    pub fn toggle_notes_table(&mut self) {
        self.midi_subview = self.midi_subview.next();
        self.note_scroll = 0;
        self.note_offset.set(0);
    }

    pub fn toggle_compact_pitch(&mut self) {
        self.compact_pitch = !self.compact_pitch;
    }

    pub fn toggle_scopes(&mut self) {
        self.show_scopes = !self.show_scopes;
    }

    pub fn toggle_channel_fold(&mut self) {
        self.channel_fold = !self.channel_fold;
    }

    pub fn cycle_layout(&mut self) {
        self.layout = self.layout.next();
    }
}

impl Default for TimelineState {
    fn default() -> Self {
        Self {
            follow: true,
            start_seconds: 0.0,
            top_pitch: 72,
            pitch_manual: false,
            channel: None,
            order: 0,
            raw_pattern: None,
            queued_order: None,
            search_active: false,
            search_query: String::new(),
            search_cursor: 0,
            search_matches: Vec::new(),
            search_index: 0,
            row: 0,
            first_channel: 0,
            selected_channel: 0,
            total_channels_hint: std::cell::Cell::new(0),
            visible_channels_hint: std::cell::Cell::new(4),
            midi_subview: MidiSubView::Roll,
            compact_pitch: false,
            show_scopes: false,
            channel_fold: false,
            layout: TrackerLayout::Standard,
            subview: TrackerSubView::Pattern,
            selected_sample: 0,
            selected_instrument: 0,
            env_tab: 0,
            message_scroll: 0,
            last_audition_note: None,
            note_scroll: 0,
            note_offset: std::cell::Cell::new(0),
            note_page_size: std::cell::Cell::new(12),
            last_order_hits: Vec::new(),
            last_channel_hits: Vec::new(),
            zoom: 2,
            vu_smoothed: [0.0; 64],
            vu_last_tick: None,
            vu_initialized: false,
            last_order_grid: None,
            last_order_selected: None,
            last_order_live_rollover: false,
            channel_hit: [0.0; 64],
            channel_peak: [0.0; 64],
            beat_pulse: 0.0,
            chip_history: std::collections::VecDeque::with_capacity(128),
            chip_history_tick: 0,
            chip_history_last: None,
            chip_history_chip: String::new(),
            last_chip_tele: None,
            chip_tele_live: false,
            gd3_prefer_jp: false,
            prev_fm_detail: None,
            fm_op_changed: [false; 4],
        }
    }
}

pub(crate) struct TimelineRenderParams<'a, 'g> {
    pub(crate) source: TimelineSource<'a>,
    pub(crate) audible: Option<AudiblePosition>,
    pub(crate) extras: Option<&'a TrackerExtras<'a>>,
    pub(crate) flags: TimelineStyle,
    pub(crate) gfx: Option<&'g mut super::PixelTarget<'g>>,
}

impl TimelineState {
    pub fn update_vu(
        &mut self,
        raw: &[u8],
        playing: bool,
        hold_static: bool,
        instant_snap: bool,
        now: Instant,
    ) {
        if playing && !hold_static && !instant_snap {
            let dt = self.vu_last_tick.map_or(0.0, |last| {
                now.saturating_duration_since(last).as_secs_f32()
            });
            let decay = 255.0 * (dt / 0.200);
            for (i, slot) in self.vu_smoothed.iter_mut().enumerate() {
                let target = f32::from(raw.get(i).copied().unwrap_or(0));
                *slot = target.max((*slot - decay).max(0.0));
            }
            self.vu_last_tick = Some(now);
            self.vu_initialized = true;
        } else if hold_static && self.vu_initialized {
            self.vu_last_tick = None;
        } else {
            for (i, slot) in self.vu_smoothed.iter_mut().enumerate() {
                *slot = f32::from(raw.get(i).copied().unwrap_or(0));
            }
            self.vu_last_tick = None;
            self.vu_initialized = true;
        }
    }

    pub fn vu_level(&self, channel: usize, raw: &[u8]) -> u8 {
        if self.vu_initialized && channel < 64 {
            self.vu_smoothed[channel].round().clamp(0.0, 255.0) as u8
        } else {
            raw.get(channel).copied().unwrap_or(0)
        }
    }
    pub const fn window_seconds(&self) -> f64 {
        WINDOWS[self.zoom]
    }
    pub fn toggle_follow(&mut self) {
        self.follow = !self.follow;
    }
    pub fn home(&mut self) {
        self.follow = true;
        self.pitch_manual = false;
        self.note_scroll = 0;
    }
    pub fn pan(&mut self, direction: i32) {
        self.follow = false;
        self.note_scroll = 0;
        self.start_seconds =
            (self.start_seconds + f64::from(direction) * self.window_seconds() / 2.0).max(0.0);
    }
    pub fn scroll_pitch(&mut self, direction: i32) {
        self.follow = false;
        self.pitch_manual = true;
        self.top_pitch = i32::from(self.top_pitch)
            .saturating_add(direction)
            .clamp(0, 127) as u8;
    }
    pub fn zoom(&mut self, direction: i32) {
        self.zoom = self
            .zoom
            .saturating_sub_signed(direction as isize)
            .min(WINDOWS.len() - 1);
    }
    pub fn cycle_channel(&mut self) {
        self.channel = match self.channel {
            None => Some(0),
            Some(15) => None,
            Some(c) => Some(c + 1),
        };
    }
    pub fn cycle_channel_prev(&mut self) {
        self.channel = match self.channel {
            None => Some(15),
            Some(0) => None,
            Some(c) => Some(c - 1),
        };
    }
    pub fn clear_channel(&mut self) {
        self.channel = None;
    }
    pub fn select_order(&mut self, order: usize) {
        self.follow = false;
        self.order = order;
        self.row = 0;
    }
    pub fn jump_row_end(&mut self, row_count: usize) {
        self.follow = false;
        self.row = row_count.saturating_sub(1);
    }
    pub fn browse_rows(&mut self, direction: i32) {
        self.follow = false;
        self.row = self.row.saturating_add_signed(direction as isize);
    }
    pub fn browse_channels(&mut self, direction: i32) {
        self.follow = false;
        let max_ch = self.total_channels_hint.get().saturating_sub(1);
        let next = self
            .selected_channel
            .saturating_add_signed(direction as isize)
            .min(max_ch);
        self.selected_channel = next;
        let vis = self.visible_channels_hint.get().max(1);
        if next < self.first_channel {
            self.first_channel = next;
        } else if next >= self.first_channel + vis {
            self.first_channel = next + 1 - vis;
        }
    }
    pub fn browse_orders(&mut self, direction: i32) {
        self.follow = false;
        self.order = self.order.saturating_add_signed(direction as isize);
        self.row = 0;
    }

    pub fn tracker_request(
        &self,
        area: Rect,
        order_count: usize,
        row_count: Option<usize>,
        channel_count: usize,
    ) -> TrackerRequest {
        self.tracker_request_at(
            area,
            self.order,
            self.row,
            order_count,
            row_count,
            channel_count,
        )
    }

    pub fn tracker_request_at(
        &self,
        area: Rect,
        order: usize,
        row: usize,
        order_count: usize,
        row_count: Option<usize>,
        channel_count: usize,
    ) -> TrackerRequest {
        let order = order.min(order_count.saturating_sub(1));
        let order_slots = usize::from(area.width.saturating_sub(36) / 8).max(1);
        let order_start = if order_count <= order_slots {
            0
        } else {
            order
                .saturating_sub(order_slots / 3)
                .min(order_count.saturating_sub(order_slots))
        };
        let tall = area.height >= 22 && area.width >= 72;
        let overhead = if tall {
            9
        } else if area.width >= 20 && area.height >= 10 {
            7
        } else if area.width >= 20 && area.height >= 4 {
            4
        } else {
            3
        };
        let visible_rows = usize::from(area.height.saturating_sub(overhead)).max(1);
        // Fetch complete normal-length patterns (<= 256 rows) in one request so cached orders
        // serve continuous cross-order scrolling with zero per-row IPC churn.
        let rows = visible_rows.max(256);
        let first_row = if row_count.is_none_or(|rc| rc <= rows) {
            0
        } else {
            row.saturating_sub(rows / 2)
                .min(row_count.unwrap_or(usize::MAX).saturating_sub(rows))
        };
        let first_channel = if self.channel_fold && channel_count > 8 {
            0
        } else {
            self.first_channel.min(channel_count.saturating_sub(1))
        };
        let grid_width = area
            .width
            .saturating_sub(u16::from(area.width >= 20 && area.height >= 4) * 2);
        let channels = if self.channel_fold && channel_count > 8 {
            channel_count.min(64)
        } else {
            tracker_view::channel_layout(
                grid_width,
                channel_count.saturating_sub(first_channel),
                self.layout,
                true,
            )
            .1
        };
        TrackerRequest {
            order,
            raw_pattern: self.raw_pattern,
            order_start,
            order_len: order_count.saturating_sub(order_start).min(order_slots),
            first_row,
            rows,
            first_channel,
            channels,
            globals: grid_width >= 70,
        }
    }

    /// Caller dispatches contextual keys; rendering consumes immutable cached metadata only.
    pub fn render(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        source: TimelineSource<'_>,
        audible: Option<AudiblePosition>,
        flags: TimelineStyle,
    ) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let border = area.width >= 20 && area.height >= 4;
        let title = match &source {
            TimelineSource::Midi { .. } => self.midi_subview.title(),
            TimelineSource::Tracker(_) => " TRACKER SEQUENCE ",
            TimelineSource::Chip(_) => " CHIP VOICES & REGISTERS ",
            TimelineSource::Unavailable => " TIMELINE ",
        };
        let block = Block::default()
            .borders(if border { Borders::ALL } else { Borders::NONE })
            .title(if border { title } else { "" })
            .border_style(
                Style::default()
                    .fg(ink(
                        if flags.focused { FOCUS } else { DIVIDER },
                        flags.ascii,
                    ))
                    .add_modifier(if flags.focused {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
            );
        let block = if flags.ascii {
            block.border_set(ASCII_BORDER)
        } else {
            block.border_set(symbols::border::ROUNDED)
        };
        let inner = block.inner(area);
        frame.render_widget(
            block.style(Style::default().bg(ink(SURFACE, flags.ascii))),
            area,
        );
        self.render_inner_with_extras(
            frame,
            inner,
            TimelineRenderParams {
                source,
                audible,
                extras: None,
                flags,
                gfx: None,
            },
        );
    }

    pub(crate) fn render_inner_with_extras<'a, 'g>(
        &mut self,
        frame: &mut Frame<'_>,
        inner: Rect,
        params: TimelineRenderParams<'a, 'g>,
    ) {
        let TimelineRenderParams {
            source,
            audible,
            extras,
            flags,
            gfx,
        } = params;
        match source {
            TimelineSource::Midi { notes, generation } => {
                if audible.is_some_and(|position| position.generation != generation) {
                    line(
                        frame,
                        inner,
                        0,
                        0,
                        "Timeline metadata unavailable for current song",
                        MUTED,
                        flags.ascii,
                    );
                } else if self.midi_subview == MidiSubView::Matrix {
                    midi_matrix::render(
                        self,
                        frame,
                        inner,
                        midi_matrix::MidiMatrixParams {
                            notes,
                            audible: audible.and_then(AudiblePosition::seconds),
                            flags,
                            muted_mask: extras.map_or(0, |e| e.muted_mask),
                            solo_mask: extras.map_or(0, |e| e.solo_mask),
                            midi_backend: extras.and_then(|e| e.midi_backend),
                            soundfont_info: extras.and_then(|e| e.soundfont_info),
                        },
                    );
                } else if self.midi_subview == MidiSubView::Notes && inner.height < 3 {
                    if let Some(note) = notes
                        .viewport(
                            self.start_seconds,
                            self.start_seconds + self.window_seconds(),
                        )
                        .filter(|note| self.channel.is_none_or(|channel| note.channel == channel))
                        .nth(self.note_scroll)
                    {
                        line(
                            frame,
                            inner,
                            0,
                            0,
                            &format!("Note {} ch{}", note.pitch, note.channel + 1),
                            TEXT,
                            flags.ascii,
                        );
                    }
                } else if self.midi_subview == MidiSubView::Notes && inner.height >= 3 {
                    note_table::render(
                        self,
                        frame,
                        inner,
                        notes,
                        audible.and_then(AudiblePosition::seconds),
                        flags,
                    );
                } else {
                    midi_view::render(
                        self,
                        frame,
                        inner,
                        midi_view::MidiRenderParams {
                            notes,
                            audible: audible.and_then(AudiblePosition::seconds),
                            flags,
                            show_header: extras.is_none(),
                            bookmarks: extras.map_or(&[], |e| e.bookmarks),
                            muted_mask: extras.map_or(0, |e| e.muted_mask),
                            solo_mask: extras.map_or(0, |e| e.solo_mask),
                            gfx,
                        },
                    );
                }
            }
            TimelineSource::Tracker(view) => {
                if audible.is_some_and(|position| position.generation != view.generation) {
                    line(
                        frame,
                        inner,
                        0,
                        0,
                        "Timeline metadata unavailable for current song",
                        MUTED,
                        flags.ascii,
                    );
                } else {
                    if view.order_count > 0 {
                        self.order = self.order.min(view.order_count.saturating_sub(1));
                    }
                    if let Some(rc) = view.row_count.filter(|&rc| rc > 0) {
                        self.row = self.row.min(rc.saturating_sub(1));
                    }
                    let total_channels = view
                        .request
                        .first_channel
                        .saturating_add(view.request.channels);
                    if total_channels > 0 {
                        self.first_channel =
                            self.first_channel.min(total_channels.saturating_sub(1));
                    }
                    let view_cursor = extras.and_then(|e| e.audible_cursor).or(view.audible);
                    let cursor = audible
                        .filter(|position| position.sample_rate != 0)
                        .and_then(|position| {
                            view_cursor.filter(|cursor| {
                                cursor.generation == view.generation
                                    && cursor.song_frame <= position.song_frame
                            })
                        });
                    tracker_view::render(
                        self,
                        frame,
                        inner,
                        view,
                        &mut tracker_view::TrackerRenderContext {
                            audible: cursor,
                            extras,
                            flags,
                            gfx,
                        },
                    );
                }
            }
            TimelineSource::Chip(tele) => {
                chip_view::render(self, frame, inner, tele, extras, flags);
            }
            TimelineSource::Unavailable => {}
        }
    }
}

pub(super) const fn ink(color: Color, ascii: bool) -> Color {
    if ascii { Color::Reset } else { color }
}

pub(super) fn line(
    frame: &mut Frame<'_>,
    area: Rect,
    x: u16,
    y: u16,
    text: &str,
    color: Color,
    ascii: bool,
) {
    if x >= area.width || y >= area.height {
        return;
    }
    for (column, ch) in (x..).zip(text.chars()) {
        if column >= area.width {
            break;
        }
        let symbol = if ch.is_ascii_graphic() || ch == ' ' || (!ascii && !ch.is_control()) {
            ch
        } else {
            '?'
        };
        let mut bytes = [0; 4];
        if let Some(cell) = frame.buffer_mut().cell_mut((area.x + column, area.y + y)) {
            cell.set_symbol(symbol.encode_utf8(&mut bytes))
                .set_style(Style::default().fg(ink(color, ascii)));
        }
    }
}
