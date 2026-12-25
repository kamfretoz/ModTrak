use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Borders, Clear, Paragraph},
};

use crate::{
    app::{App, Overlay},
    platform::logging::{self, LogEntry, LogFilter},
};

use crate::ui::{
    FOCUS, INFO, MUTED, TEXT,
    chrome::{BorderChrome, render_border_chrome},
    clip_ellipsis, display_width,
    hit_map::LogsHit,
    ink,
    overlays::push_text_cursor_spans,
    palette::{DIVIDER, ERROR, PLAYING, RAISED, WARNING},
    rounded_block, safe_text, scroll,
};

fn level_tag(level: log::Level) -> &'static str {
    match level {
        log::Level::Error => "ERR",
        log::Level::Warn => "WRN",
        log::Level::Info => "INF",
        log::Level::Debug => "DBG",
        log::Level::Trace => "TRC",
    }
}

fn level_style(app: &App, level: log::Level) -> Style {
    match level {
        log::Level::Error => Style::default()
            .fg(ink(app, ERROR))
            .add_modifier(Modifier::BOLD),
        log::Level::Warn => Style::default().fg(ink(app, WARNING)),
        log::Level::Info => Style::default().fg(ink(app, INFO)),
        log::Level::Debug | log::Level::Trace => Style::default().fg(ink(app, MUTED)),
    }
}

fn compact_target(target: &str) -> &str {
    target
        .strip_prefix("modtrak::")
        .or_else(|| target.strip_prefix("modtrak_"))
        .unwrap_or(target)
}

fn format_log_line(app: &App, entry: &LogEntry, max_width: usize) -> Line<'static> {
    let ts = format!("[{}] ", logging::format_elapsed(entry.elapsed));
    let tag = format!("{} ", level_tag(entry.level));
    let target = compact_target(&entry.target);
    let target_part = if target.is_empty() {
        String::new()
    } else {
        format!("{target}: ")
    };

    let prefix_w = display_width(&ts) + display_width(&tag);
    let mut spans = vec![
        Span::styled(ts, Style::default().fg(ink(app, MUTED))),
        Span::styled(tag, level_style(app, entry.level)),
    ];

    let rem = max_width.saturating_sub(prefix_w);
    if rem == 0 {
        return Line::from(spans);
    }

    let target_safe = safe_text(&target_part).into_owned();
    let target_w = display_width(&target_safe);
    if target_w < rem && !target_safe.is_empty() {
        spans.push(Span::styled(
            target_safe,
            Style::default().fg(ink(app, MUTED)),
        ));
        let msg_max = rem.saturating_sub(target_w);
        let msg = crate::ui::text::safe_clip_ellipsis(&entry.message, msg_max, app.ascii_mode)
            .into_owned();
        spans.push(Span::styled(msg, Style::default().fg(ink(app, TEXT))));
    } else {
        let combined = if target_part.is_empty() {
            safe_text(&entry.message)
        } else {
            std::borrow::Cow::Owned(format!("{target_safe}{}", safe_text(&entry.message)))
        };
        let clipped = clip_ellipsis(&combined, rem, app.ascii_mode);
        spans.push(Span::styled(
            clipped.into_owned(),
            Style::default().fg(ink(app, TEXT)),
        ));
    }

    Line::from(spans)
}

