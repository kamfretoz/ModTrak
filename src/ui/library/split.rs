use std::time::{Duration, Instant};

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Style},
    widgets::Paragraph,
};

use crate::ui::{
    ColorDepth, ERROR, INFO, WARNING, browser,
    chassis::{self, ChassisLayout, SplitChassisSpec, SplitPaneSpec},
    chrome::{PaneContext, PanelChrome, render_panel_frame},
    info_panel::{self, InspectorTarget},
    ink, library,
    playlist::{self, QueueScrollCells, QueueViewOptions},
    playlists,
};
use crate::{
    EntryId,
    app::{ActiveTab, App, Focus, SplitSource},
    audio::{Snapshot, State, Track},
    queue::{Entry, Queue},
};

const FILES_HINTS: &[(&str, &str)] = &[
    ("↵", "open/play"),
    ("a", "queue"),
    ("Tab", "queue"),
    ("L", "library"),
    ("/", "filter"),
    ("S", "sort"),
    ("I", "info"),
    ("w", "split"),
    ("?", "help"),
];

const FILES_FILTERED_HINTS: &[(&str, &str)] = &[
    ("↵", "open/play"),
    ("a", "queue"),
    ("Esc", "clear"),
    ("/", "edit"),
    ("S", "sort"),
    ("?", "help"),
];

const FILTER_EDIT_HINTS: &[(&str, &str)] = &[
    ("↑/↓", "select"),
    ("↵", "apply"),
    ("^U", "clear"),
    ("Esc", "cancel"),
];

const QUEUE_SEARCH_EDIT_HINTS: &[(&str, &str)] = &[
    ("↑/↓", "match"),
    ("↵", "apply"),
    ("^U", "clear"),
    ("Esc", "cancel"),
];

const QUEUE_HINTS: &[(&str, &str)] = &[
    ("↵", "play"),
    ("Tab", "files"),
    ("J/K", "move"),
    ("P", "next"),
    ("d", "delete"),
    ("c", "clear"),
    ("u", "undo"),
    ("/", "find"),
    ("I", "info"),
    ("w", "split"),
    ("?", "help"),
];

const QUEUE_MISSING_HINTS: &[(&str, &str)] = &[
    ("↵", "play"),
    ("X", "prune"),
    ("d", "delete"),
    ("c", "clear"),
    ("u", "undo"),
    ("/", "find"),
    ("Tab", "files"),
    ("w", "split"),
    ("?", "help"),
];

const QUEUE_SEARCHED_HINTS: &[(&str, &str)] = &[
    ("↵", "play"),
    ("</>", "match"),
    ("Esc", "clear"),
    ("/", "edit"),
    ("I", "info"),
    ("?", "help"),
];

const PLAYLISTS_HINTS: &[(&str, &str)] = &[
    ("↵", "load"),
    ("a", "append"),
    ("L", "files"),
    ("Tab", "queue"),
    ("e", "rename"),
    ("d", "delete"),
    ("S", "sort"),
    ("/", "filter"),
    ("I", "info"),
    ("w", "split"),
    ("?", "help"),
];

const PLAYLISTS_FILTERED_HINTS: &[(&str, &str)] = &[
    ("↵", "load"),
    ("a", "append"),
    ("Esc", "clear"),
    ("/", "edit"),
    ("?", "help"),
];

const SPLIT_FILES_HINTS: &[(&str, &str)] = &[
    ("↵", "play"),
    ("a", "add"),
    ("/", "filter"),
    ("Tab", "focus"),
    ("w", "unsplit"),
    ("?", "help"),
];
const SPLIT_FILES_FILTERED_HINTS: &[(&str, &str)] =
    &[("↵", "play"), ("Esc", "clear"), ("Tab", "focus")];
