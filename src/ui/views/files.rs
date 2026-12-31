use ratatui::{
    Frame,
    layout::{Constraint, Rect},
    style::{Color, Modifier, Style},
    widgets::{Cell, Paragraph, Row, Table, TableState},
};

use crate::ui::{
    FOCUS, INFO, MUTED, PLAYING, TEXT, WARNING, browse_strip, clip_ellipsis, display_width,
    filter_bar::{self, FilterBarSpec},
    hit_map::{BrowserStripHit, FilterBarHit, FilterOwner, ListHit},
    ink, safe_text,
    text::format_ext,
};
use crate::{
    app::App,
    audio::State,
    files::{Browser, SortOrder},
};

pub(in crate::ui) fn pane_chrome(
    app: &App,
    browser: &Browser,
    title_budget: usize,
) -> (String, Option<(String, Color)>, Option<String>) {
    let (matched, total) = browser.counts();
    let badge = if browser.loading && total > 0 {
        Some(("loading...".to_owned(), INFO))
    } else if !browser.loading {
        let mut parts: Vec<String> = Vec::new();
        if browser.sort != SortOrder::NameAsc {
            parts.push(format!("sort: {}", browser.sort.label(app.ascii_mode)));
        }
        if browser.hidden {
            parts.push(if app.ascii_mode {
                "hidden".to_owned()
            } else {
                ".*".to_owned()
            });
        }
        if parts.is_empty() {
            None
        } else {
            let sep = if app.ascii_mode { " | " } else { " · " };
            let color = if !browser.query.is_empty() && matched == 0 {
                WARNING
            } else {
                INFO
            };
            Some((parts.join(sep), color))
        }
    } else {
        None
    };
    let badge_w = badge.as_ref().map_or(0, |(s, _)| display_width(s) + 3);
    let max_title = title_budget.saturating_sub(badge_w).max(12);
    let count_suffix = if !browser.query.is_empty() {
        format!(" ({matched}/{total})")
    } else {
        format!(" ({total})")
    };
    let top_left =
        clip_ellipsis(&format!("Files{count_suffix}"), max_title, app.ascii_mode).into_owned();
    let err_owned = (!matches!(app.overlay, crate::app::Overlay::Bank(_)))
        .then(|| {
            browser
                .error
                .as_ref()
                .map(|e| format!("! ERROR {}", safe_text(e)))
        })
        .flatten();
    (top_left, badge, err_owned)
}

