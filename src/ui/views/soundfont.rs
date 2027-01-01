use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Borders, List, ListItem, ListState, Paragraph, Tabs, Wrap},
};

use crate::app::{
    App, Overlay,
    soundfont::{Focus, Kind, Phase},
};
use crate::ui::{
    FOCUS, INFO, MUTED, PLAYING, TEXT, WARNING,
    chrome::{BorderChrome, render_border_chrome},
    filter_bar::{self, FilterBarSpec},
    hit_map::{BankHit, FilterOwner, ListHit},
    ink,
    palette::ERROR,
    rounded_block, safe_text, scroll,
    text::{clip_ellipsis, display_width, format_bytes, tail_clip},
};

pub(in crate::ui) fn render(frame: &mut Frame<'_>, app: &mut App, main: Rect) {
    let Overlay::Bank(dialog) = &app.overlay else {
        return;
    };
    let focus = dialog.focus;
    let path_text = dialog.text.clone();
    let picker = app
        .browser
        .as_ref()
        .and_then(|browser| browser.picker.as_ref());
    let reason = match &dialog.phase {
        Phase::Error(reason) => reason.clone(),
        Phase::Validating(_, _) => "Validating...".to_owned(),
        Phase::Resolving(_) => "Checking path...".to_owned(),
        Phase::Idle if picker.is_some_and(|p| p.loading) => "Loading...".to_owned(),
        Phase::Idle if picker.and_then(|p| p.error.as_ref()).is_some() => {
            format!(
                "! ERROR Browse: {}",
                picker
                    .and_then(|p| p.error.as_ref())
                    .map_or(String::new(), ToString::to_string)
            )
        }
        Phase::Idle if picker.and_then(|p| p.notice.as_deref()).is_some() => {
            picker.and_then(|p| p.notice.clone()).unwrap_or_default()
        }
        Phase::Idle if app.waiting_bank && dialog.kind == Kind::SoundFont => {
            "MIDI needs a SoundFont (.sf2).".to_owned()
        }
        Phase::Idle => String::new(),
    };
    let has_notice = matches!(dialog.phase, Phase::Idle)
        && picker.is_some_and(|p| !p.loading && p.error.is_none() && p.notice.is_some());

    let hit = render_inner(frame, app, main, focus, &path_text, &reason, has_notice);
    if let Some(bank_hit) = hit {
        app.hit_map.overlay_box = Some(bank_hit.modal);
        app.hit_map.bank = Some(bank_hit);
    }
}