const LIBRARY_HINTS: &[(&str, &str)] = &[
    ("↵", "play"),
    ("a/A", "queue"),
    ("P", "next"),
    ("Alt+O", "files"),
    ("Tab", "queue"),
    ("L", "mode"),
    ("e", "sources"),
    ("F", "group"),
    ("S", "sort"),
    ("*", "fav"),
    ("/", "filter"),
    ("w", "split"),
    ("?", "help"),
];
const LIBRARY_FILTERED_HINTS: &[(&str, &str)] = &[
    ("↵", "play"),
    ("a/A", "queue"),
    ("P", "next"),
    ("Esc", "clear"),
    ("/", "edit"),
    ("?", "help"),
];
const SPLIT_LIBRARY_HINTS: &[(&str, &str)] = &[
    ("↵", "play"),
    ("a/A", "add"),
    ("P", "next"),
    ("*", "fav"),
    ("L", "files"),
    ("/", "filter"),
    ("Tab", "focus"),
    ("w", "unsplit"),
    ("?", "help"),
];
const SPLIT_LIBRARY_FILTERED_HINTS: &[(&str, &str)] =
    &[("↵", "play"), ("Esc", "clear"), ("Tab", "focus")];
const SPLIT_PLAYLISTS_HINTS: &[(&str, &str)] = &[
    ("↵", "load"),
    ("a", "append"),
    ("L", "files"),
    ("/", "filter"),
    ("Tab", "focus"),
    ("w", "unsplit"),
    ("?", "help"),
];
const SPLIT_PLAYLISTS_FILTERED_HINTS: &[(&str, &str)] =
    &[("↵", "load"), ("Esc", "clear"), ("Tab", "focus")];
const SPLIT_QUEUE_HINTS: &[(&str, &str)] = &[
    ("↵", "play"),
    ("J/K", "move"),
    ("d", "remove"),
    ("c", "clear"),
    ("u", "undo"),
    ("w", "unsplit"),
    ("?", "help"),
];
const SPLIT_QUEUE_MISSING_HINTS: &[(&str, &str)] = &[
    ("↵", "play"),
    ("X", "prune"),
    ("d", "remove"),
    ("u", "undo"),
    ("w", "unsplit"),
    ("?", "help"),
];
const SPLIT_QUEUE_SEARCHED_HINTS: &[(&str, &str)] = &[
    ("↵", "play"),
    ("</>", "match"),
    ("Esc", "clear"),
    ("Tab", "focus"),
];

fn files_hints(app: &App, split: bool) -> &'static [(&'static str, &'static str)] {
    if app.library_mode {
        if app.library.filter_active {
            return FILTER_EDIT_HINTS;
        }
        if !app.library.query.is_empty() {
            return if split {
                SPLIT_LIBRARY_FILTERED_HINTS
            } else {
                LIBRARY_FILTERED_HINTS
            };
        }
        return if split {
            SPLIT_LIBRARY_HINTS
        } else {
            LIBRARY_HINTS
        };
    }
    if let Some(browser) = &app.browser {
        if browser.filter_active {
            return FILTER_EDIT_HINTS;
        }
        if browser.has_active_filter() {
            return if split {
                SPLIT_FILES_FILTERED_HINTS
            } else {
                FILES_FILTERED_HINTS
            };
        }
    }
    if split {
        SPLIT_FILES_HINTS
    } else {
        FILES_HINTS
    }
}

fn queue_hints(app: &App, split: bool) -> &'static [(&'static str, &'static str)] {
    if app.queue_ui.search_active {
        return QUEUE_SEARCH_EDIT_HINTS;
    }
    if !app.queue_ui.query.is_empty() {
        return if split {
            SPLIT_QUEUE_SEARCHED_HINTS
        } else {
            QUEUE_SEARCHED_HINTS
        };
    }
    if app.queue.unavailable_count() > 0 {
        return if split {
            SPLIT_QUEUE_MISSING_HINTS
        } else {
            QUEUE_MISSING_HINTS
        };
    }
    if split {
        SPLIT_QUEUE_HINTS
    } else {
        QUEUE_HINTS
    }
}

fn playlists_hints(app: &App, split: bool) -> &'static [(&'static str, &'static str)] {
    if app.playlists.filter_active {
        return FILTER_EDIT_HINTS;
    }
    if !app.playlists.query.is_empty() {
        return if split {
            SPLIT_PLAYLISTS_FILTERED_HINTS
        } else {
            PLAYLISTS_FILTERED_HINTS
        };
    }
    if split {
        SPLIT_PLAYLISTS_HINTS
    } else {
        PLAYLISTS_HINTS
    }
}

