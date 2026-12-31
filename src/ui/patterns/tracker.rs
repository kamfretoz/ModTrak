use std::{
    cell::RefCell,
    collections::hash_map::DefaultHasher,
    fmt::Write as _,
    hash::{Hash, Hasher},
};

use crate::audio::tracker::CHANNEL_SCOPE_SAMPLES;
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
};

use super::{
    super::{
        ERROR, display_width,
        kitty::{GraphicPlacement, GraphicSlot, PixelTarget},
        palette::theme_colors,
        pixel_canvas::{PixelCanvas, Rgba, draw_channel_scope_into},
        theme::{RAISED, SURFACE},
    },
    DIVIDER, FOCUS, INFO, MUTED, PLAYING, PLAYING_ROW, TEXT, TimelineState, TimelineStyle,
    TrackerCursor, TrackerExtras, TrackerLayout, TrackerViewport, WARNING, line,
};

const DEFAULT_ROW_LABEL: u16 = 6;
const SIDEBAR_VU_W: u16 = 6;
const SIDEBAR_PAN_W: u16 = 5;
const SIDEBAR_CORE_W: u16 = 13; // "Ch02 C-5  06 "
const SIDEBAR_VOL_W: u16 = 4; // " 64 "
const SIDEBAR_CHROME_W: u16 = 3; // "│ " + trailing margin

const fn mix_channel(s: u8, a: u8, num: u16, den: u16) -> u8 {
    let v = s as i32 + ((a as i32 - s as i32) * num as i32) / den as i32;
    if v < 0 {
        0
    } else if v > 255 {
        255
    } else {
        v as u8
    }
}

/// Linear RGB blend along `SURFACE -> anchor` so `theme::themed_scalar` preserves
/// the exact semantic axis across every built-in and custom theme.
const fn tint_from_surface(anchor: Color, num: u16, den: u16) -> Color {
    let (Color::Rgb(sr, sg, sb), Color::Rgb(ar, ag, ab)) = (SURFACE, anchor) else {
        return anchor;
    };
    Color::Rgb(
        mix_channel(sr, ar, num, den),
        mix_channel(sg, ag, num, den),
        mix_channel(sb, ab, num, den),
    )
}

const BROWSE_ROW: Color = tint_from_surface(WARNING, 14, 100);
const BAR_ROW: Color = tint_from_surface(RAISED, 65, 100);
const BEAT_ROW: Color = tint_from_surface(RAISED, 32, 100);
const EMPTY_CELL: Color = tint_from_surface(DIVIDER, 55, 100);
const FX_VOL_SOFT: Color = tint_from_surface(PLAYING, 86, 100);
const FX_PAN_SOFT: Color = tint_from_surface(FOCUS, 86, 100);
const FX_PIT_SOFT: Color = tint_from_surface(WARNING, 84, 100);
const FX_GEN_SOFT: Color = tint_from_surface(INFO, 86, 100);
const ADJ_NOTE: Color = tint_from_surface(TEXT, 48, 100);
const ADJ_INST: Color = tint_from_surface(MUTED, 62, 100);
const ADJ_VOL: Color = tint_from_surface(PLAYING, 48, 100);
const ADJ_PAN: Color = tint_from_surface(FOCUS, 48, 100);
const ADJ_PIT: Color = tint_from_surface(WARNING, 46, 100);
const ADJ_GEN: Color = tint_from_surface(INFO, 48, 100);
const ADJ_GLB: Color = tint_from_surface(ERROR, 50, 100);
const ADJ_EMPTY: Color = tint_from_surface(DIVIDER, 35, 100);
const ADJ_DIV_LABEL: Color = tint_from_surface(INFO, 76, 100);

const fn row_label_width(row_count: usize) -> u16 {
    if row_count > 100 { 6 } else { 5 }
}

pub(super) struct TrackerRenderContext<'a, 'g> {
    pub audible: Option<TrackerCursor>,
    pub extras: Option<&'a TrackerExtras<'a>>,
    pub flags: TimelineStyle,
    pub gfx: Option<&'g mut PixelTarget<'g>>,
}

pub(super) fn format_has_volume_column(format_short: &str) -> bool {
    !(format_short.eq_ignore_ascii_case("MOD")
        || format_short.eq_ignore_ascii_case("M15")
        || format_short.eq_ignore_ascii_case("STK")
        || format_short.eq_ignore_ascii_case("NST"))
}

/// Per-channel width bounds `(min, ideal, flex_max)` derived from active fields.
const fn col_bounds(layout: TrackerLayout, has_volume: bool) -> (u16, u16, u16) {
    match layout {
        TrackerLayout::Compact => (9, 14, 20),
        TrackerLayout::Standard => (13, 20, 28),
        TrackerLayout::Detailed if has_volume => (17, 24, 32),
        TrackerLayout::Detailed => (13, 20, 28),
    }
}

/// Content-derived `(min_pane, ideal_pane)` width bounds for the adaptive right workspace.
fn pane_bounds(max_asset_name: usize) -> (u16, u16) {
    let extras_w = (SIDEBAR_VU_W + 2) + (SIDEBAR_PAN_W + 2);
    if max_asset_name == 0 {
        let base = SIDEBAR_CHROME_W + SIDEBAR_CORE_W + SIDEBAR_VOL_W;
        (base, base + extras_w)
    } else {
        let name_min = u16::try_from(max_asset_name.clamp(6, 12)).unwrap_or(12);
        let name_ideal = u16::try_from(max_asset_name.clamp(8, 22)).unwrap_or(22);
        let min_pane = SIDEBAR_CHROME_W + SIDEBAR_CORE_W + 1 + name_min;
        let ideal_pane = SIDEBAR_CHROME_W + SIDEBAR_CORE_W + 1 + name_ideal + extras_w;
        (min_pane, ideal_pane)
    }
}

/// Shared DRY predicate used by both `frame.rs` and `tracker.rs`.
pub(super) fn sidebar_visible(
    layout: TrackerLayout,
    density: crate::persistence::UiDensity,
    area_width: u16,
    has_pane_content: bool,
    total_ch: usize,
    has_volume: bool,
) -> bool {
    if density == crate::persistence::UiDensity::Compact || !has_pane_content {
        return false;
    }
    let (min_col, _, flex_max_col) = col_bounds(layout, has_volume);
    let min_pane = SIDEBAR_CHROME_W + SIDEBAR_CORE_W + SIDEBAR_VOL_W;
    if layout == TrackerLayout::Detailed {
        let min_channels = u16::try_from(total_ch.clamp(1, 4)).unwrap_or(4);
        area_width >= DEFAULT_ROW_LABEL + min_channels.saturating_mul(min_col) + min_pane
    } else {
        // In Compact/Standard, automatically promote the adaptive workspace once every channel
        // reaches comfortable max width and genuine surplus width remains.
        let ch_u16 = u16::try_from(total_ch.max(1)).unwrap_or(u16::MAX);
        area_width
            >= DEFAULT_ROW_LABEL
                .saturating_add(ch_u16.saturating_mul(flex_max_col))
                .saturating_add(min_pane)
    }
}

/// Distributes `grid_ch_w` across `count` channel columns in O(N) integer math (no Kasuari
/// solver), guaranteeing exact full-bleed coverage with widths differing by at most 1 cell.
fn split_channel_columns(row_w: u16, grid_ch_w: u16, count: usize) -> Vec<(u16, u16)> {
    let mut cols = Vec::with_capacity(count);
    let n = u16::try_from(count).unwrap_or(0);
    if n == 0 {
        return cols;
    }
    let base_w = grid_ch_w / n;
    let rem = grid_ch_w % n;
    let mut cur_x = row_w;
    for i in 0..n {
        let w = base_w + u16::from(i < rem);
        cols.push((cur_x, w));
        cur_x = cur_x.saturating_add(w);
    }
    cols
}

/// Computes full-bleed right workspace width so `grid_w + pane_w == area_width` always,
/// while keeping the pattern grid visually dominant (>= 55% of width).
fn compute_pane_width(
    area_width: u16,
    row_w: u16,
    vis_u16: u16,
    bounds: (u16, u16, u16),
    pane_range: (u16, u16),
) -> u16 {
    let (min_col, ideal_col, flex_max_col) = bounds;
    let (min_pane, ideal_pane) = pane_range;
    let grid_min = row_w.saturating_add(vis_u16.saturating_mul(min_col));
    let grid_ideal = row_w.saturating_add(vis_u16.saturating_mul(ideal_col));
    let grid_max = row_w.saturating_add(vis_u16.saturating_mul(flex_max_col));
    let max_avail_pane = area_width.saturating_sub(grid_min);
    if max_avail_pane < min_pane {
        return 0;
    }
    let ratio_cap = ((u32::from(area_width) * 45) / 100) as u16;
    let hard_max_pane = max_avail_pane.min(ratio_cap.max(min_pane));
    if area_width <= grid_ideal.saturating_add(min_pane) {
        return min_pane.min(hard_max_pane);
    }
    if area_width >= grid_max.saturating_add(ideal_pane) {
        return area_width
            .saturating_sub(grid_max)
            .clamp(min_pane, hard_max_pane);
    }
    let spare = area_width.saturating_sub(grid_ideal.saturating_add(min_pane));
    let pane_grow = ideal_pane.saturating_sub(min_pane);
    let grid_grow = grid_max.saturating_sub(grid_ideal);
    let total_grow = pane_grow.saturating_add(grid_grow);
    let add = if total_grow == 0 {
        0
    } else {
        ((u32::from(spare) * u32::from(pane_grow)) / u32::from(total_grow)) as u16
    };
    min_pane.saturating_add(add).min(hard_max_pane)
}

pub(super) fn channel_layout(
    width: u16,
    remaining: usize,
    layout: TrackerLayout,
    has_volume: bool,
) -> (TrackerLayout, usize, u16) {
    let space = width.saturating_sub(DEFAULT_ROW_LABEL);
    let mut chosen = layout;
    loop {
        let (min, ideal, _) = col_bounds(chosen, has_volume);
        let visible = remaining.min(usize::from((space / min).max(1)));
        if space >= min || chosen == TrackerLayout::Compact {
            let cap = ideal.max(min.min(space));
            let column_width = (space / u16::try_from(visible.max(1)).unwrap_or(1))
                .max(min.min(space))
                .min(cap);
            return (chosen, visible, column_width);
        }
        chosen = match chosen {
            TrackerLayout::Detailed => TrackerLayout::Standard,
            _ => TrackerLayout::Compact,
        };
    }
}

