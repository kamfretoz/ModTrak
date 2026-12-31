pub(super) mod sources;
pub(super) mod split;

use std::time::{SystemTime, UNIX_EPOCH};

use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Cell, Paragraph, Row, Table, TableState},
};

use crate::{
    app::App,
    audio::State,
    library::{LibraryGroup, LibrarySort},
};

use super::{
    FOCUS, INFO, MUTED, PLAYING, TEXT, WARNING, browse_strip, clip_ellipsis, display_width,
    filter_bar::{self, FilterBarSpec},
    hit_map::{BrowserStripHit, FilterBarHit, FilterOwner, ListHit},
    ink, safe_text, scroll,
    text::format_mmss,
};

pub(super) fn pane_chrome(
    app: &App,
    title_budget: usize,
) -> (String, Option<(String, Color)>, Option<String>) {
    let total = app.library.len();
    let matched = app.library.filtered_len();
    let mut parts: Vec<String> = Vec::new();
    if app.library.scan.active {
        parts.push(format!("SCANNING {}", app.library.scan.scanned));
    }
    if app.library.group != LibraryGroup::All {
        parts.push(app.library.group.label().to_owned());
    }
    if app.library.sort != LibrarySort::NameAsc {
        parts.push(format!("sort: {}", app.library.sort.label(app.ascii_mode)));
    }
    let badge = if parts.is_empty() {
        None
    } else {
        let sep = if app.ascii_mode { " | " } else { " · " };
        let color = if !app.library.query.is_empty() && matched == 0 {
            WARNING
        } else {
            INFO
        };
        Some((parts.join(sep), color))
    };

    let count_suffix = if !app.library.query.is_empty() || app.library.group != LibraryGroup::All {
        format!(" ({matched}/{total})")
    } else {
        format!(" ({total})")
    };
    let badge_w = badge.as_ref().map_or(0, |(s, _)| display_width(s) + 3);
    let max_title = title_budget.saturating_sub(badge_w).max(12);
    let top_left =
        clip_ellipsis(&format!("Library{count_suffix}"), max_title, app.ascii_mode).into_owned();
    let err_owned = app
        .library
        .scan
        .error
        .as_ref()
        .map(|e| format!("! ERROR {}", safe_text(e)));
    (top_left, badge, err_owned)
}

