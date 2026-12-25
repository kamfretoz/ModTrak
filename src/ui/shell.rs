use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::ui::{
    DIVIDER, FOCUS, INFO, MUTED, WARNING, chassis, clip_ellipsis, display_width, ink, safe_text,
};
use crate::{
    app::{ActiveTab, App, Overlay},
    persistence::UiDensity,
};

pub(in crate::ui) struct Shell {
    pub content: Rect,
    pub chassis: Option<chassis::ChassisLayout>,
    pub transport: Rect,
    pub status: Rect,
    pub footer: Rect,
    pub windowed: bool,
}

pub(in crate::ui) fn render(frame: &mut Frame<'_>, app: &mut App, error: &str) -> Shell {
    let area = frame.area();
    if area.width >= 60 && area.height >= 14 {
        let mut m = crate::ui::density::shell_metrics(area, app.ui_density, app.transport_size);
        if app.zen_mode {
            m.nav_h = 0;
            m.dock_gap = 0;
            m.transport_h = 1;
        }
        let content_h = m
            .shell_area
            .height
            .saturating_sub(m.nav_h + m.dock_gap + m.transport_h);
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(m.nav_h),
                Constraint::Length(content_h),
                Constraint::Length(m.dock_gap),
                Constraint::Length(m.transport_h),
            ])
            .split(m.shell_area);
        let chassis = if app.zen_mode {
            None
        } else {
            chassis::ChassisLayout::compute(
                rows[1],
                area,
                app.visual_deck,
                app.show_logo,
                app.ui_fx.deck_scale(),
                app.ui_density,
            )
        };
        let nav_limit = chassis.and_then(|c| c.nav_right_limit());
        if rows[0].height > 0 {
            let nav_row_y = if rows[0].height >= 3 {
                rows[0].y + 1
            } else {
                rows[0].y
            };
            top_nav(frame, app, rows[0], error, nav_limit);
            let active_tab_rect = app
                .hit_map
                .tabs
                .iter()
                .find(|(_, t)| *t == app.active_tab)
                .map(|(r, _)| *r);
            app.ui_fx.sync_nav_pill(active_tab_rect);
            app.ui_fx.render_nav_pill(frame, nav_row_y);
        } else {
            app.hit_map.tabs.clear();
            app.ui_fx.sync_nav_pill(None);
        }
        return Shell {
            content: rows[1],
            chassis,
            transport: rows[3],
            status: Rect::default(),
            footer: Rect::default(),
            windowed: true,
        };
    }

    if area.width >= 40 && area.height >= 12 {
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(1),
                Constraint::Length(area.height.saturating_sub(4)),
                Constraint::Length(2),
                Constraint::Length(1),
            ])
            .split(area);
        top_nav(frame, app, rows[0], error, None);
        return Shell {
            content: rows[1],
            chassis: None,
            transport: rows[2],
            status: rows[3],
            footer: Rect::default(),
            windowed: false,
        };
    }

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(area.height.saturating_sub(3)),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(area);
    top_nav(frame, app, rows[0], error, None);
    Shell {
        content: rows[1],
        chassis: None,
        transport: rows[2],
        status: Rect::default(),
        footer: rows[3],
        windowed: false,
    }
}

fn top_nav(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    error: &str,
    nav_right_limit: Option<u16>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    app.hit_map.nav_bar = Some(area);
    let width = usize::from(area.width);
    if width < 40 {
        render_tiny_nav(frame, app, area, width, error);
        return;
    }

    let q_count = app.queue.entries().len();
    let p_count = app.playlists.entries.len();
    if width < 76 {
        render_compact_nav(frame, app, area, width, q_count, p_count);
    } else {
        render_full_nav(frame, app, area, width, q_count, p_count, nav_right_limit);
    }
}