pub(super) fn render(
    state: &mut TimelineState,
    frame: &mut Frame<'_>,
    area: Rect,
    view: &TrackerViewport,
    ctx: &mut TrackerRenderContext<'_, '_>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    state.last_order_hits.clear();
    state.last_channel_hits.clear();
    state.last_order_grid = None;
    state.last_order_selected = None;
    state.last_order_live_rollover = false;
    if state.follow
        && let Some(cursor) = ctx.audible
    {
        state.order = cursor.order;
        state.row = cursor.row;
    }
    let selected = state.order.min(view.order_count.saturating_sub(1));
    let pattern = view
        .orders
        .iter()
        .find(|order| order.index == selected)
        .and_then(|order| order.pattern)
        .or_else(|| {
            ctx.audible
                .filter(|cursor| cursor.order == selected)
                .map(|cursor| cursor.pattern)
        });

    if view.order_count == 0 {
        line(frame, area, 0, 0, "No pattern data", MUTED, ctx.flags.ascii);
        return;
    }

    let tall = ctx.flags.density != crate::persistence::UiDensity::Compact
        && area.height >= 20
        && area.width >= 70;
    let mut y_cursor: u16 = 0;

    if area.height > y_cursor + 4 {
        render_orders_strip(
            frame,
            area,
            state,
            &mut y_cursor,
            selected,
            pattern,
            tall,
            view,
            ctx,
        );
    }

    if area.height <= y_cursor + 1 {
        return;
    }
    let Some(row_count) = view.row_count else {
        line(
            frame,
            area,
            1,
            y_cursor,
            "Pattern unavailable",
            WARNING,
            ctx.flags.ascii,
        );
        return;
    };
    if row_count == 0 {
        line(
            frame,
            area,
            1,
            y_cursor,
            "Empty pattern",
            MUTED,
            ctx.flags.ascii,
        );
        return;
    }

    let count = view
        .request
        .first_channel
        .saturating_add(view.request.channels);
    let total_ch = ctx.extras.map_or(count, |e| e.total_channels.max(count));

    let row_label = row_label_width(row_count);
    let global_w = global_lane_width(view, area.width);
    let row_w = row_label + global_w;

    let has_volume = format_has_volume_column(ctx.extras.map_or("", |e| e.format_short));
    let max_asset_name = ctx.extras.map_or(0usize, |e| {
        let list = if !e.instrument_names.is_empty() {
            e.instrument_names
        } else {
            e.sample_names
        };
        list.iter()
            .map(|s| display_width(s.trim()))
            .max()
            .unwrap_or(0)
    });
    let has_pane_data = ctx.extras.is_some_and(|e| {
        !e.channel_telemetry.is_empty() || !e.channel_scopes.is_empty() || max_asset_name > 0
    });
    let show_pane = sidebar_visible(
        state.layout,
        ctx.flags.density,
        area.width,
        has_pane_data,
        total_ch,
        has_volume,
    );
    let pane_range = if show_pane {
        pane_bounds(max_asset_name)
    } else {
        (0, 0)
    };
    let (min_pane, _) = pane_range;
    let remaining_ch = if state.channel_fold && total_ch > 8 {
        count
    } else {
        count.saturating_sub(state.first_channel)
    };
    let (layout, max_visible, _) = channel_layout(
        area.width.saturating_sub(min_pane + global_w),
        remaining_ch,
        state.layout,
        has_volume,
    );
    let channels =
        select_visible_channels(state, view, ctx, count, total_ch, max_visible, selected);
    let visible_channels = channels.len().max(1);
    let vis_u16 = u16::try_from(visible_channels).unwrap_or(u16::MAX);
    let bounds = col_bounds(layout, has_volume);
    let (min_col, _, _) = bounds;

    // Full-bleed edge-to-edge canvas: zero left/right deadzones at any terminal width.
    let canvas = area;
    let pane_w = if show_pane {
        compute_pane_width(canvas.width, row_w, vis_u16, bounds, pane_range)
    } else {
        0
    };

    // Split channel columns with O(N) integer math instead of Ratatui's Kasuari solver:
    // Ratatui's `configure_fill_constraints` generates O(N^2) pairwise constraints across
    // `Constraint::Fill(1)` entries, which causes Kasuari simplex cycling/hangs at >= 30 channels.
    let grid_ch_w = canvas.width.saturating_sub(row_w).saturating_sub(pane_w);
    let channel_cols = split_channel_columns(row_w, grid_ch_w, channels.len());
    let min_ch_w = channel_cols
        .iter()
        .map(|&(_, w)| w)
        .min()
        .unwrap_or(min_col);
    let pane_x = if pane_w > 0 {
        canvas.width.saturating_sub(pane_w)
    } else {
        channel_cols
            .last()
            .map_or(row_w, |&(x, w)| x.saturating_add(w))
    };
    let fields = field_offsets(layout, min_ch_w, has_volume);
    let grid_area = canvas;

    let scopes = ctx.extras.map_or(&[][..], |e| e.channel_scopes);
    let scope_top_y = y_cursor;
    let mut scopes_shown = false;
    if state.show_scopes
        && !scopes.is_empty()
        && grid_area.height >= y_cursor + 10
        && grid_area.width >= 70
    {
        scopes_shown = true;
        render_channel_scope_strip(
            frame,
            state,
            ctx,
            &mut y_cursor,
            ScopeStripParams {
                area: grid_area,
                strip_w: pane_x.min(grid_area.width),
                channels: &channels,
                channel_cols: &channel_cols,
                scopes,
            },
        );
    }

    let table = grid_area.height >= y_cursor + 6;
    let body_top = if table { y_cursor + 3 } else { y_cursor + 1 };
    let total_body_h = usize::from(grid_area.height.saturating_sub(body_top));
    let is_playing = ctx.extras.is_some_and(|e| e.is_playing);
    let show_decoder = total_body_h >= 3 && (!state.follow || !is_playing);
    let after_decoder = if show_decoder {
        total_body_h - 1
    } else {
        total_body_h
    };
    let show_minimap = state.channel_fold && total_ch > 8 && after_decoder >= 5;
    let body_height = if show_minimap {
        after_decoder - 1
    } else {
        after_decoder
    };

    state.total_channels_hint.set(total_ch);
    state.visible_channels_hint.set(visible_channels);
    if total_ch > 0 && state.selected_channel >= total_ch {
        state.selected_channel = total_ch - 1;
    }

    let grid = GridLayout {
        y_cursor,
        pane_top_y: if scopes_shown { scope_top_y } else { y_cursor },
        has_pane: pane_w > 0,
        pane_w,
        pane_has_names: max_asset_name > 0,
        scopes_shown,
        body_top,
        body_height,
        row_count,
        row_label,
        selected,
        channels,
        channel_cols,
        fields,
        row_w,
        global_w,
        pane_x,
        total_ch,
        table,
    };
    render_channel_headers(frame, grid_area, state, ctx, &grid);
    render_rows(frame, grid_area, state, view, ctx, &grid);
    if pane_w > 0 {
        render_workspace_pane(frame, grid_area, state, view, ctx, &grid);
    }
    if show_minimap {
        render_minimap_bar(frame, grid_area, state, ctx, &grid, total_ch);
    }
    if show_decoder {
        render_decoder_bar(frame, grid_area, state, view, ctx, &grid, show_minimap);
    }
    state.last_order_selected = Some(selected);
    state.last_order_live_rollover =
        state.follow && ctx.audible.is_some_and(|c| c.order == selected);
    state.last_order_grid = Some(Rect::new(
        grid_area.x,
        grid_area.y + grid.body_top,
        grid_area.width.min(pane_x),
        u16::try_from(grid.body_height).unwrap_or(grid_area.height.saturating_sub(grid.body_top)),
    ));
}

struct GridLayout {
    y_cursor: u16,
    pane_top_y: u16,
    has_pane: bool,
    pane_w: u16,
    pane_has_names: bool,
    scopes_shown: bool,
    body_top: u16,
    body_height: usize,
    row_count: usize,
    row_label: u16,
    selected: usize,
    channels: Vec<usize>,
    /// Per-visible-channel `(x, width)` relative to the full-bleed canvas `Rect`.
    channel_cols: Vec<(u16, u16)>,
    /// Precomputed sub-column `(field_idx, offset)` table shared by headers and rows.
    fields: ([(usize, u16); 4], usize),
    /// Column where channel data starts (past the row marker and global lane).
    row_w: u16,
    global_w: u16,
    pane_x: u16,
    total_ch: usize,
    table: bool,
}

impl GridLayout {
    fn is_col_sep(&self, x: u16) -> bool {
        x == self.row_label - 1
            || (self.global_w > 0 && x == self.row_w - 1)
            || (self.has_pane && x == self.pane_x)
            || self
                .channel_cols
                .iter()
                .take(self.channel_cols.len().saturating_sub(1))
                .any(|&(cx, cw)| cx + cw - 1 == x)
    }
}

fn select_visible_channels(
    state: &TimelineState,
    view: &TrackerViewport,
    ctx: &TrackerRenderContext<'_, '_>,
    count: usize,
    total_ch: usize,
    max_visible: usize,
    selected_order: usize,
) -> Vec<usize> {
    if !state.channel_fold || total_ch <= 8 {
        return (state.first_channel..count.min(state.first_channel.saturating_add(max_visible)))
            .collect();
    }
    let selected_row = state.row.min(view.row_count.unwrap_or(1).saturating_sub(1));
    let row_cells = view
        .rows
        .iter()
        .find(|r| r.order == selected_order && r.row == selected_row)
        .map(|r| r.cells.as_slice());
    let has_tele = ctx.extras.is_some_and(|e| !e.channel_telemetry.is_empty());
    let mut picked = Vec::with_capacity(max_visible.min(count));
    for ch in 0..count {
        let soloed = is_ch_soloed(ctx, ch);
        let selected_ch = ch == state.selected_channel;
        let tele_active = ctx
            .extras
            .and_then(|e| e.channel_telemetry.get(ch))
            .is_some_and(|t| t.active);
        let vu_active = ctx
            .extras
            .and_then(|e| e.channel_vu.get(ch))
            .is_some_and(|&v| v > 0);
        let hit_active = state.channel_hit.get(ch).copied().unwrap_or(0.0) > 0.01;
        let cell_active = !has_tele
            && row_cells
                .and_then(|cells| {
                    ch.checked_sub(view.request.first_channel)
                        .and_then(|idx| cells.get(idx))
                })
                .is_some_and(|cell| {
                    cell.split_whitespace()
                        .any(|f| !f.chars().all(|c| c == '.'))
                });
        if soloed || selected_ch || tele_active || vu_active || hit_active || cell_active {
            picked.push(ch);
            if picked.len() >= max_visible {
                break;
            }
        }
    }
    if picked.is_empty() && count > 0 {
        picked.push(state.selected_channel.min(count - 1));
    }
    picked
}

/// Width of the global-command lane including its separator, or 0 when no visible row has one.
fn global_lane_width(view: &TrackerViewport, area_width: u16) -> u16 {
    if area_width < 70 || !view.request.globals {
        return 0;
    }
    let widest = view
        .rows
        .iter()
        .map(|row| row.globals.len())
        .max()
        .unwrap_or(0);
    if widest == 0 {
        return 0;
    }
    // Wide terminals get the full header; narrow ones keep the lane compact.
    let floor = if area_width >= 90 { 6 } else { 3 };
    u16::try_from(widest.min(14)).unwrap_or(14).max(floor) + 1
}

