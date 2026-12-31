use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Borders, Clear, Paragraph},
};

use crate::app::App;

use crate::ui::{
    FOCUS, MUTED, PLAYING, TEXT,
    chrome::{BorderChrome, render_border_chrome},
    display_width,
    hit_map::HelpHit,
    ink,
    palette::RAISED,
    rounded_block, scroll,
    text::{clip_ellipsis, safe_clip_ellipsis},
};

struct Binding {
    key: &'static str,
    action: &'static str,
    context: &'static str,
}

struct Category {
    name: &'static str,
    rows: &'static [Binding],
}

const CATEGORIES: &[Category] = &[
    Category {
        name: "Navigation",
        rows: &[],
    },
    Category {
        name: "Library & Files",
        rows: &[
            Binding {
                key: "a / A",
                action: "Queue track / all filtered tracks",
                context: "Library",
            },
            Binding {
                key: "P",
                action: "Queue selected track next",
                context: "Library",
            },
            Binding {
                key: "Alt+O",
                action: "Reveal track in Files browser",
                context: "Library",
            },
            Binding {
                key: "*",
                action: "Toggle favorite",
                context: "Library",
            },
            Binding {
                key: "F / [ / ]",
                action: "Cycle group / format filter",
                context: "Library",
            },
            Binding {
                key: "S / N",
                action: "Cycle sort / toggle filename",
                context: "Library",
            },
            Binding {
                key: "e / F5",
                action: "Manage folders / rescan library",
                context: "Library",
            },
            Binding {
                key: "M / .",
                action: "Add folder to Library / hidden files",
                context: "Files",
            },
        ],
    },
    Category {
        name: "Playback",
        rows: &[],
    },
    Category {
        name: "Queue & Playlists",
        rows: &[
            Binding {
                key: "Enter",
                action: "Play track / load playlist",
                context: "Queue / Playlists",
            },
            Binding {
                key: "a",
                action: "Append playlist tracks to queue",
                context: "Playlists",
            },
            Binding {
                key: "e / U",
                action: "Rename / update saved playlist",
                context: "Playlists",
            },
            Binding {
                key: "J / K / Shift+↑↓",
                action: "Move entry down / up",
                context: "Queue",
            },
            Binding {
                key: "P / .",
                action: "Play next / jump to playing track",
                context: "Queue",
            },
            Binding {
                key: "< / > / F3",
                action: "Previous / next search match",
                context: "Queue search",
            },
            Binding {
                key: "Delete / d",
                action: "Remove track / delete playlist",
                context: "Queue / Playlists",
            },
            Binding {
                key: "u / X",
                action: "Undo remove/clear / prune missing",
                context: "Queue",
            },
            Binding {
                key: "c",
                action: "Confirm clear queue",
                context: "Queue",
            },
        ],
    },
    Category {
        name: "Visuals",
        rows: &[],
    },
    Category {
        name: "Patterns",
        rows: &[
            Binding {
                key: "t / Home",
                action: "Follow / recenter",
                context: "Patterns",
            },
            Binding {
                key: "arrows / hjkl",
                action: "Browse rows / channels",
                context: "Tracker (Ctrl+U/D 16)",
            },
            Binding {
                key: "PgUp / PgDn",
                action: "Previous / next order or octave",
                context: "Tracker / MIDI Roll",
            },
            Binding {
                key: "Left / Right / h / l",
                action: "Pan time",
                context: "MIDI",
            },
            Binding {
                key: "Up / Down / j / k",
                action: "Pitch / note row",
                context: "MIDI",
            },
            Binding {
                key: "Enter",
                action: "Jump to order & row / audition",
                context: "Tracker",
            },
            Binding {
                key: "M / S / U",
                action: "Mute / solo / unmute channel",
                context: "Tracker / MIDI (Alt+1..8)",
            },
            Binding {
                key: "O",
                action: "Toggle per-channel scopes",
                context: "Tracker",
            },
            Binding {
                key: "F",
                action: "Cycle pattern density",
                context: "Tracker (Compact/Standard/Detailed)",
            },
            Binding {
                key: "Alt+F",
                action: "Fold idle channels (>8 ch)",
                context: "Tracker",
            },
            Binding {
                key: "F6",
                action: "Cycle subview",
                context: "Tracker / MIDI",
            },
            Binding {
                key: "z..m / e",
                action: "Piano audition / rip sample WAV",
                context: "Samples / Inst",
            },
            Binding {
                key: "Z / X",
                action: "Zoom out / in",
                context: "MIDI",
            },
            Binding {
                key: "H",
                action: "Toggle 2x compact pitch",
                context: "MIDI Roll",
            },
            Binding {
                key: "c / C / 0",
                action: "Next / prev / all MIDI channel",
                context: "MIDI",
            },
            Binding {
                key: ", / .",
                action: "Previous / next subsong",
                context: "Tracker Info",
            },
        ],
    },
    Category {
        name: "Import",
        rows: &[
            Binding {
                key: "F3",
                action: "Change parsing mode",
                context: "Add paths",
            },
            Binding {
                key: "Ctrl+N",
                action: "Insert newline",
                context: "Add paths edit",
            },
            Binding {
                key: "Enter",
                action: "Preview / confirm / apply value",
                context: "dialogs",
            },
            Binding {
                key: "Backspace",
                action: "Delete previous character",
                context: "text entry",
            },
            Binding {
                key: "j / k",
                action: "Choose preview entry",
                context: "Add paths preview",
            },
            Binding {
                key: "l / e",
                action: "Open directory / edit",
                context: "Add paths preview",
            },
            Binding {
                key: "y / n",
                action: "Confirm / keep original",
                context: "prompts",
            },
            Binding {
                key: "paste",
                action: "Open Add paths",
                context: "bracketed paste",
            },
            Binding {
                key: "Esc",
                action: "Cancel dialog",
                context: "dialogs",
            },
            Binding {
                key: "F2",
                action: "Inspect MIDI without SF2",
                context: "SoundFont prompt",
            },
            Binding {
                key: "j/k / h/l",
                action: "Scroll text / path",
                context: "Info dialog",
            },
        ],
    },
    Category {
        name: "Session",
        rows: &[
            Binding {
                key: "1..4 / / / t / c",
                action: "Filter / search / follow / clear",
                context: "Logs",
            },
            Binding {
                key: "u / Backspace",
                action: "Undo Reset All / reset setting",
                context: "Settings",
            },
            Binding {
                key: "b",
                action: "Choose SoundFont (.sf2/.sf3)",
                context: "SoundFont MIDI",
            },
            Binding {
                key: "E",
                action: "Export track to WAV",
                context: "loaded / selected",
            },
            Binding {
                key: "Tab / Enter",
                action: "Browse / Path; select or validate",
                context: "SoundFont dialog",
            },
            Binding {
                key: "/ / ~ / s",
                action: "Filter / home / system SF2 folders",
                context: "SoundFont Browse",
            },
            Binding {
                key: "Backspace / h",
                action: "Parent / delete character",
                context: "SoundFont dialog",
            },
        ],
    },
];

