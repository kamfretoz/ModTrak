use std::{collections::HashSet, path::PathBuf};

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Borders, List, ListItem, ListState, Paragraph, Tabs, Wrap},
};

use crate::app::{
    App, Overlay,
    library::{AddFolderFocus, AddFolderState},
};

use crate::ui::{
    FOCUS, INFO, MUTED, PLAYING, TEXT, WARNING,
    chrome::{BorderChrome, render_border_chrome},
    filter_bar::{self, FilterBarSpec},
    hit_map::{FilterOwner, LibraryAddHit, ListHit},
    ink,
    overlays::{
        ModalSizeSpec, centered_box, modal_size, push_text_cursor_spans, render_styled_box,
        render_styled_box_in_area,
    },
    palette::ERROR,
    rounded_block, safe_text, scroll,
    text::{clip_ellipsis, display_width, tail_clip},
};

pub(in crate::ui) fn render(frame: &mut Frame<'_>, app: &mut App, main: Rect) {
    let Overlay::LibrarySources(dialog) = &app.overlay else {
        return;
    };
    let selected_idx = dialog.selected;
    let adding = dialog.adding.clone();
    let confirm_delete = dialog.confirm_delete;
    let dialog_error = dialog.error.clone();

    if let Some(add) = adding {
        render_folder_picker_modal(frame, app, main, &add, dialog_error.as_deref());
        return;
    }

    if let Some(idx) = confirm_delete {
        let label = app
            .library_sources
            .get(idx)
            .and_then(|s| s.path.on_host(None).ok().flatten())
            .map(|p| safe_text(&p.to_string_lossy()).into_owned())
            .unwrap_or_else(|| "selected folder".to_owned());
        let lines = vec![
            Line::from(Span::styled(
                format!("Remove {label} from Library?"),
                Style::default()
                    .fg(ink(app, WARNING))
                    .add_modifier(Modifier::BOLD),
            )),
            Line::from(Span::styled(
                "Files on disk are not deleted; only the library index is pruned.",
                Style::default().fg(ink(app, MUTED)),
            )),
        ];
        render_styled_box(
            frame,
            app,
            main,
            72,
            8,
            "Remove Library Folder",
            lines,
            WARNING,
            &[("y", "remove"), ("Esc", "keep")],
        );
        return;
    }

    let (modal_w, modal_h) = modal_size(main, ModalSizeSpec::picker(), app.ui_density, app.cell_px);
    let max_rows = usize::from(modal_h.saturating_sub(6)).max(4);
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut hit_start = 0_usize;
    let mut hit_count = 0_usize;
    if app.library_sources.is_empty() {
        lines.push(Line::from(Span::styled(
            "No library folders configured yet.",
            Style::default().fg(ink(app, MUTED)),
        )));
        lines.push(Line::from(Span::styled(
            "Press 'a' to add a folder, or 'M' on a directory in Files.",
            Style::default().fg(ink(app, TEXT)),
        )));
    } else {
        let start = selected_idx.saturating_sub(max_rows.saturating_sub(1));
        hit_start = start;
        for (idx, source) in app
            .library_sources
            .iter()
            .enumerate()
            .skip(start)
            .take(max_rows)
        {
            hit_count += 1;
            let selected = idx == selected_idx;
            let badge = if source.recursive {
                "[x] Subfolders"
            } else {
                "[ ] Subfolders"
            };
            let path_text = source
                .path
                .on_host(None)
                .ok()
                .flatten()
                .map(|p| safe_text(&p.to_string_lossy()).into_owned())
                .unwrap_or_else(|| "<foreign path>".to_owned());
            let marker = if selected {
                if app.ascii_mode { "> " } else { "▸ " }
            } else {
                "  "
            };
            let style = if selected {
                Style::default()
                    .fg(ink(app, FOCUS))
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(ink(app, TEXT))
            };
            let badge_style = if source.recursive {
                Style::default().fg(ink(app, INFO))
            } else {
                Style::default().fg(ink(app, MUTED))
            };
            lines.push(Line::from(vec![
                Span::styled(marker, style),
                Span::styled(format!("{badge}  "), badge_style),
                Span::styled(
                    clip_ellipsis(
                        &path_text,
                        usize::from(modal_w).saturating_sub(22),
                        app.ascii_mode,
                    )
                    .into_owned(),
                    style,
                ),
            ]));
        }
    }

    let area = centered_box(main, modal_w, modal_h);
    if hit_count > 0 {
        app.hit_map.library_sources = Some(ListHit {
            area,
            rows_area: Rect::new(
                area.x.saturating_add(1),
                area.y.saturating_add(1),
                area.width.saturating_sub(2),
                u16::try_from(hit_count).unwrap_or(1),
            ),
            offset: hit_start,
            len: app.library_sources.len(),
        });
    }
    render_styled_box_in_area(
        frame,
        app,
        area,
        "Library Folders",
        lines,
        FOCUS,
        &[
            ("a", "add"),
            ("Space", "subfolders"),
            ("d", "remove"),
            ("R", "rescan"),
            ("Esc", "close"),
        ],
    );
}