#[allow(clippy::too_many_arguments)]
fn render_orders_strip(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut TimelineState,
    y_cursor: &mut u16,
    selected: usize,
    pattern: Option<usize>,
    tall: bool,
    view: &TrackerViewport,
    ctx: &TrackerRenderContext<'_, '_>,
) {
    let ascii = ctx.flags.ascii;
    let sep = if ascii { " | " } else { " · " };

    // Right-aligned live transport readout (Tempo, Speed, optional Subsong/GVol, non-default DSP).
    let right_summary = if tall {
        let tempo = ctx.extras.map_or(0, |e| e.tempo);
        let speed = ctx.extras.map_or(0, |e| e.speed);
        let sub_idx = ctx.extras.map_or(1, |e| e.subsong_index + 1);
        let sub_cnt = ctx.extras.map_or(1, |e| e.subsong_count.max(1));
        let mut parts = Vec::with_capacity(6);
        if tempo > 0 || speed > 0 {
            parts.push(format!("{tempo} BPM"));
            parts.push(format!("Spd {speed:02}"));
        }
        if sub_cnt > 1 {
            parts.push(format!("Sub {sub_idx:02}/{sub_cnt:02}"));
        }
        if let Some(gv) = ctx.extras.and_then(|e| e.global_volume) {
            parts.push(format!("GVol {gv}"));
        }
        if let Some(dsp) = ctx.extras.and_then(|e| e.dsp) {
            if dsp.interpolation != modtrak_audio_core::dsp::InterpolationMode::Auto {
                parts.push(dsp.interpolation.label().to_owned());
            }
            if dsp.stereo_separation != 100 {
                parts.push(format!("Sep {}%", dsp.stereo_separation));
            }
            if dsp.amiga_filter != modtrak_audio_core::dsp::AmigaFilterMode::Auto {
                parts.push(format!("Filter {}", dsp.amiga_filter.label()));
            }
        }
        if let Some(q) = state.queued_order {
            parts.push(format!("Q:{q:02}"));
        }
        let nna_total: u32 = ctx
            .extras
            .map_or(0, |e| e.channel_telemetry.iter().map(|t| u32::from(t.nna_voices)).sum());
        if nna_total > 0 {
            parts.push(format!("NNA +{nna_total}"));
        }
        if state.search_active || !state.search_query.is_empty() {
            let total = state.search_matches.len();
            let cur = if total > 0 { state.search_index + 1 } else { 0 };
            let cursor_ch = if state.search_active { "_" } else { "" };
            parts.push(format!("/{}{cursor_ch} ({cur}/{total})", state.search_query));
        }
        (!parts.is_empty()).then(|| parts.join(sep))
    } else {
        None
    };

    let right_w = right_summary
        .as_deref()
        .map_or(0u16, |s| u16::try_from(display_width(s) + 3).unwrap_or(0));

    let prefix = if let Some(raw_pat) = state.raw_pattern {
        let pat_count = ctx.extras.map_or(0, |e| e.pattern_count);
        let used_in_orders = view.orders.iter().any(|o| o.pattern == Some(raw_pat));
        let unused_tag = if used_in_orders { "" } else { " (unused)" };
        if pat_count > 0 {
            format!("RAW PAT {raw_pat:02}/{pat_count:02}{unused_tag}  ")
        } else {
            format!("RAW PAT {raw_pat:02}{unused_tag}  ")
        }
    } else if area.width >= 96 {
        let pat_str = pattern.map_or_else(|| "--".to_owned(), |id| format!("{id:02}"));
        let pat_name = pattern
            .and_then(|id| ctx.extras?.pattern_names.get(id))
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());
        let pat_name_suffix = pat_name.map_or_else(String::new, |name| {
            let safe = crate::ui::text::safe_text(name);
            let clipped = crate::ui::text::clip_ellipsis(&safe, 16, ascii);
            format!(" \"{clipped}\"")
        });
        let pat_count = ctx.extras.map_or(0, |e| e.pattern_count);
        if pat_count > 0 {
            format!(
                "Orders {:02}/{:02}{sep}Pat {pat_str}/{pat_count:02}{pat_name_suffix}  ",
                selected, view.order_count
            )
        } else {
            format!(
                "Orders {:02}/{:02}{sep}Pat {pat_str}{pat_name_suffix}  ",
                selected, view.order_count
            )
        }
    } else {
        "Orders  ".to_owned()
    };
    line(frame, area, 1, *y_cursor, &prefix, MUTED, ascii);
    let mut x = 1 + u16::try_from(display_width(&prefix)).unwrap_or(0);

    let max_x = area.width.saturating_sub(right_w.max(6));
    let avail_w = max_x.saturating_sub(x);
    let all_fit = view.order_count.saturating_mul(8) <= usize::from(avail_w);
    let loop_max_x = if all_fit {
        max_x
    } else {
        // Reserve room for trailing "+NN" overflow count.
        max_x.saturating_sub(5)
    };
    let slots = usize::from(loop_max_x.saturating_sub(x) / 8).max(1);
    let first = if all_fit || view.order_count <= slots {
        0
    } else {
        selected
            .saturating_sub(slots / 3)
            .min(view.order_count.saturating_sub(slots))
    };

    if first > 0 && x + 2 < loop_max_x {
        let left_arrow = if ascii { "< " } else { "‹ " };
        line(frame, area, x, *y_cursor, left_arrow, MUTED, ascii);
        x += 2;
    }

    let mut last_shown = first;
    let mut order_cursor = 0usize;
    let mut label = String::with_capacity(16);
    for index in first..view.order_count {
        if x + 8 > loop_max_x {
            break;
        }
        while order_cursor < view.orders.len() && view.orders[order_cursor].index < index {
            order_cursor += 1;
        }
        let reference = view
            .orders
            .get(order_cursor)
            .filter(|order| order.index == index)
            .and_then(|order| order.pattern)
            .or_else(|| {
                ctx.audible
                    .filter(|cursor| cursor.order == index)
                    .map(|cursor| cursor.pattern)
            });
        let playing = ctx.audible.is_some_and(|c| c.order == index);
        let browsed = index == selected && !playing;
        let bookmarked = ctx
            .extras
            .is_some_and(|e| e.bookmarks.iter().any(|b| b.order == Some(index)));
        let pin = if bookmarked {
            if ascii { '*' } else { '◆' }
        } else {
            ' '
        };
        let (open, close, color) = if playing {
            (if ascii { '*' } else { '▶' }, None, PLAYING)
        } else if browsed {
            ('[', Some(']'), FOCUS)
        } else {
            (' ', None, MUTED)
        };
        label.clear();
        label.push(open);
        let _ = write!(label, "{index:02}:");
        match reference {
            Some(id) => {
                let _ = write!(label, "{id:02}");
            }
            None => label.push_str("--"),
        }
        if let Some(c) = close {
            label.push(c);
        }
        label.push(pin);
        line(frame, area, x, *y_cursor, &label, color, ascii);
        state
            .last_order_hits
            .push((Rect::new(area.x + x, area.y + *y_cursor, 7, 1), index));
        x += 8;
        last_shown = index + 1;
    }

    if last_shown < view.order_count {
        let rem = view.order_count - last_shown;
        let more = format!("+{rem}");
        let more_w = u16::try_from(display_width(&more)).unwrap_or(0);
        if x + more_w <= max_x {
            line(frame, area, x, *y_cursor, &more, MUTED, ascii);
        }
    }

    if let Some(summary) = right_summary {
        let sw = u16::try_from(display_width(&summary)).unwrap_or(0);
        if area.width > sw + 2 {
            let rx = area.width.saturating_sub(sw + 1);
            line(frame, area, rx, *y_cursor, &summary, TEXT, ascii);
        }
    }

    *y_cursor += 1;
    if area.height > *y_cursor + 4 {
        let h_rule = if ascii { "-" } else { "─" };
        for col_x in 0..area.width {
            line(frame, area, col_x, *y_cursor, h_rule, DIVIDER, ascii);
        }
        *y_cursor += 1;
    }
}

fn is_ch_muted(ctx: &TrackerRenderContext<'_, '_>, channel: usize) -> bool {
    let Some(e) = ctx.extras else { return false };
    if channel >= 64 {
        return false;
    }
    if e.solo_mask != 0 {
        (e.solo_mask & (1_u64 << channel)) == 0
    } else {
        (e.muted_mask & (1_u64 << channel)) != 0
    }
}

fn is_ch_soloed(ctx: &TrackerRenderContext<'_, '_>, channel: usize) -> bool {
    ctx.extras
        .is_some_and(|e| channel < 64 && (e.solo_mask & (1_u64 << channel)) != 0)
}

fn render_channel_headers(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut TimelineState,
    ctx: &TrackerRenderContext<'_, '_>,
    grid: &GridLayout,
) {
    let ascii = ctx.flags.ascii;
    let chan_vu = ctx.extras.map_or(&[][..], |e| e.channel_vu);
    line(frame, area, 1, grid.y_cursor, "ROW", MUTED, ascii);
    if grid.global_w > 0 {
        let label = if grid.global_w >= 7 { "GLOBAL" } else { "GLB" };
        line(
            frame,
            area,
            grid.row_label,
            grid.y_cursor,
            label,
            ERROR,
            ascii,
        );
        if grid.table {
            line(
                frame,
                area,
                grid.row_w - 1,
                grid.y_cursor,
                v_rule(ascii),
                DIVIDER,
                ascii,
            );
            line(
                frame,
                area,
                grid.row_w - 1,
                grid.y_cursor + 1,
                v_rule(ascii),
                DIVIDER,
                ascii,
            );
        }
    }
    let mut ch_title = String::with_capacity(16);
    for (col_idx, &channel) in grid.channels.iter().enumerate() {
        let (x, ch_w) = grid.channel_cols[col_idx];
        let muted = is_ch_muted(ctx, channel);
        let soloed = is_ch_soloed(ctx, channel);
        let selected_ch = channel == state.selected_channel;
        let lead = if soloed {
            "S"
        } else if muted {
            "M"
        } else if selected_ch {
            if ascii { ">" } else { "▸" }
        } else {
            " "
        };
        ch_title.clear();
        let custom_name = ctx
            .extras
            .and_then(|e| e.channel_names.get(channel))
            .map(|s| s.trim())
            .filter(|s| !s.is_empty());
        let (vu_off, vu_max) = if let Some(name) = custom_name {
            let safe = crate::ui::text::safe_text(name);
            let max_name = usize::from(ch_w.saturating_sub(9)).clamp(3, 12);
            let clipped = crate::ui::text::clip_ellipsis(&safe, max_name, ascii);
            let _ = write!(ch_title, "{lead}{:02}:{clipped} ", channel + 1);
            let used = u16::try_from(display_width(&ch_title)).unwrap_or(6);
            (used, ch_w.saturating_sub(used + 2).min(20))
        } else if area.width >= 70 && ch_w >= 19 {
            let _ = write!(ch_title, "{lead}Channel {:02} ", channel + 1);
            (12u16, ch_w.saturating_sub(14).min(28))
        } else {
            let _ = write!(ch_title, "{lead}Ch{:02} ", channel + 1);
            (6u16, ch_w.saturating_sub(8).min(12))
        };
        let hit = state.channel_hit.get(channel).copied().unwrap_or(0.0);
        let title_color = if soloed {
            PLAYING
        } else if muted {
            MUTED
        } else if selected_ch {
            FOCUS
        } else if hit > 0.01 && !ascii {
            super::super::animations::lerp_color(TEXT, FOCUS, hit)
        } else {
            TEXT
        };
        line(frame, area, x, grid.y_cursor, &ch_title, title_color, ascii);
        state.last_channel_hits.push((
            Rect::new(
                area.x + x,
                area.y + grid.y_cursor,
                ch_w.saturating_sub(1),
                1,
            ),
            channel,
        ));
        let vu = if muted {
            0
        } else {
            state.vu_level(channel, chan_vu)
        };
        if vu_max > 0 {
            render_est_vu(frame, area, x + vu_off, grid.y_cursor, vu_max, vu, ascii);
        }

        if grid.table {
            let (offsets, count) = grid.fields;
            for i in 0..count {
                let (field, off) = offsets[i];
                let end = if i + 1 < count {
                    offsets[i + 1].1
                } else {
                    ch_w.saturating_sub(1)
                };
                let slot = end.saturating_sub(off);
                line(
                    frame,
                    area,
                    x + off,
                    grid.y_cursor + 1,
                    field_label(field, slot),
                    MUTED,
                    ascii,
                );
            }
        }
        if col_idx + 1 < grid.channels.len() && x + ch_w - 1 < area.width {
            line(
                frame,
                area,
                x + ch_w - 1,
                grid.y_cursor,
                v_rule(ascii),
                DIVIDER,
                ascii,
            );
            if grid.table {
                line(
                    frame,
                    area,
                    x + ch_w - 1,
                    grid.y_cursor + 1,
                    v_rule(ascii),
                    DIVIDER,
                    ascii,
                );
            }
        }
    }

    if grid.table {
        let sep_y = grid.y_cursor + 2;
        let h_rule = if ascii { "-" } else { "─" };
        let v_rule = v_rule(ascii);
        let cross = if ascii { "+" } else { "┼" };
        line(
            frame,
            area,
            grid.row_label - 1,
            grid.y_cursor,
            v_rule,
            DIVIDER,
            ascii,
        );
        line(
            frame,
            area,
            grid.row_label - 1,
            grid.y_cursor + 1,
            v_rule,
            DIVIDER,
            ascii,
        );
        let sep_end = if grid.has_pane {
            if grid.pane_top_y < grid.y_cursor {
                grid.pane_x.min(area.width)
            } else {
                grid.pane_x.saturating_add(grid.pane_w).min(area.width)
            }
        } else {
            grid.pane_x.min(area.width)
        };
        for x in 0..sep_end {
            line(
                frame,
                area,
                x,
                sep_y,
                if grid.is_col_sep(x) { cross } else { h_rule },
                DIVIDER,
                ascii,
            );
        }
    }
}

const fn v_rule(ascii: bool) -> &'static str {
    if ascii { "|" } else { "│" }
}

/// Field indices map to `OrderRow::cells` order: note, instrument, volume, effect.
/// Packs sub-columns to natural tracker widths so each channel event reads as one unit.
fn field_offsets(
    layout: TrackerLayout,
    width: u16,
    has_volume: bool,
) -> ([(usize, u16); 4], usize) {
    let raw = layout.fields();
    let mut fields = [0_usize; 4];
    let mut len = 0_usize;
    for &field in raw {
        if !has_volume && field == 2 {
            continue;
        }
        fields[len] = field;
        len += 1;
    }
    let inner = width.saturating_sub(1);
    let mut out = [(0_usize, 0_u16); 4];
    if inner >= 25 && len > 0 {
        let left = 2u16;
        let usable = inner.saturating_sub(left + 1);
        let step = (usable / u16::try_from(len).unwrap_or(1)).max(5);
        for (i, &field) in fields[..len].iter().enumerate() {
            out[i] = (field, left + u16::try_from(i).unwrap_or(0) * step);
        }
        return (out, len);
    }
    match len {
        2 => {
            let (p0, p1) = if inner >= 11 {
                (1, 7)
            } else if inner >= 9 {
                (1, 5)
            } else {
                (0, 4)
            };
            out[0] = (fields[0], p0);
            out[1] = (fields[1], p1);
        }
        3 => {
            let (p0, p1, p2) = if inner >= 17 {
                (1, 7, 13)
            } else if inner >= 14 {
                (1, 6, 11)
            } else if inner >= 12 {
                (1, 5, 8)
            } else {
                (0, 4, 7)
            };
            out[0] = (fields[0], p0);
            out[1] = (fields[1], p1);
            out[2] = (fields[2], p2);
        }
        4 => {
            let (p0, p1, p2, p3) = if inner >= 21 {
                (1, 7, 12, 17)
            } else if inner >= 18 {
                (1, 6, 10, 14)
            } else if inner >= 16 {
                (1, 5, 8, 12)
            } else {
                (0, 4, 7, 11)
            };
            out[0] = (fields[0], p0);
            out[1] = (fields[1], p1);
            out[2] = (fields[2], p2);
            out[3] = (fields[3], p3);
        }
        _ => {
            for (i, &field) in fields[..len].iter().enumerate() {
                out[i] = (field, u16::try_from(i * 4).unwrap_or(0));
            }
        }
    }
    (out, len)
}

fn field_label(field: usize, slot: u16) -> &'static str {
    match (field, slot) {
        (0, 0..=2) => "N",
        (0, 3..=4) => "NT",
        (0, _) => "NOTE",
        (1, 0..=2) => "I",
        (1, 3..=4) => "IN",
        (1, _) => "INST",
        (2, 0..=2) => "V",
        (2, 3) => "VL",
        (2, _) => "VOL",
        _ => "FX",
    }
}