struct LibrarySplitView<'a> {
    active: bool,
    paused: bool,
    added: Option<EntryId>,
    current_duration: Option<Duration>,
    left_bottom: Option<(&'a str, Color)>,
}

fn queue_top_right_badge(app: &App, current_duration: Option<Duration>) -> Option<(String, Color)> {
    let sep = if app.ascii_mode { " | " } else { " · " };
    let mut parts: Vec<String> = Vec::new();
    let (mut sum, mut known, total) = app.queue.total_duration();
    if let Some(cur_id) = app.queue.current()
        && let Some(cur) = app.queue.entries().iter().find(|e| e.id == cur_id)
        && cur.duration.is_none()
        && let Some(d) = current_duration
    {
        sum += d;
        known += 1;
    }
    if known > 0 {
        let mut formatted = crate::ui::text::format_total_duration(sum);
        if known < total {
            formatted.push('+');
        }
        parts.push(formatted);
    }
    let missing = app.queue.unavailable_count();
    if missing > 0 {
        parts.push(format!("! {missing} missing"));
    }
    if parts.is_empty() {
        None
    } else {
        let color = if missing > 0 { WARNING } else { INFO };
        Some((parts.join(sep), color))
    }
}

pub(in crate::ui) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    chassis: Option<ChassisLayout>,
    app: &mut App,
    now: Instant,
    windowed: bool,
    left_bottom: Option<(&str, Color)>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }

    let snapshot = app.controller.as_ref().map(|c| c.current());
    let current_duration = app
        .queue
        .current()
        .and_then(|id| app.queue.entries().iter().find(|e| e.id == id))
        .and_then(|entry| known_duration(entry, &app.queue, snapshot.as_ref()));
    let paused = snapshot
        .as_ref()
        .is_some_and(|s| matches!(s.state, State::Paused));
    let active = snapshot.as_ref().is_some_and(|s| {
        matches!(
            s.state,
            State::Playing | State::Paused | State::Loading | State::Seeking
        )
    });
    let added = app
        .add_highlight
        .filter(|(_, until)| {
            now < *until && !app.visual_state.reduced_motion && !app.message.starts_with('!')
        })
        .map(|(id, _)| id);

    if app.split_view && area.width >= 76 && area.height >= 10 {
        render_split(
            frame,
            area,
            chassis,
            app,
            windowed,
            &LibrarySplitView {
                active,
                paused,
                added,
                current_duration,
                left_bottom,
            },
        );
        return;
    }

    let plain =
        app.ascii_mode || matches!(app.color_depth, ColorDepth::Ansi16 | ColorDepth::Default);
    match app.active_tab {
        ActiveTab::Library if app.focus == Focus::Queue => {
            let hints = queue_hints(app, false);
            render_queue_panel(
                frame,
                app,
                QueuePanelParams {
                    area,
                    chassis,
                    pane: &PaneContext {
                        windowed,
                        focused: true,
                        left_bottom,
                        hints,
                    },
                    active,
                    paused,
                    added,
                    current_duration,
                    plain,
                    in_split: false,
                },
            );
        }
        ActiveTab::Library if app.split_source == SplitSource::Playlists => {
            let hints = playlists_hints(app, false);
            let (list_hit, filter_hit, info_hit, strip_hit) = playlists::render(
                frame,
                area,
                chassis,
                app,
                &PaneContext {
                    windowed,
                    focused: true,
                    left_bottom,
                    hints,
                },
                false,
            );
            app.hit_map.playlists = list_hit;
            if let Some(hit) = strip_hit {
                app.hit_map.browser_strip = hit;
            }
            if let Some(hit) = filter_hit {
                app.hit_map.filter_bars.push(hit);
            }
            if let Some(hit) = info_hit {
                apply_info_hit(&mut app.hit_map, hit);
            }
        }
        ActiveTab::Library => {
            let hints = files_hints(app, false);
            render_files(
                frame,
                area,
                chassis,
                app,
                &PaneContext {
                    windowed,
                    focused: true,
                    left_bottom,
                    hints,
                },
                false,
            );
        }
        ActiveTab::Visualizer | ActiveTab::Timeline | ActiveTab::Settings => {}
    }
}