fn render_tiny_nav(frame: &mut Frame<'_>, app: &mut App, area: Rect, width: usize, error: &str) {
    if error.starts_with("! ERROR") && matches!(app.overlay, Overlay::None) {
        let short_err = if error.contains("R retry") {
            let trimmed = error
                .trim_start_matches("! ERROR ")
                .trim_end_matches("; R retry");
            format!("! ERROR R retry: {trimmed}")
        } else {
            error.to_owned()
        };
        let text = crate::ui::text::safe_clip_ellipsis(&short_err, width, app.ascii_mode);
        frame.render_widget(
            Paragraph::new(text.as_ref()).style(
                Style::default()
                    .fg(ink(app, WARNING))
                    .add_modifier(Modifier::BOLD),
            ),
            area,
        );
        return;
    }

    let items = [
        (ActiveTab::Library, "1L"),
        (ActiveTab::Visualizer, "2V"),
        (ActiveTab::Timeline, "3T"),
        (ActiveTab::Settings, "4S"),
    ];
    let mut spans = vec![Span::raw(" ")];
    let mut cursor_x = area.x.saturating_add(1);
    for (idx, (tab, label)) in items.iter().enumerate() {
        if idx > 0 {
            spans.push(Span::raw(" "));
            cursor_x = cursor_x.saturating_add(1);
        }
        let text = if app.active_tab == *tab {
            let s = format!("[{label}]");
            spans.push(Span::styled(
                s.clone(),
                Style::default()
                    .fg(ink(app, FOCUS))
                    .add_modifier(Modifier::BOLD),
            ));
            s
        } else {
            spans.push(Span::styled(*label, Style::default().fg(ink(app, MUTED))));
            (*label).to_owned()
        };
        let w = u16::try_from(display_width(&text)).unwrap_or(u16::MAX);
        app.hit_map
            .tabs
            .push((Rect::new(cursor_x, area.y, w, 1), *tab));
        cursor_x = cursor_x.saturating_add(w);
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn render_compact_nav(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    width: usize,
    q_count: usize,
    p_count: usize,
) {
    let nav_row = Rect {
        y: if area.height >= 3 { area.y + 1 } else { area.y },
        height: 1,
        ..area
    };
    let numbered = width >= 56;
    let gap = match app.ui_density {
        UiDensity::Compact => " ",
        UiDensity::Normal => "  ",
        UiDensity::Relaxed => {
            if width >= 66 {
                "   "
            } else {
                "  "
            }
        }
    };
    let _ = (q_count, p_count);
    let tabs = [
        (ActiveTab::Library, "1", "Lib".to_owned()),
        (ActiveTab::Visualizer, "2", "Viz".to_owned()),
        (ActiveTab::Timeline, "3", "Pat".to_owned()),
        (ActiveTab::Settings, "4", "Set".to_owned()),
    ];
    let mut spans = vec![Span::raw(" ")];
    let mut cursor_x = area.x.saturating_add(1);
    for (idx, (tab, num, label)) in tabs.into_iter().enumerate() {
        if idx > 0 {
            spans.push(Span::raw(gap));
            cursor_x = cursor_x.saturating_add(gap.len() as u16);
        }
        let active = app.active_tab == tab;
        let text = if numbered {
            format!("{num} {label}")
        } else {
            label
        };
        let rendered = if app.ascii_mode && active {
            format!("[{text}]")
        } else {
            text
        };
        let w = u16::try_from(display_width(&rendered)).unwrap_or(u16::MAX);
        app.hit_map
            .tabs
            .push((Rect::new(cursor_x, area.y, w, area.height), tab));
        cursor_x = cursor_x.saturating_add(w);
        if numbered && (!app.ascii_mode || !active) {
            let num_prefix = format!("{num} ");
            let rest = rendered
                .strip_prefix(&num_prefix)
                .unwrap_or(&rendered)
                .to_owned();
            spans.push(Span::styled(
                num_prefix,
                Style::default().fg(ink(app, if active { FOCUS } else { MUTED })),
            ));
            spans.push(Span::styled(rest, tab_style(app, tab)));
        } else {
            spans.push(Span::styled(rendered, tab_style(app, tab)));
        }
    }

    let help_label = if app.ascii_mode { "[?]" } else { "?" };
    let help_w = display_width(help_label);
    let used = usize::from(cursor_x.saturating_sub(area.x));
    if used + 2 + help_w < width {
        let pad = width - used - help_w - 1;
        spans.push(Span::raw(" ".repeat(pad)));
        let help_x = area
            .x
            .saturating_add(u16::try_from(used + pad).unwrap_or(u16::MAX));
        app.hit_map.help_button = Some(Rect::new(
            help_x,
            area.y,
            u16::try_from(help_w).unwrap_or(u16::MAX),
            area.height,
        ));
        spans.push(Span::styled(
            help_label,
            Style::default().fg(ink(app, MUTED)),
        ));
        spans.push(Span::raw(" "));
    }

    frame.render_widget(Paragraph::new(Line::from(spans)), nav_row);
}

fn render_full_nav(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    width: usize,
    q_count: usize,
    p_count: usize,
    nav_right_limit: Option<u16>,
) {
    let nav_row = Rect {
        y: if area.height >= 3 { area.y + 1 } else { area.y },
        height: 1,
        ..area
    };
    let target_right = nav_right_limit.map_or(width, |limit| {
        usize::from(limit.saturating_sub(area.x)).min(width)
    });
    let budget = if target_right >= 76 {
        target_right
    } else {
        width
    };
    let (lead_pad, gap, right_sep, trail_pad) = match app.ui_density {
        UiDensity::Compact => (" ", " ", " ", " "),
        UiDensity::Normal => (
            " ",
            if budget >= 114 {
                "   "
            } else if budget >= 104 {
                "  "
            } else {
                " "
            },
            "  ",
            " ",
        ),
        UiDensity::Relaxed => (
            "  ",
            if budget >= 122 {
                "    "
            } else if budget >= 96 {
                "   "
            } else if budget >= 90 {
                "  "
            } else {
                " "
            },
            if budget >= 96 { "   " } else { "  " },
            "  ",
        ),
    };
    let brand = if app.ascii_mode { "*" } else { "♪" };
    let _ = (q_count, p_count);
    let tabs = [
        (ActiveTab::Library, "1", "Library".to_owned()),
        (ActiveTab::Visualizer, "2", "Visualizer".to_owned()),
        (ActiveTab::Timeline, "3", "Patterns".to_owned()),
        (ActiveTab::Settings, "4", "Settings".to_owned()),
    ];

    let mut left_spans = vec![
        Span::raw(lead_pad),
        Span::styled(
            brand,
            Style::default()
                .fg(ink(app, FOCUS))
                .add_modifier(Modifier::BOLD),
        ),
    ];
    let mut left_width = lead_pad.len() + display_width(brand);
    let plain = crate::ui::is_plain_color(app);
    for (tab, num, label) in tabs {
        left_spans.push(Span::raw(gap));
        left_width += gap.len();
        let active = app.active_tab == tab;
        let full = format!("{num} {label}");
        let rendered = if active && app.ui_density == UiDensity::Relaxed {
            if app.ascii_mode {
                format!("[ {full} ]")
            } else {
                format!(" {full} ")
            }
        } else if app.ascii_mode && active {
            format!("[{full}]")
        } else {
            full
        };
        let tab_w = display_width(&rendered);
        let tab_x = area
            .x
            .saturating_add(u16::try_from(left_width).unwrap_or(u16::MAX));
        app.hit_map.tabs.push((
            Rect::new(
                tab_x,
                area.y,
                u16::try_from(tab_w).unwrap_or(u16::MAX),
                area.height,
            ),
            tab,
        ));
        left_width += tab_w;
        if active && app.ui_density == UiDensity::Relaxed {
            if app.ascii_mode {
                left_spans.push(Span::styled(rendered, tab_style(app, tab)));
            } else {
                let mut pad_st = Style::default().fg(ink(app, FOCUS));
                let mut lbl_st = if plain {
                    tab_style(app, tab)
                } else {
                    Style::default()
                        .fg(ink(app, FOCUS))
                        .add_modifier(Modifier::BOLD)
                };
                if !plain {
                    pad_st = pad_st.bg(crate::ui::palette::RAISED);
                    lbl_st = lbl_st.bg(crate::ui::palette::RAISED);
                }
                left_spans.push(Span::styled(" ", pad_st));
                left_spans.push(Span::styled(format!("{num} "), pad_st));
                left_spans.push(Span::styled(label, lbl_st));
                left_spans.push(Span::styled(" ", pad_st));
            }
        } else if !app.ascii_mode || !active {
            left_spans.push(Span::styled(
                format!("{num} "),
                Style::default().fg(ink(app, if active { FOCUS } else { MUTED })),
            ));
            let label_style =
                if tab == ActiveTab::Library && app.ui_fx.queue_pulse > 0.01 && !app.ascii_mode {
                    let base = tab_style(app, tab);
                    base.fg(crate::ui::fx::lerp_color(
                        base.fg.unwrap_or(crate::ui::TEXT),
                        crate::ui::PLAYING,
                        app.ui_fx.queue_pulse,
                    ))
                } else {
                    tab_style(app, tab)
                };
            left_spans.push(Span::styled(label, label_style));
        } else {
            left_spans.push(Span::styled(rendered, tab_style(app, tab)));
        }
    }

    let theme_label = app.theme.label();
    let help_label = if app.ascii_mode { "[?]" } else { "?" };
    let right_sep_w = right_sep.len();
    let trail_w = trail_pad.len();

    let (show_theme, show_help, right_width) = [(true, true), (false, true)]
        .into_iter()
        .find_map(|(t, h)| {
            let mut w = trail_w;
            if t {
                w += display_width(theme_label);
            }
            if h {
                if t {
                    w += right_sep_w;
                }
                w += display_width(help_label);
            }
            (left_width + 2 + w <= budget).then_some((t, h, w))
        })
        .unwrap_or((false, false, 0));

    if right_width > 0 && left_width + 2 + right_width <= width {
        let pad = if left_width + 2 + right_width <= target_right {
            target_right - left_width - right_width
        } else if nav_right_limit.is_some() {
            3.min(width - left_width - right_width)
        } else {
            width - left_width - right_width
        };
        left_spans.push(Span::raw(" ".repeat(pad)));
        let mut rx = area
            .x
            .saturating_add(u16::try_from(left_width + pad).unwrap_or(u16::MAX));
        let mut need_sep = false;

        if show_theme {
            if need_sep {
                left_spans.push(Span::raw(right_sep));
                rx = rx.saturating_add(right_sep_w as u16);
            }
            let tw = u16::try_from(display_width(theme_label)).unwrap_or(u16::MAX);
            app.hit_map.theme_toggle = Some(Rect::new(rx, area.y, tw, area.height));
            left_spans.push(Span::styled(
                theme_label,
                Style::default()
                    .fg(ink(app, DIVIDER))
                    .add_modifier(Modifier::DIM),
            ));
            rx = rx.saturating_add(tw);
            need_sep = true;
        }
        if show_help {
            if need_sep {
                left_spans.push(Span::raw(right_sep));
                rx = rx.saturating_add(right_sep_w as u16);
            }
            let hw = u16::try_from(display_width(help_label)).unwrap_or(u16::MAX);
            app.hit_map.help_button = Some(Rect::new(rx, area.y, hw, area.height));
            left_spans.push(Span::styled(
                help_label,
                Style::default().fg(ink(app, MUTED)),
            ));
        }
        left_spans.push(Span::raw(trail_pad));
    }

    frame.render_widget(Paragraph::new(Line::from(left_spans)), nav_row);
}

fn tab_style(app: &App, tab: ActiveTab) -> Style {
    if app.active_tab == tab {
        Style::default()
            .fg(ink(app, FOCUS))
            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
    } else {
        Style::default().fg(ink(app, MUTED))
    }
}

pub(in crate::ui) fn compact_status_bar(frame: &mut Frame<'_>, app: &App, area: Rect, error: &str) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let width = usize::from(area.width);
    if error.starts_with('!') {
        let clipped = crate::ui::text::safe_clip_ellipsis(error, width, app.ascii_mode);
        frame.render_widget(
            Paragraph::new(clipped.as_ref()).style(
                Style::default()
                    .fg(ink(app, WARNING))
                    .add_modifier(Modifier::BOLD),
            ),
            area,
        );
        return;
    }
    let trimmed = safe_text(error);
    let right_hints = "  ? help  q quit";
    let right_w = display_width(right_hints);
    if !trimmed.is_empty() && width >= right_w + 8 {
        let msg_budget = width - right_w - 1;
        let clipped = clip_ellipsis(&trimmed, msg_budget, app.ascii_mode);
        let used = 1 + display_width(&clipped);
        let pad = width.saturating_sub(used + right_w);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::raw(" "),
                Span::styled(clipped, Style::default().fg(ink(app, INFO))),
                Span::raw(" ".repeat(pad)),
                Span::styled(right_hints, Style::default().fg(ink(app, MUTED))),
            ])),
            area,
        );
        return;
    }
    let hints = " Space play  ? help  q quit";
    let clipped = clip_ellipsis(hints, width, app.ascii_mode);
    frame.render_widget(
        Paragraph::new(clipped).style(Style::default().fg(ink(app, MUTED))),
        area,
    );
}

pub(in crate::ui) fn emergency_footer(frame: &mut Frame<'_>, app: &App, area: Rect) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let text = if matches!(app.overlay, Overlay::None) {
        "Space ? q"
    } else {
        "Esc Enter"
    };
    frame.render_widget(
        Paragraph::new(text).style(
            Style::default()
                .fg(ink(app, FOCUS))
                .add_modifier(Modifier::BOLD),
        ),
        area,
    );
}
