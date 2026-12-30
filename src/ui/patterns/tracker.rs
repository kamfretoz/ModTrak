use std::{
    cell::RefCell,
    collections::hash_map::DefaultHasher,
    fmt::Write as _,
    hash::{Hash, Hasher},
};

use crate::audio::tracker::CHANNEL_SCOPE_SAMPLES;
use ratatui::{
    Frame,
    layout::{Constraint, Flex, Layout, Rect},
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
    !matches!(
        format_short.to_ascii_uppercase().as_str(),
        "MOD" | "M15" | "STK" | "NST"
    )
}

/// Per-channel width bounds `(min, ideal, flex_max)` derived from active fields.
const fn col_bounds(layout: TrackerLayout, has_volume: bool) -> (u16, u16, u16) {
    match layout {
        TrackerLayout::Compact => (9, 13, 19),
        TrackerLayout::Standard => (13, 20, 26),
        TrackerLayout::Detailed if has_volume => (17, 24, 30),
        TrackerLayout::Detailed => (13, 20, 26),
    }
}

/// Content-derived `(min_pane, max_pane)` width bounds for the `ACTIVE` sidebar.
fn pane_bounds(max_asset_name: usize) -> (u16, u16) {
    let extras_w = (SIDEBAR_VU_W + 2) + (SIDEBAR_PAN_W + 2);
    if max_asset_name == 0 {
        let base = SIDEBAR_CHROME_W + SIDEBAR_CORE_W + SIDEBAR_VOL_W;
        (base, base + extras_w)
    } else {
        let name_min = u16::try_from(max_asset_name.clamp(6, 12)).unwrap_or(12);
        let name_ideal = u16::try_from(max_asset_name.clamp(8, 22)).unwrap_or(22);
        let min_pane = SIDEBAR_CHROME_W + SIDEBAR_CORE_W + 1 + name_min;
        let max_pane = SIDEBAR_CHROME_W + SIDEBAR_CORE_W + 1 + name_ideal + extras_w;
        (min_pane, max_pane)
    }
}

/// Shared DRY predicate used by both `frame.rs` and `tracker.rs`.
pub(super) fn sidebar_visible(
    layout: TrackerLayout,
    density: crate::persistence::UiDensity,
    area_width: u16,
    has_telemetry: bool,
    total_ch: usize,
    has_volume: bool,
) -> bool {
    if layout != TrackerLayout::Detailed
        || density == crate::persistence::UiDensity::Compact
        || !has_telemetry
    {
        return false;
    }
    let (min_col, _, _) = col_bounds(layout, has_volume);
    let min_channels = u16::try_from(total_ch.clamp(1, 4)).unwrap_or(4);
    let min_pane = SIDEBAR_CHROME_W + SIDEBAR_CORE_W + SIDEBAR_VOL_W;
    area_width >= DEFAULT_ROW_LABEL + min_channels.saturating_mul(min_col) + min_pane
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
    let has_pane_data = ctx.extras.is_some_and(|e| !e.channel_telemetry.is_empty());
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
    let show_pane = sidebar_visible(
        state.layout,
        ctx.flags.density,
        area.width,
        has_pane_data,
        total_ch,
        has_volume,
    );
    let (min_pane, max_pane) = if show_pane {
        pane_bounds(max_asset_name)
    } else {
        (0, 0)
    };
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
    let (min_col, ideal_col, flex_max_col) = col_bounds(layout, has_volume);

    // Combine flex column scaling, adaptive sidebar expansion, and Flex::Center via Ratatui Layout.
    let grid_max = row_w.saturating_add(vis_u16.saturating_mul(flex_max_col));
    let content_max = grid_max.saturating_add(max_pane);
    let [canvas] = Layout::horizontal([Constraint::Max(content_max)])
        .flex(Flex::Center)
        .areas(area);

    let pane_w = if show_pane {
        let min_total = row_w
            .saturating_add(vis_u16.saturating_mul(min_col))
            .saturating_add(min_pane);
        let spare = canvas.width.saturating_sub(min_total);
        // Bring channels to comfortable `ideal_col` first, then grow sidebar and channels together.
        let ideal_need = vis_u16.saturating_mul(ideal_col.saturating_sub(min_col));
        let post_ideal = spare.saturating_sub(ideal_need);
        let pane_grow = max_pane.saturating_sub(min_pane);
        let grid_extra_grow = vis_u16.saturating_mul(flex_max_col.saturating_sub(ideal_col));
        let total_extra_grow = pane_grow.saturating_add(grid_extra_grow);
        let pane_add = if total_extra_grow == 0 {
            0
        } else {
            ((u32::from(post_ideal) * u32::from(pane_grow)) / u32::from(total_extra_grow)) as u16
        };
        min_pane.saturating_add(pane_add).min(max_pane)
    } else {
        0
    };

    let mut constraints = Vec::with_capacity(visible_channels + 3);
    constraints.push(Constraint::Length(row_label));
    if global_w > 0 {
        constraints.push(Constraint::Length(global_w));
    }
    for _ in 0..channels.len() {
        constraints.push(Constraint::Fill(1));
    }
    if pane_w > 0 {
        constraints.push(Constraint::Length(pane_w));
    }
    let slots = Layout::horizontal(constraints).split(canvas);
    let ch_slot_start = 1 + usize::from(global_w > 0);
    let channel_cols: Vec<(u16, u16)> = (0..channels.len())
        .map(|i| {
            let r = slots[ch_slot_start + i];
            (r.x.saturating_sub(canvas.x), r.width)
        })
        .collect();
    let min_ch_w = channel_cols
        .iter()
        .map(|&(_, w)| w)
        .min()
        .unwrap_or(min_col);
    let pane_x = if pane_w > 0 {
        slots[ch_slot_start + channels.len()]
            .x
            .saturating_sub(canvas.x)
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
    let show_decoder =
        total_body_h >= 3 && (!state.follow || state.layout == TrackerLayout::Detailed);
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
        render_trigger_pane(frame, grid_area, state, view, ctx, &grid);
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
        grid_area.height.saturating_sub(grid.body_top),
    ));
}