pub(crate) const fn section_count() -> usize {
    CATEGORIES.len()
}

fn compiled_engines_label() -> String {
    #[allow(unused_mut)]
    let mut engines: Vec<&'static str> = Vec::new();
    #[cfg(feature = "backend-openmpt")]
    engines.push("openmpt");
    #[cfg(feature = "backend-xmp")]
    engines.push("xmp");
    #[cfg(feature = "backend-replayers")]
    {
        engines.push("pt2-clone");
        engines.push("ft2play");
        engines.push("st3play");
        engines.push("it2play");
    }
    #[cfg(feature = "backend-soundfont")]
    engines.push("soundfont");
    #[cfg(feature = "backend-ymfmidi")]
    engines.push("ymfmidi");
    #[cfg(feature = "backend-chip")]
    engines.push("chip");
    if engines.is_empty() {
        "none".to_owned()
    } else {
        engines.join(", ")
    }
}

fn color_depth_label(depth: crate::ui::ColorDepth) -> &'static str {
    match depth {
        crate::ui::ColorDepth::TrueColor => "TrueColor",
        crate::ui::ColorDepth::Ansi256 => "256-color",
        crate::ui::ColorDepth::Ansi16 => "16-color",
        crate::ui::ColorDepth::Default => "Default",
    }
}