pub(super) fn render_body(
    frame: &mut Frame<'_>,
    area: Rect,
    inner: Rect,
    app: &App,
    windowed: bool,
) -> (Option<ListHit>, Option<FilterBarHit>, BrowserStripHit) {
    let inner = super::density_inner(inner, app.ui_density);
    if inner.width == 0 || inner.height == 0 {
        return (None, None, BrowserStripHit::default());
    }

    let plain = super::is_plain_color(app);
    let total = app.library.len();
    let matched = app.library.filtered_len();
    let (strip_hit, filter_hit, list_area) = browse_strip::render(
        frame,
        inner,
        app,
        true,
        &FilterBarSpec {
            query: &app.library.query,
            active: app.library.filter_active,
            matched,
            total,
            match_index: None,
            owner: FilterOwner::Files,
            ascii: app.ascii_mode,
            plain,
            placeholder: Some("fmt: ch: fav: unplayed: dup:"),
        },
    );

    if list_area.width == 0 || list_area.height == 0 {
        return (
            Some(ListHit {
                area,
                rows_area: Rect::default(),
                offset: 0,
                len: 0,
            }),
            filter_hit,
            strip_hit,
        );
    }

    if matched == 0 {
        let (headline, hint): (String, Option<&'static str>) = if app.library_sources.is_empty() {
            (
                "No library folders configured".to_owned(),
                Some("Press 'e' to add folders, or 'M' on a folder in Files"),
            )
        } else if app.library.scan.active && total == 0 {
            (
                format!("Scanning library ({} files)...", app.library.scan.scanned),
                Some("Esc to cancel"),
            )
        } else if !app.library.query.is_empty() {
            (
                format!("No matches for \"{}\"", safe_text(&app.library.query)),
                Some("Esc to clear filter"),
            )
        } else {
            match app.library.group {
                LibraryGroup::Favorites => (
                    "No favorite tracks yet".to_owned(),
                    Some("Press '*' on any track to star it"),
                ),
                LibraryGroup::Recent => (
                    "No recently played tracks".to_owned(),
                    Some("Tracks appear here after you play them"),
                ),
                _ => (
                    "No supported tracks found".to_owned(),
                    Some("Press 'e' to manage folders or F5 to rescan"),
                ),
            }
        };
        let mid_y = list_area.y + list_area.height / 2;
        if let Some(hint_text) = hint
            && list_area.height >= 3
        {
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
            frame.render_widget(
                Paragraph::new(clip_ellipsis(
                    &headline,
                    usize::from(list_area.width),
                    app.ascii_mode,
                ))
                .alignment(Alignment::Center)
                .style(Style::default().fg(ink(app, TEXT))),
                head_area,
            );
            frame.render_widget(
                Paragraph::new(clip_ellipsis(
                    hint_text,
                    usize::from(list_area.width),
                    app.ascii_mode,
                ))
                .alignment(Alignment::Center)
                .style(Style::default().fg(ink(app, MUTED))),
                hint_area,
            );
        } else {
            let msg_area = Rect {
                x: list_area.x,
                y: mid_y,
                width: list_area.width,
                height: 1,
            };
            frame.render_widget(
                Paragraph::new(clip_ellipsis(
                    &headline,
                    usize::from(list_area.width),
                    app.ascii_mode,
                ))
                .alignment(Alignment::Center)
                .style(Style::default().fg(ink(app, MUTED))),
                msg_area,
            );
        }
        return (
            Some(ListHit {
                area,
                rows_area: list_area,
                offset: 0,
                len: 0,
            }),
            filter_hit,
            strip_hit,
        );
    }

    let show_header = windowed
        && list_area.height >= 4
        && app.ui_density != crate::persistence::UiDensity::Compact;
    let header_margin = crate::ui::density::list_header_margin(app.ui_density, list_area.height);
    let header_rows = if show_header { 1 + header_margin } else { 0 };
    let body_rows = usize::from(list_area.height.saturating_sub(header_rows));
    app.library.page_size.set(body_rows.max(1));
    let selected_pos = app.library.selected_filtered_index().unwrap_or(0);
    let offset = scroll::compute_offset_with(
        app.library.scroll_offset.get(),
        selected_pos,
        matched,
        body_rows,
        false,
        app.scrolloff,
    );
    app.library.scroll_offset.set(offset);

    let playing_path = app
        .queue
        .current()
        .and_then(|id| app.queue.entries().iter().find(|e| e.id == id))
        .map(|e| e.path.as_path());
    let playing_state = app.controller.as_ref().map(|c| c.current().state);
    let is_playing_active = matches!(playing_state, Some(State::Playing | State::Paused));
    let is_paused = matches!(playing_state, Some(State::Paused));
    let playing_glyph: String = if app.ascii_mode {
        ">".to_owned()
    } else if app.visual_state.reduced_motion || !is_playing_active || is_paused {
        "▸".to_owned()
    } else {
        const BARS: [char; 4] = ['▂', '▄', '▆', '▄'];
        BARS[((app.ui_fx.shimmer_phase * 2.5) as usize) % BARS.len()].to_string()
    };

    let width = usize::from(list_area.width);
    let show_format = width >= 34;
    let show_duration = width >= 44;
    let show_played = app.library.group == LibraryGroup::Recent && width >= 54;
    let show_folder = width >= 62;
    let show_channels = width >= 76;

    let now_secs = if show_played {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    } else {
        0
    };

    let end = (offset + body_rows).min(matched);
    let focused_pane = !windowed || app.focus == crate::app::Focus::Browser;
    let accent = ink(app, FOCUS);
    let playing_fg = ink(app, PLAYING);
    let warning_fg = ink(app, WARNING);
    let text_fg = ink(app, TEXT);
    let muted_fg = ink(app, MUTED);

    let col_spacing = crate::ui::density::list_col_spacing(app.ui_density);
    let table_area = crate::ui::widgets::scroll::content_area(list_area, matched, body_rows);
    let col_count = 2usize
        + usize::from(show_folder)
        + usize::from(show_channels)
        + usize::from(show_format)
        + usize::from(show_duration)
        + usize::from(show_played);
    let gaps = usize::from(col_spacing) * col_count.saturating_sub(1);
    let fixed_other = 3usize
        + if show_channels { 4 } else { 0 }
        + if show_format { 5 } else { 0 }
        + if show_duration { 6 } else { 0 }
        + if show_played { 6 } else { 0 }
        + gaps;
    let avail_for_title_and_folder = usize::from(table_area.width).saturating_sub(fixed_other);
    let folder_w: u16 = if show_folder {
        let mut title_max = 0usize;
        let mut folder_max = 6usize; // "Folder"
        for pos in offset..end {
            if let Some(entry) = app.library.entry_at_filtered(pos) {
                let title_len = if app.library.show_filenames {
                    crate::ui::text::display_width(&entry.file_name)
                } else {
                    let cleaned: String = entry.title.chars().filter(|c| !c.is_control()).collect();
                    let trimmed = cleaned.trim();
                    let name = if trimmed.is_empty() {
                        entry.file_name.as_str()
                    } else {
                        trimmed
                    };
                    crate::ui::text::display_width(name)
                };
                title_max = title_max.max(title_len);
                if let Some(folder_name) = entry.path.parent().and_then(|p| p.file_name()) {
                    let raw = folder_name.to_string_lossy();
                    let folder = safe_text(&raw);
                    folder_max = folder_max.max(crate::ui::text::display_width(&folder));
                }
            }
        }
        crate::ui::text::auto_fit_folder_width(
            avail_for_title_and_folder,
            title_max,
            folder_max,
            6,
            14,
        )
    } else {
        0
    };
    let title_budget = avail_for_title_and_folder
        .saturating_sub(usize::from(folder_w))
        .max(8);

    let rows: Vec<Row<'static>> = (offset..end)
        .filter_map(|pos| {
            let entry = app.library.entry_at_filtered(pos)?;
            let is_selected = pos == selected_pos;
            let is_playing = is_playing_active && playing_path == Some(entry.path.as_path());
            let in_queue = app.queue.contains_path(&entry.path);
            let sel_span = Span::styled(
                if is_selected {
                    if app.ascii_mode || plain { "|" } else { "│" }
                } else {
                    " "
                },
                Style::default().fg(if is_playing {
                    playing_fg
                } else if is_selected {
                    accent
                } else {
                    muted_fg
                }),
            );
            let status_span = if is_playing {
                Span::styled(playing_glyph.clone(), Style::default().fg(playing_fg))
            } else if in_queue {
                Span::styled(
                    if app.ascii_mode { "+" } else { "✓" },
                    Style::default().fg(playing_fg),
                )
            } else {
                Span::raw(" ")
            };
            let fav_span = if entry.favorite {
                Span::styled(
                    if app.ascii_mode { "*" } else { "★" },
                    Style::default().fg(warning_fg),
                )
            } else {
                Span::raw(" ")
            };
            let marker_cell = Cell::from(Line::from(vec![sel_span, status_span, fav_span]));

            let cleaned: String;
            let shown = if app.library.show_filenames {
                entry.file_name.as_str()
            } else {
                cleaned = entry.title.chars().filter(|c| !c.is_control()).collect();
                let trimmed = cleaned.trim();
                if trimmed.is_empty() {
                    entry.file_name.as_str()
                } else {
                    trimmed
                }
            };
            let title = crate::ui::text::safe_clip_ellipsis(shown, title_budget, app.ascii_mode)
                .into_owned();
            let title_fg = if is_playing {
                playing_fg
            } else if is_selected && focused_pane {
                accent
            } else {
                text_fg
            };
            let title_cell = if !app.library.query.is_empty() {
                let mut base_style = Style::default().fg(title_fg);
                if is_selected && focused_pane && !plain {
                    base_style = base_style.add_modifier(Modifier::BOLD);
                }
                let match_style = if plain {
                    Style::default().add_modifier(Modifier::UNDERLINED)
                } else {
                    Style::default()
                        .fg(ink(app, super::INFO))
                        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                };
                Cell::from(filter_bar::highlight_matches(
                    &title,
                    &app.library.query,
                    base_style,
                    match_style,
                ))
            } else {
                Cell::from(title).style(Style::default().fg(title_fg))
            };

            let mut cells = vec![marker_cell, title_cell];
            if show_folder {
                let folder = entry
                    .path
                    .parent()
                    .and_then(|p| p.file_name())
                    .map(|n| safe_text(&n.to_string_lossy()).into_owned())
                    .unwrap_or_default();
                cells.push(
                    Cell::from(
                        clip_ellipsis(&folder, usize::from(folder_w), app.ascii_mode).into_owned(),
                    )
                    .style(Style::default().fg(muted_fg)),
                );
            }
            if show_channels {
                let ch = if entry.channels > 0 {
                    format!("{:>4}", entry.channels)
                } else {
                    "   -".to_owned()
                };
                cells.push(Cell::from(ch).style(Style::default().fg(muted_fg)));
            }
            if show_format {
                cells.push(
                    Cell::from(
                        clip_ellipsis(&entry.format_tag(), 5, app.ascii_mode).into_owned(),
                    )
                    .style(Style::default().fg(muted_fg)),
                );
            }
            if show_duration {
                let dur = entry
                    .duration
                    .map(format_mmss)
                    .unwrap_or_else(|| "--:--".to_owned());
                cells.push(Cell::from(format!("{dur:>6}")).style(Style::default().fg(muted_fg)));
            }
            if show_played {
                let age = format_relative_age(entry.last_played_secs, now_secs);
                cells.push(Cell::from(format!("{age:>6}")).style(Style::default().fg(muted_fg)));
            }

            let row_style = if is_selected {
                if plain {
                    if focused_pane {
                        Style::default().add_modifier(Modifier::REVERSED)
                    } else {
                        Style::default().add_modifier(Modifier::BOLD)
                    }
                } else if focused_pane {
                    Style::default()
                        .bg(crate::ui::theme::SELECTED_ROW)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().bg(crate::ui::theme::RAISED)
                }
            } else {
                Style::default()
            };
            Some(Row::new(cells).style(row_style))
        })
        .collect();

    let mut constraints = vec![Constraint::Length(3), Constraint::Min(8)];
    if show_folder {
        constraints.push(Constraint::Length(folder_w));
    }
    if show_channels {
        constraints.push(Constraint::Length(4));
    }
    if show_format {
        constraints.push(Constraint::Length(5));
    }
    if show_duration {
        constraints.push(Constraint::Length(6));
    }
    if show_played {
        constraints.push(Constraint::Length(6));
    }

    let mut state = TableState::default();
    state.select(Some(selected_pos.saturating_sub(offset)));
    let mut table = Table::new(rows, constraints).column_spacing(col_spacing);
    if show_header {
        let name_label = if app.library.show_filenames {
            "Filename"
        } else {
            "Title"
        };
        let up = if app.ascii_mode { "^" } else { "▲" };
        let down = if app.ascii_mode { "v" } else { "▼" };
        let title_hdr: String = match (app.library.group, app.library.sort) {
            (LibraryGroup::ByFormat | LibraryGroup::Recent, _) => name_label.to_owned(),
            (_, LibrarySort::NameAsc) => format!("{name_label} {up}"),
            (_, LibrarySort::NameDesc) => format!("{name_label} {down}"),
            (_, LibrarySort::Format | LibrarySort::Duration | LibrarySort::Channels) => {
                name_label.to_owned()
            }
        };
        let ch_hdr = if !matches!(app.library.group, LibraryGroup::ByFormat | LibraryGroup::Recent)
            && app.library.sort == LibrarySort::Channels
        {
            format!("Ch {down}")
        } else {
            "  Ch".to_owned()
        };
        let fmt_hdr = if app.library.group == LibraryGroup::ByFormat
            || (app.library.group != LibraryGroup::Recent && app.library.sort == LibrarySort::Format)
        {
            format!("Fmt {up}")
        } else {
            "Fmt".to_owned()
        };
        let time_hdr =
            if !matches!(app.library.group, LibraryGroup::ByFormat | LibraryGroup::Recent)
                && app.library.sort == LibrarySort::Duration
            {
                format!("Time {down}")
            } else {
                "  Time".to_owned()
            };
        let played_hdr = format!("Age {down}");
        let mut hdr = vec![Cell::from(""), Cell::from(title_hdr)];
        if show_folder {
            hdr.push(Cell::from("Folder"));
        }
        if show_channels {
            hdr.push(Cell::from(ch_hdr));
        }
        if show_format {
            hdr.push(Cell::from(fmt_hdr));
        }
        if show_duration {
            hdr.push(Cell::from(time_hdr));
        }
        if show_played {
            hdr.push(Cell::from(played_hdr));
        }
        table = table.header(
            Row::new(hdr)
                .style(
                    Style::default()
                        .fg(ink(app, WARNING))
                        .add_modifier(Modifier::BOLD),
                )
                .bottom_margin(header_margin),
        );
    }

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
    crate::ui::widgets::scroll::render_scrollbar(
        frame,
        rows_area,
        matched,
        body_rows,
        offset,
        app.ascii_mode,
    );

    (
        Some(ListHit {
            area,
            rows_area,
            offset,
            len: matched,
        }),
        filter_hit,
        strip_hit,
    )
}

fn format_relative_age(timestamp_secs: u64, now_secs: u64) -> String {
    if timestamp_secs == 0 {
        return "--".to_owned();
    }
    let diff = now_secs.saturating_sub(timestamp_secs);
    if diff < 60 {
        "now".to_owned()
    } else if diff < 3_600 {
        format!("{}m", diff / 60)
    } else if diff < 86_400 {
        format!("{}h", diff / 3_600)
    } else if diff < 86_400 * 30 {
        format!("{}d", diff / 86_400)
    } else if diff < 86_400 * 365 {
        format!("{}mo", diff / (86_400 * 30))
    } else {
        format!("{}y", diff / (86_400 * 365))
    }
}