fn render_folder_picker_modal(
    frame: &mut Frame<'_>,
    app: &mut App,
    main: Rect,
    add: &AddFolderState,
    dialog_error: Option<&str>,
) {
    let Some((area, surface)) = crate::ui::modals::prepare_picker_surface(frame, app, main) else {
        return;
    };

    app.hit_map.overlay_box = Some(area);
    let mut hit = LibraryAddHit {
        modal: area,
        ..LibraryAddHit::default()
    };

    let picker = app.browser.as_ref().and_then(|b| b.picker.as_ref());
    let editing_filter =
        add.focus == AddFolderFocus::Browse && picker.is_some_and(|p| p.filter_active);

    let hints: &[(&str, &str)] = if editing_filter {
        &[("↑/↓", "move"), ("Enter", "apply"), ("Esc", "cancel")]
    } else if add.focus == AddFolderFocus::Browse {
        if area.width >= 60 {
            &[
                ("Enter", "open"),
                ("Space", "select"),
                ("a", "add"),
                ("r", "subfolders"),
                ("Tab", "path"),
                ("Esc", "back"),
            ]
        } else {
            &[
                ("Enter", "open"),
                ("Space", "select"),
                ("a", "add"),
                ("Tab", "path"),
                ("Esc", "back"),
            ]
        }
    } else {
        &[
            ("Enter", "add"),
            ("^R", "subfolders"),
            ("Tab", "browse"),
            ("Esc", "back"),
        ]
    };

    let inner = if area.width >= 26 && area.height >= 7 {
        let block = rounded_block(app, Borders::ALL, FOCUS, true);
        let inside = block.inner(area);
        frame.render_widget(block, area);
        render_border_chrome(
            frame.buffer_mut(),
            app.ascii_mode,
            area,
            &BorderChrome {
                top_left: "Add Library Folder",
                top_right: None,
                left_bottom: None,
                center_bottom: None,
                density: app.ui_density,
                hints,
            },
        );
        inside
    } else {
        area
    };

    if inner.width == 0 || inner.height == 0 {
        app.hit_map.library_add = Some(hit);
        return;
    }

    let cwd_display = picker.map_or_else(String::new, |p| {
        if p.cwd.as_os_str().is_empty() {
            "Drives".to_owned()
        } else {
            safe_text(&p.cwd.to_string_lossy()).into_owned()
        }
    });

    if inner.height <= 7 {
        let mode_badge = if add.recursive {
            "[x] Subfolders"
        } else {
            "[ ] Subfolders"
        };
        let focus_title = match add.focus {
            AddFolderFocus::Browse => format!("Add Folder (Browse) {mode_badge}"),
            AddFolderFocus::Path => format!("Add Folder (Path) {mode_badge}"),
        };
        let field = match add.focus {
            AddFolderFocus::Browse => picker.and_then(|p| p.selected()).map_or_else(
                || "No subfolders".to_owned(),
                |entry| {
                    let name = if entry.parent {
                        std::borrow::Cow::Borrowed("../")
                    } else {
                        safe_text(&entry.name)
                    };
                    format!("> {name}")
                },
            ),
            AddFolderFocus::Path => format!("Path: {}", safe_text(&add.path_text)),
        };
        let status = if let Some(err) = dialog_error {
            format!("! {}", safe_text(err))
        } else if let Some(err) = picker.and_then(|p| p.error.as_ref()) {
            format!("! {}", safe_text(&err.to_string()))
        } else {
            "a add dir  Enter open  Esc back".to_owned()
        };
        let lines = [focus_title, format!("Dir: {cwd_display}"), field, status];
        for (offset, line) in lines.iter().take(usize::from(inner.height)).enumerate() {
            let clipped = clip_ellipsis(line, usize::from(inner.width), app.ascii_mode);
            frame.render_widget(
                Paragraph::new(clipped).style(surface),
                Rect {
                    y: inner.y + offset as u16,
                    height: 1,
                    ..inner
                },
            );
        }
        app.hit_map.library_add = Some(hit);
        return;
    }

    let status_line: Option<(String, ratatui::style::Color, bool)> = if let Some(err) = dialog_error
    {
        Some((format!("! ERROR {}", safe_text(err)), ERROR, true))
    } else if let Some(err) = picker.and_then(|p| p.error.as_ref()) {
        Some((
            format!("! ERROR Browse: {}", safe_text(&err.to_string())),
            ERROR,
            true,
        ))
    } else if let Some(notice) = picker.and_then(|p| p.notice.as_deref()) {
        Some((safe_text(notice).into_owned(), INFO, false))
    } else if editing_filter {
        Some((
            "Type to filter folders. Enter keeps filter; Esc clears.".to_owned(),
            MUTED,
            false,
        ))
    } else {
        None
    };

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(if status_line.is_some() { 2 } else { 0 }),
        ])
        .split(inner);

    // Row 0: Browse | Path tabs + quick-jump hints
    frame.render_widget(
        Tabs::new(["Browse", "Path"])
            .select(usize::from(add.focus == AddFolderFocus::Path))
            .padding(" ", " ")
            .divider(" | ")
            .style(surface.fg(ink(app, MUTED)))
            .highlight_style(surface.fg(ink(app, FOCUS)).add_modifier(Modifier::BOLD)),
        rows[0],
    );
    hit.browse_tab = Rect {
        x: rows[0].x,
        y: rows[0].y,
        width: 8.min(rows[0].width),
        height: 1,
    };
    let path_tab_x = rows[0].x.saturating_add(11);
    if path_tab_x < rows[0].right() {
        hit.path_tab = Rect {
            x: path_tab_x,
            y: rows[0].y,
            width: 6.min(rows[0].right().saturating_sub(path_tab_x)),
            height: 1,
        };
    }

    if add.focus == AddFolderFocus::Browse
        && picker.is_some_and(|p| p.query.is_empty())
        && rows[0].width >= 44
    {
        let hint = if cfg!(windows) && rows[0].width >= 66 {
            "/ filter  ~ home  m music  . hidden  d drives"
        } else if rows[0].width >= 56 {
            "/ filter  ~ home  m music  . hidden"
        } else {
            "/ filter  ~ home  m music"
        };
        let bw = display_width(hint) as u16;
        if rows[0].width > 18 + bw {
            let bx = rows[0].right().saturating_sub(bw);
            frame.buffer_mut().set_stringn(
                bx,
                rows[0].y,
                hint,
                usize::from(bw),
                surface.fg(ink(app, MUTED)),
            );
        }
    }

    // Row 1: Current directory + optional [hidden] indicator
    let hidden_tag = if picker.is_some_and(|p| p.hidden) {
        " [hidden]"
    } else {
        ""
    };
    let hidden_w = display_width(hidden_tag);
    let dir_prefix = "Dir: ";
    let dir_text = if picker.is_none() {
        "Browser unavailable — enter path below".to_owned()
    } else {
        cwd_display
    };
    let dir_budget = usize::from(rows[1].width).saturating_sub(dir_prefix.len() + hidden_w);
    let clipped_dir = tail_clip(&dir_text, dir_budget, app.ascii_mode);
    let mut dir_spans = vec![
        Span::styled(dir_prefix, surface.fg(ink(app, MUTED))),
        Span::styled(
            clipped_dir,
            surface.fg(ink(app, if picker.is_some() { TEXT } else { MUTED })),
        ),
    ];
    if !hidden_tag.is_empty() && usize::from(rows[1].width) > dir_prefix.len() + hidden_w + 4 {
        let used =
            dir_prefix.len() + display_width(dir_spans.get(1).map_or("", |s| s.content.as_ref()));
        let pad = usize::from(rows[1].width).saturating_sub(used + hidden_w);
        if pad > 0 {
            dir_spans.push(Span::styled(" ".repeat(pad), surface));
        }
        dir_spans.push(Span::styled(hidden_tag, surface.fg(ink(app, INFO))));
    }
    frame.render_widget(
        Paragraph::new(Line::from(dir_spans)).style(surface),
        rows[1],
    );

    // Known Library paths for badges (1 canonicalize for cwd at most per frame)
    let known_sources: HashSet<PathBuf> = app
        .library_sources
        .iter()
        .filter_map(|s| s.path.on_host(None).ok().flatten())
        .collect();
    let canon_cwd = picker
        .filter(|p| !p.cwd.as_os_str().is_empty())
        .and_then(|p| std::fs::canonicalize(&p.cwd).ok());

    let plain = crate::ui::is_plain_color(app);
    if let Some(picker) = picker {
        let (matched, total) = picker.counts();
        let (fhit, list_rect) = filter_bar::render_if_visible(
            frame,
            rows[2],
            &FilterBarSpec {
                query: &picker.query,
                active: picker.filter_active,
                matched,
                total,
                match_index: None,
                owner: FilterOwner::LibraryPicker,
                ascii: app.ascii_mode,
                plain,
                placeholder: None,
            },
            3,
        );
        hit.filter_bar = fhit;

        let visible = picker.visible();
        let selected = picker
            .selected()
            .and_then(|entry| visible.iter().position(|item| item.path == entry.path));
        let body_rows = usize::from(list_rect.height);
        picker.page_size.set(body_rows.max(1));

        let list_content_rect = scroll::content_area(list_rect, visible.len(), body_rows);
        let item_w = usize::from(list_content_rect.width.saturating_sub(2));
        let hl_style = if plain {
            Style::default().add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        } else {
            Style::default()
                .fg(ink(app, WARNING))
                .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
        };
        let added_label = if app.ascii_mode {
            " * added"
        } else {
            " ✓ added"
        };

        let mut items: Vec<ListItem<'static>> = visible
            .iter()
            .map(|entry| {
                let is_added = !entry.parent
                    && (known_sources.contains(&entry.path)
                        || canon_cwd
                            .as_ref()
                            .is_some_and(|c| known_sources.contains(&c.join(&entry.name))));
                let is_checked = !entry.parent
                    && (add.selected_dirs.contains(&entry.path)
                        || canon_cwd
                            .as_ref()
                            .is_some_and(|c| add.selected_dirs.contains(&c.join(&entry.name)))
                        || std::fs::canonicalize(&entry.path)
                            .ok()
                            .is_some_and(|c| add.selected_dirs.contains(&c)));
                let check_prefix = if entry.parent {
                    "    "
                } else if is_checked {
                    "[x] "
                } else {
                    "[ ] "
                };
                let badge = if is_added && item_w >= 24 {
                    added_label
                } else {
                    ""
                };
                let badge_w = display_width(badge);
                let prefix_w = 6; // "[x] / " or "    / "
                let name_budget = item_w.saturating_sub(prefix_w + badge_w);
                let raw_name = if entry.parent {
                    std::borrow::Cow::Borrowed("../")
                } else {
                    safe_text(&entry.name)
                };
                let clipped_name = clip_ellipsis(&raw_name, name_budget, app.ascii_mode);
                let name_w = display_width(&clipped_name);

                let glyph_color = if add.focus == AddFolderFocus::Path {
                    MUTED
                } else {
                    INFO
                };
                let check_color = if add.focus == AddFolderFocus::Path {
                    MUTED
                } else if is_checked {
                    PLAYING
                } else {
                    MUTED
                };
                let name_color = if add.focus == AddFolderFocus::Path {
                    MUTED
                } else if is_checked || is_added {
                    PLAYING
                } else if entry.parent {
                    INFO
                } else {
                    TEXT
                };
                let name_style = surface.fg(ink(app, name_color));

                let mut spans = vec![
                    Span::styled(check_prefix, surface.fg(ink(app, check_color))),
                    Span::styled("/ ", surface.fg(ink(app, glyph_color))),
                ];
                if !picker.query.is_empty() && !entry.parent {
                    let mut line = filter_bar::highlight_matches(
                        &clipped_name,
                        &picker.query,
                        name_style,
                        hl_style,
                    );
                    spans.append(&mut line.spans);
                } else {
                    spans.push(Span::styled(clipped_name.into_owned(), name_style));
                }
                if !badge.is_empty() {
                    let pad = item_w.saturating_sub(prefix_w + name_w + badge_w);
                    if pad > 0 {
                        spans.push(Span::styled(" ".repeat(pad), surface));
                    }
                    spans.push(Span::styled(badge, surface.fg(ink(app, PLAYING))));
                }
                ListItem::new(Line::from(spans))
            })
            .collect();

        let has_subdirs = visible.iter().any(|e| !e.parent);
        let entry_len = visible.len();
        if picker.loading && visible.is_empty() {
            items.push(ListItem::new(Line::from(Span::styled(
                clip_ellipsis("  Loading folders...", item_w, app.ascii_mode),
                surface.fg(ink(app, MUTED)),
            ))));
        } else if !picker.loading && !has_subdirs && visible.len() < body_rows {
            let hint = if !picker.query.is_empty() {
                "  No matching folders"
            } else {
                "  No subfolders (press 'a' to add this folder)"
            };
            items.push(ListItem::new(Line::from(Span::styled(
                clip_ellipsis(hint, item_w, app.ascii_mode),
                surface.fg(ink(app, MUTED)),
            ))));
        }

        let offset = scroll::compute_offset(
            picker.scroll_offset.get(),
            selected.unwrap_or(0),
            entry_len,
            body_rows,
            false,
        );
        picker.scroll_offset.set(offset);
        let mut state = ListState::default()
            .with_selected(selected)
            .with_offset(offset);
        let hl = if add.focus == AddFolderFocus::Browse {
            Style::default()
                .fg(ink(app, FOCUS))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(ink(app, MUTED))
        };
        frame.render_stateful_widget(
            List::new(items)
                .highlight_symbol(if add.focus == AddFolderFocus::Browse {
                    "> "
                } else {
                    "  "
                })
                .highlight_style(hl),
            list_content_rect,
            &mut state,
        );
        scroll::render_scrollbar(
            frame,
            list_rect,
            entry_len,
            body_rows,
            state.offset(),
            app.ascii_mode,
        );
        hit.list = Some(ListHit {
            area: list_rect,
            rows_area: list_rect,
            offset: state.offset(),
            len: entry_len,
        });
    } else {
        frame.render_widget(
            Paragraph::new(Span::styled(
                "Folder browser unavailable. Type or paste a path below.",
                surface.fg(ink(app, MUTED)),
            )),
            rows[2],
        );
    }

    // Row 3: Action bar ([+ Add this folder] + [x] Include subfolders)
    let cwd_empty = picker.is_some_and(|p| p.cwd.as_os_str().is_empty());
    let cwd_added = picker.is_some_and(|p| {
        !p.cwd.as_os_str().is_empty()
            && (known_sources.contains(&p.cwd)
                || canon_cwd
                    .as_ref()
                    .is_some_and(|c| known_sources.contains(c)))
    });
    let selected_count = add.selected_dirs.len();
    let multi_label: String;
    let (action_label, action_style, action_clickable) = if selected_count > 0 {
        multi_label = if selected_count == 1 {
            "[+ Add 1 folder]".to_owned()
        } else {
            format!("[+ Add {selected_count} folders]")
        };
        let style = if add.focus == AddFolderFocus::Browse {
            surface.fg(ink(app, PLAYING)).add_modifier(Modifier::BOLD)
        } else {
            surface.fg(ink(app, TEXT))
        };
        (multi_label.as_str(), style, true)
    } else if picker.is_none() {
        ("Type path below", surface.fg(ink(app, MUTED)), false)
    } else if cwd_empty {
        ("Open a drive to add", surface.fg(ink(app, MUTED)), false)
    } else if cwd_added {
        (
            if app.ascii_mode {
                "* Already in Library"
            } else {
                "✓ Already in Library"
            },
            surface.fg(ink(app, PLAYING)),
            true,
        )
    } else {
        let style = if add.focus == AddFolderFocus::Browse {
            surface.fg(ink(app, PLAYING)).add_modifier(Modifier::BOLD)
        } else {
            surface.fg(ink(app, TEXT))
        };
        ("[+ Add this folder]", style, true)
    };
    let mode_label = if rows[3].width >= 48 {
        if add.recursive {
            "[x] Include subfolders".to_owned()
        } else {
            "[ ] Include subfolders".to_owned()
        }
    } else if add.recursive {
        "[x] Subfolders".to_owned()
    } else {
        "[ ] Subfolders".to_owned()
    };
    let action_w = display_width(action_label) as u16;
    let mode_w = display_width(&mode_label) as u16;
    let mut action_spans = vec![Span::styled(action_label, action_style)];
    if action_clickable {
        hit.add_button = Rect {
            x: rows[3].x,
            y: rows[3].y,
            width: action_w.min(rows[3].width),
            height: 1,
        };
    }
    if rows[3].width > action_w + mode_w + 1 {
        let pad = usize::from(rows[3].width - action_w - mode_w);
        action_spans.push(Span::styled(" ".repeat(pad), surface));
        action_spans.push(Span::styled(
            mode_label,
            surface.fg(ink(app, INFO)).add_modifier(Modifier::BOLD),
        ));
        hit.mode_toggle = Rect {
            x: rows[3].right().saturating_sub(mode_w),
            y: rows[3].y,
            width: mode_w,
            height: 1,
        };
    }
    frame.render_widget(
        Paragraph::new(Line::from(action_spans)).style(surface),
        rows[3],
    );

    // Row 4: Path input
    hit.path_input = rows[4];
    let path_label = "Path: ";
    let cursor = if add.focus == AddFolderFocus::Path {
        if app.ascii_mode { "_" } else { "▌" }
    } else {
        ""
    };
    let cursor_w = display_width(cursor);
    let safe_path = safe_text(&add.path_text);
    let path_budget = usize::from(rows[4].width).saturating_sub(path_label.len() + cursor_w);
    let shown_path = tail_clip(&safe_path, path_budget, app.ascii_mode);
    let path_spans = if add.focus == AddFolderFocus::Path {
        let active_style = surface.fg(ink(app, FOCUS)).add_modifier(Modifier::BOLD);
        let mut spans = vec![Span::styled(path_label, active_style)];
        let clipped_bytes = safe_path.len().saturating_sub(shown_path.len());
        let rel_cursor = app.modal_cursor.saturating_sub(clipped_bytes);
        push_text_cursor_spans(
            &mut spans,
            app,
            &shown_path,
            rel_cursor,
            active_style,
            active_style,
        );
        spans
    } else {
        vec![
            Span::styled(path_label, surface.fg(ink(app, MUTED))),
            Span::styled(shown_path, surface.fg(ink(app, TEXT))),
        ]
    };
    frame.render_widget(
        Paragraph::new(Line::from(path_spans)).style(surface),
        rows[4],
    );

    // Row 5: Inline error / notice / filter status (only when active)
    if let Some((status_text, status_color, status_bold)) = status_line {
        frame.render_widget(
            Paragraph::new(Line::from(Span::styled(
                status_text,
                surface
                    .fg(ink(app, status_color))
                    .add_modifier(if status_bold {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
            )))
            .wrap(Wrap { trim: true }),
            rows[5],
        );
    }

    app.hit_map.library_add = Some(hit);
}