struct OrderSource<'a> {
    order: usize,
    pattern: Option<usize>,
    row_count: usize,
    rows: &'a [crate::audio::tracker::OrderRow],
    first_channel: usize,
}

enum StreamLine<'a> {
    Row {
        order: usize,
        row_index: usize,
        row_data: Option<&'a crate::audio::tracker::OrderRow>,
        first_channel: usize,
        is_current_order: bool,
    },
    OrderDivider {
        order: usize,
        pattern: Option<usize>,
        is_loop_wrap: bool,
    },
}

fn find_order_pattern(view: &TrackerViewport, order_idx: usize) -> Option<usize> {
    view.orders
        .iter()
        .find(|o| o.index == order_idx)
        .and_then(|o| o.pattern)
}

fn resolve_order_source<'a>(
    view: &'a TrackerViewport,
    cached: &'a [std::sync::Arc<TrackerViewport>],
    order_idx: usize,
) -> Option<OrderSource<'a>> {
    if order_idx == view.request.order {
        return Some(OrderSource {
            order: order_idx,
            pattern: find_order_pattern(view, order_idx),
            row_count: view.row_count?,
            rows: &view.rows,
            first_channel: view.request.first_channel,
        });
    }
    let vp = cached.iter().find(|v| {
        v.generation == view.generation
            && v.request.order == order_idx
            && v.request.first_row == 0
            && v.request.first_channel == view.request.first_channel
            && v.request.channels >= view.request.channels
    })?;
    Some(OrderSource {
        order: order_idx,
        pattern: find_order_pattern(vp, order_idx).or_else(|| find_order_pattern(view, order_idx)),
        row_count: vp.row_count?,
        rows: &vp.rows,
        first_channel: vp.request.first_channel,
    })
}

fn lookup_order_row(
    rows: &[crate::audio::tracker::OrderRow],
    order: usize,
    row_index: usize,
) -> Option<&crate::audio::tracker::OrderRow> {
    if let Some(direct) = rows.get(row_index)
        && direct.order == order
        && direct.row == row_index
    {
        return Some(direct);
    }
    rows.binary_search_by_key(&row_index, |r| r.row)
        .ok()
        .and_then(|idx| rows.get(idx))
        .filter(|r| r.order == order)
}

/// Builds a continuous cross-order row stream of up to `height` lines anchored on
/// `(selected_order, selected_row)`, edge-clamped at song start/end with loop-wrap
/// fallback only when the entire song has fewer rows than `height`.
fn build_row_stream<'a>(
    view: &'a TrackerViewport,
    cached: &'a [std::sync::Arc<TrackerViewport>],
    selected_order: usize,
    selected_row: usize,
    height: usize,
) -> Vec<StreamLine<'a>> {
    if height == 0 {
        return Vec::new();
    }
    let Some(cur) = resolve_order_source(view, cached, selected_order) else {
        return Vec::new();
    };
    if cur.row_count == 0 {
        return Vec::new();
    }
    let cur_row = selected_row.min(cur.row_count - 1);
    let max_side = height.saturating_sub(1);

    // Collect lines above cursor (nearest first).
    let mut above: Vec<StreamLine<'a>> = Vec::with_capacity(max_side);
    for r in (0..cur_row).rev() {
        if above.len() >= max_side {
            break;
        }
        above.push(StreamLine::Row {
            order: cur.order,
            row_index: r,
            row_data: lookup_order_row(cur.rows, cur.order, r),
            first_channel: cur.first_channel,
            is_current_order: true,
        });
    }
    let mut above_order = cur.order;
    let mut above_pat = cur.pattern;
    while above.len() < max_side && above_order > 0 {
        let mut found_prev: Option<OrderSource<'a>> = None;
        let mut probe = above_order;
        while probe > 0 {
            probe -= 1;
            let Some(src) = resolve_order_source(view, cached, probe) else {
                break;
            };
            if src.row_count > 0 {
                found_prev = Some(src);
                break;
            }
        }
        let Some(prev) = found_prev else {
            break;
        };
        above.push(StreamLine::OrderDivider {
            order: above_order,
            pattern: above_pat,
            is_loop_wrap: false,
        });
        for r in (0..prev.row_count).rev() {
            if above.len() >= max_side {
                break;
            }
            above.push(StreamLine::Row {
                order: prev.order,
                row_index: r,
                row_data: lookup_order_row(prev.rows, prev.order, r),
                first_channel: prev.first_channel,
                is_current_order: false,
            });
        }
        above_order = prev.order;
        above_pat = prev.pattern;
    }

    // Collect lines below cursor.
    let mut below: Vec<StreamLine<'a>> = Vec::with_capacity(max_side);
    for r in (cur_row + 1)..cur.row_count {
        if below.len() >= max_side {
            break;
        }
        below.push(StreamLine::Row {
            order: cur.order,
            row_index: r,
            row_data: lookup_order_row(cur.rows, cur.order, r),
            first_channel: cur.first_channel,
            is_current_order: true,
        });
    }
    let mut reached_song_end = true;
    let mut probe = cur.order + 1;
    while below.len() < max_side && probe < view.order_count {
        let Some(next) = resolve_order_source(view, cached, probe) else {
            reached_song_end = false;
            break;
        };
        probe += 1;
        if next.row_count == 0 {
            continue;
        }
        below.push(StreamLine::OrderDivider {
            order: next.order,
            pattern: next.pattern,
            is_loop_wrap: false,
        });
        for r in 0..next.row_count {
            if below.len() >= max_side {
                break;
            }
            below.push(StreamLine::Row {
                order: next.order,
                row_index: r,
                row_data: lookup_order_row(next.rows, next.order, r),
                first_channel: next.first_channel,
                is_current_order: false,
            });
        }
    }

    // Tiny songs whose entire length is shorter than `height`: wrap into the next loop pass
    // so even a 1-order 64-row loop fills tall terminals cleanly.
    if reached_song_end && above.len() + 1 + below.len() < height && view.order_count > 0 {
        let mut wrap_idx = 0usize;
        let mut empty_streak = 0usize;
        while above.len() + 1 + below.len() < height && below.len() < max_side {
            let ord = wrap_idx % view.order_count;
            wrap_idx += 1;
            let Some(src) = resolve_order_source(view, cached, ord) else {
                break;
            };
            if src.row_count == 0 {
                empty_streak += 1;
                if empty_streak >= view.order_count {
                    break;
                }
                continue;
            }
            empty_streak = 0;
            below.push(StreamLine::OrderDivider {
                order: src.order,
                pattern: src.pattern,
                is_loop_wrap: ord == 0,
            });
            for r in 0..src.row_count {
                if below.len() >= max_side || above.len() + 1 + below.len() >= height {
                    break;
                }
                below.push(StreamLine::Row {
                    order: src.order,
                    row_index: r,
                    row_data: lookup_order_row(src.rows, src.order, r),
                    first_channel: src.first_channel,
                    is_current_order: false,
                });
            }
        }
    }

    let target_above = height / 2;
    let mut take_above = target_above.min(above.len());
    let take_below = max_side.saturating_sub(take_above).min(below.len());
    if take_above + take_below < max_side {
        take_above = max_side.saturating_sub(take_below).min(above.len());
    }

    let mut out = Vec::with_capacity(take_above + 1 + take_below);
    for item in above.drain(..take_above).rev() {
        out.push(item);
    }
    out.push(StreamLine::Row {
        order: cur.order,
        row_index: cur_row,
        row_data: lookup_order_row(cur.rows, cur.order, cur_row),
        first_channel: cur.first_channel,
        is_current_order: true,
    });
    out.extend(below.drain(..take_below));
    out
}

#[allow(clippy::too_many_arguments)]
fn render_order_divider(
    frame: &mut Frame<'_>,
    area: Rect,
    row_y: u16,
    grid: &GridLayout,
    order: usize,
    pattern: Option<usize>,
    is_loop_wrap: bool,
    ascii: bool,
    scratch: &mut String,
) {
    let row_highlight_w = grid.pane_x.min(area.width);
    let h_rule = if ascii { "-" } else { "─" };
    let cross = if ascii { "+" } else { "┼" };
    for x in 0..row_highlight_w {
        let sym = if grid.table && grid.is_col_sep(x) {
            cross
        } else {
            h_rule
        };
        line(frame, area, x, row_y, sym, DIVIDER, ascii);
    }
    scratch.clear();
    if is_loop_wrap {
        if ascii {
            let _ = write!(scratch, " Loop Ord {order:02}");
        } else {
            let _ = write!(scratch, " ↻ Loop · Ord {order:02}");
        }
    } else {
        let _ = write!(scratch, " Ord {order:02}");
    }
    if let Some(pat) = pattern {
        let sep = if ascii { " | " } else { " · " };
        let _ = write!(scratch, "{sep}Pat {pat:02}");
    }
    scratch.push(' ');
    let label_x = grid.row_w.saturating_add(1);
    let avail = row_highlight_w.saturating_sub(label_x);
    if avail >= 6 {
        let clipped = crate::ui::text::clip_ellipsis(scratch, usize::from(avail), ascii);
        line(frame, area, label_x, row_y, &clipped, ADJ_DIV_LABEL, ascii);
    }
}

