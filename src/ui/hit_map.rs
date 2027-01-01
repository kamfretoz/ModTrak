use std::{path::PathBuf, time::Instant};

use ratatui::layout::{Position, Rect};

use crate::{
    app::{ActiveTab, Visual},
    library::LibraryGroup,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct ListHit {
    pub area: Rect,
    pub rows_area: Rect,
    pub offset: usize,
    pub len: usize,
}

impl ListHit {
    pub fn has_scrollbar(&self) -> bool {
        let body_rows = usize::from(self.rows_area.height);
        self.len > body_rows && self.rows_area.width > 2 && body_rows > 0
    }

    pub fn is_on_scrollbar(&self, column: u16, row: u16) -> bool {
        self.has_scrollbar()
            && self.rows_area.contains(Position::new(column, row))
            && column == self.rows_area.right() - 1
    }

    pub fn row_at(&self, column: u16, row: u16) -> Option<usize> {
        let pos = Position::new(column, row);
        if !self.rows_area.contains(pos) || self.is_on_scrollbar(column, row) {
            return None;
        }
        let idx = self
            .offset
            .saturating_add(usize::from(row - self.rows_area.y));
        (idx < self.len).then_some(idx)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FilterOwner {
    #[default]
    Files,
    Queue,
    Playlists,
    Settings,
    Soundfont,
    LibraryPicker,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FilterBarHit {
    pub bar: Rect,
    pub clear: Option<Rect>,
    pub owner: FilterOwner,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct BankHit {
    pub modal: Rect,
    pub browse_tab: Rect,
    pub path_tab: Rect,
    pub filter_bar: Option<FilterBarHit>,
    pub list: Option<ListHit>,
    pub path_input: Rect,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct LibraryAddHit {
    pub modal: Rect,
    pub browse_tab: Rect,
    pub path_tab: Rect,
    pub filter_bar: Option<FilterBarHit>,
    pub list: Option<ListHit>,
    pub add_button: Rect,
    pub mode_toggle: Rect,
    pub path_input: Rect,
}

#[derive(Debug, Clone, Default)]
pub struct TimelineHit {
    pub body: Rect,
    pub orders: Vec<(Rect, usize)>,
    pub channel_headers: Vec<(Rect, usize)>,
    pub subview_tabs: Vec<(Rect, crate::ui::timeline::TrackerSubView)>,
    pub midi_subview_tabs: Vec<(Rect, crate::ui::timeline::MidiSubView)>,
    pub follow_badge: Option<Rect>,
    pub sample_rows: Vec<(Rect, usize)>,
    pub piano_keys: Vec<(Rect, u8)>,
}

#[derive(Debug, Clone, Default)]
pub struct HelpHit {
    pub total_lines: usize,
    pub viewport_height: usize,
    pub section_offsets: Vec<usize>,
}

#[derive(Debug, Clone, Default)]
pub struct LogsHit {
    pub tabs: Vec<(Rect, usize)>,
}

#[derive(Debug, Clone, Default)]
pub struct BrowserStripHit {
    pub area: Rect,
    pub mode_library: Option<Rect>,
    pub mode_files: Option<Rect>,
    pub mode_playlists: Option<Rect>,
    pub group_tabs: Vec<(Rect, LibraryGroup)>,
    pub format_chips: Vec<(Rect, Option<String>)>,
    pub format_prev: Option<Rect>,
    pub format_next: Option<Rect>,
    pub breadcrumbs: Vec<(Rect, PathBuf)>,
}

#[derive(Debug, Clone, Default)]
pub struct SettingsHit {
    pub categories_area: Option<Rect>,
    pub categories: Vec<(Rect, crate::app::SettingsCategory)>,
    pub subtabs: Vec<(Rect, usize)>,
    pub list: Option<ListHit>,
    pub narrow_drill: bool,
}

#[derive(Debug, Clone, Default)]
pub struct UiHitMap {
    pub nav_bar: Option<Rect>,
    pub tabs: Vec<(Rect, ActiveTab)>,
    pub theme_toggle: Option<Rect>,
    pub help_button: Option<Rect>,
    pub filter_bars: Vec<FilterBarHit>,
    pub browser_strip: BrowserStripHit,
    pub info_panel_close: Option<Rect>,
    pub info_panel_area: Option<Rect>,
    pub info_panel_max_scroll: usize,
    pub browser: Option<ListHit>,
    pub queue: Option<ListHit>,
    pub playlists: Option<ListHit>,
    pub settings: Option<ListHit>,
    pub settings_nav: Option<SettingsHit>,
    pub bank: Option<BankHit>,
    pub help: Option<HelpHit>,
    pub logs: Option<LogsHit>,
    pub import_list: Option<ListHit>,
    pub library_sources: Option<ListHit>,
    pub library_add: Option<LibraryAddHit>,
    pub timeline: Option<TimelineHit>,
    pub prev_track: Option<Rect>,
    pub play_toggle: Option<Rect>,
    pub next_track: Option<Rect>,
    pub seek_bar: Option<Rect>,
    pub time_toggle: Option<Rect>,
    pub volume_area: Option<Rect>,
    pub volume_slider: Option<Rect>,
    pub shuffle_badge: Option<Rect>,
    pub repeat_badge: Option<Rect>,
    pub visual_modes: Vec<(Rect, Visual)>,
    pub visual_split_toggle: Option<Rect>,
    pub dash_headers: Vec<(Rect, usize)>,
    pub visual_plot: Option<Rect>,
    pub frozen_badge: Option<Rect>,
    pub deck_scope: Option<Rect>,
    pub deck_center: Option<Rect>,
    pub hint_buttons: Vec<(Rect, String)>,
    pub overlay_box: Option<Rect>,
    pub last_click: Option<(Instant, u16, u16)>,
}

impl UiHitMap {
    pub fn clear(&mut self) {
        self.nav_bar = None;
        self.tabs.clear();
        self.theme_toggle = None;
        self.help_button = None;
        self.hint_buttons.clear();
        self.filter_bars.clear();
        self.browser_strip.area = Rect::default();
        self.browser_strip.mode_library = None;
        self.browser_strip.mode_files = None;
        self.browser_strip.mode_playlists = None;
        self.browser_strip.group_tabs.clear();
        self.browser_strip.format_chips.clear();
        self.browser_strip.format_prev = None;
        self.browser_strip.format_next = None;
        self.browser_strip.breadcrumbs.clear();
        self.info_panel_close = None;
        self.info_panel_area = None;
        self.info_panel_max_scroll = 0;
        self.browser = None;
        self.queue = None;
        self.playlists = None;
        self.settings = None;
        self.settings_nav = None;
        self.bank = None;
        self.help = None;
        self.logs = None;
        self.import_list = None;
        self.library_sources = None;
        self.library_add = None;
        self.timeline = None;
        self.prev_track = None;
        self.play_toggle = None;
        self.next_track = None;
        self.seek_bar = None;
        self.time_toggle = None;
        self.volume_area = None;
        self.volume_slider = None;
        self.shuffle_badge = None;
        self.repeat_badge = None;
        self.visual_modes.clear();
        self.visual_split_toggle = None;
        self.dash_headers.clear();
        self.visual_plot = None;
        self.frozen_badge = None;
        self.deck_scope = None;
        self.deck_center = None;
        self.overlay_box = None;
    }

    pub fn is_double_click(&mut self, now: Instant, column: u16, row: u16) -> bool {
        let double = self.last_click.is_some_and(|(prev, px, py)| {
            px == column
                && py == row
                && now.saturating_duration_since(prev) <= std::time::Duration::from_millis(400)
        });
        if double {
            self.last_click = None;
        } else {
            self.last_click = Some((now, column, row));
        }
        double
    }
}