enum DocRow {
    Blank,
    WordmarkRow(u16),
    Heading(String),
    Tagline(String),
    Meta { label: &'static str, value: String },
    Section(&'static str),
    Binding(crate::keymap::HelpEntry),
}

struct Document {
    rows: Vec<DocRow>,
    section_offsets: Vec<usize>,
}

fn build_document(app: &App, width: u16, height: u16) -> Document {
    let mut rows = Vec::with_capacity(140);
    let mut section_offsets = Vec::with_capacity(CATEGORIES.len());
    let sep = if app.ascii_mode { "." } else { "·" };
    let show_wordmark = !app.ascii_mode && width >= 52 && height >= 16;

    if show_wordmark {
        if height >= 18 {
            rows.push(DocRow::Blank);
        }
        for row_idx in 0..4 {
            rows.push(DocRow::WordmarkRow(row_idx));
        }
        rows.push(DocRow::Blank);
    } else {
        rows.push(DocRow::Heading(format!(
            "ModTrak v{}",
            env!("CARGO_PKG_VERSION")
        )));
        if height >= 8 {
            rows.push(DocRow::Blank);
        }
    }

    rows.push(DocRow::Tagline(format!(
        "modtrak {} {sep} tracker & MIDI player {sep} MIT",
        env!("CARGO_PKG_VERSION")
    )));

    if height >= 10 && width >= 30 {
        if let Some((cfg, data)) = crate::persistence::locations() {
            rows.push(DocRow::Meta {
                label: "config",
                value: cfg.display().to_string(),
            });
            rows.push(DocRow::Meta {
                label: "data",
                value: data.display().to_string(),
            });
        }
        rows.push(DocRow::Meta {
            label: "engines",
            value: compiled_engines_label(),
        });

        let rate_suffix = app
            .controller
            .as_ref()
            .map(|c| c.current())
            .filter(|s| s.track.is_some() && s.sample_rate > 0)
            .map_or_else(String::new, |s| format!(" @ {} Hz", s.sample_rate));
        let active_engine_label = app
            .controller
            .as_ref()
            .and_then(|c| c.current().active_engine)
            .map(|e| e.label().to_owned());
        let configured_label = format!(
            "{} / {}",
            app.tracker_engine.label(),
            app.midi_engine.label(),
        );
        let active_part = match active_engine_label {
            Some(engine) => format!("{engine} ({configured_label}){rate_suffix}"),
            None => format!("{configured_label}{rate_suffix}"),
        };
        let transparent_tag = if app.transparent_bg && !crate::ui::is_plain_color(app) {
            format!(" {sep} transparent")
        } else {
            String::new()
        };
        let display_part = format!(
            "{} {sep} {}{}",
            app.theme.label(),
            color_depth_label(app.color_depth),
            transparent_tag
        );
        rows.push(DocRow::Meta {
            label: "active",
            value: format!("{active_part} {sep} {display_part}"),
        });
    }

    for category in CATEGORIES {
        rows.push(DocRow::Blank);
        section_offsets.push(rows.len());
        rows.push(DocRow::Section(category.name));
        for entry in app.keymap.help_entries_for(category.name) {
            rows.push(DocRow::Binding(entry));
        }
        for binding in category.rows {
            if !binding.context.is_empty()
                && matches!(
                    category.name,
                    "Queue & Playlists" | "Patterns" | "Import" | "Session"
                )
            {
                rows.push(DocRow::Binding(crate::keymap::HelpEntry {
                    key: binding.key.to_owned(),
                    action: binding.action,
                    context: binding.context,
                }));
            }
        }
    }

    Document {
        rows,
        section_offsets,
    }
}

fn fallback_doc(app: &App) -> Document {
    build_document(app, 80, 20)
}

pub(crate) fn max_scroll(app: &App, hit: Option<&HelpHit>) -> u16 {
    if let Some(hit) = hit {
        return hit.total_lines.saturating_sub(hit.viewport_height) as u16;
    }
    let doc = fallback_doc(app);
    doc.rows.len().saturating_sub(1) as u16
}

pub(crate) fn section_scroll(app: &App, hit: Option<&HelpHit>, section: usize) -> u16 {
    let (offsets, max) = if let Some(hit) = hit {
        (
            &hit.section_offsets,
            hit.total_lines.saturating_sub(hit.viewport_height),
        )
    } else {
        let doc = fallback_doc(app);
        let max = doc.rows.len().saturating_sub(1);
        let target = doc
            .section_offsets
            .get(section)
            .copied()
            .unwrap_or(0)
            .min(max);
        return target as u16;
    };
    offsets.get(section).copied().unwrap_or(0).min(max) as u16
}

pub(crate) fn next_section_scroll(
    app: &App,
    hit: Option<&HelpHit>,
    current_scroll: u16,
    backwards: bool,
) -> u16 {
    let owned_doc;
    let (offsets, max) = if let Some(hit) = hit {
        (
            &hit.section_offsets,
            hit.total_lines.saturating_sub(hit.viewport_height),
        )
    } else {
        owned_doc = fallback_doc(app);
        (
            &owned_doc.section_offsets,
            owned_doc.rows.len().saturating_sub(1),
        )
    };
    let cur = usize::from(current_scroll);
    if backwards {
        let prev = offsets
            .iter()
            .copied()
            .rev()
            .find(|&pos| pos < cur)
            .unwrap_or(0);
        prev.min(max) as u16
    } else {
        let next = offsets.iter().copied().find(|&pos| pos > cur).unwrap_or(0);
        next.min(max) as u16
    }
}

pub(in crate::ui) fn render(frame: &mut Frame<'_>, app: &mut App, main: Rect, scroll: u16) {
    if main.width == 0 || main.height == 0 {
        return;
    }
    let inset = u16::from(main.width >= 40);
    let available = main.width.saturating_sub(2 * inset);
    let area = Rect {
        x: main.x + inset + available.saturating_sub(132) / 2,
        width: available.min(132),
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
    let base_style = if app.ascii_mode {
        Style::default()
    } else {
        Style::default().bg(RAISED).fg(TEXT)
    };
    frame.render_widget(block.style(base_style), area);

    if inner.width == 0 || inner.height == 0 {
        if border {
            render_border_chrome(
                frame.buffer_mut(),
                app.ascii_mode,
                area,
                &BorderChrome {
                    top_left: "? Help & About",
                    top_right: None,
                    left_bottom: None,
                    center_bottom: None,
                    density: app.ui_density,
                    hints: &[("Esc", "close")],
                },
            );
        }
        return;
    }

    let doc = build_document(app, inner.width, inner.height);
    let total_lines = doc.rows.len();
    let viewport_height = usize::from(inner.height);
    let max_offset = total_lines.saturating_sub(viewport_height);
    let offset = usize::from(scroll).min(max_offset);

    let has_scroll = total_lines > viewport_height && inner.width > 3;
    let content_area = if has_scroll {
        Rect {
            width: inner.width.saturating_sub(scroll::SCROLLBAR_RESERVE),
            ..inner
        }
    } else {
        inner
    };

    let pad_x = if content_area.width >= 52 { 2u16 } else { 0u16 };
    let text_x = content_area.x.saturating_add(pad_x);
    let text_w = usize::from(content_area.width.saturating_sub(pad_x * 2));

    let wordmark_start = doc
        .rows
        .iter()
        .position(|r| matches!(r, DocRow::WordmarkRow(0)));
    if let Some(wm_start) = wordmark_start {
        let wm_end = wm_start + 4;
        if offset <= wm_start && wm_end <= offset + viewport_height {
            let rel_y = (wm_start - offset) as u16;
            let wm_w = 41u16.min(text_w as u16);
            if wm_w > 0 {
                let wm_rect = Rect::new(text_x, content_area.y.saturating_add(rel_y), wm_w, 4);
                let _ = crate::ui::halfblock::draw_wordmark(
                    frame.buffer_mut(),
                    wm_rect,
                    "MODTRAK",
                    false,
                );
            }
        }
    }

    for (vis_idx, row) in doc
        .rows
        .iter()
        .skip(offset)
        .take(viewport_height)
        .enumerate()
    {
        let y = content_area.y.saturating_add(vis_idx as u16);
        if text_w == 0 {
            break;
        }
        match row {
            DocRow::Blank | DocRow::WordmarkRow(_) => {}
            DocRow::Heading(heading) => {
                let clipped = clip_ellipsis(heading, text_w, app.ascii_mode);
                let line = Line::from(Span::styled(
                    clipped,
                    Style::default()
                        .fg(ink(app, FOCUS))
                        .add_modifier(Modifier::BOLD),
                ));
                frame.render_widget(Paragraph::new(line), Rect::new(text_x, y, text_w as u16, 1));
            }
            DocRow::Tagline(tagline) => {
                let clipped = clip_ellipsis(tagline, text_w, app.ascii_mode);
                let line = Line::from(Span::styled(clipped, Style::default().fg(ink(app, TEXT))));
                frame.render_widget(Paragraph::new(line), Rect::new(text_x, y, text_w as u16, 1));
            }
            DocRow::Meta { label, value } => {
                let label_w = if text_w >= 24 { 9usize } else { 0usize };
                let line = if label_w > 0 {
                    let lbl = format!("{label:<9}");
                    let val_max = text_w.saturating_sub(label_w);
                    let clipped = safe_clip_ellipsis(value, val_max, app.ascii_mode);
                    Line::from(vec![
                        Span::styled(lbl, Style::default().fg(ink(app, MUTED))),
                        Span::styled(clipped, Style::default().fg(ink(app, TEXT))),
                    ])
                } else {
                    let combined = format!("{label}: {value}");
                    let clipped = safe_clip_ellipsis(&combined, text_w, app.ascii_mode);
                    Line::from(Span::styled(
                        clipped.into_owned(),
                        Style::default().fg(ink(app, TEXT)),
                    ))
                };
                frame.render_widget(Paragraph::new(line), Rect::new(text_x, y, text_w as u16, 1));
            }
            DocRow::Section(name) => {
                let clipped = clip_ellipsis(name, text_w, app.ascii_mode);
                let line = Line::from(Span::styled(
                    clipped,
                    Style::default()
                        .fg(ink(app, FOCUS))
                        .add_modifier(Modifier::BOLD),
                ));
                frame.render_widget(Paragraph::new(line), Rect::new(text_x, y, text_w as u16, 1));
            }
            DocRow::Binding(binding) => {
                let line = format_binding_line(app, binding, text_w);
                frame.render_widget(Paragraph::new(line), Rect::new(text_x, y, text_w as u16, 1));
            }
        }
    }

    if has_scroll {
        scroll::render_scrollbar(
            frame,
            inner,
            total_lines,
            viewport_height,
            offset,
            app.ascii_mode,
        );
    }

    if border {
        let scroll_hint = if app.vim_keys() { "j/k" } else { "↑/↓" };
        let hints: &[(&str, &str)] = if area.width >= 60 {
            &[
                (scroll_hint, "scroll"),
                ("1-7", "section"),
                ("Esc", "close"),
            ]
        } else if area.width >= 40 {
            &[(scroll_hint, "scroll"), ("Esc", "close")]
        } else {
            &[("Esc", "close")]
        };
        let range_label = if area.width >= 48 && total_lines > 0 {
            let start = offset + 1;
            let end = (offset + viewport_height).min(total_lines);
            Some(format!("{start}-{end} of {total_lines}"))
        } else {
            None
        };
        let top_left = if area.width >= 40 {
            "? Help & About"
        } else {
            "Help"
        };
        render_border_chrome(
            frame.buffer_mut(),
            app.ascii_mode,
            area,
            &BorderChrome {
                top_left,
                top_right: range_label.as_deref().map(|s| (s, MUTED)),
                left_bottom: None,
                center_bottom: None,
                density: app.ui_density,
                hints,
            },
        );
    }

    app.hit_map.help = Some(HelpHit {
        body: content_area,
        total_lines,
        viewport_height,
        section_offsets: doc.section_offsets,
    });
}

fn format_binding_line(
    app: &App,
    binding: &crate::keymap::HelpEntry,
    width: usize,
) -> Line<'static> {
    let key_style = Style::default().fg(ink(app, PLAYING));
    let action_style = Style::default().fg(ink(app, TEXT));
    let ctx_style = Style::default().fg(ink(app, MUTED));

    if width < 52 {
        let key_w = display_width(&binding.key);
        if key_w + 2 >= width {
            let clipped = clip_ellipsis(&binding.key, width, app.ascii_mode).into_owned();
            return Line::from(Span::styled(clipped, key_style));
        }
        let action_max = width.saturating_sub(key_w + 2);
        let action = clip_ellipsis(binding.action, action_max, app.ascii_mode);
        return Line::from(vec![
            Span::styled(binding.key.clone(), key_style),
            Span::raw("  "),
            Span::styled(action, action_style),
        ]);
    }

    let indent = "  ";
    let indent_w = 2usize;
    let key_col = 18usize;
    let key_clipped = clip_ellipsis(&binding.key, key_col, app.ascii_mode).into_owned();
    let key_w = display_width(&key_clipped);
    let key_pad = " ".repeat(key_col.saturating_sub(key_w) + 2);

    let left_used = indent_w + key_col + 2;
    let remaining = width.saturating_sub(left_used);

    if width >= 88 && !binding.context.is_empty() && remaining > 16 {
        let ctx_w = display_width(binding.context).min(remaining / 2);
        let ctx_clipped = clip_ellipsis(binding.context, ctx_w, app.ascii_mode);
        let actual_ctx_w = display_width(&ctx_clipped);
        let action_max = remaining.saturating_sub(actual_ctx_w + 2);
        let action_clipped = clip_ellipsis(binding.action, action_max, app.ascii_mode);
        let action_w = display_width(&action_clipped);
        let gap = remaining.saturating_sub(action_w + actual_ctx_w);
        Line::from(vec![
            Span::raw(indent),
            Span::styled(key_clipped, key_style),
            Span::raw(key_pad),
            Span::styled(action_clipped, action_style),
            Span::raw(" ".repeat(gap)),
            Span::styled(ctx_clipped, ctx_style),
        ])
    } else {
        let action_clipped = clip_ellipsis(binding.action, remaining, app.ascii_mode);
        Line::from(vec![
            Span::raw(indent),
            Span::styled(key_clipped, key_style),
            Span::raw(key_pad),
            Span::styled(action_clipped, action_style),
        ])
    }
}