fn render_rows(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TimelineState,
    view: &TrackerViewport,
    ctx: &TrackerRenderContext<'_, '_>,
    grid: &GridLayout,
) {
    let ascii = ctx.flags.ascii;
    let selected_row = state.row.min(grid.row_count - 1);
    let cached = ctx.extras.map_or(&[][..], |e| e.cached_viewports);
    let stream = build_row_stream(view, cached, grid.selected, selected_row, grid.body_height);

    let audible_row = ctx
        .audible
        .filter(|c| c.order == grid.selected)
        .map(|c| c.row);
    let row_highlight_w = grid.pane_x.min(area.width);
    let mut marker = String::with_capacity(12);
    let mut div_buf = String::with_capacity(32);

    for (y, entry) in stream.iter().enumerate() {
        let row_y = grid.body_top + y as u16;
        match *entry {
            StreamLine::OrderDivider {
                order,
                pattern,
                is_loop_wrap,
            } => {
                render_order_divider(
                    frame,
                    area,
                    row_y,
                    grid,
                    order,
                    pattern,
                    is_loop_wrap,
                    ascii,
                    &mut div_buf,
                );
                continue;
            }
            StreamLine::Row {
                order,
                row_index,
                row_data,
                first_channel,
                is_current_order,
            } => {
                let playing = is_current_order && audible_row == Some(row_index);
                let is_selected = is_current_order && row_index == selected_row;
                let beat_rows = usize::from(ctx.flags.rows_per_beat.max(1));
                let bar_rows = usize::from(ctx.flags.rows_per_bar.max(ctx.flags.rows_per_beat.max(1)));
                let is_bar = row_index.is_multiple_of(bar_rows);
                let is_beat = row_index.is_multiple_of(beat_rows);
                if !ascii && is_current_order {
                    let row_bg = if playing {
                        Some(PLAYING_ROW)
                    } else if let Some(pr) =
                        audible_row.filter(|&pr| row_index < pr && pr - row_index <= 2)
                    {
                        let trail_num = if pr - row_index == 1 { 48 } else { 22 };
                        Some(tint_from_surface(PLAYING_ROW, trail_num, 100))
                    } else if is_selected && !state.follow {
                        Some(BROWSE_ROW)
                    } else if is_bar {
                        Some(BAR_ROW)
                    } else if is_beat {
                        Some(BEAT_ROW)
                    } else {
                        None
                    };
                    if let Some(bg) = row_bg {
                        frame.buffer_mut().set_style(
                            Rect {
                                x: area.x,
                                y: area.y + row_y,
                                width: row_highlight_w,
                                height: 1,
                            },
                            Style::default().bg(bg),
                        );
                    }
                }
                let has_bookmark = ctx.extras.is_some_and(|e| {
                    e.bookmarks
                        .iter()
                        .any(|b| b.order == Some(order) && b.row == Some(row_index))
                });
                let lead = if playing || is_selected {
                    if ascii { '>' } else { '▸' }
                } else if has_bookmark {
                    if ascii { '*' } else { '◆' }
                } else {
                    ' '
                };
                let tail = if has_bookmark {
                    if ascii { '*' } else { '◆' }
                } else {
                    ' '
                };
                let hex = ctx.flags.hex_rows;
                let three_digit = grid.row_label >= 6 || (!hex && row_index >= 100) || (hex && row_index >= 0x100);
                marker.clear();
                if hex {
                    if three_digit && grid.row_label < 6 {
                        let _ = write!(marker, "{lead}{row_index:03X}");
                    } else if three_digit {
                        let _ = write!(marker, "{lead}{row_index:03X}{tail}");
                    } else {
                        let _ = write!(marker, "{lead}{row_index:02X}{tail}");
                    }
                } else if three_digit && grid.row_label < 6 {
                    let _ = write!(marker, "{lead}{row_index:03}");
                } else if three_digit {
                    let _ = write!(marker, "{lead}{row_index:03}{tail}");
                } else {
                    let _ = write!(marker, "{lead}{row_index:02}{tail}");
                }
                let row_color = if !is_current_order {
                    if has_bookmark {
                        ADJ_PIT
                    } else if is_bar {
                        ADJ_INST
                    } else {
                        ADJ_EMPTY
                    }
                } else if playing {
                    if state.beat_pulse > 0.01 && !ascii {
                        super::super::animations::lerp_color(PLAYING, TEXT, state.beat_pulse * 0.55)
                    } else {
                        PLAYING
                    }
                } else if is_selected {
                    if state.follow { FOCUS } else { WARNING }
                } else if has_bookmark {
                    WARNING
                } else if is_bar {
                    TEXT
                } else if is_beat {
                    MUTED
                } else {
                    DIVIDER
                };
                if is_selected && !playing && !state.follow {
                    let marker_style = Style::default()
                        .fg(super::ink(WARNING, ascii))
                        .add_modifier(Modifier::BOLD);
                    frame.render_widget(
                        ratatui::widgets::Paragraph::new(marker.as_str()).style(marker_style),
                        Rect {
                            x: area.x,
                            y: area.y + row_y,
                            width: area.width.min(grid.row_label.saturating_sub(1)),
                            height: 1,
                        },
                    );
                } else {
                    line(frame, area, 0, row_y, &marker, row_color, ascii);
                }
                if grid.table {
                    line(
                        frame,
                        area,
                        grid.row_label - 1,
                        row_y,
                        v_rule(ascii),
                        DIVIDER,
                        ascii,
                    );
                }
                if grid.global_w > 0 {
                    let lane = row_data.map(|r| r.globals.as_str()).unwrap_or("");
                    let color = if !is_current_order {
                        ADJ_GLB
                    } else if playing {
                        ERROR
                    } else {
                        tint_from_surface(ERROR, 80, 100)
                    };
                    line(frame, area, grid.row_label, row_y, lane, color, ascii);
                    if grid.table {
                        line(
                            frame,
                            area,
                            grid.row_w - 1,
                            row_y,
                            v_rule(ascii),
                            DIVIDER,
                            ascii,
                        );
                    }
                }
                let fmt = ctx.extras.map_or("", |e| e.format_short);
                for (col_idx, &channel) in grid.channels.iter().enumerate() {
                    let (x, ch_w) = grid.channel_cols[col_idx];
                    if let Some(cell) = row_data.and_then(|r| {
                        channel
                            .checked_sub(first_channel)
                            .and_then(|idx| r.cells.get(idx))
                    }) {
                        let muted = is_ch_muted(ctx, channel);
                        let hit = if playing && !muted {
                            state.channel_hit.get(channel).copied().unwrap_or(0.0)
                        } else {
                            0.0
                        };
                        render_syntax_cell(
                            frame,
                            area,
                            (x, row_y),
                            grid.fields,
                            cell,
                            fmt,
                            (playing, muted, ascii, hit, !is_current_order),
                        );
                    }
                    if col_idx + 1 < grid.channels.len() && x + ch_w - 1 < area.width {
                        line(
                            frame,
                            area,
                            x + ch_w - 1,
                            row_y,
                            v_rule(ascii),
                            DIVIDER,
                            ascii,
                        );
                    }
                }
            }
        }
    }

    // While adjacent orders are still in-flight (first ~1ms after track load), extend column
    // dividers cleanly down to the bottom edge so the grid never stops mid-air.
    for y in stream.len()..grid.body_height {
        let row_y = grid.body_top + y as u16;
        if grid.table {
            line(
                frame,
                area,
                grid.row_label - 1,
                row_y,
                v_rule(ascii),
                DIVIDER,
                ascii,
            );
            if grid.global_w > 0 {
                line(
                    frame,
                    area,
                    grid.row_w - 1,
                    row_y,
                    v_rule(ascii),
                    DIVIDER,
                    ascii,
                );
            }
        }
        for (col_idx, &(x, ch_w)) in grid.channel_cols.iter().enumerate() {
            if col_idx + 1 < grid.channels.len() && x + ch_w - 1 < area.width {
                line(
                    frame,
                    area,
                    x + ch_w - 1,
                    row_y,
                    v_rule(ascii),
                    DIVIDER,
                    ascii,
                );
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_syntax_cell(
    frame: &mut Frame<'_>,
    area: Rect,
    (x, y): (u16, u16),
    (offsets, count): ([(usize, u16); 4], usize),
    cell: &str,
    format_short: &str,
    (playing, muted, ascii, hit, dimmed): (bool, bool, bool, f32, bool),
) {
    for (idx, field) in cell.split_whitespace().take(4).enumerate() {
        let is_empty = field.chars().all(|c| c == '.');
        let Some(off) = offsets
            .iter()
            .take(count)
            .find_map(|&(f, off)| (f == idx).then_some(off))
        else {
            continue;
        };
        let display_text: &str = if is_empty && !ascii {
            match field.len() {
                2 => "··",
                3 => "···",
                _ => field,
            }
        } else {
            field
        };
        let color = if is_empty {
            if dimmed { ADJ_EMPTY } else { EMPTY_CELL }
        } else if muted {
            if dimmed { ADJ_INST } else { MUTED }
        } else if dimmed {
            match idx {
                0 => {
                    if field.starts_with("==") || field.starts_with("^^") || field.starts_with("--")
                    {
                        ADJ_INST
                    } else {
                        ADJ_NOTE
                    }
                }
                1 => ADJ_INST,
                2 => ADJ_VOL,
                _ => {
                    let (_, cat) = modtrak_audio_core::effects::decode_effect(format_short, field);
                    match cat {
                        modtrak_audio_core::effects::EffectCategory::None => ADJ_EMPTY,
                        modtrak_audio_core::effects::EffectCategory::Global => ADJ_GLB,
                        modtrak_audio_core::effects::EffectCategory::Volume => ADJ_VOL,
                        modtrak_audio_core::effects::EffectCategory::Panning => ADJ_PAN,
                        modtrak_audio_core::effects::EffectCategory::Pitch => ADJ_PIT,
                        modtrak_audio_core::effects::EffectCategory::General => ADJ_GEN,
                    }
                }
            }
        } else {
            let base = match idx {
                0 => {
                    if playing {
                        FOCUS
                    } else if field.starts_with("==")
                        || field.starts_with("^^")
                        || field.starts_with("--")
                    {
                        MUTED
                    } else {
                        TEXT
                    }
                }
                1 => MUTED,
                2 => {
                    if playing {
                        PLAYING
                    } else {
                        FX_VOL_SOFT
                    }
                }
                _ => {
                    let (_, cat) = modtrak_audio_core::effects::decode_effect(format_short, field);
                    match cat {
                        modtrak_audio_core::effects::EffectCategory::None => EMPTY_CELL,
                        modtrak_audio_core::effects::EffectCategory::Global => ERROR,
                        modtrak_audio_core::effects::EffectCategory::Volume => {
                            if playing {
                                PLAYING
                            } else {
                                FX_VOL_SOFT
                            }
                        }
                        modtrak_audio_core::effects::EffectCategory::Panning => {
                            if playing {
                                FOCUS
                            } else {
                                FX_PAN_SOFT
                            }
                        }
                        modtrak_audio_core::effects::EffectCategory::Pitch => {
                            if playing {
                                WARNING
                            } else {
                                FX_PIT_SOFT
                            }
                        }
                        modtrak_audio_core::effects::EffectCategory::General => {
                            if playing {
                                INFO
                            } else {
                                FX_GEN_SOFT
                            }
                        }
                    }
                }
            };
            if idx == 0 && hit > 0.01 && !ascii {
                super::super::animations::lerp_color(base, TEXT, hit)
            } else {
                base
            }
        };
        line(frame, area, x + off, y, display_text, color, ascii);
    }
}

fn render_minimap_bar(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TimelineState,
    ctx: &TrackerRenderContext<'_, '_>,
    grid: &GridLayout,
    total_ch: usize,
) {
    let y = grid.body_top + grid.body_height as u16;
    if y >= area.height || total_ch == 0 {
        return;
    }
    let ascii = ctx.flags.ascii;
    let prefix = if state.channel_fold && total_ch > 8 {
        format!("FOLD {}/{total_ch:02} ", grid.channels.len())
    } else {
        format!("MAP {}/{total_ch:02} ", grid.channels.len())
    };
    line(frame, area, 1, y, &prefix, MUTED, ascii);
    let mut x = 1 + u16::try_from(display_width(&prefix)).unwrap_or(0);
    let chan_vu = ctx.extras.map_or(&[][..], |e| e.channel_vu);
    let bars = if ascii {
        ['.', '-', '=', '#']
    } else {
        ['·', '▃', '▆', '█']
    };
    let mut slot = String::with_capacity(8);
    for ch in 0..total_ch.min(64) {
        if x + 4 > area.width {
            break;
        }
        let muted = is_ch_muted(ctx, ch);
        let soloed = is_ch_soloed(ctx, ch);
        let shown = grid.channels.contains(&ch);
        let vu = if muted {
            0
        } else {
            state.vu_level(ch, chan_vu)
        };
        let glyph = if muted {
            'M'
        } else if soloed && vu == 0 {
            'S'
        } else {
            let idx = (usize::from(vu) * 3 / 255).min(3);
            bars[idx]
        };
        slot.clear();
        let _ = write!(slot, "{:02}{glyph} ", ch + 1);
        let color = if ch == state.selected_channel {
            FOCUS
        } else if muted {
            DIVIDER
        } else if vu > 0 {
            PLAYING
        } else if shown {
            TEXT
        } else {
            MUTED
        };
        line(frame, area, x, y, &slot, color, ascii);
        x += 4;
    }
}

fn render_decoder_bar(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TimelineState,
    view: &TrackerViewport,
    ctx: &TrackerRenderContext<'_, '_>,
    grid: &GridLayout,
    has_minimap: bool,
) {
    let y = grid.body_top + grid.body_height as u16 + u16::from(has_minimap);
    if y >= area.height {
        return;
    }
    let ascii = ctx.flags.ascii;
    let selected_row = state.row.min(grid.row_count.saturating_sub(1));
    let ch = state.selected_channel;
    let fmt = ctx.extras.map_or("", |e| e.format_short);
    let cell = view
        .rows
        .iter()
        .find(|r| r.order == grid.selected && r.row == selected_row)
        .and_then(|r| {
            ch.checked_sub(view.request.first_channel)
                .and_then(|idx| r.cells.get(idx))
        });

    let mut desc = String::with_capacity(64);
    if grid.row_count > 100 {
        let _ = write!(desc, "Ch{:02} Row {selected_row:03}", ch + 1);
    } else {
        let _ = write!(desc, "Ch{:02} Row {selected_row:02}", ch + 1);
    }
    let sep = if ascii { " | " } else { " · " };
    if let Some(tel) = ctx.extras.and_then(|e| e.channel_telemetry.get(ch))
        && tel.active
    {
        if grid.has_pane {
            let _ = write!(desc, "{sep}Vol {:02} Pan {:03}", tel.volume, tel.pan);
        } else {
            let id = tel.sample.unwrap_or(0);
            if id > 0 {
                let _ = write!(
                    desc,
                    "{sep}S{id:02} Vol {:02} Pan {:03}",
                    tel.volume, tel.pan
                );
            } else {
                let _ = write!(desc, "{sep}Vol {:02} Pan {:03}", tel.volume, tel.pan);
            }
        }
    }
    let mut desc_color = MUTED;
    if let Some(c) = cell {
        let mut parts = c.split_whitespace();
        let (_, _, vol_field, fx_field) = (parts.next(), parts.next(), parts.next(), parts.next());
        if let Some(v) = vol_field
            && let Some(vol) = modtrak_audio_core::effects::decode_volume_col(v)
        {
            let _ = write!(desc, "{sep}{v} {vol}");
            desc_color = PLAYING;
        }
        if let Some(fx) = fx_field {
            let (fx_name, cat) = modtrak_audio_core::effects::decode_effect(fmt, fx);
            if cat != modtrak_audio_core::effects::EffectCategory::None {
                desc_color = match cat {
                    modtrak_audio_core::effects::EffectCategory::Global => ERROR,
                    modtrak_audio_core::effects::EffectCategory::Volume => PLAYING,
                    modtrak_audio_core::effects::EffectCategory::Panning => FOCUS,
                    modtrak_audio_core::effects::EffectCategory::Pitch => WARNING,
                    modtrak_audio_core::effects::EffectCategory::None => MUTED,
                    _ => INFO,
                };
                let _ = write!(desc, "{sep}{fx} {fx_name}");
            }
        }
    }
    let max_desc = usize::from(area.width.saturating_sub(2));
    let desc_clipped = crate::ui::text::clip_ellipsis(&desc, max_desc, ascii);
    line(frame, area, 1, y, &desc_clipped, desc_color, ascii);
}

struct ScopeStripParams<'a> {
    area: Rect,
    strip_w: u16,
    channels: &'a [usize],
    channel_cols: &'a [(u16, u16)],
    scopes: &'a [[f32; CHANNEL_SCOPE_SAMPLES]],
}

fn render_channel_scope_strip(
    frame: &mut Frame<'_>,
    state: &TimelineState,
    ctx: &mut TrackerRenderContext<'_, '_>,
    y_cursor: &mut u16,
    params: ScopeStripParams<'_>,
) {
    let ScopeStripParams {
        area,
        strip_w,
        channels,
        channel_cols,
        scopes,
    } = params;
    let ascii = ctx.flags.ascii;
    let scope_h = 2u16;
    line(frame, area, 1, *y_cursor, "SCOPE", MUTED, ascii);
    let strip_rect = Rect::new(area.x, area.y + *y_cursor, strip_w, scope_h);
    type StripSlot = (Rect, [f32; 224], usize, bool, bool);
    thread_local! {
        static STRIP_SLOTS: RefCell<Vec<StripSlot>> = const { RefCell::new(Vec::new()) };
    }
    let mut kitty_hasher = DefaultHasher::new();
    let use_kitty = !ascii && ctx.gfx.is_some();
    if use_kitty {
        "tracker_strip".hash(&mut kitty_hasher);
        (
            strip_rect.x,
            strip_rect.y,
            strip_rect.width,
            strip_rect.height,
        )
            .hash(&mut kitty_hasher);
    }

    STRIP_SLOTS.with(|slots_cell| {
        let mut kitty_slots = slots_cell.borrow_mut();
        kitty_slots.clear();

    for (col_idx, &channel) in channels.iter().enumerate() {
        let (x, ch_w) = channel_cols[col_idx];
        let scope_w = ch_w.saturating_sub(2).min(area.width.saturating_sub(x));
        if scope_w >= 4 {
            let muted = is_ch_muted(ctx, channel);
            let selected = channel == state.selected_channel;
            let color = if muted {
                DIVIDER
            } else if selected {
                FOCUS
            } else {
                PLAYING
            };
            if let Some(raw) = scopes.get(channel) {
                let mut trig = [0.0_f32; 224];
                let trig_len = crate::analysis::scope_trigger::stabilize_scope_window_into(
                    &crate::analysis::scope_trigger::scope_window(raw),
                    usize::from(scope_w) * 2,
                    &mut trig,
                );
                if use_kitty {
                    let slot_rect = Rect::new(area.x + x, area.y + *y_cursor, scope_w, scope_h);
                    (muted, selected).hash(&mut kitty_hasher);
                    for s in trig[..trig_len].iter().step_by(8) {
                        s.to_bits().hash(&mut kitty_hasher);
                    }
                    kitty_slots.push((slot_rect, trig, trig_len, muted, selected));
                } else {
                    crate::analysis::scope_trigger::render_mini_scope(
                        frame,
                        Rect::new(area.x + x, area.y + *y_cursor, scope_w, scope_h),
                        &trig[..trig_len],
                        color,
                        ascii,
                    );
                }
            }
        }
        if col_idx + 1 < channels.len() && x + ch_w - 1 < area.width {
            let sep = if ascii { "|" } else { "│" };
            line(frame, area, x + ch_w - 1, *y_cursor, sep, DIVIDER, ascii);
            line(
                frame,
                area,
                x + ch_w - 1,
                *y_cursor + 1,
                sep,
                DIVIDER,
                ascii,
            );
        }
    }

    if use_kitty
        && !kitty_slots.is_empty()
        && let Some(target) = ctx.gfx.as_deref_mut()
        && let Some((pw, ph)) = target.cell_px.pixel_dims(strip_rect)
        && pw >= 8
        && ph >= 8
    {
        (target.theme as u8).hash(&mut kitty_hasher);
        target.transparent_bg.hash(&mut kitty_hasher);
        (pw, ph).hash(&mut kitty_hasher);
        let content_hash = kitty_hasher.finish();

        thread_local! {
            static CACHE: RefCell<(u64, PixelCanvas)> = RefCell::new((0, PixelCanvas::default()));
        }

        let rgba = CACHE.with(|cell| {
            let mut cache = cell.borrow_mut();
            if cache.0 != content_hash || cache.1.width != pw || cache.1.height != ph {
                let tc = theme_colors(target.theme);
                let bg = if target.transparent_bg {
                    Rgba::TRANSPARENT
                } else {
                    Rgba::rgb(tc.surface)
                };
                cache.1.resize_clear(pw, ph, bg);
                let cw = u32::from(target.cell_px.width);
                let ch_px = u32::from(target.cell_px.height);
                let zero_col = Rgba::with_alpha(tc.divider, 90);
                for (rect, trig, trig_len, muted, selected) in kitty_slots.iter() {
                    let x0 = u32::from(rect.x.saturating_sub(strip_rect.x)) * cw;
                    let y0 = u32::from(rect.y.saturating_sub(strip_rect.y)) * ch_px;
                    let w = u32::from(rect.width) * cw;
                    let h = u32::from(rect.height) * ch_px;
                    let col = if *muted {
                        Rgba::with_alpha(tc.divider, 180)
                    } else if *selected {
                        Rgba::rgb(tc.focus)
                    } else {
                        Rgba::rgb(tc.playing)
                    };
                    draw_channel_scope_into(
                        &mut cache.1,
                        x0,
                        y0,
                        w,
                        h,
                        &trig[..*trig_len],
                        col,
                        zero_col,
                    );
                }
                cache.0 = content_hash;
                cache.1.commit_shared()
            } else {
                cache.1.share_unchanged()
            }
        });

        target.frame_gfx.push(GraphicPlacement {
            slot: GraphicSlot::ChannelGrid,
            area: strip_rect,
            content_hash,
            width: pw,
            height: ph,
            opaque: !target.transparent_bg,
            rgba,
        });
    }
    });

    *y_cursor += scope_h;
    let h_rule = if ascii { "-" } else { "─" };
    for col_x in 0..strip_w {
        line(frame, area, col_x, *y_cursor, h_rule, DIVIDER, ascii);
    }
    *y_cursor += 1;
}

fn write_tracker_pitch(out: &mut String, pitch: u8) {
    let name = super::PITCHES[usize::from(pitch % 12)];
    let oct = pitch / 12;
    if name.len() == 1 {
        let _ = write!(out, "{name}-{oct}");
    } else {
        let _ = write!(out, "{name}{oct}");
    }
}

fn render_pan_bar(frame: &mut Frame<'_>, area: Rect, x: u16, y: u16, pan: u8, ascii: bool) {
    let pos = ((usize::from(pan) * 4 + 127) / 255).min(4);
    for i in 0..usize::from(SIDEBAR_PAN_W) {
        let (sym, color) = if i == pos {
            (if ascii { "*" } else { "●" }, FOCUS)
        } else {
            (if ascii { "-" } else { "─" }, EMPTY_CELL)
        };
        line(frame, area, x + i as u16, y, sym, color, ascii);
    }
}

/// Adaptive right workspace filling 100% of surplus width and full vertical height.
/// Progressively composes `ACTIVE`, `INSTRUMENTS`/`SAMPLES`, `PITCH`, and `CHANNEL SCOPES`
/// using rock-steady section heights (never jittering with live voice count) and zero redundancy.
fn render_workspace_pane(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TimelineState,
    view: &TrackerViewport,
    ctx: &mut TrackerRenderContext<'_, '_>,
    grid: &GridLayout,
) {
    let Some(extras) = ctx.extras else { return };
    let ascii = ctx.flags.ascii;
    let pane_left = grid.pane_x + 1;
    let pane_right = grid.pane_x.saturating_add(grid.pane_w).min(area.width);
    let inner_w = pane_right.saturating_sub(pane_left);
    if inner_w < 10 || grid.body_height == 0 {
        return;
    }

    let extended = grid.pane_top_y < grid.y_cursor;
    let top_y = if extended {
        grid.pane_top_y
    } else if grid.table {
        grid.y_cursor
    } else {
        grid.body_top
    };
    let bottom_y = grid.body_top + grid.body_height as u16;
    let total_h = bottom_y.saturating_sub(top_y);
    if total_h < 3 {
        return;
    }

    let has_telemetry = !extras.channel_telemetry.is_empty();
    let can_show_scopes = !grid.scopes_shown && !extras.channel_scopes.is_empty();
    let (asset_title, asset_names, is_instruments) =
        if extras.instrument_names.iter().any(|s| !s.trim().is_empty()) {
            ("INSTRUMENTS", extras.instrument_names, true)
        } else if extras.sample_names.iter().any(|s| !s.trim().is_empty()) {
            ("SAMPLES", extras.sample_names, false)
        } else {
            ("", &[][..], false)
        };
    let has_named_assets = !asset_names.is_empty();
    let has_bottom_content = can_show_scopes || has_named_assets || has_telemetry;

    let mut rule_ys: [u16; 2] = [u16::MAX; 2];
    let mut rule_count = 0usize;

    let wide_split =
        inner_w >= 82 && total_h >= 16 && has_telemetry && (can_show_scopes || has_named_assets);
    if wide_split {
        // Ultra-wide workspace: rock-steady top band (ACTIVE | ASSETS or PITCH) + full-width bottom.
        let show_top_assets = has_named_assets && can_show_scopes;
        let show_top_pitch = !show_top_assets && has_telemetry;
        let est_right_w = inner_w.saturating_sub((u32::from(inner_w) * 46 / 100) as u16 + 2);
        let est_cols = usize::from((est_right_w / 28).clamp(1, 4));
        let asset_rows = if show_top_assets {
            asset_names.len().div_ceil(est_cols).clamp(6, 16)
        } else {
            0
        };
        let top_h = u16::try_from(grid.total_ch.max(asset_rows).clamp(6, 16))
            .unwrap_or(16)
            .saturating_add(3)
            .min(total_h / 3)
            .max(7);
        let div_y = top_y + top_h;
        let bot_y = div_y + 1;
        let bot_h = bottom_y.saturating_sub(bot_y);

        let split_x = pane_left.saturating_add(((u32::from(inner_w) * 46) / 100) as u16);

        let left_w = split_x.saturating_sub(pane_left + 1);
        render_active_voices(
            frame,
            area,
            state,
            view,
            ctx,
            grid,
            VoicePaneArea {
                x: pane_left + 1,
                width: left_w,
                top_y,
                bottom_y: div_y,
                extended,
            },
        );

        if show_top_assets {
            render_asset_roster(
                frame,
                area,
                ctx,
                RosterArea {
                    x: split_x + 2,
                    width: pane_right.saturating_sub(split_x + 2),
                    top_y,
                    bottom_y: div_y,
                    extended,
                    table: grid.table,
                    title: asset_title,
                    names: asset_names,
                    is_instruments,
                    with_header: true,
                },
            );
        } else if show_top_pitch {
            render_pitch_section(
                frame,
                area,
                state,
                ctx,
                PitchSectionArea {
                    x: split_x + 2,
                    width: pane_right.saturating_sub(split_x + 2),
                    top_y,
                    bottom_y: div_y,
                    extended,
                    table: grid.table,
                    with_header: true,
                },
            );
        }

        // Vertical divider between top-left and top-right sections.
        let cross = if ascii { "+" } else { "┼" };
        let sep_y = (!extended && grid.table).then_some(grid.y_cursor + 2);
        for dy in top_y..div_y {
            let sym = if sep_y == Some(dy) {
                cross
            } else {
                v_rule(ascii)
            };
            line(frame, area, split_x, dy, sym, DIVIDER, ascii);
        }

        if bot_h >= 4 {
            let bot_title = if can_show_scopes {
                "CHANNEL SCOPES"
            } else if has_named_assets {
                asset_title
            } else {
                "PITCH"
            };
            render_pane_h_divider(
                frame,
                area,
                div_y,
                pane_left,
                pane_right,
                Some(split_x),
                bot_title,
                ascii,
            );
            rule_ys[rule_count] = div_y;
            rule_count += 1;

            let bot_rect = Rect::new(area.x + pane_left, area.y + bot_y, inner_w, bot_h);
            if can_show_scopes {
                render_sidebar_scopes(frame, bot_rect, ctx, grid.total_ch);
            } else if has_named_assets {
                render_asset_roster(
                    frame,
                    area,
                    ctx,
                    RosterArea {
                        x: pane_left + 1,
                        width: inner_w.saturating_sub(1),
                        top_y: bot_y,
                        bottom_y,
                        extended: false,
                        table: false,
                        title: asset_title,
                        names: asset_names,
                        is_instruments,
                        with_header: false,
                    },
                );
            } else {
                render_pitch_section(
                    frame,
                    area,
                    state,
                    ctx,
                    PitchSectionArea {
                        x: pane_left + 1,
                        width: inner_w.saturating_sub(1),
                        top_y: bot_y,
                        bottom_y,
                        extended: false,
                        table: false,
                        with_header: false,
                    },
                );
            }
        }
    } else if total_h >= 18 && has_telemetry && has_bottom_content {
        // Medium / narrow tall workspace: rock-steady vertical stack filling to `bottom_y`.
        let top_h = u16::try_from(grid.total_ch.clamp(4, 12))
            .unwrap_or(12)
            .saturating_add(3)
            .min(total_h / 2)
            .max(6);
        let div1_y = top_y + top_h;
        let rem_y = div1_y + 1;
        let rem_h = bottom_y.saturating_sub(rem_y);

        render_active_voices(
            frame,
            area,
            state,
            view,
            ctx,
            grid,
            VoicePaneArea {
                x: pane_left + 1,
                width: inner_w.saturating_sub(1),
                top_y,
                bottom_y: div1_y,
                extended,
            },
        );

        if rem_h >= 6 {
            if can_show_scopes && has_named_assets && rem_h >= 18 {
                let scopes_h = ((u32::from(rem_h) * 58) / 100).max(8) as u16;
                let div2_y = rem_y + scopes_h;
                let assets_y = div2_y + 1;

                render_pane_h_divider(
                    frame, area, div1_y, pane_left, pane_right, None, "SCOPES", ascii,
                );
                rule_ys[rule_count] = div1_y;
                rule_count += 1;

                let scope_rect = Rect::new(area.x + pane_left, area.y + rem_y, inner_w, scopes_h);
                render_sidebar_scopes(frame, scope_rect, ctx, grid.total_ch);

                if assets_y < bottom_y {
                    render_pane_h_divider(
                        frame,
                        area,
                        div2_y,
                        pane_left,
                        pane_right,
                        None,
                        asset_title,
                        ascii,
                    );
                    rule_ys[rule_count] = div2_y;
                    rule_count += 1;

                    render_asset_roster(
                        frame,
                        area,
                        ctx,
                        RosterArea {
                            x: pane_left + 1,
                            width: inner_w.saturating_sub(1),
                            top_y: assets_y,
                            bottom_y,
                            extended: false,
                            table: false,
                            title: asset_title,
                            names: asset_names,
                            is_instruments,
                            with_header: false,
                        },
                    );
                }
            } else if can_show_scopes {
                render_pane_h_divider(
                    frame, area, div1_y, pane_left, pane_right, None, "SCOPES", ascii,
                );
                rule_ys[rule_count] = div1_y;
                rule_count += 1;
                let scope_rect = Rect::new(area.x + pane_left, area.y + rem_y, inner_w, rem_h);
                render_sidebar_scopes(frame, scope_rect, ctx, grid.total_ch);
            } else if has_named_assets {
                render_pane_h_divider(
                    frame,
                    area,
                    div1_y,
                    pane_left,
                    pane_right,
                    None,
                    asset_title,
                    ascii,
                );
                rule_ys[rule_count] = div1_y;
                rule_count += 1;
                render_asset_roster(
                    frame,
                    area,
                    ctx,
                    RosterArea {
                        x: pane_left + 1,
                        width: inner_w.saturating_sub(1),
                        top_y: rem_y,
                        bottom_y,
                        extended: false,
                        table: false,
                        title: asset_title,
                        names: asset_names,
                        is_instruments,
                        with_header: false,
                    },
                );
            } else {
                render_pane_h_divider(
                    frame, area, div1_y, pane_left, pane_right, None, "PITCH", ascii,
                );
                rule_ys[rule_count] = div1_y;
                rule_count += 1;
                render_pitch_section(
                    frame,
                    area,
                    state,
                    ctx,
                    PitchSectionArea {
                        x: pane_left + 1,
                        width: inner_w.saturating_sub(1),
                        top_y: rem_y,
                        bottom_y,
                        extended: false,
                        table: false,
                        with_header: false,
                    },
                );
            }
        }
    } else if has_telemetry {
        render_active_voices(
            frame,
            area,
            state,
            view,
            ctx,
            grid,
            VoicePaneArea {
                x: pane_left + 1,
                width: inner_w.saturating_sub(1),
                top_y,
                bottom_y,
                extended,
            },
        );
    } else if can_show_scopes {
        let scope_rect = Rect::new(
            area.x + pane_left,
            area.y + grid.body_top,
            inner_w,
            bottom_y.saturating_sub(grid.body_top),
        );
        if grid.table && !extended {
            line(
                frame,
                area,
                pane_left + 1,
                grid.y_cursor,
                "CHANNEL SCOPES",
                TEXT,
                ascii,
            );
        }
        render_sidebar_scopes(frame, scope_rect, ctx, grid.total_ch);
    } else if has_named_assets {
        render_asset_roster(
            frame,
            area,
            ctx,
            RosterArea {
                x: pane_left + 1,
                width: inner_w.saturating_sub(1),
                top_y,
                bottom_y,
                extended,
                table: grid.table,
                title: asset_title,
                names: asset_names,
                is_instruments,
                with_header: true,
            },
        );
    }

    // Continuous full-height vertical rule separating the pattern grid and right workspace.
    let join_right = if ascii { "+" } else { "┤" };
    let join_left = if ascii { "+" } else { "├" };
    let cross = if ascii { "+" } else { "┼" };
    for dy in top_y..bottom_y {
        let meets_left = (extended
            && (dy == grid.y_cursor - 1 || (grid.table && dy == grid.y_cursor + 2)))
            || (!extended && grid.table && dy == grid.y_cursor + 2);
        let meets_right = rule_ys[..rule_count].contains(&dy)
            || (!extended && grid.table && dy == grid.y_cursor + 2);
        let sym = match (meets_left, meets_right) {
            (true, true) => cross,
            (true, false) => join_right,
            (false, true) => join_left,
            (false, false) => v_rule(ascii),
        };
        line(frame, area, grid.pane_x, dy, sym, DIVIDER, ascii);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_pane_h_divider(
    frame: &mut Frame<'_>,
    area: Rect,
    y: u16,
    left_x: u16,
    right_x: u16,
    split_x: Option<u16>,
    title: &str,
    ascii: bool,
) {
    let h_rule = if ascii { "-" } else { "─" };
    let join_up = if ascii { "+" } else { "┴" };
    for cx in left_x..right_x {
        let sym = if split_x == Some(cx) { join_up } else { h_rule };
        line(frame, area, cx, y, sym, DIVIDER, ascii);
    }
    let avail = right_x.saturating_sub(left_x + 2);
    if !title.is_empty() && avail >= 4 {
        let mut label = String::with_capacity(title.len() + 2);
        label.push(' ');
        label.push_str(title);
        label.push(' ');
        let clipped = crate::ui::text::clip_ellipsis(&label, usize::from(avail), ascii);
        line(frame, area, left_x + 1, y, &clipped, MUTED, ascii);
    }
}

fn render_sidebar_scopes(
    frame: &mut Frame<'_>,
    rect: Rect,
    ctx: &mut TrackerRenderContext<'_, '_>,
    total_ch: usize,
) {
    let Some(extras) = ctx.extras else { return };
    if rect.width < 8 || rect.height < 3 {
        return;
    }
    let effective_muted = if extras.solo_mask != 0 {
        !extras.solo_mask
    } else {
        extras.muted_mask
    };
    let mut ch_view = crate::ui::visualizer_panel::TrackerChannelsView {
        ascii_mode: ctx.flags.ascii,
        channel_scopes: extras.channel_scopes,
        channel_vu: extras.channel_vu,
        total_channels: total_ch,
        muted_mask: effective_muted,
        gfx: ctx.gfx.take(),
    };
    crate::ui::visualizer_panel::render_channel_scopes_grid(frame, rect, &mut ch_view);
}

struct PitchSectionArea {
    x: u16,
    width: u16,
    top_y: u16,
    bottom_y: u16,
    extended: bool,
    table: bool,
    with_header: bool,
}

fn render_pitch_section(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TimelineState,
    ctx: &TrackerRenderContext<'_, '_>,
    sect: PitchSectionArea,
) {
    let Some(extras) = ctx.extras else { return };
    if sect.width < 12 || sect.bottom_y <= sect.top_y {
        return;
    }
    let ascii = ctx.flags.ascii;
    let body_y = if sect.with_header {
        line(frame, area, sect.x, sect.top_y, "PITCH", TEXT, ascii);
        if sect.extended {
            line(
                frame,
                area,
                sect.x,
                sect.top_y + 1,
                "CH   RANGE",
                MUTED,
                ascii,
            );
            sect.top_y + 2
        } else if sect.table {
            line(
                frame,
                area,
                sect.x,
                sect.top_y + 1,
                "CH   RANGE",
                MUTED,
                ascii,
            );
            sect.top_y + 3
        } else {
            sect.top_y + 1
        }
    } else {
        sect.top_y
    };
    let plot_h = sect.bottom_y.saturating_sub(body_y);
    if plot_h == 0 {
        return;
    }
    let effective_muted = if extras.solo_mask != 0 {
        !extras.solo_mask
    } else {
        extras.muted_mask
    };
    crate::ui::visualizer_panel::render_pitch_lanes(
        frame,
        Rect::new(area.x + sect.x, area.y + body_y, sect.width, plot_h),
        extras.channel_telemetry,
        effective_muted,
        Some(state.selected_channel),
        ascii,
    );
}

struct RosterArea<'a> {
    x: u16,
    width: u16,
    top_y: u16,
    bottom_y: u16,
    extended: bool,
    table: bool,
    title: &'a str,
    names: &'a [String],
    is_instruments: bool,
    with_header: bool,
}

fn render_asset_roster(
    frame: &mut Frame<'_>,
    area: Rect,
    ctx: &TrackerRenderContext<'_, '_>,
    sect: RosterArea<'_>,
) {
    let Some(extras) = ctx.extras else { return };
    if sect.width < 8 || sect.bottom_y <= sect.top_y || sect.names.is_empty() {
        return;
    }
    let ascii = ctx.flags.ascii;
    let body_y = if sect.with_header {
        line(frame, area, sect.x, sect.top_y, sect.title, TEXT, ascii);
        if sect.extended {
            line(
                frame,
                area,
                sect.x,
                sect.top_y + 1,
                "ID  NAME",
                MUTED,
                ascii,
            );
            sect.top_y + 2
        } else if sect.table {
            line(
                frame,
                area,
                sect.x,
                sect.top_y + 1,
                "ID  NAME",
                MUTED,
                ascii,
            );
            sect.top_y + 3
        } else {
            sect.top_y + 1
        }
    } else {
        sect.top_y
    };
    let rows_avail = usize::from(sect.bottom_y.saturating_sub(body_y));
    if rows_avail == 0 {
        return;
    }

    let mut active_ids = [false; 256];
    for (ch, tel) in extras.channel_telemetry.iter().enumerate() {
        if !tel.active || is_ch_muted(ctx, ch) {
            continue;
        }
        let id = if sect.is_instruments {
            tel.instrument.or(tel.sample).unwrap_or(0)
        } else {
            tel.sample.or(tel.instrument).unwrap_or(0)
        };
        if id > 0 && usize::from(id) < active_ids.len() {
            active_ids[usize::from(id)] = true;
        }
    }

    let cols = usize::from((sect.width / 28).clamp(1, 4));
    let col_w = sect.width / u16::try_from(cols).unwrap_or(1);
    let mut entry_buf = String::with_capacity(40);
    for (idx, raw_name) in sect.names.iter().enumerate() {
        let col = idx / rows_avail;
        if col >= cols {
            break;
        }
        let row = idx % rows_avail;
        let id = idx + 1;
        let is_active = id < active_ids.len() && active_ids[id];
        let trimmed = raw_name.trim();
        let mark = if is_active { '*' } else { ' ' };
        entry_buf.clear();
        let _ = write!(entry_buf, "{id:02}{mark} ");
        if !trimmed.is_empty() {
            entry_buf.push_str(&crate::ui::text::safe_text(trimmed));
        }
        let color = if is_active {
            PLAYING
        } else if trimmed.is_empty() {
            DIVIDER
        } else {
            MUTED
        };
        let cx = sect.x + u16::try_from(col).unwrap_or(0) * col_w;
        let max_w = usize::from(col_w.saturating_sub(1));
        let clipped = crate::ui::text::clip_ellipsis(&entry_buf, max_w, ascii);
        line(frame, area, cx, body_y + row as u16, &clipped, color, ascii);
    }
}

struct VoicePaneArea {
    x: u16,
    width: u16,
    top_y: u16,
    bottom_y: u16,
    extended: bool,
}

fn render_active_voices(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TimelineState,
    view: &TrackerViewport,
    ctx: &TrackerRenderContext<'_, '_>,
    grid: &GridLayout,
    pane: VoicePaneArea,
) {
    let Some(extras) = ctx.extras else { return };
    let ascii = ctx.flags.ascii;
    let x = pane.x;
    let width = pane.width;
    if width < 8 || pane.bottom_y <= pane.top_y {
        return;
    }
    let active_count = extras.channel_telemetry.iter().filter(|t| t.active).count();
    let header_title = format!("ACTIVE ({active_count}/{})", grid.total_ch);

    // Single column plan shared by header and rows.
    let base_after_core = if grid.pane_has_names {
        SIDEBAR_CORE_W + 1
    } else {
        SIDEBAR_CORE_W + SIDEBAR_VOL_W + 1
    };
    let min_name_reserve: u16 = if grid.pane_has_names { 8 } else { 0 };
    let vu_off =
        (width >= base_after_core + SIDEBAR_VU_W + min_name_reserve).then_some(base_after_core);
    let after_vu = vu_off.map_or(base_after_core, |o| o + SIDEBAR_VU_W + 2);
    let pan_off = (vu_off.is_some() && width >= after_vu + SIDEBAR_PAN_W + min_name_reserve)
        .then_some(after_vu);
    let name_off = if grid.pane_has_names {
        Some(pan_off.map_or(after_vu, |o| o + SIDEBAR_PAN_W + 2))
    } else {
        None
    };

    let sub_y = (pane.extended || grid.table).then_some(pane.top_y + 1);
    let hdr_y = (pane.extended || grid.table).then_some(pane.top_y);
    if let Some(hy) = hdr_y {
        line(
            frame,
            area,
            x,
            hy,
            &crate::ui::text::clip_ellipsis(&header_title, usize::from(width), ascii),
            TEXT,
            ascii,
        );
    }
    if let Some(sy) = sub_y {
        let base_hdr = match (grid.pane_has_names, !extras.instrument_names.is_empty()) {
            (true, true) => "CH   NOTE INS",
            (true, false) => "CH   NOTE SMP",
            (false, true) => "CH   NOTE INS VOL",
            (false, false) => "CH   NOTE SMP VOL",
        };
        line(
            frame,
            area,
            x,
            sy,
            &crate::ui::text::clip_ellipsis(base_hdr, usize::from(width), ascii),
            MUTED,
            ascii,
        );
        if let Some(vo) = vu_off {
            line(frame, area, x + vo, sy, "VU", MUTED, ascii);
        }
        if let Some(po) = pan_off {
            line(frame, area, x + po, sy, "PAN", MUTED, ascii);
        }
        if let Some(no) = name_off {
            let rem = usize::from(width.saturating_sub(no));
            if rem >= 4 {
                line(frame, area, x + no, sy, "NAME", MUTED, ascii);
            }
        }
    }

    let pane_body_top = if pane.extended {
        pane.top_y + 2
    } else if grid.table {
        pane.top_y + 3
    } else {
        pane.top_y
    };
    let chan_vu = extras.channel_vu;
    let mut y = pane_body_top;
    let mut shown = 0usize;
    let mut base_row = String::with_capacity(32);
    for (channel, tel) in extras.channel_telemetry.iter().enumerate() {
        if !tel.active {
            continue;
        }
        if y >= pane.bottom_y {
            break;
        }
        let id = if !extras.instrument_names.is_empty() {
            tel.instrument.or(tel.sample).unwrap_or(0)
        } else {
            tel.sample.or(tel.instrument).unwrap_or(0)
        };
        let muted = is_ch_muted(ctx, channel);
        let selected = channel == state.selected_channel;
        base_row.clear();
        let _ = write!(base_row, "Ch{:02} ", channel + 1);
        match tel.note {
            Some(pitch) => write_tracker_pitch(&mut base_row, pitch),
            None => base_row.push_str("---"),
        }
        base_row.push_str("  ");
        if id == 0 {
            base_row.push_str("--");
        } else {
            let _ = write!(base_row, "{id:02}");
        }
        if !grid.pane_has_names {
            let _ = write!(base_row, "  {:02}", tel.volume);
        }
        let color = if muted {
            MUTED
        } else if selected {
            FOCUS
        } else {
            TEXT
        };
        line(
            frame,
            area,
            x,
            y,
            &crate::ui::text::clip_ellipsis(&base_row, usize::from(width), ascii),
            color,
            ascii,
        );
        if let Some(vo) = vu_off {
            if extras.has_stereo_vu && SIDEBAR_VU_W >= 4 {
                let (vu_l, vu_r) = if muted {
                    (0, 0)
                } else {
                    (
                        extras.channel_vu_left.get(channel).copied().unwrap_or(0),
                        extras.channel_vu_right.get(channel).copied().unwrap_or(0),
                    )
                };
                render_stereo_vu(frame, area, x + vo, y, SIDEBAR_VU_W, vu_l, vu_r, ascii);
            } else {
                let vu = if muted {
                    0
                } else {
                    state.vu_level(channel, chan_vu)
                };
                render_est_vu(frame, area, x + vo, y, SIDEBAR_VU_W, vu, ascii);
            }
        }
        if let Some(po) = pan_off {
            render_pan_bar(frame, area, x + po, y, tel.pan, ascii);
        }
        if let Some(no) = name_off {
            let rem = usize::from(width.saturating_sub(no));
            if rem > 0 {
                let name = id
                    .checked_sub(1)
                    .and_then(|idx| {
                        extras
                            .instrument_names
                            .get(usize::from(idx))
                            .filter(|s| !s.trim().is_empty())
                            .or_else(|| {
                                extras
                                    .sample_names
                                    .get(usize::from(idx))
                                    .filter(|s| !s.trim().is_empty())
                            })
                    })
                    .map_or("", String::as_str);
                if !name.is_empty() {
                    let safe = crate::ui::text::safe_text(name);
                    let clipped = crate::ui::text::clip_ellipsis(&safe, rem, ascii);
                    line(frame, area, x + no, y, &clipped, color, ascii);
                }
            }
        }
        y += 1;
        shown += 1;
    }
    if shown == 0 && y < pane.bottom_y {
        let idle = if view.row_count.is_some() {
            "No active voices"
        } else {
            "--"
        };
        line(frame, area, x, y, idle, MUTED, ascii);
    }
}

#[allow(clippy::too_many_arguments)]
fn render_est_vu(
    frame: &mut Frame<'_>,
    area: Rect,
    x: u16,
    y: u16,
    max_slots: u16,
    level: u8,
    ascii: bool,
) {
    let avail = area.width.saturating_sub(x);
    let slots = max_slots.min(avail);
    if slots == 0 {
        return;
    }
    super::super::animations::render_subcell_bar(
        frame.buffer_mut(),
        area.x + x,
        area.y + y,
        slots,
        f32::from(level) / 255.0,
        None,
        ascii,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_stereo_vu(
    frame: &mut Frame<'_>,
    area: Rect,
    x: u16,
    y: u16,
    max_slots: u16,
    left: u8,
    right: u8,
    ascii: bool,
) {
    let avail = area.width.saturating_sub(x);
    let slots = max_slots.min(avail);
    if slots < 4 {
        render_est_vu(frame, area, x, y, slots, left.max(right), ascii);
        return;
    }
    let half = slots / 2;
    let right_x = x + half;
    let right_slots = slots.saturating_sub(half);
    super::super::animations::render_subcell_bar(
        frame.buffer_mut(),
        area.x + x,
        area.y + y,
        half,
        f32::from(left) / 255.0,
        None,
        ascii,
    );
    super::super::animations::render_subcell_bar(
        frame.buffer_mut(),
        area.x + right_x,
        area.y + y,
        right_slots,
        f32::from(right) / 255.0,
        None,
        ascii,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::tracker::{OrderRow, TrackerRequest};
    use modtrak_audio_core::tracker::OrderRef;

    fn fake_viewport(
        order: usize,
        pattern: usize,
        order_count: usize,
        row_count: usize,
    ) -> TrackerViewport {
        let rows = (0..row_count)
            .map(|row| OrderRow {
                order,
                row,
                cells: vec!["C-4 01 .. ...".to_owned(); 4],
                globals: String::new(),
            })
            .collect();
        TrackerViewport {
            generation: 1,
            request: TrackerRequest {
                order,
                raw_pattern: None,
                order_start: 0,
                order_len: order_count,
                first_row: 0,
                rows: 256,
                first_channel: 0,
                channels: 4,
                globals: false,
            },
            orders: (0..order_count)
                .map(|i| OrderRef {
                    index: i,
                    pattern: Some(if i == order { pattern } else { i + 10 }),
                })
                .collect(),
            order_count,
            row_count: Some(row_count),
            rows,
            audible: None,
        }
    }

    #[test]
    fn pane_width_is_full_bleed_monotonic_and_grid_dominant() {
        let bounds = col_bounds(TrackerLayout::Detailed, true);
        let pane_range = pane_bounds(0);
        let mut prev_pane = 0u16;
        for w in [170u16, 200, 240, 295, 296, 300, 380, 470] {
            let pw = compute_pane_width(w, 5, 8, bounds, pane_range);
            assert!(pw >= pane_range.0, "width {w}: pane {pw} below min");
            assert!(
                pw >= prev_pane,
                "width {w}: pane {pw} shrank below {prev_pane}"
            );
            let grid_w = w - pw;
            assert!(
                u32::from(grid_w) * 100 >= u32::from(w) * 55,
                "width {w}: grid_w {grid_w} fell below 55% dominance"
            );
            prev_pane = pw;
        }

        // 4-channel MOD on ultra-wide terminal must still keep grid >= 55% of width.
        let mod_bounds = col_bounds(TrackerLayout::Detailed, false);
        let pw_mod = compute_pane_width(470, 5, 4, mod_bounds, pane_bounds(16));
        assert!(u32::from(470 - pw_mod) * 100 >= 470 * 55);
    }

    #[test]
    fn continuous_stream_fills_tall_viewport_at_start_middle_end_and_loop() {
        let v0 = fake_viewport(0, 10, 3, 64);
        let v1 = fake_viewport(1, 11, 3, 64);
        let v2 = fake_viewport(2, 12, 3, 64);
        let cache = [
            std::sync::Arc::new(v0.clone()),
            std::sync::Arc::new(v1.clone()),
            std::sync::Arc::new(v2.clone()),
        ];

        // Start of song: clamped at Order 0 Row 0, filled downward by Order 1.
        let start = build_row_stream(&v0, &cache, 0, 0, 120);
        assert_eq!(start.len(), 120);
        assert!(matches!(
            start[0],
            StreamLine::Row {
                order: 0,
                row_index: 0,
                is_current_order: true,
                ..
            }
        ));
        assert!(matches!(
            start[64],
            StreamLine::OrderDivider {
                order: 1,
                is_loop_wrap: false,
                ..
            }
        ));
        assert!(matches!(
            start[65],
            StreamLine::Row {
                order: 1,
                row_index: 0,
                is_current_order: false,
                ..
            }
        ));

        // Middle of song: Order 1 Row 10 sits at center (y = 60), framed by Order 0 & Order 2.
        let mid = build_row_stream(&v1, &cache, 1, 10, 120);
        assert_eq!(mid.len(), 120);
        assert!(matches!(
            mid[60],
            StreamLine::Row {
                order: 1,
                row_index: 10,
                is_current_order: true,
                ..
            }
        ));
        assert!(matches!(
            mid[0],
            StreamLine::Row {
                order: 0,
                is_current_order: false,
                ..
            }
        ));
        assert!(matches!(
            mid[119],
            StreamLine::Row {
                order: 2,
                is_current_order: false,
                ..
            }
        ));

        // End of song: last row of Order 2 pinned at bottom edge, filled upward by Order 1.
        let end = build_row_stream(&v2, &cache, 2, 63, 120);
        assert_eq!(end.len(), 120);
        assert!(matches!(
            end[119],
            StreamLine::Row {
                order: 2,
                row_index: 63,
                is_current_order: true,
                ..
            }
        ));

        // Tiny 1-order 64-row loop on a 120-row terminal wraps cleanly instead of leaving a void.
        let solo = fake_viewport(0, 10, 1, 64);
        let wrapped = build_row_stream(&solo, &[], 0, 10, 120);
        assert_eq!(wrapped.len(), 120);
        assert!(wrapped.iter().any(|l| matches!(
            l,
            StreamLine::OrderDivider {
                order: 0,
                is_loop_wrap: true,
                ..
            }
        )));
    }

    #[test]
    fn channel_columns_split_is_exact_and_fast_up_to_64_channels() {
        for n in [1usize, 4, 8, 16, 24, 30, 32, 48, 64] {
            let row_w = 5u16;
            let total_w = (n as u16) * 18 + 37;
            let pane_w = 32u16;
            let grid_ch_w = total_w - row_w - pane_w;
            let cols = split_channel_columns(row_w, grid_ch_w, n);
            assert_eq!(cols.len(), n);
            let mut expected_x = row_w;
            let mut min_w = u16::MAX;
            let mut max_w = 0u16;
            for &(x, w) in &cols {
                assert_eq!(x, expected_x);
                expected_x += w;
                min_w = min_w.min(w);
                max_w = max_w.max(w);
            }
            assert_eq!(expected_x, total_w - pane_w);
            assert!(max_w - min_w <= 1);
        }
    }
}