pub(in crate::ui) fn render_body(
    frame: &mut Frame<'_>,
    area: Rect,
    inner: Rect,
    app: &App,
    browser: &Browser,
    windowed: bool,
) -> (Option<ListHit>, Option<FilterBarHit>, BrowserStripHit) {
    let visible = browser.visible();
    let selected = browser.selected().map(|entry| &entry.path);
    let position = visible
        .iter()
        .position(|entry| Some(&entry.path) == selected)
        .unwrap_or(0);

    let inner = crate::ui::density_inner(inner, app.ui_density);
    if inner.width == 0 || inner.height == 0 {
        return (None, None, BrowserStripHit::default());
    }

    let plain = crate::ui::is_plain_color(app);
    let (matched, total) = browser.counts();
    let (strip_hit, filter_hit, list_area) = browse_strip::render(
        frame,
        inner,
        app,
        false,
        &FilterBarSpec {
            query: &browser.query,
            active: browser.filter_active,
            matched,
            total,
            match_index: None,
            owner: FilterOwner::Files,
            ascii: app.ascii_mode,
            plain,
            placeholder: None,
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

    if visible.is_empty() {
        let msg = if browser.loading {
            "Loading...".to_owned()
        } else if !browser.query.is_empty() {
            filter_bar::no_matches_message(&browser.query, list_area.width, app.ascii_mode)
        } else {
            "No audio files".to_owned()
        };
        crate::ui::chrome::render_centered_message(
            frame,
            list_area,
            &msg,
            app.ascii_mode,
            Style::default().fg(ink(app, MUTED)),
        );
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

    let playing_path = active_playing_path(app);
    let focused_pane = !windowed || app.focus == crate::app::Focus::Browser;
    let show_header = windowed
        && list_area.height >= 4
        && app.ui_density != crate::persistence::UiDensity::Compact;
    let show_format = list_area.width >= 30;
    let emergency = !windowed && list_area.height <= 4;

    let rows: Vec<Row<'static>> = visible
        .iter()
        .map(|entry| {
            let is_sel = Some(&entry.path) == selected;
            let is_playing = !entry.directory
                && !entry.parent
                && playing_path.as_deref() == Some(entry.path.as_path());
            let in_queue =
                !entry.directory && !entry.parent && app.queue.contains_path(&entry.path);
            let is_lib_dir = entry.directory
                && !entry.parent
                && app.find_library_source_index(&entry.path).is_some();

            let sel_mark = if emergency {
                if is_sel { "F" } else { " " }
            } else if is_sel {
                if plain { ">" } else { "│" }
            } else {
                " "
            };
            let type_or_status = if entry.parent {
                if app.ascii_mode { ".." } else { "↩ " }
            } else if entry.directory {
                if app.ascii_mode { "/ " } else { "› " }
            } else if is_playing {
                if app.ascii_mode { "* " } else { "▸ " }
            } else if in_queue {
                if app.ascii_mode { "+ " } else { "✓ " }
            } else {
                "  "
            };
            let prefix_text = format!("{sel_mark}{type_or_status}");

            let base_name = if entry.parent {
                std::borrow::Cow::Borrowed("../")
            } else if entry.directory {
                let safe = safe_text(&entry.name);
                if safe.ends_with(['/', '\\']) {
                    std::borrow::Cow::Owned(safe.into_owned())
                } else {
                    std::borrow::Cow::Owned(format!("{safe}/"))
                }
            } else {
                std::borrow::Cow::Owned(safe_text(&entry.name).into_owned())
            };
            let name_str: std::borrow::Cow<'_, str> = if is_lib_dir {
                std::borrow::Cow::Owned(format!("{base_name} [LIB]"))
            } else {
                base_name
            };

            let fmt_str = if entry.parent {
                std::borrow::Cow::Borrowed("")
            } else if entry.directory {
                std::borrow::Cow::Borrowed("DIR")
            } else {
                format_ext(&entry.path)
            };

            let sel_style = if is_playing {
                Style::default()
                    .fg(ink(app, PLAYING))
                    .add_modifier(Modifier::BOLD)
            } else if is_sel && focused_pane {
                Style::default()
                    .fg(ink(app, FOCUS))
                    .add_modifier(Modifier::BOLD)
            } else if entry.directory && !entry.parent {
                Style::default().fg(ink(app, INFO))
            } else if entry.parent {
                Style::default().fg(ink(app, MUTED))
            } else {
                Style::default().fg(ink(app, TEXT))
            };

            let name_cell = if !browser.query.is_empty() && !entry.parent {
                let match_style = if plain {
                    sel_style.add_modifier(Modifier::UNDERLINED | Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(ink(app, WARNING))
                        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                };
                Cell::from(filter_bar::highlight_matches(
                    &name_str,
                    &browser.query,
                    sel_style,
                    match_style,
                ))
            } else {
                Cell::from(name_str).style(sel_style)
            };

            let prefix_color = if is_playing {
                PLAYING
            } else if is_sel && focused_pane {
                FOCUS
            } else if in_queue {
                PLAYING
            } else if entry.directory && !entry.parent {
                INFO
            } else {
                MUTED
            };
            let fmt_color = if is_playing {
                PLAYING
            } else if is_sel && focused_pane {
                FOCUS
            } else {
                MUTED
            };

            let mut cells = vec![
                Cell::from(prefix_text).style(Style::default().fg(ink(app, prefix_color))),
                name_cell,
            ];
            if show_format {
                cells.push(Cell::from(fmt_str).style(Style::default().fg(ink(app, fmt_color))));
            }
            let row_style = if is_sel {
                if plain {
                    if focused_pane {
                        Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
                    } else {
                        Style::default().add_modifier(Modifier::BOLD)
                    }
                } else if focused_pane {
                    Style::default().bg(crate::ui::palette::SELECTED_ROW)
                } else {
                    Style::default().bg(crate::ui::palette::RAISED)
                }
            } else {
                Style::default()
            };
            Row::new(cells).style(row_style)
        })
        .collect();

    let mut widths = vec![Constraint::Length(3), Constraint::Min(8)];
    if show_format {
        widths.push(Constraint::Length(6));
    }

    let col_spacing = crate::ui::density::list_col_spacing(app.ui_density);
    let header_margin = crate::ui::density::list_header_margin(app.ui_density, list_area.height);
    let header_rows = if show_header { 1 + header_margin } else { 0 };
    let mut table = Table::new(rows, widths).column_spacing(col_spacing);
    if show_header {
        let name_hdr = match browser.sort {
            SortOrder::NameAsc => {
                if app.ascii_mode {
                    "Name ^"
                } else {
                    "Name ▲"
                }
            }
            SortOrder::NameDesc => {
                if app.ascii_mode {
                    "Name v"
                } else {
                    "Name ▼"
                }
            }
            SortOrder::Format => "Name",
        };
        let fmt_hdr = match browser.sort {
            SortOrder::Format => {
                if app.ascii_mode {
                    "Fmt ^"
                } else {
                    "Fmt ▲"
                }
            }
            _ => "Fmt",
        };
        let mut hdr = vec![Cell::from(""), Cell::from(name_hdr)];
        if show_format {
            hdr.push(Cell::from(fmt_hdr));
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

    let body_rows = usize::from(list_area.height.saturating_sub(header_rows));
    browser.page_size.set(body_rows.max(1));
    let offset = crate::ui::scroll::compute_offset_with(
        browser.scroll_offset.get(),
        position,
        visible.len(),
        body_rows,
        browser.center_on_next_draw.take(),
        app.scrolloff,
    );
    browser.scroll_offset.set(offset);
    let mut state = TableState::default()
        .with_selected(Some(position))
        .with_offset(offset);
    let table_area = crate::ui::scroll::content_area(list_area, visible.len(), body_rows);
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

    if visible.len() == 1 && visible[0].parent && body_rows >= 2 && !browser.loading {
        let hint_area = Rect {
            x: rows_area.x.saturating_add(4),
            y: rows_area.y.saturating_add(1),
            width: rows_area.width.saturating_sub(4),
            height: 1,
        };
        if hint_area.width >= 10 {
            let msg = if !browser.query.is_empty() {
                filter_bar::no_matches_message(&browser.query, hint_area.width, app.ascii_mode)
            } else {
                "No audio files".to_owned()
            };
            frame.render_widget(
                Paragraph::new(msg)
                    .alignment(ratatui::layout::Alignment::Center)
                    .style(Style::default().fg(ink(app, MUTED))),
                hint_area,
            );
        }
    }

    crate::ui::scroll::render_scrollbar(
        frame,
        rows_area,
        visible.len(),
        body_rows,
        state.offset(),
        app.ascii_mode,
    );
    (
        Some(ListHit {
            area,
            rows_area,
            offset: state.offset(),
            len: visible.len(),
        }),
        filter_hit,
        strip_hit,
    )
}

fn active_playing_path(app: &App) -> Option<std::path::PathBuf> {
    if let Some(controller) = &app.controller {
        let snap = controller.current();
        if matches!(
            snap.state,
            State::Playing | State::Paused | State::Loading | State::Seeking
        ) && let Some(track) = snap.track
        {
            return Some(track.path().to_path_buf());
        }
    }
    None
}
