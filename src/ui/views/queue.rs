use std::cell::Cell;

use ratatui::{
    Frame,
    layout::{Constraint, Rect},
    style::{Color, Modifier, Style},
    widgets::{Borders, Cell as TableCell, Row, Table, TableState},
};

use crate::ui::{
    chrome::{ink_flag, rounded_block_flags},
    filter_bar::{self, FilterBarSpec},
    hit_map::{FilterBarHit, FilterOwner, ListHit},
    palette::{DIVIDER, FOCUS, INFO, MUTED, PLAYING, SELECTED_ROW, SURFACE, TEXT, WARNING},
    text::{format_ext, format_mmss, safe_text, short_parent_dir},
};
use crate::{
    EntryId,
    persistence::UiDensity,
    queue::{Availability, Queue},
};

pub(in crate::ui) struct QueueScrollCells<'a> {
    pub offset: &'a Cell<usize>,
    pub page_size: &'a Cell<usize>,
    pub center: &'a Cell<bool>,
}

pub(in crate::ui) struct QueueViewOptions<'a> {
    pub active: bool,
    pub paused: bool,
    pub added: Option<EntryId>,
    pub current_duration: Option<std::time::Duration>,
    pub ascii: bool,
    pub plain: bool,
    pub windowed: bool,
    pub scrolloff: usize,
    pub density: UiDensity,
    pub query: &'a str,
    pub search_active: bool,
    pub dragging: Option<EntryId>,
    pub playing_glyph: char,
}

#[allow(clippy::too_many_arguments)]
pub fn render_status(
    frame: &mut Frame<'_>,
    area: Rect,
    queue: &Queue,
    focused: bool,
    ascii: bool,
    active: bool,
    added: Option<EntryId>,
    current_duration: Option<std::time::Duration>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let windowed = area.width >= 40 && area.height >= 8;
    let inner = if windowed {
        let border_color = if focused { FOCUS } else { DIVIDER };
        let block = rounded_block_flags(ascii, Borders::ALL, border_color, focused)
            .title(format!(" Queue ({}) ", queue.entries().len()));
        let inner = block.inner(area);
        frame.render_widget(
            block.style(if ascii {
                Style::default()
            } else {
                Style::default().bg(SURFACE)
            }),
            area,
        );
        inner
    } else {
        area
    };
    let opts = QueueViewOptions {
        active,
        paused: false,
        added,
        current_duration,
        ascii,
        plain: ascii,
        windowed,
        scrolloff: crate::ui::scroll::SCROLLOFF_MAX,
        density: UiDensity::Normal,
        query: "",
        search_active: false,
        dragging: None,
        playing_glyph: '▸',
    };
    let _ = render_inner(frame, inner, queue, &opts, None);
}