fn render_split(
    frame: &mut Frame<'_>,
    area: Rect,
    chassis: Option<ChassisLayout>,
    app: &mut App,
    windowed: bool,
    view: &LibrarySplitView<'_>,
) {
    let gutter_w = crate::ui::density::split_gutter_width(area.width, app.ui_density);
    let rem = area.width.saturating_sub(gutter_w);
    let target_left_w = (rem / 2).max(10);
    let target_right_w = rem.saturating_sub(target_left_w);
    let split_scale = app.ui_fx.split_scale();
    let right_w = if split_scale >= 0.99 || app.ascii_mode || app.visual_state.reduced_motion {
        target_right_w
    } else {
        ((f32::from(target_right_w) * split_scale).round().max(10.0) as u16).min(target_right_w)
    };
    let left_w = rem.saturating_sub(right_w);

    let left_focused = app.focus == Focus::Browser;
    let right_focused = app.focus == Focus::Queue;
    let left_err = if left_focused { view.left_bottom } else { None };
    let right_err = if right_focused {
        view.left_bottom
    } else {
        None
    };
    let plain =
        app.ascii_mode || matches!(app.color_depth, ColorDepth::Ansi16 | ColorDepth::Default);
    let playing_glyph =
        if app.ascii_mode || app.visual_state.reduced_motion || !view.active || view.paused {
            '▸'
        } else {
            const BARS: [char; 4] = ['▂', '▄', '▆', '▄'];
            BARS[((app.ui_fx.shimmer_phase * 2.5) as usize) % BARS.len()]
        };
    let q_hints = queue_hints(app, true);

    if let Some(layout) = chassis {
        let (left_title, left_badge, left_err_owned, left_hints) = match app.split_source {
            SplitSource::Files => {
                let hints = files_hints(app, true);
                if app.library_mode {
                    let (t, badge, err) =
                        library::pane_chrome(app, usize::from(left_w).saturating_sub(4));
                    (t, badge, err, hints)
                } else if let Some(b) = &app.browser {
                    let (t, badge, err) =
                        browser::pane_chrome(app, b, usize::from(left_w).saturating_sub(4));
                    (t, badge, err, hints)
                } else {
                    ("Files".to_owned(), None, None, hints)
                }
            }
            SplitSource::Playlists => {
                let (t, badge, err) = playlists::pane_chrome(app);
                (t, badge, err, playlists_hints(app, true))
            }
        };
        let left_sel_err =
            if matches!(app.split_source, SplitSource::Playlists) && left_err_owned.is_none() {
                playlists::selected_error(app)
            } else {
                None
            };
        let left_bot = match app.split_source {
            SplitSource::Files => left_err
                .filter(|(m, _)| m.starts_with('!'))
                .or_else(|| left_err_owned.as_deref().map(|e| (e, ERROR)))
                .or(left_err),
            SplitSource::Playlists => left_err_owned
                .as_deref()
                .map(|e| (e, ERROR))
                .or_else(|| left_err.filter(|(m, _)| m.starts_with('!')))
                .or_else(|| left_sel_err.as_deref().map(|e| (e, WARNING)))
                .or(left_err),
        };
        let right_title = format!("Queue ({})", app.queue.entries().len());
        let right_badge = queue_top_right_badge(app, view.current_duration);
        let frozen_badge = app.visual_state.frozen.then_some(("FROZEN", WARNING));

        let split = chassis::render_split_chassis(
            frame.buffer_mut(),
            layout,
            app.ascii_mode,
            &SplitChassisSpec {
                top_title: "",
                top_right_badge: frozen_badge,
                left_w,
                gutter_w,
                left_focused,
                left: SplitPaneSpec {
                    title: &left_title,
                    badge: left_badge.as_ref().map(|(s, c)| (s.as_str(), *c)),
                    bottom: left_bot,
                    hints: if left_focused { left_hints } else { &[] },
                },
                right: SplitPaneSpec {
                    title: &right_title,
                    badge: right_badge.as_ref().map(|(s, c)| (s.as_str(), *c)),
                    bottom: right_err,
                    hints: if right_focused { q_hints } else { &[] },
                },
            },
        );

        match app.split_source {
            SplitSource::Files => {
                let (left_list_inner, left_ins) = info_panel::split_for_inspector(
                    split.left_inner,
                    app.info_panel && left_focused,
                    true,
                    app.ui_density,
                );
                if app.library_mode {
                    let (list_hit, filter_hit, strip_hit) =
                        library::render_body(frame, split.left_area, left_list_inner, app, true);
                    app.hit_map.browser = list_hit;
                    app.hit_map.browser_strip = strip_hit;
                    if let Some(hit) = filter_hit {
                        app.hit_map.filter_bars.push(hit);
                    }
                } else if let Some(b) = &app.browser {
                    let (list_hit, filter_hit, strip_hit) =
                        browser::render_body(frame, split.left_area, left_list_inner, app, b, true);
                    app.hit_map.browser = list_hit;
                    app.hit_map.browser_strip = strip_hit;
                    if let Some(hit) = filter_hit {
                        app.hit_map.filter_bars.push(hit);
                    }
                } else if left_list_inner.width > 0 && left_list_inner.height > 0 {
                    let msg_area = Rect {
                        x: left_list_inner.x,
                        y: left_list_inner.y + left_list_inner.height / 2,
                        width: left_list_inner.width,
                        height: 1,
                    };
                    frame.render_widget(
                        Paragraph::new("Browser unavailable")
                            .alignment(ratatui::layout::Alignment::Center)
                            .style(Style::default().fg(ink(app, WARNING))),
                        msg_area,
                    );
                }
                if let Some(ins_rect) = left_ins {
                    let hit = info_panel::render(frame, ins_rect, app, InspectorTarget::Files);
                    apply_info_hit(&mut app.hit_map, hit);
                }
            }
            SplitSource::Playlists => {
                let (left_list_inner, left_ins) = info_panel::split_for_inspector(
                    split.left_inner,
                    app.info_panel && left_focused,
                    true,
                    app.ui_density,
                );
                let (list_hit, filter_hit, strip_hit) =
                    playlists::render_body(frame, split.left_area, left_list_inner, app, true);
                app.hit_map.playlists = list_hit;
                if let Some(hit) = strip_hit {
                    app.hit_map.browser_strip = hit;
                }
                if let Some(hit) = filter_hit {
                    app.hit_map.filter_bars.push(hit);
                }
                if let Some(ins_rect) = left_ins {
                    let hit = info_panel::render(frame, ins_rect, app, InspectorTarget::Playlists);
                    apply_info_hit(&mut app.hit_map, hit);
                }
            }
        }

        let (q_list_inner, q_ins) = info_panel::split_for_inspector(
            split.right_inner,
            app.info_panel && right_focused,
            true,
            app.ui_density,
        );
        let q_inner = crate::ui::density_inner(q_list_inner, app.ui_density);
        let (list_hit, filter_hit) = playlist::render_inner(
            frame,
            q_inner,
            &app.queue,
            &QueueViewOptions {
                active: view.active,
                paused: view.paused,
                added: view.added,
                current_duration: view.current_duration,
                ascii: app.ascii_mode,
                plain,
                windowed: true,
                scrolloff: app.scrolloff,
                density: app.ui_density,
                query: &app.queue_ui.query,
                search_active: app.queue_ui.search_active,
                dragging: app.queue_ui.dragging,
                playing_glyph,
            },
            Some(QueueScrollCells {
                offset: &app.queue_scroll,
                page_size: &app.queue_ui.page_size,
                center: &app.queue_ui.center_on_next_draw,
            }),
        );
        if let Some(mut hit) = list_hit {
            hit.area = split.right_area;
            app.hit_map.queue = Some(hit);
        }
        if let Some(hit) = filter_hit {
            app.hit_map.filter_bars.push(hit);
        }
        if let Some(ins_rect) = q_ins {
            let hit = info_panel::render(frame, ins_rect, app, InspectorTarget::Queue);
            apply_info_hit(&mut app.hit_map, hit);
        }
        return;
    }

    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Length(left_w),
            Constraint::Length(gutter_w),
            Constraint::Length(right_w),
        ])
        .split(area);

    match app.split_source {
        SplitSource::Files => {
            let hints = if left_focused {
                files_hints(app, true)
            } else {
                &[]
            };
            render_files(
                frame,
                cols[0],
                None,
                app,
                &PaneContext {
                    windowed,
                    focused: left_focused,
                    left_bottom: left_err,
                    hints,
                },
                true,
            );
        }
        SplitSource::Playlists => {
            let hints = if left_focused {
                playlists_hints(app, true)
            } else {
                &[]
            };
            let (list_hit, filter_hit, info_hit, strip_hit) = playlists::render(
                frame,
                cols[0],
                None,
                app,
                &PaneContext {
                    windowed,
                    focused: left_focused,
                    left_bottom: left_err,
                    hints,
                },
                true,
            );
            app.hit_map.playlists = list_hit;
            if let Some(hit) = strip_hit {
                app.hit_map.browser_strip = hit;
            }
            if let Some(hit) = filter_hit {
                app.hit_map.filter_bars.push(hit);
            }
            if let Some(hit) = info_hit {
                apply_info_hit(&mut app.hit_map, hit);
            }
        }
    }

    render_queue_panel(
        frame,
        app,
        QueuePanelParams {
            area: cols[2],
            chassis: None,
            pane: &PaneContext {
                windowed,
                focused: right_focused,
                left_bottom: right_err,
                hints: if right_focused { q_hints } else { &[] },
            },
            active: view.active,
            paused: view.paused,
            added: view.added,
            current_duration: view.current_duration,
            plain,
            in_split: true,
        },
    );
}

