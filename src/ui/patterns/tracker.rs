use std::{
    cell::RefCell,
    collections::hash_map::DefaultHasher,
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
    },
    DIVIDER, FOCUS, INFO, MUTED, PLAYING, PLAYING_ROW, TEXT, TimelineState, TimelineStyle,
    TrackerCursor, TrackerExtras, TrackerLayout, TrackerViewport, WARNING, line,
};

const ROW_LABEL: u16 = 7;
const PANE_WIDTH: u16 = 26;
const WIDE_PANE_WIDTH: u16 = 38;
const PANE_MIN_AREA: u16 = 104;
const WIDE_PANE_MIN_AREA: u16 = 140;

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

pub(super) fn channel_layout(
    width: u16,
    remaining: usize,
    layout: TrackerLayout,
    has_volume: bool,
) -> (TrackerLayout, usize, u16) {
    let space = width.saturating_sub(ROW_LABEL);
    let max_col: u16 = if has_volume { 24 } else { 20 };
    let mut chosen = layout;
    loop {
        let min = if !has_volume && chosen == TrackerLayout::Detailed {
            TrackerLayout::Standard.min_width()
        } else {
            chosen.min_width()
        };
        let visible = remaining.min(usize::from((space / min).max(1)));
        if space >= min || chosen == TrackerLayout::Compact {
            let cap = max_col.max(min.min(space));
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

    if tall {
        render_tall_header(frame, area, selected, pattern, view, ctx);
        y_cursor = 2;
    }

    if area.height > y_cursor + 4 {
        render_orders_strip(frame, area, state, &mut y_cursor, selected, tall, view, ctx);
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

    let global_w = global_lane_width(view, area.width);
    let row_w = ROW_LABEL + global_w;

    let has_pane_data = ctx.extras.is_some_and(|e| {
        !e.channel_telemetry.is_empty()
            || !e.instrument_names.is_empty()
            || !e.sample_names.is_empty()
    });
    let pane_w = if state.layout == TrackerLayout::Detailed
        && ctx.flags.density != crate::persistence::UiDensity::Compact
        && has_pane_data
    {
        if area.width >= WIDE_PANE_MIN_AREA {
            WIDE_PANE_WIDTH
        } else if area.width >= PANE_MIN_AREA
            && ctx.extras.is_some_and(|e| !e.channel_telemetry.is_empty())
        {
            PANE_WIDTH
        } else {
            0
        }
    } else {
        0
    };
    let has_volume = format_has_volume_column(ctx.extras.map_or("", |e| e.format_short));
    let remaining_ch = if state.channel_fold && total_ch > 8 {
        count
    } else {
        count.saturating_sub(state.first_channel)
    };
    let (layout, max_visible, column_width) = channel_layout(
        area.width.saturating_sub(pane_w + global_w),
        remaining_ch,
        state.layout,
        has_volume,
    );
    let channels =
        select_visible_channels(state, view, ctx, count, total_ch, max_visible, selected);
    let visible_channels = channels.len();
    let space = area.width.saturating_sub(row_w + pane_w);
    let column_width =
        (space / u16::try_from(visible_channels.max(1)).unwrap_or(1)).max(column_width);
    let grid_area = area;
    let pane_x = row_w.saturating_add(
        u16::try_from(visible_channels)
            .unwrap_or(u16::MAX)
            .saturating_mul(column_width),
    );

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
                strip_w: if pane_w > 0 {
                    pane_x.min(grid_area.width)
                } else {
                    grid_area.width
                },
                channels: &channels,
                column_width,
                row_w,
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
    state.visible_channels_hint.set(visible_channels.max(1));
    if total_ch > 0 && state.selected_channel >= total_ch {
        state.selected_channel = total_ch - 1;
    }

    let grid = GridLayout {
        y_cursor,
        pane_top_y: if scopes_shown { scope_top_y } else { y_cursor },
        has_pane: pane_w > 0,
        body_top,
        body_height,
        row_count,
        selected,
        channels,
        column_width,
        row_w,
        global_w,
        pane_x,
        layout,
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
    body_top: u16,
    body_height: usize,
    row_count: usize,
    selected: usize,
    channels: Vec<usize>,
    column_width: u16,
    /// Column where channel data starts (past the row marker and global lane).
    row_w: u16,
    global_w: u16,
    pane_x: u16,
    layout: TrackerLayout,
    table: bool,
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
    tall: bool,
    view: &TrackerViewport,
    ctx: &TrackerRenderContext<'_, '_>,
) {
    let ascii = ctx.flags.ascii;
    line(frame, area, 1, *y_cursor, "Orders", MUTED, ascii);
    let mut x = 8;
    let first = selected.saturating_sub(2);
    let mut last_shown = first;
    for index in first..view.order_count {
        let reference = view
            .orders
            .iter()
            .find(|order| order.index == index)
            .and_then(|order| order.pattern)
            .or_else(|| {
                ctx.audible
                    .filter(|cursor| cursor.order == index)
                    .map(|cursor| cursor.pattern)
            });
        let playing = ctx.audible.is_some_and(|c| c.order == index);
        let bookmarked = ctx
            .extras
            .is_some_and(|e| e.bookmarks.iter().any(|b| b.order == Some(index)));
        let pin = if bookmarked {
            if ascii { '*' } else { '◆' }
        } else {
            ' '
        };
        let label = format!(
            "{}{:02}:{}{}",
            if playing || index == selected {
                if ascii { ">" } else { "▸" }
            } else {
                " "
            },
            index,
            reference.map_or_else(|| "--".to_owned(), |id| format!("{id:02}")),
            pin
        );
        if x + 8 > area.width.saturating_sub(18) {
            break;
        }
        let color = if playing {
            PLAYING
        } else if index == selected {
            FOCUS
        } else {
            MUTED
        };
        line(frame, area, x, *y_cursor, &label, color, ascii);
        state
            .last_order_hits
            .push((Rect::new(area.x + x, area.y + *y_cursor, 7, 1), index));
        x += 8;
        last_shown = index + 1;
    }

    let right_label: Option<(String, Color)> = if tall {
        if last_shown < view.order_count {
            let rem = view.order_count - last_shown;
            Some((format!("+{rem}"), MUTED))
        } else {
            None
        }
    } else {
        None
    };

    if let Some((label, color)) = right_label {
        let label_w = display_width(&label);
        if usize::from(area.width) > label_w + 2 {
            let rx = area.width.saturating_sub(label_w as u16 + 1);
            line(frame, area, rx, *y_cursor, &label, color, ascii);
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
    line(frame, area, 1, grid.y_cursor, "ROW", TEXT, ascii);
    if grid.global_w > 0 {
        let label = if grid.global_w >= 7 { "GLOBAL" } else { "GLB" };
        line(frame, area, ROW_LABEL, grid.y_cursor, label, ERROR, ascii);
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
    for (col_idx, &channel) in grid.channels.iter().enumerate() {
        let x = grid.row_w + (col_idx as u16) * grid.column_width;
        let muted = is_ch_muted(ctx, channel);
        let soloed = is_ch_soloed(ctx, channel);
        let selected_ch = channel == state.selected_channel;
        let badge = if soloed {
            "S"
        } else if muted {
            "M"
        } else if selected_ch {
            if ascii { ">" } else { "▸" }
        } else {
            ""
        };
        let (ch_title, vu_off) = if area.width >= 70 && grid.column_width >= 20 {
            (
                format!("{badge}Channel {:02} ", channel + 1),
                if badge.is_empty() { 11u16 } else { 12u16 },
            )
        } else {
            (
                format!("{badge}Ch{:02} ", channel + 1),
                if badge.is_empty() { 5u16 } else { 6u16 },
            )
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
                grid.column_width.saturating_sub(1),
                1,
            ),
            channel,
        ));
        let peak = state
            .channel_peak
            .get(channel)
            .copied()
            .filter(|&p| p > 0.01);
        let vu = if muted {
            0
        } else {
            state.vu_level(channel, chan_vu)
        };
        render_est_vu(frame, area, x + vu_off, grid.y_cursor, vu, peak, ascii);

        if grid.table {
            let fmt = ctx.extras.map_or("", |e| e.format_short);
            let (offsets, count) = field_offsets(
                grid.layout,
                grid.column_width,
                format_has_volume_column(fmt),
            );
            for i in 0..count {
                let (field, off) = offsets[i];
                let end = offsets.get(i + 1).map_or(grid.column_width, |next| next.1);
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
        if col_idx + 1 < grid.channels.len() && x + grid.column_width - 1 < area.width {
            line(
                frame,
                area,
                x + grid.column_width - 1,
                grid.y_cursor,
                v_rule(ascii),
                DIVIDER,
                ascii,
            );
            if grid.table {
                line(
                    frame,
                    area,
                    x + grid.column_width - 1,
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
            ROW_LABEL - 1,
            grid.y_cursor,
            v_rule,
            DIVIDER,
            ascii,
        );
        line(
            frame,
            area,
            ROW_LABEL - 1,
            grid.y_cursor + 1,
            v_rule,
            DIVIDER,
            ascii,
        );
        let sep_end = if grid.has_pane && grid.pane_top_y < grid.y_cursor {
            grid.pane_x.min(area.width)
        } else {
            area.width
        };
        for x in 0..sep_end {
            let is_col_sep = x == ROW_LABEL - 1
                || (grid.global_w > 0 && x == grid.row_w - 1)
                || ((x >= grid.row_w)
                    && (0..grid.channels.len().saturating_sub(1))
                        .any(|i| grid.row_w + (i as u16 + 1) * grid.column_width - 1 == x));
            line(
                frame,
                area,
                x,
                sep_y,
                if is_col_sep { cross } else { h_rule },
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
/// Offsets split the column evenly so headers and data stay aligned at any width.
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
    let step = width / u16::try_from(len.max(1)).unwrap_or(1);
    let mut out = [(0_usize, 0_u16); 4];
    for (i, &field) in fields[..len].iter().enumerate() {
        out[i] = (field, step * u16::try_from(i).unwrap_or(0));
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
        (_, 7..) => "EFFECT",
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

    let audible_row = ctx
        .audible
        .filter(|c| c.order == grid.selected)
        .map(|c| c.row);

    for y in 0..grid.body_height {
        let row_index = first_row + y;
        if row_index >= grid.row_count {
            break;
        }
        let row_y = grid.body_top + y as u16;
        let playing = audible_row == Some(row_index);
        if !ascii {
            let row_highlight_w = if grid.has_pane {
                grid.pane_x.min(area.width)
            } else {
                area.width
            };
            if playing {
                frame.buffer_mut().set_style(
                    Rect {
                        x: area.x,
                        y: area.y + row_y,
                        width: row_highlight_w,
                        height: 1,
                    },
                    Style::default().bg(PLAYING_ROW),
                );
            } else if let Some(pr) = audible_row.filter(|&pr| row_index < pr && pr - row_index <= 2)
            {
                let trail_t = if pr - row_index == 1 { 0.48 } else { 0.22 };
                let trail_bg = super::super::animations::lerp_color(
                    super::super::theme::SURFACE,
                    PLAYING_ROW,
                    trail_t,
                );
                frame.buffer_mut().set_style(
                    Rect {
                        x: area.x,
                        y: area.y + row_y,
                        width: row_highlight_w,
                        height: 1,
                    },
                    Style::default().bg(trail_bg),
                );
            } else if row_index == selected_row && !state.follow {
                let browse_bg = super::super::animations::lerp_color(
                    super::super::theme::RAISED,
                    WARNING,
                    0.14,
                );
                frame.buffer_mut().set_style(
                    Rect {
                        x: area.x,
                        y: area.y + row_y,
                        width: row_highlight_w,
                        height: 1,
                    },
                    Style::default().bg(browse_bg),
                );
            }
        }
        let is_bar = row_index.is_multiple_of(16);
        let is_beat = row_index.is_multiple_of(4);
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
        } else if is_bar || is_beat {
            ':'
        } else {
            ' '
        };
        let marker = format!("{lead}{row_index:03}{tail}");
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
            INFO
        } else if is_beat {
            WARNING
        } else {
            MUTED
        };
        if row_index == selected_row && !playing && !state.follow {
            let marker_style = Style::default()
                .fg(super::ink(WARNING, ascii))
                .add_modifier(Modifier::BOLD);
            frame.render_widget(
                ratatui::widgets::Paragraph::new(marker).style(marker_style),
                Rect {
                    x: area.x,
                    y: area.y + row_y,
                    width: area.width.min(ROW_LABEL),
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
                ROW_LABEL - 1,
                row_y,
                v_rule(ascii),
                DIVIDER,
                ascii,
            );
        }
        let row = view
            .rows
            .iter()
            .find(|row| row.order == grid.selected && row.row == row_index);
        if grid.global_w > 0 {
            let lane = row.map(|r| r.globals.as_str()).unwrap_or("");
            let color = if playing {
                ERROR
            } else {
                super::super::animations::lerp_color(ERROR, MUTED, 0.45)
            };
            line(frame, area, ROW_LABEL, row_y, lane, color, ascii);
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
            let x = grid.row_w + (col_idx as u16) * grid.column_width;
            if let Some(cell) = row.and_then(|r| {
                channel
                    .checked_sub(view.request.first_channel)
                    .and_then(|idx| r.cells.get(idx))
            }) {
                let muted = is_ch_muted(ctx, channel);
                if muted {
                    line(frame, area, x, row_y, cell, MUTED, ascii);
                } else {
                    let hit = if playing {
                        state.channel_hit.get(channel).copied().unwrap_or(0.0)
                    } else {
                        0.0
                    };
                    let fmt = ctx.extras.map_or("", |e| e.format_short);
                    render_syntax_cell(
                        frame,
                        area,
                        (x, row_y),
                        grid.layout,
                        grid.column_width,
                        cell,
                        fmt,
                        (playing, ascii, hit),
                    );
                }
            }
            if col_idx + 1 < grid.channels.len() && x + grid.column_width - 1 < area.width {
                line(
                    frame,
                    area,
                    x + grid.column_width - 1,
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
    layout: TrackerLayout,
    column_width: u16,
    cell: &str,
    format_short: &str,
    (playing, ascii, hit): (bool, bool, f32),
) {
    let (offsets, _) = field_offsets(layout, column_width, format_has_volume_column(format_short));
    for (idx, field) in cell.split_whitespace().take(4).enumerate() {
        let is_empty = field.chars().all(|c| c == '.');
        let Some(off) = offsets
            .iter()
            .take(4)
            .find_map(|&(f, off)| (f == idx).then_some(off))
        else {
            continue;
        };
        let color = if is_empty {
            DIVIDER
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
                    } else if let Some(pitch) = crate::ui::text::parse_tracker_note(field) {
                        if pitch < 60 {
                            super::super::animations::lerp_color(WARNING, TEXT, 0.45)
                        } else if pitch >= 84 {
                            super::super::animations::lerp_color(FOCUS, TEXT, 0.35)
                        } else {
                            TEXT
                        }
                    } else {
                        TEXT
                    }
                }
                1 => WARNING,
                2 => PLAYING,
                _ => {
                    let (_, cat) = modtrak_audio_core::effects::decode_effect(format_short, field);
                    match cat {
                        modtrak_audio_core::effects::EffectCategory::None => DIVIDER,
                        modtrak_audio_core::effects::EffectCategory::Global => ERROR,
                        modtrak_audio_core::effects::EffectCategory::Volume => PLAYING,
                        modtrak_audio_core::effects::EffectCategory::Panning => FOCUS,
                        modtrak_audio_core::effects::EffectCategory::Pitch => WARNING,
                        modtrak_audio_core::effects::EffectCategory::General => INFO,
                    }
                }
            };
            if idx == 0 && hit > 0.01 && !ascii {
                super::super::animations::lerp_color(base, TEXT, hit)
            } else {
                base
            }
        };
        line(frame, area, x + off, y, field, color, ascii);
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
        let slot = format!("{:02}{glyph} ", ch + 1);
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

    let mut desc = format!("Ch{:02} R{selected_row:03}", ch + 1);
    if let Some(tel) = ctx.extras.and_then(|e| e.channel_telemetry.get(ch))
        && tel.active
    {
        desc.push_str(&format!(
            " S{:02} V{:02} P{:03}",
            tel.sample.unwrap_or(0),
            tel.volume,
            tel.pan
        ));
    }
    let mut desc_color = INFO;
    if let Some(c) = cell {
        let parts: Vec<&str> = c.split_whitespace().collect();
        if let Some(vol) = parts
            .get(2)
            .and_then(|v| modtrak_audio_core::effects::decode_volume_col(v))
        {
            desc.push_str(&format!("  {}: {vol}", parts[2]));
            desc_color = PLAYING;
        }
        if let Some(fx) = parts.get(3) {
            let (fx_name, cat) = modtrak_audio_core::effects::decode_effect(fmt, fx);
            if cat != modtrak_audio_core::effects::EffectCategory::None {
                let (tag, color) = match cat {
                    modtrak_audio_core::effects::EffectCategory::Global => ("GLB", ERROR),
                    modtrak_audio_core::effects::EffectCategory::Volume => ("VOL", PLAYING),
                    modtrak_audio_core::effects::EffectCategory::Panning => ("PAN", FOCUS),
                    modtrak_audio_core::effects::EffectCategory::Pitch => ("PIT", WARNING),
                    modtrak_audio_core::effects::EffectCategory::None => ("", INFO),
                    _ => ("FX", INFO),
                };
                desc.push_str(&format!("  {fx}: {fx_name} [{tag}]"));
                desc_color = color;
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
    column_width: u16,
    row_w: u16,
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
        column_width,
        row_w,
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
        let x = row_w + (col_idx as u16) * column_width;
        let scope_w = column_width
            .saturating_sub(2)
            .min(area.width.saturating_sub(x));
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
        if col_idx + 1 < channels.len() && x + column_width - 1 < area.width {
            let sep = if ascii { "|" } else { "│" };
            line(
                frame,
                area,
                x + column_width - 1,
                *y_cursor,
                sep,
                DIVIDER,
                ascii,
            );
            line(
                frame,
                area,
                x + column_width - 1,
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
            }
            cache.1.data.clone()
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

/// Live per-channel instrument pane. On wide terminals (`>= 140`), splits into
/// live active channels above and the format-native instrument/sample list below.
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
    let x = grid.pane_x + 1;
    let width = area.width.saturating_sub(x);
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
    let join_right = if ascii { "+" } else { "┤" };
    let cross = if ascii { "+" } else { "┼" };
    for y in top_y..grid.body_top + grid.body_height as u16 {
        let sym = if extended && (y == grid.y_cursor - 1 || (grid.table && y == grid.y_cursor + 2))
        {
            join_right
        } else if !extended && grid.table && y == grid.y_cursor + 2 {
            cross
        } else {
            v_rule(ascii)
        };
        line(frame, area, grid.pane_x, y, sym, DIVIDER, ascii);
    }
    if extended {
        line(frame, area, x, grid.pane_top_y, "ACTIVE", MUTED, ascii);
    } else if grid.table {
        line(frame, area, x, grid.y_cursor + 1, "ACTIVE", MUTED, ascii);
    }

    let (asset_title, assets): (&str, &[String]) = if !extras.instrument_names.is_empty() {
        ("INSTRUMENTS", extras.instrument_names)
    } else {
        ("SAMPLES", extras.sample_names)
    };
    let pane_body_top = if extended {
        grid.pane_top_y + 2
    } else {
        grid.body_top
    };
    let pane_body_height =
        usize::from((grid.body_top + grid.body_height as u16).saturating_sub(pane_body_top));
    let show_assets = width >= 30 && pane_body_height >= 8 && !assets.is_empty();
    let active_cap = if show_assets {
        (pane_body_height / 2).max(3)
    } else {
        pane_body_height
    };

    let mut y = pane_body_top;
    let active_bottom = pane_body_top + active_cap as u16;
    let mut active_ids = Vec::<u16>::new();
    let mut shown = 0usize;
    for (channel, tel) in extras.channel_telemetry.iter().enumerate() {
        if !tel.active {
            continue;
        }
        let id = if !extras.instrument_names.is_empty() {
            tel.instrument.or(tel.sample).unwrap_or(0)
        } else {
            tel.sample.or(tel.instrument).unwrap_or(0)
        };
        if id > 0 && !active_ids.contains(&id) {
            active_ids.push(id);
        }
        if y >= active_bottom {
            continue;
        }
        let muted = is_ch_muted(ctx, channel);
        let selected = channel == state.selected_channel;
        let note = tel.note.map_or_else(
            || "---".to_owned(),
            |pitch| format!("{}{}", super::PITCHES[usize::from(pitch % 12)], pitch / 12),
        );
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
        let entry = format!("Ch{:02} {note} S{id:02} {name}", channel + 1);
        let entry = crate::ui::text::safe_text(&entry);
        let entry = crate::ui::text::clip_ellipsis(&entry, usize::from(width), ascii);
        let color = if muted {
            DIVIDER
        } else if selected {
            FOCUS
        } else {
            TEXT
        };
        line(frame, area, x, y, &entry, color, ascii);
        y += 1;
        shown += 1;
    }
    if shown == 0 && y < active_bottom {
        let idle = if view.row_count.is_some() {
            "idle"
        } else {
            "--"
        };
        line(frame, area, x, y, idle, MUTED, ascii);
    }

    if show_assets {
        let hdr_y = active_bottom;
        let total_bottom = grid.body_top + grid.body_height as u16;
        if hdr_y + 1 < total_bottom {
            line(frame, area, x, hdr_y, asset_title, MUTED, ascii);
            let list_rows = usize::from(total_bottom.saturating_sub(hdr_y + 1));
            let first_active = active_ids
                .iter()
                .filter_map(|&id| usize::from(id).checked_sub(1))
                .min()
                .unwrap_or(0);
            let start_idx = first_active
                .saturating_sub(list_rows / 3)
                .min(assets.len().saturating_sub(list_rows));
            for (row_off, (idx, raw_name)) in assets
                .iter()
                .enumerate()
                .skip(start_idx)
                .take(list_rows)
                .enumerate()
            {
                let row_y = hdr_y + 1 + row_off as u16;
                let one_based = u16::try_from(idx + 1).unwrap_or(u16::MAX);
                let is_playing = active_ids.contains(&one_based);
                let mark = if is_playing { "*" } else { " " };
                let label = format!("{one_based:02}{mark} {raw_name}");
                let label = crate::ui::text::safe_text(&label);
                let label = crate::ui::text::clip_ellipsis(&label, usize::from(width), ascii);
                let color = if is_playing {
                    PLAYING
                } else if raw_name.trim().is_empty() {
                    DIVIDER
                } else {
                    MUTED
                };
                line(frame, area, x, row_y, &label, color, ascii);
            }
        }
    }
}

fn render_est_vu(
    frame: &mut Frame<'_>,
    area: Rect,
    x: u16,
    y: u16,
    level: u8,
    peak: Option<f32>,
    ascii: bool,
) {
    let avail = area.width.saturating_sub(x);
    let slots = 6u16.min(avail);
    if slots == 0 {
        return;
    }
    super::super::animations::render_subcell_bar(
        frame.buffer_mut(),
        area.x + x,
        area.y + y,
        slots,
        f32::from(level) / 255.0,
        peak,
        ascii,
    );
}

fn render_tall_header(
    frame: &mut Frame<'_>,
    area: Rect,
    selected: usize,
    pattern: Option<usize>,
    view: &TrackerViewport,
    ctx: &TrackerRenderContext<'_, '_>,
) {
    let ascii = ctx.flags.ascii;
    let sep = if ascii { " | " } else { " · " };
    let tempo = ctx.extras.map_or(0, |e| e.tempo);
    let speed = ctx.extras.map_or(0, |e| e.speed);
    let pat = pattern.unwrap_or(0);
    let pat_c = ctx.extras.map_or(0, |e| e.pattern_count);
    let sub_idx = ctx.extras.map_or(1, |e| e.subsong_index + 1);
    let sub_cnt = ctx.extras.map_or(1, |e| e.subsong_count.max(1));

    let mut left = if area.width >= 108 {
        format!(
            "Order {selected:02}/{:02}{sep}Pattern {pat:02}/{pat_c:02}{sep}Tempo {tempo} BPM{sep}Speed {speed:02}",
            view.order_count
        )
    } else {
        format!(
            "POS {selected:02}/{:02}{sep}PAT {pat:02}/{pat_c:02}{sep}BPM {tempo}{sep}SPD {speed:02}",
            view.order_count
        )
    };
    if sub_cnt > 1 {
        left.push_str(&format!("{sep}Sub {sub_idx:02}/{sub_cnt:02}"));
    }
    if let Some(gv) = ctx.extras.and_then(|e| e.global_volume) {
        left.push_str(&format!("{sep}GVol {gv}"));
    }

    let dsp_badge = ctx.extras.and_then(|e| e.dsp).map(|dsp| {
        let dot = if ascii { "|" } else { "·" };
        format!(
            "DSP: {} {dot} Sep {}% {dot} {}",
            dsp.interpolation.label(),
            dsp.stereo_separation,
            dsp.amiga_filter.label()
        )
    });
    let dsp_w = dsp_badge.as_deref().map_or(0, |b| display_width(b) + 2);
    let avail = usize::from(area.width.saturating_sub(2));
    let show_dsp = dsp_badge.is_some() && display_width(&left) + dsp_w <= avail;
    let left_budget = if show_dsp {
        avail.saturating_sub(dsp_w)
    } else {
        avail
    };
    let clipped_left = crate::ui::text::clip_ellipsis(&left, left_budget, ascii);
    line(frame, area, 1, 0, &clipped_left, TEXT, ascii);
    if show_dsp && let Some(badge) = dsp_badge {
        let bw = u16::try_from(display_width(&badge)).unwrap_or(0);
        let bx = area.width.saturating_sub(bw + 1);
        line(frame, area, bx, 0, &badge, INFO, ascii);
    }

    let h_rule = if ascii { "-" } else { "─" };
    for x in 0..area.width {
        line(frame, area, x, 1, h_rule, DIVIDER, ascii);
    }
}
