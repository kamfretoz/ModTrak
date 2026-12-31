use ratatui::{
    Frame,
    layout::{Constraint, Rect},
    style::{Color, Modifier, Style},
    widgets::{Cell, Row, Table, TableState},
};

use crate::ui::{
    ERROR, FOCUS, INFO, MUTED, PLAYING, TEXT, WARNING, browse_strip,
    chassis::ChassisLayout,
    chrome::{PaneContext, PanelChrome, render_panel_frame},
    filter_bar::{self, FilterBarSpec},
    hit_map::{BrowserStripHit, FilterBarHit, FilterOwner, ListHit},
    info_panel::{self, InfoPanelHit, InspectorTarget},
    ink, safe_text,
    text::format_total_duration,
};
use crate::{
    app::{App, PlaylistSort},
    persistence::SavedPlaylistSummary,
};

pub(in crate::ui) fn pane_chrome(app: &App) -> (String, Option<(String, Color)>, Option<String>) {
    let (matched, total) = app.playlists.counts();
    let top_left = if !app.playlists.query.is_empty() {
        format!("Playlists ({matched}/{total})")
    } else {
        format!("Playlists ({total})")
    };
    let sep = if app.ascii_mode { " | " } else { " · " };
    let mut parts: Vec<String> = Vec::new();
    if app.playlists.sort != PlaylistSort::Name {
        parts.push(format!("sort: {}", app.playlists.sort.label()));
    }
    if app.playlists.truncated {
        parts.push("first 500 shown".to_owned());
    }
    if app.playlists.loading && !app.playlists.entries.is_empty() {
        parts.push("loading...".to_owned());
    }
    let badge = (!parts.is_empty()).then(|| {
        let color = if (!app.playlists.query.is_empty() && matched == 0)
            || (app.playlists.truncated && app.playlists.query.is_empty())
        {
            WARNING
        } else {
            INFO
        };
        (parts.join(sep), color)
    });
    let err_owned = app
        .playlists
        .error
        .as_ref()
        .map(|e| format!("! ERROR {}", safe_text(e)));
    (top_left, badge, err_owned)
}

pub(in crate::ui) fn selected_error(app: &App) -> Option<String> {
    let selected = app.playlists.selected.as_deref();
    let entry = selected
        .and_then(|sel| app.playlists.filtered_entries().find(|e| e.name == sel))
        .or_else(|| app.playlists.filtered_entries().next())?;
    entry
        .error
        .as_ref()
        .map(|e| format!("! Corrupt: {}", safe_text(e)))
}

pub(in crate::ui) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    chassis: Option<ChassisLayout>,
    app: &App,
    pane: &PaneContext<'_>,
    in_split: bool,
) -> (
    Option<ListHit>,
    Option<FilterBarHit>,
    Option<InfoPanelHit>,
    Option<BrowserStripHit>,
) {
    if area.width == 0 || area.height == 0 {
        return (None, None, None, None);
    }

    let (top_left, badge, err_owned) = pane_chrome(app);
    let sel_err = err_owned.is_none().then(|| selected_error(app)).flatten();
    let bot_left = err_owned
        .as_deref()
        .map(|e| (e, ERROR))
        .or_else(|| pane.left_bottom.filter(|(m, _)| m.starts_with('!')))
        .or_else(|| sel_err.as_deref().map(|e| (e, WARNING)))
        .or(pane.left_bottom);
    let inner = render_panel_frame(
        frame,
        area,
        chassis,
        app.ascii_mode,
        pane.windowed,
        &PanelChrome {
            chassis_title: "Playlists",
            top_left: &top_left,
            top_right: badge.as_ref().map(|(s, c)| (s.as_str(), *c)),
            left_bottom: bot_left,
            center_bottom: None,
            frozen: app.visual_state.frozen,
            focused: pane.focused,
            density: app.ui_density,
            hints: pane.hints,
        },
    );

    let (list_inner, ins_rect) = info_panel::split_for_inspector(
        inner,
        app.info_panel && pane.focused,
        in_split,
        app.ui_density,
    );
    let (list_hit, filter_hit, strip_hit) =
        render_body(frame, area, list_inner, app, pane.windowed);
    let info_hit =
        ins_rect.map(|rect| info_panel::render(frame, rect, app, InspectorTarget::Playlists));
    (list_hit, filter_hit, info_hit, strip_hit)
}