pub(in crate::ui) fn render(frame: &mut Frame<'_>, app: &mut App, main: Rect) {
    if main.width == 0 || main.height == 0 {
        return;
    }

    let Overlay::Logs(logs_snapshot) = &app.overlay else {
        return;
    };
    let filter = logs_snapshot.filter;
    let follow = logs_snapshot.follow;
    let query = logs_snapshot.query.clone();
    let search_active = logs_snapshot.search_active;
    let mut scroll_pos = logs_snapshot.scroll;

    let inset = if main.width >= 60 {
        2
    } else {
        u16::from(main.width >= 40)
    };
    let available = main.width.saturating_sub(2 * inset);
    let area = Rect {
        x: main.x + inset,
        width: available,
        ..main
    };
    app.hit_map.overlay_box = Some(area);

    let border = area.width >= 32 && area.height >= 6;
    frame.render_widget(Clear, area);
    let block = rounded_block(
        app,
        if border { Borders::ALL } else { Borders::NONE },
        FOCUS,
        true,
    );
    let inner = block.inner(area);
    frame.render_widget(
        block.style(if app.ascii_mode {
            Style::default()
        } else {
            Style::default().bg(RAISED).fg(TEXT)
        }),
        area,
    );

    let entries = logging::snapshot_filtered(filter, &query);
    let total = entries.len();

    if border {
        let sep = if app.ascii_mode { "|" } else { "·" };
        let status_label = if follow { "FOLLOW" } else { "PAUSED" };
        let status_color = if follow { PLAYING } else { WARNING };
        let top_right_text = format!("{status_label} {sep} {total}");
        let scroll_hint = if app.vim_keys() { "j/k" } else { "↑/↓" };
        let hints: &[(&str, &str)] = if search_active {
            &[("Enter", "apply"), ("Esc", "cancel")]
        } else {
            &[
                ("1-4", "level"),
                (scroll_hint, "scroll"),
                ("/", "filter"),
                ("t", "follow"),
                ("c", "clear"),
                ("Esc", "close"),
            ]
        };
        render_border_chrome(
            frame.buffer_mut(),
            app.ascii_mode,
            area,
            &BorderChrome {
                top_left: "Logs",
                top_right: Some((&top_right_text, status_color)),
                left_bottom: None,
                center_bottom: None,
                density: app.ui_density,
                hints,
            },
        );
    }

    if inner.height == 0 {
        return;
    }

    // Row 0: level filter tabs
    let tabs_rect = Rect { height: 1, ..inner };
    let mut tab_hits = Vec::new();
    let divider = if inner.width < 46 {
        " "
    } else if app.ascii_mode {
        " | "
    } else {
        " │ "
    };
    let numbered = inner.width >= 44;
    let mut tab_spans = Vec::new();
    let mut cursor_x = tabs_rect.x;
    for (index, item) in LogFilter::ALL.iter().enumerate() {
        if index > 0 {
            let dw = display_width(divider) as u16;
            tab_spans.push(Span::styled(divider, Style::default().fg(ink(app, MUTED))));
            cursor_x = cursor_x.saturating_add(dw);
        }
        let active = *item == filter;
        let label = match (numbered, active && app.ascii_mode) {
            (true, true) => format!("[{} {}]", index + 1, item.label()),
            (true, false) => format!(" {} {} ", index + 1, item.label()),
            (false, true) => format!("[{}]", item.label()),
            (false, false) => format!(" {} ", item.label()),
        };
        let w = display_width(&label) as u16;
        if cursor_x < tabs_rect.right() {
            tab_hits.push((
                Rect::new(
                    cursor_x,
                    tabs_rect.y,
                    w.min(tabs_rect.right().saturating_sub(cursor_x)),
                    1,
                ),
                index,
            ));
        }
        cursor_x = cursor_x.saturating_add(w);
        let style = if active {
            Style::default()
                .fg(ink(app, FOCUS))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(ink(app, MUTED))
        };
        tab_spans.push(Span::styled(label, style));
    }
    frame.render_widget(Paragraph::new(Line::from(tab_spans)), tabs_rect);

    let mut next_y = inner.y + 1;
    let bottom_y = inner.bottom();

    // Optional search/filter bar row
    if (search_active || !query.is_empty()) && next_y < bottom_y {
        let search_rect = Rect {
            y: next_y,
            height: 1,
            ..inner
        };
        next_y += 1;
        if search_active {
            let mut spans = vec![Span::styled(
                "Filter: ",
                Style::default().fg(ink(app, FOCUS)),
            )];
            push_text_cursor_spans(
                &mut spans,
                app,
                &query,
                query.len(),
                Style::default().fg(ink(app, TEXT)),
                Style::default().fg(ink(app, FOCUS)),
            );
            frame.render_widget(Paragraph::new(Line::from(spans)), search_rect);
        } else {
            let line = Line::from(vec![
                Span::styled("Filter: ", Style::default().fg(ink(app, MUTED))),
                Span::styled(
                    crate::ui::text::safe_clip_ellipsis(
                        &query,
                        usize::from(search_rect.width).saturating_sub(8),
                        app.ascii_mode,
                    )
                    .into_owned(),
                    Style::default().fg(ink(app, TEXT)),
                ),
            ]);
            frame.render_widget(Paragraph::new(line), search_rect);
        }
    }

    // Optional horizontal divider
    if next_y + 1 < bottom_y {
        let div_rect = Rect {
            y: next_y,
            height: 1,
            ..inner
        };
        next_y += 1;
        let ch = if app.ascii_mode { "-" } else { "─" };
        let rule = ch.repeat(usize::from(div_rect.width));
        frame.render_widget(
            Paragraph::new(rule).style(Style::default().fg(ink(app, DIVIDER))),
            div_rect,
        );
    }

    let body = Rect {
        y: next_y,
        height: bottom_y.saturating_sub(next_y),
        ..inner
    };
    app.hit_map.logs = Some(LogsHit {
        tabs: tab_hits,
        body,
    });
    if body.height == 0 {
        return;
    }

    let visible_rows = usize::from(body.height);
    let max_offset = total.saturating_sub(visible_rows);
    let offset = if follow {
        scroll_pos = max_offset;
        max_offset
    } else {
        scroll_pos = scroll_pos.min(max_offset);
        scroll_pos
    };
    if let Overlay::Logs(logs) = &mut app.overlay {
        logs.scroll = scroll_pos;
    }

    let content_rect = scroll::content_area(body, total, visible_rows);
    if entries.is_empty() {
        let msg = if logging::total_count() == 0 {
            "No log entries yet"
        } else {
            "No logs match filter"
        };
        frame.render_widget(
            Paragraph::new(msg).style(Style::default().fg(ink(app, MUTED))),
            content_rect,
        );
    } else {
        let max_w = usize::from(content_rect.width);
        let lines: Vec<Line<'static>> = entries
            .iter()
            .skip(offset)
            .take(visible_rows)
            .map(|entry| format_log_line(app, entry, max_w))
            .collect();
        frame.render_widget(Paragraph::new(lines), content_rect);
        scroll::render_scrollbar(frame, body, total, visible_rows, offset, app.ascii_mode);
    }
}