fn render_inner(
    frame: &mut Frame<'_>,
    app: &App,
    main: Rect,
    focus: Focus,
    path_text: &str,
    reason: &str,
    has_notice: bool,
) -> Option<BankHit> {
    let Overlay::Bank(dialog) = &app.overlay else {
        return None;
    };
    let kind = dialog.kind;
    let (area, surface) = crate::ui::modals::prepare_picker_surface(frame, app, main)?;

    let mut bank_hit = BankHit {
        modal: area,
        ..BankHit::default()
    };

    let picker = app
        .browser
        .as_ref()
        .and_then(|browser| browser.picker.as_ref());
    let editing_filter = focus == Focus::Browse && picker.is_some_and(|p| p.filter_active);
    let hints: &[(&str, &str)] = if editing_filter {
        &[
            ("↑/↓", "move"),
            ("Enter", "apply"),
            ("Esc", "cancel"),
            ("F2", "notes"),
        ]
    } else if kind.spec().picks_dirs() {
        &[
            ("Esc", "cancel"),
            ("Enter", "open"),
            ("Space", "use dir"),
            ("Tab", "focus"),
            ("F2", "notes"),
        ]
    } else {
        &[
            ("Esc", "cancel"),
            ("Enter", "select"),
            ("Tab", "focus"),
            ("F2", "notes"),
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
                top_left: kind.spec().title,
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
    if inner.height == 0 {
        return Some(bank_hit);
    }

    let accepted_path = app.picker_accepted(kind);
    let accepted = accepted_path.map_or_else(
        || "none".to_owned(),
        |bank| safe_text(&bank.to_string_lossy()).into_owned(),
    );
    let base = picker
        .filter(|p| !p.loading || !p.entries.is_empty())
        .map_or_else(String::new, |p| {
            if p.cwd.as_os_str().is_empty() {
                "Drives".to_owned()
            } else {
                safe_text(&p.cwd.to_string_lossy()).into_owned()
            }
        });

    if inner.height <= 7 {
        let brief = if reason.contains("path not found") {
            "ERROR path not found".to_owned()
        } else if reason.contains("RIFF chunk") {
            "ERROR SF2 RIFF".to_owned()
        } else if reason.contains("No such file") {
            "ERROR file missing".to_owned()
        } else if reason.contains("output device") {
            "ERROR output device".to_owned()
        } else {
            reason.to_owned()
        };
        let selected = picker.and_then(|p| p.selected()).map_or_else(
            || kind.spec().empty_hint.to_owned(),
            |entry| {
                format!(
                    "> {}",
                    if entry.parent {
                        std::borrow::Cow::Borrowed("../")
                    } else {
                        safe_text(&entry.name)
                    }
                )
            },
        );
        let field = match focus {
            Focus::Browse => selected,
            Focus::Path => format!("Path: {}", safe_text(path_text)),
        };
        let focus_title = match focus {
            Focus::Browse => format!("{} Browse", kind.spec().short),
            Focus::Path => format!("{} Path", kind.spec().short),
        };
        let lines = if inner.height <= 4 {
            [
                focus_title,
                brief,
                field,
                format!("Base: {base}"),
                format!("Accepted: {accepted}"),
            ]
        } else {
            [
                focus_title,
                format!("Accepted: {accepted}"),
                format!("Base: {base}"),
                field,
                brief,
            ]
        };
        for (offset, line) in lines.iter().take(usize::from(inner.height)).enumerate() {
            frame.render_widget(
                Paragraph::new(line.as_str()).style(surface),
                Rect {
                    y: inner.y + offset as u16,
                    height: 1,
                    ..inner
                },
            );
        }
        return Some(bank_hit);
    }

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
            Constraint::Length(3),
        ])
        .split(inner);

    // Row 0: Tabs + Browse quick hints / filter counts
    frame.render_widget(
        Tabs::new(["Browse", "Path"])
            .select(usize::from(focus == Focus::Path))
            .padding(" ", " ")
            .divider(" | ")
            .style(Style::default().fg(ink(app, MUTED)))
            .highlight_style(
                Style::default()
                    .fg(ink(app, FOCUS))
                    .add_modifier(Modifier::BOLD),
            ),
        rows[0],
    );
    bank_hit.browse_tab = Rect {
        x: rows[0].x,
        y: rows[0].y,
        width: 8.min(rows[0].width),
        height: 1,
    };
    let path_tab_x = rows[0].x.saturating_add(11);
    if path_tab_x < rows[0].right() {
        bank_hit.path_tab = Rect {
            x: path_tab_x,
            y: rows[0].y,
            width: 6.min(rows[0].right().saturating_sub(path_tab_x)),
            height: 1,
        };
    }

    let right_tabs_badge = picker.and_then(|p| {
        if p.query.is_empty() && focus == Focus::Browse && rows[0].width >= 44 {
            let mut hint = String::from("/ filter  ~ home");
            if kind.spec().system_dirs {
                hint.push_str("  s sys");
            }
            if kind.spec().picks_dirs() {
                hint.push_str("  Space use dir");
            }
            if cfg!(windows) && rows[0].width >= 54 {
                hint.push_str("  d drives");
            }
            Some((hint, MUTED))
        } else {
            None
        }
    });
    if let Some((badge, color)) = right_tabs_badge {
        let bw = display_width(&badge) as u16;
        let tabs_used = 18u16;
        if rows[0].width > tabs_used + bw {
            let bx = rows[0].right().saturating_sub(bw);
            frame.buffer_mut().set_stringn(
                bx,
                rows[0].y,
                &badge,
                usize::from(bw),
                surface.fg(ink(app, color)),
            );
        }
    }

    // Row 1: Base directory (keep head intact so prefix/directory tests match reliably)
    let base_prefix = "Base: ";
    let base_clipped = clip_ellipsis(
        &base,
        usize::from(rows[1].width).saturating_sub(base_prefix.len()),
        app.ascii_mode,
    );
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(base_prefix, surface.fg(ink(app, MUTED))),
            Span::styled(base_clipped, surface.fg(ink(app, TEXT))),
        ])),
        rows[1],
    );

    // Row 2: Accepted SoundFont (tail-clip long paths so .sf2 filename stays visible)
    let acc_prefix = "Accepted: ";
    let stack_badge = if app.extra_banks.is_empty() || !kind.spec().stackable {
        String::new()
    } else {
        format!("  [+{} stacked]", app.extra_banks.len())
    };
    let acc_budget =
        usize::from(rows[2].width).saturating_sub(acc_prefix.len() + stack_badge.len());
    let acc_clipped = if accepted_path.is_some() {
        tail_clip(&accepted, acc_budget, app.ascii_mode)
    } else {
        std::borrow::Cow::Owned(accepted.clone())
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(acc_prefix, surface.fg(ink(app, MUTED))),
            Span::styled(
                acc_clipped,
                surface.fg(ink(
                    app,
                    if accepted_path.is_some() { PLAYING } else { MUTED },
                )),
            ),
            Span::styled(stack_badge, surface.fg(ink(app, INFO))),
        ])),
        rows[2],
    );

    let plain = crate::ui::is_plain_color(app);
    if let Some(picker) = picker {
        let (matched, total) = picker.counts();
        let (fhit, list_rect) = filter_bar::render_if_visible(
            frame,
            rows[3],
            &FilterBarSpec {
                query: &picker.query,
                active: picker.filter_active,
                matched,
                total,
                match_index: None,
                owner: FilterOwner::Soundfont,
                ascii: app.ascii_mode,
                plain,
                placeholder: None,
            },
            3,
        );
        bank_hit.filter_bar = fhit;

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

        let mut items: Vec<ListItem<'static>> = visible
            .iter()
            .map(|entry| {
                let is_accepted = !entry.parent
                    && !entry.directory
                    && accepted_path == Some(entry.path.as_path());
                let (glyph, glyph_color) = if entry.parent || entry.directory {
                    ("/", INFO)
                } else if is_accepted {
                    (if app.ascii_mode { "*" } else { "✓" }, PLAYING)
                } else {
                    (" ", MUTED)
                };

                let size_str = (!entry.parent && !entry.directory && item_w >= 26)
                    .then_some(entry.size)
                    .flatten()
                    .map(|bytes| format!(" {}", format_bytes(bytes)))
                    .unwrap_or_default();
                let size_w = display_width(&size_str);
                let name_budget = item_w.saturating_sub(2 + size_w);
                let raw_name = if entry.parent {
                    std::borrow::Cow::Borrowed("../")
                } else {
                    safe_text(&entry.name)
                };
                let clipped_name = clip_ellipsis(&raw_name, name_budget, app.ascii_mode);
                let name_w = display_width(&clipped_name);

                let name_color = if entry.parent || entry.directory {
                    if focus == Focus::Path { MUTED } else { INFO }
                } else if is_accepted {
                    PLAYING
                } else if focus == Focus::Path {
                    MUTED
                } else {
                    TEXT
                };
                let name_style = surface.fg(ink(app, name_color));

                let mut spans = vec![Span::styled(
                    format!("{glyph} "),
                    surface.fg(ink(app, glyph_color)),
                )];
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
                if !size_str.is_empty() {
                    let pad = item_w.saturating_sub(2 + name_w + size_w);
                    if pad > 0 {
                        spans.push(Span::styled(" ".repeat(pad), surface));
                    }
                    spans.push(Span::styled(size_str, surface.fg(ink(app, MUTED))));
                }
                ListItem::new(Line::from(spans))
            })
            .collect();

        let has_files = visible.iter().any(|e| {
            if kind.spec().picks_dirs() {
                e.directory && !e.parent
            } else {
                !e.directory
            }
        });
        let entry_len = visible.len();
        if !picker.loading && !has_files && visible.len() < body_rows {
            let hint = if !picker.query.is_empty() {
                "  No matches".to_owned()
            } else {
                format!("  {}", kind.spec().empty_hint)
            };
            items.push(ListItem::new(Line::from(Span::styled(
                clip_ellipsis(&hint, item_w, app.ascii_mode).into_owned(),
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
        let hl = if focus == Focus::Browse {
            Style::default()
                .fg(ink(app, FOCUS))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(ink(app, MUTED))
        };
        frame.render_stateful_widget(
            List::new(items)
                .highlight_symbol(if focus == Focus::Browse { "> " } else { "  " })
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
        bank_hit.list = Some(ListHit {
            area: list_rect,
            rows_area: list_rect,
            offset: state.offset(),
            len: entry_len,
        });
    }

    // Row 4: Path input
    bank_hit.path_input = rows[4];
    let path_label = "Path: ";
    let cursor = if focus == Focus::Path {
        if app.ascii_mode { "_" } else { "▌" }
    } else {
        ""
    };
    let cursor_w = display_width(cursor);
    let safe_path = safe_text(path_text);
    let path_budget = usize::from(rows[4].width).saturating_sub(path_label.len() + cursor_w);
    let shown_path = tail_clip(&safe_path, path_budget, app.ascii_mode);
    let path_spans = if focus == Focus::Path {
        let active_style = surface.fg(ink(app, FOCUS)).add_modifier(Modifier::BOLD);
        let mut spans = vec![Span::styled(path_label, active_style)];
        let clipped_bytes = safe_path.len().saturating_sub(shown_path.len());
        let rel_cursor = app.modal_cursor.saturating_sub(clipped_bytes);
        crate::ui::overlays::push_text_cursor_spans(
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

    // Row 5: Reason / error / status
    let warning = reason.starts_with("! ERROR");
    let reason_color = if warning {
        ERROR
    } else if has_notice {
        INFO
    } else {
        TEXT
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            safe_text(reason),
            surface.fg(ink(app, reason_color)).add_modifier(if warning {
                Modifier::BOLD
            } else {
                Modifier::empty()
            }),
        )))
        .wrap(Wrap { trim: true }),
        rows[5],
    );

    Some(bank_hit)
}
