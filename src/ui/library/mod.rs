pub(super) mod sources;
pub(super) mod split;

use ratatui::{
    Frame,
    layout::{Alignment, Constraint, Rect},
    style::{Color, Modifier, Style},
    widgets::{Cell, Paragraph, Row, Table, TableState},
};

use crate::{app::App, audio::State, files::SortOrder, library::LibraryGroup};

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
    if app.library.sort != SortOrder::NameAsc {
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
        let msg = if app.library_sources.is_empty() {
            "No library folders configured. Press 'e' to add a folder or 'M' in Files.".to_owned()
        } else if app.library.scan.active && total == 0 {
            format!(
                "Scanning library folders ({})... Esc to cancel",
                app.library.scan.scanned
            )
        } else if !app.library.query.is_empty() {
            format!(
                "No matches for \"{}\" — Esc to clear",
                safe_text(&app.library.query)
            )
        } else {
            match app.library.group {
                LibraryGroup::Favorites => {
                    "No favorite tracks yet. Press '*' on a track.".to_owned()
                }
                LibraryGroup::Recent => "No recently played tracks yet.".to_owned(),
                _ => "No supported tracks found in configured folders.".to_owned(),
            }
        };
        let msg_area = Rect {
            x: list_area.x,
            y: list_area.y + list_area.height / 2,
            width: list_area.width,
            height: 1,
        };
        frame.render_widget(
            Paragraph::new(clip_ellipsis(
                &msg,
                usize::from(list_area.width),
                app.ascii_mode,
            ))
            .alignment(Alignment::Center)
            .style(Style::default().fg(ink(app, MUTED))),
            msg_area,
        );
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
    let is_playing_active = app
        .controller
        .as_ref()
        .is_some_and(|c| matches!(c.current().state, State::Playing | State::Paused));

    let width = usize::from(list_area.width);
    let show_folder = width >= 60;
    let show_duration = width >= 44;
    let show_format = width >= 34;

    let end = (offset + body_rows).min(matched);
    let focused_pane = !windowed || app.focus == crate::app::Focus::Browser;
    let accent = ink(app, FOCUS);
    let playing_fg = ink(app, PLAYING);
    let text_fg = ink(app, TEXT);
    let muted_fg = ink(app, MUTED);

    let col_spacing = crate::ui::density::list_col_spacing(app.ui_density);
    let table_area = crate::ui::widgets::scroll::content_area(list_area, matched, body_rows);
    let col_count =
        2usize + usize::from(show_folder) + usize::from(show_format) + usize::from(show_duration);
    let gaps = usize::from(col_spacing) * col_count.saturating_sub(1);
    let fixed_other =
        2usize + if show_format { 5 } else { 0 } + if show_duration { 6 } else { 0 } + gaps;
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
            let marker = match (is_selected, is_playing, entry.favorite, in_queue) {
                (true, true, _, _) => {
                    if app.ascii_mode {
                        ">*"
                    } else {
                        "│▸"
                    }
                }
                (true, false, true, _) => {
                    if app.ascii_mode {
                        ">*"
                    } else {
                        "│★"
                    }
                }
                (true, false, false, true) => {
                    if app.ascii_mode {
                        ">+"
                    } else {
                        "│✓"
                    }
                }
                (true, false, false, false) => {
                    if app.ascii_mode {
                        "> "
                    } else {
                        "│ "
                    }
                }
                (false, true, _, _) => {
                    if app.ascii_mode {
                        " *"
                    } else {
                        " ▸"
                    }
                }
                (false, false, true, _) => {
                    if app.ascii_mode {
                        " *"
                    } else {
                        " ★"
                    }
                }
                (false, false, false, true) => {
                    if app.ascii_mode {
                        " +"
                    } else {
                        " ✓"
                    }
                }
                (false, false, false, false) => "  ",
            };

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

            let mut cells = vec![
                Cell::from(marker).style(Style::default().fg(if is_playing || in_queue {
                    playing_fg
                } else if is_selected {
                    accent
                } else {
                    muted_fg
                })),
                title_cell,
            ];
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
            if show_format {
                cells.push(
                    Cell::from(crate::ui::text::format_ext(&entry.path))
                        .style(Style::default().fg(muted_fg)),
                );
            }
            if show_duration {
                let dur = entry
                    .duration
                    .map(format_mmss)
                    .unwrap_or_else(|| "--:--".to_owned());
                cells.push(Cell::from(dur).style(Style::default().fg(muted_fg)));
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

    let mut constraints = vec![Constraint::Length(2), Constraint::Min(8)];
    if show_folder {
        constraints.push(Constraint::Length(folder_w));
    }
    if show_format {
        constraints.push(Constraint::Length(5));
    }
    if show_duration {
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
        let title_hdr: String = match (app.library.group, app.library.sort) {
            (LibraryGroup::ByFormat | LibraryGroup::Recent, _) | (_, SortOrder::Format) => {
                name_label.to_owned()
            }
            (_, SortOrder::NameAsc) => {
                if app.ascii_mode {
                    format!("{name_label} ^")
                } else {
                    format!("{name_label} ▲")
                }
            }
            (_, SortOrder::NameDesc) => {
                if app.ascii_mode {
                    format!("{name_label} v")
                } else {
                    format!("{name_label} ▼")
                }
            }
        };
        let fmt_hdr = if app.library.group == LibraryGroup::ByFormat
            || app.library.sort == SortOrder::Format
        {
            if app.ascii_mode { "Fmt ^" } else { "Fmt ▲" }
        } else {
            "Fmt"
        };
        let mut hdr = vec![Cell::from(""), Cell::from(title_hdr)];
        if show_folder {
            hdr.push(Cell::from("Folder"));
        }
        if show_format {
            hdr.push(Cell::from(fmt_hdr));
        }
        if show_duration {
            hdr.push(Cell::from("Time"));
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