struct GridLayout {
    y_cursor: u16,
    pane_top_y: u16,
    has_pane: bool,
    pane_w: u16,
    pane_has_names: bool,
    body_top: u16,
    body_height: usize,
    row_count: usize,
    row_label: u16,
    selected: usize,
    channels: Vec<usize>,
    /// Per-visible-channel `(x, width)` relative to the centered canvas `Rect`.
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
        (!parts.is_empty()).then(|| parts.join(sep))
    } else {
        None
    };

    let right_w = right_summary
        .as_deref()
        .map_or(0u16, |s| u16::try_from(display_width(s) + 3).unwrap_or(0));

    let prefix = if area.width >= 96 {
        let pat_str = pattern.map_or_else(|| "--".to_owned(), |id| format!("{id:02}"));
        let pat_count = ctx.extras.map_or(0, |e| e.pattern_count);
        if pat_count > 0 {
            format!(
                "Orders {:02}/{:02}{sep}Pat {pat_str}/{pat_count:02}  ",
                selected, view.order_count
            )
        } else {
            format!(
                "Orders {:02}/{:02}{sep}Pat {pat_str}  ",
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
        let (vu_off, vu_max) = if area.width >= 70 && ch_w >= 19 {
            let _ = write!(ch_title, "{lead}Channel {:02} ", channel + 1);
            (12u16, ch_w.saturating_sub(14).min(12))
        } else {
            let _ = write!(ch_title, "{lead}Ch{:02} ", channel + 1);
            (6u16, ch_w.saturating_sub(8).min(10))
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
    let first_row = selected_row
        .saturating_sub(grid.body_height / 2)
        .min(grid.row_count.saturating_sub(grid.body_height));
    let three_digit = grid.row_count > 100;

    let audible_row = ctx
        .audible
        .filter(|c| c.order == grid.selected)
        .map(|c| c.row);
    let row_highlight_w = grid.pane_x.min(area.width);
    let mut marker = String::with_capacity(12);
    let mut row_cursor = 0usize;

    for y in 0..grid.body_height {
        let row_index = first_row + y;
        if row_index >= grid.row_count {
            break;
        }
        let row_y = grid.body_top + y as u16;
        let playing = audible_row == Some(row_index);
        let is_bar = row_index.is_multiple_of(16);
        let is_beat = row_index.is_multiple_of(4);
        if !ascii {
            let row_bg = if playing {
                Some(PLAYING_ROW)
            } else if let Some(pr) = audible_row.filter(|&pr| row_index < pr && pr - row_index <= 2)
            {
                let trail_num = if pr - row_index == 1 { 48 } else { 22 };
                Some(tint_from_surface(PLAYING_ROW, trail_num, 100))
            } else if row_index == selected_row && !state.follow {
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
                .any(|b| b.order == Some(grid.selected) && b.row == Some(row_index))
        });
        let lead = if playing || row_index == selected_row {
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
        marker.clear();
        if three_digit {
            let _ = write!(marker, "{lead}{row_index:03}{tail}");
        } else {
            let _ = write!(marker, "{lead}{row_index:02}{tail}");
        }
        let row_color = if playing {
            if state.beat_pulse > 0.01 && !ascii {
                super::super::animations::lerp_color(PLAYING, TEXT, state.beat_pulse * 0.55)
            } else {
                PLAYING
            }
        } else if row_index == selected_row {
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
        if row_index == selected_row && !playing && !state.follow {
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
        while row_cursor < view.rows.len()
            && (view.rows[row_cursor].order != grid.selected
                || view.rows[row_cursor].row < row_index)
        {
            row_cursor += 1;
        }
        let row = view
            .rows
            .get(row_cursor)
            .filter(|r| r.order == grid.selected && r.row == row_index);
        if grid.global_w > 0 {
            let lane = row.map(|r| r.globals.as_str()).unwrap_or("");
            let color = if playing {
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
        for (col_idx, &channel) in grid.channels.iter().enumerate() {
            let (x, ch_w) = grid.channel_cols[col_idx];
            if let Some(cell) = row.and_then(|r| {
                channel
                    .checked_sub(view.request.first_channel)
                    .and_then(|idx| r.cells.get(idx))
            }) {
                let muted = is_ch_muted(ctx, channel);
                let hit = if playing && !muted {
                    state.channel_hit.get(channel).copied().unwrap_or(0.0)
                } else {
                    0.0
                };
                let fmt = ctx.extras.map_or("", |e| e.format_short);
                render_syntax_cell(
                    frame,
                    area,
                    (x, row_y),
                    grid.fields,
                    cell,
                    fmt,
                    (playing, muted, ascii, hit),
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

#[allow(clippy::too_many_arguments)]
fn render_syntax_cell(
    frame: &mut Frame<'_>,
    area: Rect,
    (x, y): (u16, u16),
    (offsets, count): ([(usize, u16); 4], usize),
    cell: &str,
    format_short: &str,
    (playing, muted, ascii, hit): (bool, bool, bool, f32),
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
            EMPTY_CELL
        } else if muted {
            MUTED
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
    let mut kitty_slots: Vec<(Rect, [f32; 224], usize, bool, bool)> = Vec::new();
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
                for (rect, trig, trig_len, muted, selected) in &kitty_slots {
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

/// Live per-channel voice pane (`Detailed` layout). Dynamically unlocks live VU
/// and stereo PAN columns when width permits while keeping headers and rows aligned.
fn render_trigger_pane(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TimelineState,
    view: &TrackerViewport,
    ctx: &TrackerRenderContext<'_, '_>,
    grid: &GridLayout,
) {
    let Some(extras) = ctx.extras else { return };
    let ascii = ctx.flags.ascii;
    let x = grid.pane_x + 2;
    let max_right = grid.pane_x.saturating_add(grid.pane_w).min(area.width);
    let width = max_right.saturating_sub(x);
    if width < 8 || grid.body_height == 0 {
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

    let sub_y = if extended {
        Some(grid.pane_top_y + 1)
    } else if grid.table {
        Some(grid.y_cursor + 1)
    } else {
        None
    };
    let hdr_y = if extended {
        Some(grid.pane_top_y)
    } else if grid.table {
        Some(grid.y_cursor)
    } else {
        None
    };
    if let Some(hy) = hdr_y {
        line(frame, area, x, hy, &header_title, TEXT, ascii);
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

    let pane_body_top = if extended {
        grid.pane_top_y + 2
    } else {
        grid.body_top
    };
    let bottom_y = grid.body_top + grid.body_height as u16;
    let chan_vu = extras.channel_vu;
    let mut y = pane_body_top;
    let mut shown = 0usize;
    let mut base_row = String::with_capacity(32);
    for (channel, tel) in extras.channel_telemetry.iter().enumerate() {
        if !tel.active {
            continue;
        }
        if y >= bottom_y {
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
            let vu = if muted {
                0
            } else {
                state.vu_level(channel, chan_vu)
            };
            render_est_vu(frame, area, x + vo, y, SIDEBAR_VU_W, vu, ascii);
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
    if shown == 0 && y < bottom_y {
        let idle = if view.row_count.is_some() {
            "No active voices"
        } else {
            "--"
        };
        line(frame, area, x, y, idle, MUTED, ascii);
        y += 1;
    }

    let visible_rows_end = grid
        .body_top
        .saturating_add(u16::try_from(grid.row_count.min(grid.body_height)).unwrap_or(u16::MAX))
        .min(bottom_y);
    let divider_end_y = visible_rows_end.max(y).min(bottom_y);
    let join_right = if ascii { "+" } else { "┤" };
    let cross = if ascii { "+" } else { "┼" };
    for dy in top_y..divider_end_y {
        let sym =
            if extended && (dy == grid.y_cursor - 1 || (grid.table && dy == grid.y_cursor + 2)) {
                join_right
            } else if !extended && grid.table && dy == grid.y_cursor + 2 {
                cross
            } else {
                v_rule(ascii)
            };
        line(frame, area, grid.pane_x, dy, sym, DIVIDER, ascii);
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