pub(in crate::ui) fn render_inner(
    frame: &mut Frame<'_>,
    inner: Rect,
    queue: &Queue,
    opts: &QueueViewOptions<'_>,
    scroll: Option<QueueScrollCells<'_>>,
) -> (Option<ListHit>, Option<FilterBarHit>) {
    if inner.width == 0 || inner.height == 0 {
        return (None, None);
    }
    let ink = |c: Color| ink_flag(opts.ascii, c);
    let entries = queue.entries();

    let (matched, match_index) = if opts.query.is_empty() {
        (entries.len(), None)
    } else {
        let matches: Vec<EntryId> = entries
            .iter()
            .filter(|e| crate::files::matches_query(&e.title, opts.query))
            .map(|e| e.id)
            .collect();
        let pos = queue
            .selected()
            .and_then(|sel| matches.iter().position(|&id| id == sel))
            .map_or(0, |idx| idx + 1);
        (matches.len(), Some(pos))
    };
    let (filter_hit, mut list_area) = filter_bar::render_if_visible(
        frame,
        inner,
        &FilterBarSpec {
            query: opts.query,
            active: opts.search_active,
            matched,
            total: entries.len(),
            match_index,
            owner: FilterOwner::Queue,
            ascii: opts.ascii,
            plain: opts.plain,
            placeholder: None,
        },
        2,
    );
    if filter_hit.is_some() {
        let gap = crate::ui::density::strip_gap(opts.density, list_area.height);
        list_area = Rect {
            y: list_area.y + gap,
            height: list_area.height.saturating_sub(gap),
            ..list_area
        };
    }

    if list_area.width == 0 || list_area.height == 0 {
        return (
            Some(ListHit {
                area: inner,
                rows_area: Rect::default(),
                offset: 0,
                len: 0,
            }),
            filter_hit,
        );
    }

    if entries.is_empty() {
        let mid_y = list_area.y + list_area.height / 2;
        if list_area.height >= 3 && list_area.width >= 36 {
            let head_area = Rect {
                x: list_area.x,
                y: mid_y.saturating_sub(1),
                width: list_area.width,
                height: 1,
            };
            let hint_area = Rect {
                x: list_area.x,
                y: mid_y,
                width: list_area.width,
                height: 1,
            };
            let hint = if list_area.width >= 52 {
                "Press o to import or add tracks from Files / Library"
            } else {
                "Press o to import or add from Files"
            };
            frame.render_widget(
                ratatui::widgets::Paragraph::new("Empty queue")
                    .alignment(ratatui::layout::Alignment::Center)
                    .style(Style::default().fg(ink(TEXT))),
                head_area,
            );
            frame.render_widget(
                ratatui::widgets::Paragraph::new(hint)
                    .alignment(ratatui::layout::Alignment::Center)
                    .style(Style::default().fg(ink(MUTED))),
                hint_area,
            );
        } else {
            let msg = if list_area.width >= 48 {
                "Empty queue. Add tracks from Files or press o."
            } else {
                "Empty queue"
            };
            crate::ui::chrome::render_centered_message(
                frame,
                list_area,
                msg,
                opts.ascii,
                Style::default().fg(ink(MUTED)),
            );
        }
        return (
            Some(ListHit {
                area: inner,
                rows_area: Rect::default(),
                offset: 0,
                len: 0,
            }),
            filter_hit,
        );
    }

    let show_header = opts.windowed && list_area.height >= 4 && opts.density != UiDensity::Compact;
    let header_margin = crate::ui::density::list_header_margin(opts.density, list_area.height);
    let header_rows = if show_header { 1 + header_margin } else { 0 };
    let show_index = list_area.width >= 26;
    let idx_w: u16 = entries.len().max(1).to_string().len().max(3) as u16;
    let show_time = list_area.width >= 30;
    let show_format = list_area.width >= 66;
    let show_folder = list_area.width >= 90;
    let emergency = !opts.windowed && list_area.height <= 4;

    let selected_index = entries
        .iter()
        .position(|e| Some(e.id) == queue.selected())
        .unwrap_or(0);
    let body_rows = usize::from(list_area.height.saturating_sub(header_rows));
    let start = if let Some(cells) = &scroll {
        cells.page_size.set(body_rows.max(1));
        let center = cells.center.take();
        let off = crate::ui::scroll::compute_offset_with(
            cells.offset.get(),
            selected_index,
            entries.len(),
            body_rows,
            center,
            opts.scrolloff,
        );
        cells.offset.set(off);
        off
    } else {
        crate::ui::scroll::compute_offset_with(
            0,
            selected_index,
            entries.len(),
            body_rows,
            false,
            opts.scrolloff,
        )
    };

    let rows: Vec<Row<'static>> = entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let selected = queue.selected() == Some(entry.id);
            let is_current = queue.current() == Some(entry.id);
            let playing = opts.active && is_current;
            let paused_row = opts.paused && playing;
            let dragging_row = opts.dragging == Some(entry.id);
            let warning = matches!(entry.availability, Availability::Unavailable(_));
            let highlighted = opts.added == Some(entry.id) && !warning;

            let gutter = if emergency {
                let s = if selected { "Q>" } else { "  " };
                let p = if dragging_row || paused_row {
                    "="
                } else if playing {
                    "*"
                } else {
                    " "
                };
                format!("{s}{p}")
            } else {
                let s = if selected {
                    if opts.plain { '>' } else { '│' }
                } else {
                    ' '
                };
                let p = if warning {
                    '!'
                } else if dragging_row {
                    if opts.ascii { '=' } else { '↕' }
                } else if paused_row {
                    if opts.ascii { '=' } else { '‖' }
                } else if playing {
                    if opts.plain { '*' } else { opts.playing_glyph }
                } else if highlighted {
                    '+'
                } else {
                    ' '
                };
                format!("{s} {p}")
            };

            let duration = entry.duration.or(if is_current {
                opts.current_duration
            } else {
                None
            });
            let time = duration.map_or_else(String::new, format_mmss);
            let title_str: std::borrow::Cow<'_, str> = match &entry.availability {
                Availability::Available => safe_text(&entry.title),
                Availability::Unavailable(reason) => std::borrow::Cow::Owned(format!(
                    "{}  ({})",
                    safe_text(&entry.title),
                    safe_text(reason)
                )),
            };

            let row_color = if warning {
                WARNING
            } else if playing {
                PLAYING
            } else if selected {
                FOCUS
            } else {
                TEXT
            };

            let title_style = if selected && opts.plain {
                Style::default()
                    .fg(ink(row_color))
                    .add_modifier(Modifier::REVERSED | Modifier::BOLD)
            } else if playing || selected {
                Style::default()
                    .fg(ink(row_color))
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(ink(row_color))
            };

            let title_cell = if !opts.query.is_empty() {
                let match_style = if opts.plain {
                    title_style.add_modifier(Modifier::UNDERLINED | Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(ink(WARNING))
                        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                };
                TableCell::from(filter_bar::highlight_matches(
                    &title_str,
                    opts.query,
                    title_style,
                    match_style,
                ))
            } else {
                TableCell::from(title_str.into_owned()).style(title_style)
            };

            let gutter_color = if warning || dragging_row || paused_row {
                WARNING
            } else if highlighted {
                INFO
            } else if playing {
                PLAYING
            } else if selected {
                FOCUS
            } else {
                MUTED
            };

            let mut cells =
                vec![TableCell::from(gutter).style(Style::default().fg(ink(gutter_color)))];
            if show_index {
                cells.push(
                    TableCell::from(format!("{:>width$}", index + 1, width = usize::from(idx_w)))
                        .style(Style::default().fg(ink(MUTED))),
                );
            }
            cells.push(title_cell);
            if show_folder {
                cells.push(
                    TableCell::from(short_parent_dir(&entry.path))
                        .style(Style::default().fg(ink(MUTED))),
                );
            }
            if show_format {
                cells.push(
                    TableCell::from(format_ext(&entry.path))
                        .style(Style::default().fg(ink(if selected { FOCUS } else { MUTED }))),
                );
            }
            if show_time {
                cells.push(
                    TableCell::from(format!("{time:>5}"))
                        .style(Style::default().fg(ink(if playing { PLAYING } else { MUTED }))),
                );
            }
            let row_style = if selected {
                if opts.plain {
                    Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
                } else {
                    Style::default()
                        .bg(SELECTED_ROW)
                        .add_modifier(Modifier::BOLD)
                }
            } else {
                Style::default()
            };
            Row::new(cells).style(row_style)
        })
        .collect();

    let col_spacing = crate::ui::density::list_col_spacing(opts.density);
    let table_area = crate::ui::scroll::content_area(list_area, entries.len(), body_rows);
    let gutter_w: u16 = if emergency { 3 } else { 4 };
    let fmt_w: u16 = 5;
    let col_count = 2usize
        + usize::from(show_index)
        + usize::from(show_format)
        + usize::from(show_folder)
        + usize::from(show_time);
    let gaps = usize::from(col_spacing) * col_count.saturating_sub(1);
    let fixed_other = usize::from(gutter_w)
        + if show_index { usize::from(idx_w) } else { 0 }
        + if show_format { usize::from(fmt_w) } else { 0 }
        + if show_time { 5 } else { 0 }
        + gaps;
    let avail_for_title_and_folder = usize::from(table_area.width).saturating_sub(fixed_other);
    let folder_w: u16 = if show_folder {
        let mut title_max = 0usize;
        let mut folder_max = 6usize; // "Folder"
        for entry in entries.iter().skip(start).take(body_rows) {
            let tlen = match &entry.availability {
                Availability::Available => crate::ui::text::display_width(&safe_text(&entry.title)),
                Availability::Unavailable(reason) => crate::ui::text::display_width(&format!(
                    "{}  ({})",
                    safe_text(&entry.title),
                    safe_text(reason)
                )),
            };
            title_max = title_max.max(tlen);
            folder_max = folder_max.max(crate::ui::text::display_width(&short_parent_dir(
                &entry.path,
            )));
        }
        crate::ui::text::auto_fit_folder_width(
            avail_for_title_and_folder,
            title_max,
            folder_max,
            6,
            20,
        )
    } else {
        0
    };

    let mut widths = vec![Constraint::Length(gutter_w)];
    if show_index {
        widths.push(Constraint::Length(idx_w));
    }
    widths.push(Constraint::Min(10));
    if show_folder {
        widths.push(Constraint::Length(folder_w));
    }
    if show_format {
        widths.push(Constraint::Length(fmt_w));
    }
    if show_time {
        widths.push(Constraint::Length(5));
    }

    let mut table = Table::new(rows, widths).column_spacing(col_spacing);
    if show_header {
        let mut hdr = vec![TableCell::from("")];
        if show_index {
            hdr.push(TableCell::from(format!("{:>width$}", "#", width = usize::from(idx_w))));
        }
        hdr.push(TableCell::from("Title"));
        if show_folder {
            hdr.push(TableCell::from("Folder"));
        }
        if show_format {
            hdr.push(TableCell::from("Fmt"));
        }
        if show_time {
            hdr.push(TableCell::from(" Time"));
        }
        table = table.header(
            Row::new(hdr)
                .style(
                    Style::default()
                        .fg(ink(WARNING))
                        .add_modifier(Modifier::BOLD),
                )
                .bottom_margin(header_margin),
        );
    }

    let mut state = TableState::default()
        .with_selected(queue.selected().map(|_| selected_index))
        .with_offset(start);
    frame.render_stateful_widget(table, table_area, &mut state);

    let rows_area = if show_header {
        Rect {
            y: list_area.y + header_rows,
            height: list_area.height.saturating_sub(header_rows),
            ..list_area
        }
    } else {
        list_area
    };
    crate::ui::scroll::render_scrollbar(
        frame,
        rows_area,
        entries.len(),
        body_rows,
        state.offset(),
        opts.ascii,
    );
    (
        Some(ListHit {
            area: inner,
            rows_area,
            offset: state.offset(),
            len: entries.len(),
        }),
        filter_hit,
    )
}
