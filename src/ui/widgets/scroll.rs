use std::cell::Cell;

use ratatui::{
    Frame,
    layout::Rect,
    widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState},
};

use crate::ui::hit_map::ListHit;

pub const SCROLLOFF_MAX: usize = 3;
pub const WHEEL_STEP: usize = 3;

pub fn scroll_margin_for(body_rows: usize, max_margin: usize) -> usize {
    max_margin.min(body_rows / 4)
}

pub fn compute_offset(
    current_offset: usize,
    position: usize,
    len: usize,
    body_rows: usize,
    center: bool,
) -> usize {
    compute_offset_with(
        current_offset,
        position,
        len,
        body_rows,
        center,
        SCROLLOFF_MAX,
    )
}

pub fn compute_offset_with(
    current_offset: usize,
    position: usize,
    len: usize,
    body_rows: usize,
    center: bool,
    margin_max: usize,
) -> usize {
    let max_offset = len.saturating_sub(body_rows);
    if center {
        return position.saturating_sub(body_rows / 2).min(max_offset);
    }
    let mut off = current_offset.min(max_offset);
    let margin = scroll_margin_for(body_rows, margin_max);
    if position < off + margin {
        off = position.saturating_sub(margin);
    } else if body_rows > 0 && position >= off + body_rows.saturating_sub(margin) {
        off = (position + margin + 1)
            .saturating_sub(body_rows)
            .min(max_offset);
    }
    off
}

pub fn wheel_step_with(
    hit: ListHit,
    current_pos: usize,
    up: bool,
    offset_cell: &Cell<usize>,
    margin_max: usize,
) -> usize {
    let body_rows = usize::from(hit.rows_area.height).max(1);
    let max_offset = hit.len.saturating_sub(body_rows);
    if max_offset == 0 {
        return if up {
            current_pos.saturating_sub(1)
        } else {
            (current_pos + 1).min(hit.len.saturating_sub(1))
        };
    }
    let next_off = if up {
        hit.offset.saturating_sub(WHEEL_STEP)
    } else {
        (hit.offset + WHEEL_STEP).min(max_offset)
    };
    if next_off == hit.offset {
        return if up {
            current_pos.saturating_sub(1)
        } else {
            (current_pos + 1).min(hit.len.saturating_sub(1))
        };
    }
    offset_cell.set(next_off);
    let margin = scroll_margin_for(body_rows, margin_max);
    let min_sel = next_off
        .saturating_add(margin)
        .min(hit.len.saturating_sub(1));
    let max_sel = next_off
        .saturating_add(body_rows.saturating_sub(1 + margin))
        .min(hit.len.saturating_sub(1));
    current_pos.clamp(min_sel, max_sel)
}

pub fn jump_to_row_with(
    hit: ListHit,
    row: u16,
    current_pos: usize,
    offset_cell: &Cell<usize>,
    margin_max: usize,
) -> usize {
    let body_rows = usize::from(hit.rows_area.height).max(1);
    let max_offset = hit.len.saturating_sub(body_rows);
    if max_offset == 0 || hit.rows_area.height == 0 {
        return current_pos;
    }
    let top = hit.rows_area.y;
    let bottom = hit.rows_area.bottom().saturating_sub(1);
    let clamped = row.clamp(top, bottom);
    let span = bottom.saturating_sub(top);
    let next_off = if span == 0 {
        0
    } else {
        let ratio = f64::from(clamped - top) / f64::from(span);
        ((ratio * max_offset as f64).round() as usize).min(max_offset)
    };
    offset_cell.set(next_off);
    let margin = scroll_margin_for(body_rows, margin_max);
    let min_sel = next_off
        .saturating_add(margin)
        .min(hit.len.saturating_sub(1));
    let max_sel = next_off
        .saturating_add(body_rows.saturating_sub(1 + margin))
        .min(hit.len.saturating_sub(1));
    current_pos.clamp(min_sel, max_sel)
}

pub fn ascii_scrollbar(ascii: bool) -> Scrollbar<'static> {
    let scrollbar = Scrollbar::new(ScrollbarOrientation::VerticalRight);
    if ascii {
        scrollbar
            .thumb_symbol("#")
            .track_symbol(Some("."))
            .begin_symbol(Some("^"))
            .end_symbol(Some("v"))
    } else {
        scrollbar
    }
}

/// Columns reserved on the right of a scrollable area: 1 column of padding
/// between the content and the 1-column scrollbar.
pub const SCROLLBAR_RESERVE: u16 = 2;

/// Returns `area` shrunk by [`SCROLLBAR_RESERVE`] columns on the right when a
/// scrollbar will be rendered, leaving a 1-column gap before the scrollbar.
pub fn content_area(area: Rect, len: usize, body_rows: usize) -> Rect {
    if len > body_rows && area.width > 2 && body_rows > 0 {
        Rect {
            width: area.width.saturating_sub(SCROLLBAR_RESERVE),
            ..area
        }
    } else {
        area
    }
}

pub fn render_scrollbar(
    frame: &mut Frame<'_>,
    area: Rect,
    len: usize,
    body_rows: usize,
    offset: usize,
    ascii: bool,
) {
    if len <= body_rows || area.width <= 2 || area.height == 0 {
        return;
    }
    let mut scroll = ScrollbarState::new(len.saturating_sub(body_rows)).position(offset);
    frame.render_stateful_widget(ascii_scrollbar(ascii), area, &mut scroll);
}