struct QueuePanelParams<'a> {
    area: Rect,
    chassis: Option<ChassisLayout>,
    pane: &'a PaneContext<'a>,
    active: bool,
    paused: bool,
    added: Option<EntryId>,
    current_duration: Option<Duration>,
    plain: bool,
    in_split: bool,
}

fn render_queue_panel(frame: &mut Frame<'_>, app: &mut App, params: QueuePanelParams<'_>) {
    let QueuePanelParams {
        area,
        chassis,
        pane,
        active,
        paused,
        added,
        current_duration,
        plain,
        in_split,
    } = params;
    if area.width == 0 || area.height == 0 {
        return;
    }
    let top_left = format!("Queue ({})", app.queue.entries().len());
    let badge = queue_top_right_badge(app, current_duration);
    let inner = render_panel_frame(
        frame,
        area,
        chassis,
        app.ascii_mode,
        pane.windowed,
        &PanelChrome {
            chassis_title: "Queue",
            top_left: &top_left,
            top_right: badge.as_ref().map(|(s, c)| (s.as_str(), *c)),
            left_bottom: pane.left_bottom,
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
    let q_inner = crate::ui::density_inner(list_inner, app.ui_density);
    let playing_glyph = if app.ascii_mode || app.visual_state.reduced_motion || !active || paused {
        '▸'
    } else {
        const BARS: [char; 4] = ['▂', '▄', '▆', '▄'];
        BARS[((app.ui_fx.shimmer_phase * 2.5) as usize) % BARS.len()]
    };
    let (list_hit, filter_hit) = playlist::render_inner(
        frame,
        q_inner,
        &app.queue,
        &QueueViewOptions {
            active,
            paused,
            added,
            current_duration,
            ascii: app.ascii_mode,
            plain,
            windowed: pane.windowed,
            scrolloff: app.scrolloff,
            density: app.ui_density,
            query: &app.queue_ui.query,
            search_active: app.queue_ui.search_active,
            dragging: app.queue_ui.dragging,
            playing_glyph,
        },
        Some(QueueScrollCells {
            offset: &app.queue_scroll,
            page_size: &app.queue_ui.page_size,
            center: &app.queue_ui.center_on_next_draw,
        }),
    );
    if let Some(mut hit) = list_hit {
        hit.area = area;
        app.hit_map.queue = Some(hit);
    }
    if let Some(hit) = filter_hit {
        app.hit_map.filter_bars.push(hit);
    }
    if let Some(rect) = ins_rect {
        let hit = info_panel::render(frame, rect, app, InspectorTarget::Queue);
        apply_info_hit(&mut app.hit_map, hit);
    }
}

fn render_files(
    frame: &mut Frame<'_>,
    area: Rect,
    chassis: Option<ChassisLayout>,
    app: &mut App,
    pane: &PaneContext<'_>,
    in_split: bool,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    if app.library_mode {
        let title_budget = chassis.map_or_else(
            || usize::from(area.width).saturating_sub(6),
            |layout| usize::from(layout.divider_left_rect().width.saturating_sub(4)),
        );
        let (top_left, filter_badge, err_owned) = library::pane_chrome(app, title_budget);
        let bot_left = pane
            .left_bottom
            .filter(|(m, _)| m.starts_with('!'))
            .or_else(|| err_owned.as_deref().map(|e| (e, ERROR)))
            .or(pane.left_bottom);
        let inner = render_panel_frame(
            frame,
            area,
            chassis,
            app.ascii_mode,
            pane.windowed,
            &PanelChrome {
                chassis_title: "Library",
                top_left: &top_left,
                top_right: filter_badge.as_ref().map(|(s, c)| (s.as_str(), *c)),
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
            library::render_body(frame, area, list_inner, app, pane.windowed);
        app.hit_map.browser = list_hit;
        app.hit_map.browser_strip = strip_hit;
        if let Some(hit) = filter_hit {
            app.hit_map.filter_bars.push(hit);
        }
        if let Some(rect) = ins_rect {
            let hit = info_panel::render(frame, rect, app, InspectorTarget::Files);
            apply_info_hit(&mut app.hit_map, hit);
        }
        return;
    }
    if let Some(browser) = &app.browser {
        let title_budget = chassis.map_or_else(
            || usize::from(area.width).saturating_sub(6),
            |layout| usize::from(layout.divider_left_rect().width.saturating_sub(4)),
        );
        let (top_left, filter_badge, err_owned) = browser::pane_chrome(app, browser, title_budget);
        let bot_left = pane
            .left_bottom
            .filter(|(m, _)| m.starts_with('!'))
            .or_else(|| err_owned.as_deref().map(|e| (e, ERROR)))
            .or(pane.left_bottom);

        let inner = render_panel_frame(
            frame,
            area,
            chassis,
            app.ascii_mode,
            pane.windowed,
            &PanelChrome {
                chassis_title: "Files",
                top_left: &top_left,
                top_right: filter_badge.as_ref().map(|(s, c)| (s.as_str(), *c)),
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
            browser::render_body(frame, area, list_inner, app, browser, pane.windowed);
        app.hit_map.browser = list_hit;
        app.hit_map.browser_strip = strip_hit;
        if let Some(hit) = filter_hit {
            app.hit_map.filter_bars.push(hit);
        }
        if let Some(rect) = ins_rect {
            let hit = info_panel::render(frame, rect, app, InspectorTarget::Files);
            apply_info_hit(&mut app.hit_map, hit);
        }
        return;
    }
    let inner = render_panel_frame(
        frame,
        area,
        chassis,
        app.ascii_mode,
        pane.windowed,
        &PanelChrome {
            chassis_title: "Files",
            top_left: "Files",
            top_right: None,
            left_bottom: pane.left_bottom,
            center_bottom: None,
            frozen: app.visual_state.frozen,
            focused: pane.focused,
            density: app.ui_density,
            hints: pane.hints,
        },
    );
    if inner.width > 0 && inner.height > 0 {
        let msg_area = Rect {
            x: inner.x,
            y: inner.y + inner.height / 2,
            width: inner.width,
            height: 1,
        };
        frame.render_widget(
            Paragraph::new("Browser unavailable")
                .alignment(ratatui::layout::Alignment::Center)
                .style(Style::default().fg(ink(app, WARNING))),
            msg_area,
        );
    }
}

fn known_duration(entry: &Entry, queue: &Queue, snapshot: Option<&Snapshot>) -> Option<Duration> {
    entry.duration.or_else(|| {
        snapshot
            .filter(|s| {
                queue.current() == Some(entry.id)
                    && matches!(&s.track, Some(Track::Tracker { path: p, .. } | Track::Midi { path: p, .. } | Track::Chip { path: p, .. }) if p == &entry.path)
            })
            .and_then(|s| s.duration)
            .map(crate::secs_to_duration)
    })
}

fn apply_info_hit(hit_map: &mut crate::ui::hit_map::UiHitMap, hit: info_panel::InfoPanelHit) {
    hit_map.info_panel_close = hit.close;
    hit_map.info_panel_area = hit.area;
    hit_map.info_panel_max_scroll = hit.max_scroll;
}