pub(in crate::ui) fn render_body(
    frame: &mut Frame<'_>,
    area: Rect,
    inner: Rect,
    app: &App,
    windowed: bool,
) -> (
    Option<ListHit>,
    Option<FilterBarHit>,
    Option<BrowserStripHit>,
) {
    let filtered: Vec<&SavedPlaylistSummary> = app.playlists.filtered_entries().collect();

    let inner = crate::ui::density_inner(inner, app.ui_density);
    if inner.width == 0 || inner.height == 0 {
        return (None, None, None);
    }

    let plain = crate::ui::is_plain_color(app);
    let (matched, total) = app.playlists.counts();
    let (filter_hit, mut list_area) = filter_bar::render_if_visible(
        frame,
        inner,
        &FilterBarSpec {
            query: &app.playlists.query,
            active: app.playlists.filter_active,
            matched,
            total,
            match_index: None,
            owner: FilterOwner::Playlists,
            ascii: app.ascii_mode,
            plain,
            placeholder: None,
        },
        2,
    );
    let strip_hit = if filter_hit.is_none() && list_area.height >= 4 {
        let strip_row = Rect {
            height: 1,
            ..list_area
        };
        let hit = browse_strip::render_playlists_strip(frame, strip_row, app);
        let gap = crate::ui::density::strip_gap(app.ui_density, list_area.height.saturating_sub(1));
        list_area = Rect {
            y: list_area.y + 1 + gap,
            height: list_area.height.saturating_sub(1 + gap),
            ..list_area
        };
        Some(hit)
    } else {
        None
    };
    if filter_hit.is_some() {
        let gap = crate::ui::density::strip_gap(app.ui_density, list_area.height);
        list_area = Rect {
            y: list_area.y + gap,
            height: list_area.height.saturating_sub(gap),
            ..list_area
        };
    }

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

    if app.playlists.loading && app.playlists.entries.is_empty() {
        crate::ui::chrome::render_centered_message(
            frame,
            list_area,
            "Loading...",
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

    if filtered.is_empty() {
        if !app.playlists.query.is_empty() {
            let msg = filter_bar::no_matches_message(
                &app.playlists.query,
                list_area.width,
                app.ascii_mode,
            );
            crate::ui::chrome::render_centered_message(
                frame,
                list_area,
                &msg,
                app.ascii_mode,
                Style::default().fg(ink(app, WARNING)),
            );
        } else if list_area.height >= 3 && list_area.width >= 38 {
            let mid_y = list_area.y + list_area.height / 2;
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
                ratatui::widgets::Paragraph::new("No playlists yet")
                    .alignment(ratatui::layout::Alignment::Center)
                    .style(Style::default().fg(ink(app, TEXT))),
                head_area,
            );
            frame.render_widget(
                ratatui::widgets::Paragraph::new("Press Ctrl+S to save the current queue")
                    .alignment(ratatui::layout::Alignment::Center)
                    .style(Style::default().fg(ink(app, MUTED))),
                hint_area,
            );
        } else {
            let msg = if list_area.width >= 48 {
                "No playlists. Press Ctrl+S to save the queue."
            } else {
                "No playlists"
            };
            crate::ui::chrome::render_centered_message(
                frame,
                list_area,
                msg,
                app.ascii_mode,
                Style::default().fg(ink(app, MUTED)),
            );
        }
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

    let show_header = windowed
        && list_area.height >= 4
        && app.ui_density != crate::persistence::UiDensity::Compact;
    let header_margin = crate::ui::density::list_header_margin(app.ui_density, list_area.height);
    let header_rows = if show_header { 1 + header_margin } else { 0 };
    let show_tracks = list_area.width >= 42;
    let show_duration = list_area.width >= 56;
    let emergency = !windowed && list_area.height <= 4;

    let selected_idx = app
        .playlists
        .selected
        .as_ref()
        .and_then(|sel| filtered.iter().position(|e| &e.name == sel))
        .unwrap_or(0);

    let active_glyph = if app.ascii_mode { '*' } else { '▸' };
    let rows: Vec<Row<'static>> = filtered
        .iter()
        .enumerate()
        .map(|(idx, entry)| {
            let is_sel = app.playlists.selected.as_deref() == Some(entry.name.as_str());
            let is_active = app.playlists.active.as_deref() == Some(entry.name.as_str());
            let has_err = entry.error.is_some();

            let gutter = if emergency {
                if is_sel {
                    "P>".to_owned()
                } else if is_active {
                    format!(" {active_glyph}")
                } else {
                    "  ".to_owned()
                }
            } else {
                let s = if is_sel {
                    if plain { '>' } else { '│' }
                } else {
                    ' '
                };
                let e = if has_err {
                    '!'
                } else if is_active {
                    active_glyph
                } else {
                    ' '
                };
                format!("{s} {e}")
            };

            let gutter_color = if has_err {
                ERROR
            } else if is_active {
                PLAYING
            } else if is_sel {
                FOCUS
            } else {
                MUTED
            };

            let name_style = if is_sel && plain {
                Style::default()
                    .fg(ink(app, if has_err { ERROR } else { FOCUS }))
                    .add_modifier(Modifier::REVERSED | Modifier::BOLD)
            } else if is_sel {
                Style::default()
                    .fg(ink(app, if has_err { ERROR } else { FOCUS }))
                    .add_modifier(Modifier::BOLD)
            } else if has_err {
                Style::default().fg(ink(app, ERROR))
            } else if is_active {
                Style::default()
                    .fg(ink(app, PLAYING))
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(ink(app, TEXT))
            };

            let safe_name = safe_text(&entry.name);
            let name_cell = if !app.playlists.query.is_empty() {
                let match_style = if plain {
                    name_style.add_modifier(Modifier::UNDERLINED | Modifier::BOLD)
                } else {
                    Style::default()
                        .fg(ink(app, WARNING))
                        .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                };
                Cell::from(filter_bar::highlight_matches(
                    &safe_name,
                    &app.playlists.query,
                    name_style,
                    match_style,
                ))
            } else {
                Cell::from(safe_name.into_owned()).style(name_style)
            };

            let mut cells = vec![
                Cell::from(gutter).style(Style::default().fg(ink(app, gutter_color))),
                Cell::from(format!("{:>3}", idx + 1)).style(Style::default().fg(ink(app, MUTED))),
                name_cell,
            ];
            if show_tracks {
                if has_err {
                    cells.push(
                        Cell::from(format!("{:>6}", "err"))
                            .style(Style::default().fg(ink(app, ERROR))),
                    );
                } else {
                    let t = entry.tracks.map_or_else(String::new, |n| n.to_string());
                    cells.push(
                        Cell::from(format!("{t:>6}")).style(Style::default().fg(ink(app, MUTED))),
                    );
                }
            }
            if show_duration {
                let d = entry
                    .duration
                    .map_or_else(String::new, format_total_duration);
                cells.push(
                    Cell::from(format!("{d:>8}")).style(Style::default().fg(ink(app, MUTED))),
                );
            }
            let row_style = if is_sel {
                if plain {
                    Style::default().add_modifier(Modifier::REVERSED | Modifier::BOLD)
                } else {
                    Style::default()
                        .bg(crate::ui::palette::SELECTED_ROW)
                        .add_modifier(Modifier::BOLD)
                }
            } else {
                Style::default()
            };
            Row::new(cells).style(row_style)
        })
        .collect();

    let mut widths = vec![
        Constraint::Length(3),
        Constraint::Length(3),
        Constraint::Min(10),
    ];
    if show_tracks {
        widths.push(Constraint::Length(6));
    }
    if show_duration {
        widths.push(Constraint::Length(8));
    }

    let col_spacing = crate::ui::density::list_col_spacing(app.ui_density);
    let mut table = Table::new(rows, widths).column_spacing(col_spacing);
    if show_header {
        let mut hdr = vec![Cell::from(""), Cell::from("  #"), Cell::from("Playlist")];
        if show_tracks {
            hdr.push(Cell::from("Tracks"));
        }
        if show_duration {
            hdr.push(Cell::from("Duration"));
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
    app.playlists.page_size.set(body_rows.max(1));
    let offset = crate::ui::scroll::compute_offset_with(
        app.playlists.scroll_offset.get(),
        selected_idx,
        filtered.len(),
        body_rows,
        false,
        app.scrolloff,
    );
    app.playlists.scroll_offset.set(offset);
    let mut state = TableState::default()
        .with_selected(Some(selected_idx))
        .with_offset(offset);
    let table_area = crate::ui::scroll::content_area(list_area, filtered.len(), body_rows);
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
        filtered.len(),
        body_rows,
        state.offset(),
        app.ascii_mode,
    );
    (
        Some(ListHit {
            area,
            rows_area,
            offset: state.offset(),
            len: filtered.len(),
        }),
        filter_hit,
        strip_hit,
    )
}
