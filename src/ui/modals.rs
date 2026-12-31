use crate::library::import::{Kind, Phase};
use crate::ui::{
    FOCUS, MUTED, TEXT,
    chrome::{BorderChrome, render_border_chrome},
    hit_map::ListHit,
    ink, rounded_block, safe_text, scroll,
    text::format_seconds_mmss,
};
use crate::{
    app::{App, Focus, Overlay},
    audio::{State, Track},
    persistence::UiDensity,
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Borders, Clear, Padding, Paragraph},
};

use crate::ui::help;
use crate::ui::palette::{ERROR, INFO, PLAYING, RAISED, WARNING};

const DEFAULT_HINTS: &[(&str, &str)] = &[("Enter", "confirm"), ("Esc", "cancel")];
const CLEAR_HINTS: &[(&str, &str)] = &[("y", "clear"), ("Esc", "cancel")];
const OVERWRITE_HINTS: &[(&str, &str)] = &[("y", "overwrite"), ("Esc", "cancel")];
const DELETE_HINTS: &[(&str, &str)] = &[("y", "delete"), ("Esc", "cancel")];
const INFO_HINTS: &[(&str, &str)] = &[("j/k", "scroll"), ("b", "SF2"), ("Esc", "close")];
const INFO_WIDE_HINTS: &[(&str, &str)] = &[
    ("j/k", "scroll"),
    ("b", "SF2"),
    ("t", "follow"),
    ("Esc", "close"),
];
const INFO_NORMAL_HINTS: &[(&str, &str)] = &[("↑/↓", "scroll"), ("b", "SF2"), ("Esc", "close")];
const INFO_NORMAL_WIDE_HINTS: &[(&str, &str)] = &[
    ("↑/↓", "scroll"),
    ("b", "SF2"),
    ("t", "follow"),
    ("Esc", "close"),
];

pub(in crate::ui) fn push_text_cursor_spans(
    spans: &mut Vec<Span<'static>>,
    app: &App,
    raw: &str,
    cursor_pos: usize,
    text_style: Style,
    cursor_style: Style,
) {
    let cursor = if app.ascii_mode { "_" } else { "▌" };
    let cur = raw.floor_char_boundary(cursor_pos);
    let before = safe_text(&raw[..cur]);
    let after = safe_text(&raw[cur..]);
    if !before.is_empty() {
        spans.push(Span::styled(before.into_owned(), text_style));
    }
    spans.push(Span::styled(cursor, cursor_style));
    if !after.is_empty() {
        spans.push(Span::styled(after.into_owned(), text_style));
    }
}

pub(in crate::ui) fn render(frame: &mut Frame<'_>, app: &mut App, main: Rect) {
    match &app.overlay {
        Overlay::None => (),
        Overlay::Help { scroll } => help::render(frame, app, main, *scroll),
        Overlay::Logs(_) => crate::ui::logs::render(frame, app, main),
        Overlay::Info {
            horizontal,
            vertical,
        } => render_info_box(frame, app, main, *vertical, *horizontal),
        Overlay::Seek { text } => {
            let position = app
                .controller
                .as_ref()
                .map(|c| c.current())
                .filter(|s| s.track.is_some())
                .map(|s| {
                    let elapsed = crate::secs_to_duration(s.seconds.max(0.0));
                    let total = s
                        .duration
                        .filter(|d| d.is_finite() && *d > 0.0)
                        .map(crate::secs_to_duration);
                    match total {
                        Some(dur) => format!(
                            "Position: {} / {}",
                            crate::ui::text::format_total_duration(elapsed),
                            crate::ui::text::format_total_duration(dur),
                        ),
                        None => {
                            format!(
                                "Position: {}",
                                crate::ui::text::format_total_duration(elapsed)
                            )
                        }
                    }
                });
            let mut time_spans = vec![Span::styled("Time: ", Style::default().fg(ink(app, MUTED)))];
            push_text_cursor_spans(
                &mut time_spans,
                app,
                text,
                app.modal_cursor,
                Style::default().fg(ink(app, TEXT)),
                Style::default().fg(ink(app, FOCUS)),
            );
            let mut lines = vec![Line::from(time_spans)];
            if let Some(pos) = position {
                lines.push(Line::from(Span::styled(
                    pos,
                    Style::default().fg(ink(app, MUTED)),
                )));
            }
            lines.push(Line::from(Span::styled(
                "e.g. 90 or 1:30",
                Style::default().fg(ink(app, MUTED)),
            )));
            render_styled_box(
                frame,
                app,
                main,
                62,
                9,
                "Go to time",
                lines,
                FOCUS,
                DEFAULT_HINTS,
            )
        }
        Overlay::SettingText {
            setting,
            text,
            masked,
        } => {
            let (title, hint) = match setting {
                crate::ui::settings::SettingId::CustomOplBank => (
                    "Custom OPL Bank",
                    "Path to .wopl/.op2/.ad/.opl/.tmb (empty clears)",
                ),
                crate::ui::settings::SettingId::DiscordClientId => (
                    "Discord Client ID",
                    "Discord application ID (empty clears)",
                ),
                crate::ui::settings::SettingId::ListenBrainzToken => (
                    "ListenBrainz Token",
                    "User token, hidden while typing (empty clears)",
                ),
                crate::ui::settings::SettingId::HvscRoot => (
                    "HVSC Root",
                    "Path to HVSC directory (empty clears)",
                ),
                _ => ("Edit setting", "Leave empty to clear"),
            };
            let displayed = if *masked {
                "*".repeat(text.chars().count())
            } else {
                text.clone()
            };
            let cursor = if *masked {
                displayed.len()
            } else {
                app.modal_cursor
            };
            let mut value_spans = vec![Span::styled("Value: ", Style::default().fg(ink(app, MUTED)))];
            push_text_cursor_spans(
                &mut value_spans,
                app,
                &displayed,
                cursor,
                Style::default().fg(ink(app, TEXT)),
                Style::default().fg(ink(app, FOCUS)),
            );
            let lines = vec![
                Line::from(value_spans),
                Line::from(Span::styled(hint, Style::default().fg(ink(app, MUTED)))),
            ];
            render_styled_box(frame, app, main, 68, 8, title, lines, FOCUS, DEFAULT_HINTS)
        }
        Overlay::Bank(_) => {
            crate::ui::soundfont::render(frame, app, main);
        }
        Overlay::Export(_) => render_export_box(frame, app, main),
        Overlay::Clear => {
            let n = app.queue.entries().len();
            let lines = vec![
                Line::from(Span::styled(
                    if n == 0 {
                        "Queue is already empty.".to_owned()
                    } else {
                        format!("Remove {n} track{}?", if n == 1 { "" } else { "s" })
                    },
                    Style::default().fg(ink(app, TEXT)),
                )),
                Line::from(Span::styled(
                    "Undoable (u)",
                    Style::default().fg(ink(app, MUTED)),
                )),
            ];
            render_styled_box(
                frame,
                app,
                main,
                62,
                8,
                "Clear queue?",
                lines,
                WARNING,
                CLEAR_HINTS,
            )
        }
        Overlay::Playlist { text, save } => {
            let detail = if *save {
                let n = app.queue.entries().len();
                if n == 0 {
                    "Empty queue".to_owned()
                } else {
                    format!("Queue: {n} track{}", if n == 1 { "" } else { "s" })
                }
            } else {
                let n = app.playlists.entries.len();
                format!("{n} playlist{}", if n == 1 { "" } else { "s" })
            };
            let mut name_spans = vec![Span::styled("Name: ", Style::default().fg(ink(app, MUTED)))];
            push_text_cursor_spans(
                &mut name_spans,
                app,
                text,
                app.modal_cursor,
                Style::default().fg(ink(app, TEXT)),
                Style::default().fg(ink(app, FOCUS)),
            );
            let lines = vec![
                Line::from(name_spans),
                Line::from(Span::styled(detail, Style::default().fg(ink(app, MUTED)))),
            ];
            render_styled_box(
                frame,
                app,
                main,
                62,
                8,
                if *save {
                    "Save playlist as"
                } else {
                    "Load playlist"
                },
                lines,
                FOCUS,
                DEFAULT_HINTS,
            )
        }
        Overlay::RenamePlaylist { from, text } => {
            let mut name_spans = vec![Span::styled(
                "New name: ",
                Style::default().fg(ink(app, MUTED)),
            )];
            push_text_cursor_spans(
                &mut name_spans,
                app,
                text,
                app.modal_cursor,
                Style::default().fg(ink(app, TEXT)),
                Style::default().fg(ink(app, FOCUS)),
            );
            let lines = vec![
                Line::from(vec![
                    Span::styled("Current: ", Style::default().fg(ink(app, MUTED))),
                    Span::styled(
                        safe_text(from).into_owned(),
                        Style::default().fg(ink(app, TEXT)),
                    ),
                ]),
                Line::from(name_spans),
            ];
            render_styled_box(
                frame,
                app,
                main,
                62,
                8,
                "Rename playlist",
                lines,
                FOCUS,
                DEFAULT_HINTS,
            )
        }
        Overlay::DeletePlaylist { name } => {
            let lines = vec![Line::from(Span::styled(
                format!("Delete \"{}\"?", safe_text(name)),
                Style::default().fg(ink(app, TEXT)),
            ))];
            render_styled_box(
                frame,
                app,
                main,
                62,
                8,
                "Delete playlist?",
                lines,
                ERROR,
                DELETE_HINTS,
            )
        }
        Overlay::Overwrite { name } => {
            let lines = vec![Line::from(Span::styled(
                format!("\"{}\" already exists. Overwrite?", safe_text(name)),
                Style::default().fg(ink(app, TEXT)),
            ))];
            render_styled_box(
                frame,
                app,
                main,
                62,
                8,
                "Overwrite playlist?",
                lines,
                WARNING,
                OVERWRITE_HINTS,
            )
        }
        Overlay::Recovery { settings } => {
            let what = if *settings { "Settings" } else { "Session" };
            let lines = vec![
                Line::from(Span::styled(
                    format!("{what} could not be read."),
                    Style::default().fg(ink(app, TEXT)),
                )),
                Line::from(Span::styled(
                    "Back up and reset, or keep original (autosave blocked).",
                    Style::default().fg(ink(app, MUTED)),
                )),
            ];
            render_styled_box(
                frame,
                app,
                main,
                66,
                8,
                "Corrupt state retained",
                lines,
                WARNING,
                &[("y", "reset"), ("Esc", "keep")],
            )
        }
        Overlay::OutputRecovery => {
            let detail = if app.message.is_empty() {
                "Audio output stream disconnected.".to_owned()
            } else {
                safe_text(&app.message).into_owned()
            };
            let lines = vec![
                Line::from(Span::styled(
                    detail,
                    Style::default()
                        .fg(ink(app, ERROR))
                        .add_modifier(Modifier::BOLD),
                )),
                Line::from(Span::styled(
                    "Playback stays paused.",
                    Style::default().fg(ink(app, MUTED)),
                )),
            ];
            render_styled_box(
                frame,
                app,
                main,
                66,
                8,
                "Output device lost",
                lines,
                ERROR,
                &[("R", "retry"), ("Esc", "cancel")],
            )
        }
        Overlay::Error(dialog) => {
            let dialog = dialog.clone();
            render_error_box(frame, app, main, &dialog);
        }
        Overlay::LibrarySources(_) => crate::ui::library_sources::render(frame, app, main),
        Overlay::Bookmarks { selected } => {
            let selected = *selected;
            render_bookmarks_box(frame, app, main, selected)
        }
        Overlay::SettingPicker { setting, selected } => {
            let (setting, selected) = (*setting, *selected);
            render_setting_picker_box(frame, app, main, setting, selected)
        }
        Overlay::Subsongs(ui) => {
            let ui = ui.clone();
            render_subsongs_box(frame, app, main, &ui)
        }
        Overlay::CommandPalette { query, selected } => {
            let query = query.clone();
            let selected = *selected;
            render_command_palette(frame, app, main, &query, selected)
        }
        Overlay::Abx(st) => {
            let st = st.clone();
            render_abx_box(frame, app, main, &st)
        }
        Overlay::Stats => render_stats_box(frame, app, main),
        Overlay::Import(dialog) => {
            if matches!(dialog.phase, Phase::Preview) && main.height < 5 {
                let selected = dialog.candidates.get(dialog.selected);
                let path = selected.map_or_else(String::new, |entry| {
                    safe_text(
                        &entry
                            .path
                            .file_name()
                            .unwrap_or(entry.path.as_os_str())
                            .to_string_lossy(),
                    )
                    .into_owned()
                });
                let kind = selected.map_or("No candidates".to_owned(), |entry| match &entry.kind {
                    Kind::File => "FILE".to_owned(),
                    Kind::Directory => "DIR".to_owned(),
                    Kind::Error(error) => format!("! {}", safe_text(error)),
                });
                return render_sized_box(
                    frame,
                    app,
                    main,
                    62,
                    12,
                    &format!("Add paths [{}]", dialog.mode.label()),
                    &format!("> {path}\n{kind}"),
                    0,
                    0,
                    DEFAULT_HINTS,
                );
            }
            render_import_box(frame, app, main)
        }
    }
}

const EXPORT_CONFIG_HINTS: &[(&str, &str)] = &[
    ("Enter", "export"),
    ("Tab/F2", "format"),
    ("F3", "rate"),
    ("Esc", "cancel"),
];
const EXPORT_RUNNING_HINTS: &[(&str, &str)] = &[("Esc", "cancel")];
const EXPORT_DONE_HINTS: &[(&str, &str)] = &[("Enter/Esc", "close")];
const BOOKMARKS_HINTS: &[(&str, &str)] = &[
    ("Enter", "jump/loop"),
    ("b", "pin"),
    ("l", "save loop"),
    ("d", "delete"),
    ("Esc", "close"),
];
const SETTING_PICKER_HINTS: &[(&str, &str)] = &[("Enter", "select"), ("Esc", "close")];
const SETTING_PICKER_MULTI_HINTS: &[(&str, &str)] =
    &[("Space/Enter", "toggle"), ("Bksp", "all"), ("Esc", "done")];
const SETTING_PICKER_REFRESH_HINTS: &[(&str, &str)] =
    &[("Enter", "select"), ("F5", "refresh"), ("Esc", "close")];
const SUBSONG_VIM_HINTS: &[(&str, &str)] = &[
    ("/", "filter"),
    ("j/k", "move"),
    ("Enter", "play"),
    ("Esc", "close"),
];
const SUBSONG_STD_HINTS: &[(&str, &str)] = &[
    ("/", "filter"),
    ("↑/↓", "move"),
    ("Enter", "play"),
    ("Esc", "close"),
];
const PALETTE_HINTS: &[(&str, &str)] = &[
    ("↑/↓", "move"),
    ("Enter", "run"),
    ("Esc", "close"),
];
const ABX_HINTS: &[(&str, &str)] = &[
    ("1/2/3", "listen A/B/X"),
    ("a/b", "guess X"),
    ("r", "reset"),
    ("Esc", "close"),
];

fn render_abx_box(
    frame: &mut Frame<'_>,
    app: &mut App,
    main: Rect,
    st: &crate::app::AbxState,
) {
    let active_mark = if app.ascii_mode { "*" } else { "▶" };
    let slot_line = |idx: u8, tag: &str, name: &str| {
        let on = st.active_slot == idx;
        let prefix = if on { active_mark } else { " " };
        Line::from(vec![
            Span::styled(
                format!(" {prefix} [{tag}] "),
                Style::default()
                    .fg(ink(app, if on { FOCUS } else { MUTED }))
                    .add_modifier(if on { Modifier::BOLD } else { Modifier::empty() }),
            ),
            Span::styled(
                name.to_owned(),
                Style::default()
                    .fg(ink(app, if on { PLAYING } else { TEXT }))
                    .add_modifier(if on { Modifier::BOLD } else { Modifier::empty() }),
            ),
        ])
    };
    let p_val = crate::app::binomial_p_value(st.trials, st.correct);
    let score_text = if st.trials == 0 {
        "No guesses yet. Listen to 1 (A), 2 (B), 3 (X), then press a or b.".to_owned()
    } else {
        let sig = if p_val < 0.05 { " (p < 0.05 significant)" } else { "" };
        format!("Score: {}/{}  |  p = {:.4}{sig}", st.correct, st.trials, p_val)
    };
    let last_text = match st.last_result {
        Some(true) => ("Last trial: CORRECT", PLAYING),
        Some(false) => ("Last trial: incorrect", WARNING),
        None => ("Press 1, 2, 3 to switch between A, B, and blind X.", MUTED),
    };
    let lines = vec![
        slot_line(0, "1: A", &st.label_a),
        slot_line(1, "2: B", &st.label_b),
        slot_line(2, "3: X", "Blind sample (either A or B)"),
        Line::from(""),
        Line::from(Span::styled(
            score_text,
            Style::default()
                .fg(ink(app, if st.trials > 0 && p_val < 0.05 { PLAYING } else { INFO }))
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            last_text.0,
            Style::default().fg(ink(app, last_text.1)),
        )),
    ];
    let width = main.width.saturating_sub(4).clamp(48, 68);
    let height = 12u16.min(main.height.saturating_sub(2).max(8));
    render_styled_box(
        frame,
        app,
        main,
        width,
        height,
        "Blind ABX Comparison",
        lines,
        INFO,
        ABX_HINTS,
    );
}

fn render_stats_box(frame: &mut Frame<'_>, app: &mut App, main: Rect) {
    let stats = app.library.stats_summary();
    let hours = stats.total_duration_secs / 3600;
    let mins = (stats.total_duration_secs % 3600) / 60;
    let mut lines = vec![
        Line::from(vec![
            Span::styled("Indexed Tracks: ", Style::default().fg(ink(app, MUTED))),
            Span::styled(
                format!(
                    "{}  ({hours}h {mins:02}m total)",
                    stats.total_tracks
                ),
                Style::default()
                    .fg(ink(app, TEXT))
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(vec![
            Span::styled("Played / Starred: ", Style::default().fg(ink(app, MUTED))),
            Span::styled(
                format!(
                    "{} played  ·  {} favorites",
                    stats.played_tracks, stats.favorite_tracks
                ),
                Style::default().fg(ink(app, PLAYING)),
            ),
        ]),
        Line::from(vec![
            Span::styled("Duplicate Candidates: ", Style::default().fg(ink(app, MUTED))),
            Span::styled(
                format!(
                    "{} groups ({} extra files). Filter with dup:yes",
                    stats.duplicate_groups, stats.duplicate_files
                ),
                Style::default().fg(ink(
                    app,
                    if stats.duplicate_groups > 0 {
                        WARNING
                    } else {
                        MUTED
                    },
                )),
            ),
        ]),
        Line::from(""),
        Line::from(Span::styled(
            "Top Formats",
            Style::default()
                .fg(ink(app, INFO))
                .add_modifier(Modifier::BOLD),
        )),
    ];
    for (fmt, count) in stats.top_formats.iter().take(6) {
        lines.push(Line::from(Span::styled(
            format!("  {fmt:<10} {count:>5} tracks"),
            Style::default().fg(ink(app, TEXT)),
        )));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Smart filters: fmt:xm  ch:>4  fav:yes  unplayed:yes  dup:yes",
        Style::default().fg(ink(app, MUTED)),
    )));
    let width = main.width.saturating_sub(4).clamp(50, 68);
    let height = (lines.len() as u16 + 4).clamp(10, main.height.saturating_sub(2).max(10));
    render_styled_box(
        frame,
        app,
        main,
        width,
        height,
        "Listening Stats & Library Health",
        lines,
        INFO,
        &[("Enter/Esc", "close")],
    );
}

fn render_command_palette(
    frame: &mut Frame<'_>,
    app: &mut App,
    main: Rect,
    query: &str,
    selected: usize,
) {
    let items = app.palette_items(query);
    let total = items.len();
    let clamped = selected.min(total.saturating_sub(1));
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut input_spans = vec![Span::styled(
        "> ",
        Style::default()
            .fg(ink(app, FOCUS))
            .add_modifier(Modifier::BOLD),
    )];
    push_text_cursor_spans(
        &mut input_spans,
        app,
        query,
        app.modal_cursor,
        Style::default().fg(ink(app, TEXT)),
        Style::default().fg(ink(app, FOCUS)),
    );
    if query.is_empty() {
        input_spans.push(Span::styled(
            "  type to filter actions, themes, presets, playlists...",
            Style::default().fg(ink(app, MUTED)),
        ));
    }
    lines.push(Line::from(input_spans));
    lines.push(Line::from(""));

    let max_visible = main.height.saturating_sub(8).clamp(4, 14) as usize;
    let scroll_off = if clamped >= max_visible {
        clamped + 1 - max_visible
    } else {
        0
    };
    if items.is_empty() {
        lines.push(Line::from(Span::styled(
            format!("No commands match \"{}\"", safe_text(query)),
            Style::default().fg(ink(app, MUTED)),
        )));
    } else {
        let marker = if app.ascii_mode { ">" } else { "▸" };
        for (idx, (label, category, _)) in items
            .iter()
            .enumerate()
            .skip(scroll_off)
            .take(max_visible)
        {
            let is_sel = idx == clamped;
            let prefix = if is_sel { marker } else { " " };
            let spans = vec![
                Span::styled(
                    format!("{prefix} [{category:<9}] "),
                    Style::default().fg(ink(app, if is_sel { FOCUS } else { MUTED })),
                ),
                Span::styled(
                    safe_text(label).into_owned(),
                    Style::default()
                        .fg(ink(app, if is_sel { FOCUS } else { TEXT }))
                        .add_modifier(if is_sel {
                            Modifier::BOLD
                        } else {
                            Modifier::empty()
                        }),
                ),
            ];
            lines.push(Line::from(spans));
        }
    }
    let width = main.width.saturating_sub(4).clamp(44, 72);
    let height = (lines.len() as u16 + 4).clamp(8, main.height.saturating_sub(2).max(8));
    render_styled_box(
        frame,
        app,
        main,
        width,
        height,
        &format!("Command Palette ({total})"),
        lines,
        FOCUS,
        PALETTE_HINTS,
    );
}

fn render_bookmarks_box(frame: &mut Frame<'_>, app: &mut App, main: Rect, selected: usize) {
    let bm_len = app.track_bookmarks.len();
    let total = bm_len.saturating_add(app.track_loop_regions.len());
    let clamped = selected.min(total.saturating_sub(1));
    let mut lines: Vec<Line<'static>> = Vec::new();
    let track_label = app
        .track_markers_path
        .as_deref()
        .and_then(|p| p.file_name())
        .map(|n| safe_text(&n.to_string_lossy()).into_owned())
        .unwrap_or_else(|| "No active track".to_owned());
    lines.push(Line::from(Span::styled(
        format!("Track: {track_label}"),
        Style::default()
            .fg(ink(app, INFO))
            .add_modifier(Modifier::BOLD),
    )));
    if total == 0 {
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "No bookmarks or saved loop regions yet.",
            Style::default().fg(ink(app, MUTED)),
        )));
        lines.push(Line::from(Span::styled(
            "Press b to bookmark cursor, or l to save active A-B/Order loop.",
            Style::default().fg(ink(app, MUTED)),
        )));
    } else {
        let pin = if app.ascii_mode { "*" } else { "◆" };
        let loop_icon = if app.ascii_mode { "~" } else { "⟳" };
        if !app.track_bookmarks.is_empty() {
            lines.push(Line::from(Span::styled(
                "Bookmarks",
                Style::default()
                    .fg(ink(app, MUTED))
                    .add_modifier(Modifier::BOLD),
            )));
            for (idx, bm) in app.track_bookmarks.iter().enumerate() {
                let is_sel = idx == clamped;
                let prefix = if is_sel { ">" } else { " " };
                let pos = match (bm.order, bm.row, bm.seconds) {
                    (Some(o), Some(r), _) => format!("O{o:02}:R{r:03}"),
                    (_, _, Some(s)) => format_seconds_mmss(s),
                    _ => "-".to_owned(),
                };
                let style = if is_sel {
                    Style::default()
                        .fg(ink(app, WARNING))
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(ink(app, TEXT))
                };
                lines.push(Line::from(Span::styled(
                    format!("{prefix} {pin} {}  [{pos}]", safe_text(&bm.label)),
                    style,
                )));
            }
        }
        if !app.track_loop_regions.is_empty() {
            lines.push(Line::from(Span::styled(
                "Saved Loop Regions",
                Style::default()
                    .fg(ink(app, MUTED))
                    .add_modifier(Modifier::BOLD),
            )));
            for (offset, region) in app.track_loop_regions.iter().enumerate() {
                let idx = bm_len + offset;
                let is_sel = idx == clamped;
                let prefix = if is_sel { ">" } else { " " };
                let span_label = match (region.start_secs, region.end_secs, region.start_order) {
                    (Some(a), Some(b), _) => {
                        format!("{} -> {}", format_seconds_mmss(a), format_seconds_mmss(b))
                    }
                    (_, _, Some(o)) => format!("Order {o:02}"),
                    _ => "Saved".to_owned(),
                };
                let style = if is_sel {
                    Style::default()
                        .fg(ink(app, PLAYING))
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(ink(app, TEXT))
                };
                lines.push(Line::from(Span::styled(
                    format!(
                        "{prefix} {loop_icon} {}  [{span_label}]",
                        safe_text(&region.label)
                    ),
                    style,
                )));
            }
        }
    }
    let height = (lines.len() as u16 + 4).clamp(9, main.height.max(9));
    render_styled_box(
        frame,
        app,
        main,
        64,
        height,
        "Bookmarks & Loops",
        lines,
        INFO,
        BOOKMARKS_HINTS,
    );
}

fn render_setting_picker_box(
    frame: &mut Frame<'_>,
    app: &mut App,
    main: Rect,
    setting: crate::ui::settings::SettingId,
    selected: usize,
) {
    let options = crate::ui::settings::enum_options(app, setting).unwrap_or_default();
    let total = options.len();
    let clamped = selected.min(total.saturating_sub(1));
    let (title, _, shortcut) = crate::ui::settings::setting_meta(setting);
    let mut lines: Vec<Line<'static>> = Vec::with_capacity(total + 3);
    if setting == crate::ui::settings::SettingId::OutputDevice
        && let Some(name) = &app.output_device
        && !app.available_devices.iter().any(|d| d == name)
    {
        lines.push(Line::from(Span::styled(
            format!(
                "Saved '{}' unavailable; using System Default",
                safe_text(name)
            ),
            Style::default().fg(ink(app, WARNING)),
        )));
        lines.push(Line::from(""));
    }
    let multi = setting == crate::ui::settings::SettingId::VisualTabs;
    let active_mark = if app.ascii_mode { "*" } else { "●" };
    let mut max_line_w = title.len() + 6;
    for (idx, (label, is_active, is_default)) in options.into_iter().enumerate() {
        let is_sel = idx == clamped;
        let prefix = if is_sel { ">" } else { " " };
        let text = if multi {
            let check = match (is_active, app.ascii_mode) {
                (true, true) => "[x]",
                (true, false) => "[✓]",
                (false, _) => "[ ]",
            };
            format!("{prefix} {check} {label}")
        } else {
            let mark = if is_active { active_mark } else { " " };
            let def_suffix = if is_default { " (default)" } else { "" };
            let act_suffix = if is_active { " [active]" } else { "" };
            format!("{prefix} {mark} {label}{def_suffix}{act_suffix}")
        };
        max_line_w = max_line_w.max(text.chars().count() + 4);
        let style = if is_sel {
            Style::default()
                .fg(ink(app, FOCUS))
                .add_modifier(Modifier::BOLD)
        } else if is_active {
            Style::default()
                .fg(ink(app, PLAYING))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(ink(app, TEXT))
        };
        lines.push(Line::from(Span::styled(text, style)));
    }
    let width = (max_line_w as u16).clamp(38, main.width.saturating_sub(4).max(38));
    let height = (lines.len() as u16 + 4).clamp(6, main.height.saturating_sub(2).max(6));
    let hints = if multi {
        SETTING_PICKER_MULTI_HINTS
    } else if shortcut == Some("F5") {
        SETTING_PICKER_REFRESH_HINTS
    } else {
        SETTING_PICKER_HINTS
    };
    render_styled_box(frame, app, main, width, height, title, lines, INFO, hints);
}

fn render_subsongs_box(
    frame: &mut Frame<'_>,
    app: &mut App,
    main: Rect,
    ui: &crate::app::SubsongsUi,
) {
    let entries = app
        .subsong_entries()
        .map(|(_, list)| list)
        .unwrap_or_default();
    let matches = crate::app::filter_subsong_entries(&entries, &ui.query);
    let total = matches.len();
    let clamped = ui.selected.min(total.saturating_sub(1));

    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut filter_spans = vec![Span::styled(
        "Filter: ",
        Style::default().fg(ink(app, if ui.filtering { FOCUS } else { MUTED })),
    )];
    if ui.filtering {
        push_text_cursor_spans(
            &mut filter_spans,
            app,
            &ui.query,
            ui.cursor,
            Style::default().fg(ink(app, TEXT)),
            Style::default().fg(ink(app, FOCUS)),
        );
    } else if ui.query.is_empty() {
        filter_spans.push(Span::styled(
            "press / to filter",
            Style::default().fg(ink(app, MUTED)),
        ));
    } else {
        filter_spans.push(Span::styled(
            safe_text(&ui.query).into_owned(),
            Style::default().fg(ink(app, TEXT)),
        ));
    }
    lines.push(Line::from(filter_spans));

    if matches.is_empty() {
        lines.push(Line::from(""));
        let msg = if ui.query.trim().is_empty() {
            "No subsongs available.".to_owned()
        } else {
            format!("No subsongs match \"{}\"", safe_text(ui.query.trim()))
        };
        lines.push(Line::from(Span::styled(
            msg,
            Style::default().fg(ink(app, MUTED)),
        )));
    } else {
        let max_rows = main.height.saturating_sub(8).max(3) as usize;
        let start = if clamped >= max_rows {
            clamped + 1 - max_rows
        } else {
            0
        };
        let end = (start + max_rows).min(total);
        for (pos, entry) in matches[start..end].iter().enumerate() {
            let idx = start + pos;
            let is_sel = idx == clamped;
            let is_playing = entry.index == app.subsong_index;
            let prefix = if is_sel {
                ">"
            } else if is_playing {
                "*"
            } else {
                " "
            };
            let style = if is_sel {
                Style::default()
                    .fg(ink(app, WARNING))
                    .add_modifier(Modifier::BOLD)
            } else if is_playing {
                Style::default()
                    .fg(ink(app, PLAYING))
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(ink(app, TEXT))
            };
            let mut spans = vec![Span::styled(
                format!(
                    "{prefix} {:02}. {}",
                    entry.index + 1,
                    safe_text(&entry.label)
                ),
                style,
            )];
            if let Some(dur) = entry.duration_secs {
                spans.push(Span::styled(
                    format!("  [{}]", format_seconds_mmss(dur)),
                    Style::default().fg(ink(app, MUTED)),
                ));
            }
            if entry.is_sfx {
                spans.push(Span::styled(" [SFX]", Style::default().fg(ink(app, MUTED))));
            }
            lines.push(Line::from(spans));
        }
    }

    let hints = if app.vim_keys() {
        SUBSONG_VIM_HINTS
    } else {
        SUBSONG_STD_HINTS
    };
    let height = (lines.len() as u16 + 4).clamp(7, main.height.max(7));
    render_styled_box(
        frame,
        app,
        main,
        64,
        height,
        &format!("Subsongs ({}/{})", total, entries.len()),
        lines,
        INFO,
        hints,
    );
}

fn format_byte_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.2} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

fn render_export_box(frame: &mut Frame<'_>, app: &mut App, main: Rect) {
    let Overlay::Export(dialog) = &app.overlay else {
        return;
    };
    let dialog = dialog.clone();
    let source_line = if dialog.subsong > 0 {
        format!(
            "{} (subsong {})",
            safe_text(&dialog.source_label),
            dialog.subsong
        )
    } else {
        safe_text(&dialog.source_label).into_owned()
    };
    let mut lines = vec![Line::from(vec![
        Span::styled("Source: ", Style::default().fg(ink(app, MUTED))),
        Span::styled(
            source_line,
            Style::default()
                .fg(ink(app, TEXT))
                .add_modifier(Modifier::BOLD),
        ),
    ])];

    let editing = matches!(
        dialog.phase,
        crate::app::export::Phase::Configure | crate::app::export::Phase::Error(_)
    );
    if editing {
        let mut out_spans = vec![Span::styled(
            "Output: ",
            Style::default().fg(ink(app, MUTED)),
        )];
        push_text_cursor_spans(
            &mut out_spans,
            app,
            &dialog.output_text,
            app.modal_cursor,
            Style::default().fg(ink(app, TEXT)),
            Style::default().fg(ink(app, FOCUS)),
        );
        lines.push(Line::from(out_spans));
    } else {
        lines.push(Line::from(vec![
            Span::styled("Output: ", Style::default().fg(ink(app, MUTED))),
            Span::styled(
                safe_text(&dialog.output_text).into_owned(),
                Style::default().fg(ink(app, TEXT)),
            ),
        ]));
    }

    lines.push(Line::from(vec![
        Span::styled("Format: ", Style::default().fg(ink(app, MUTED))),
        Span::styled(
            format!(
                "{}  |  {} Hz",
                dialog.format.label(),
                dialog.format.effective_sample_rate(dialog.sample_rate)
            ),
            Style::default().fg(ink(app, FOCUS)),
        ),
    ]));
    lines.push(Line::from(vec![
        Span::styled("Mode:   ", Style::default().fg(ink(app, MUTED))),
        Span::styled(
            if dialog.stems {
                "Per-Channel / Voice Stems  [Alt+S]"
            } else {
                "Master Stereo Mix  [Alt+S]"
            },
            Style::default().fg(ink(app, if dialog.stems { PLAYING } else { TEXT })),
        ),
    ]));

    let cwd = app.browser.as_ref().map(|b| b.cwd.clone());
    let (border_role, hints) = match &dialog.phase {
        crate::app::export::Phase::Configure => {
            if dialog
                .resolved_output(cwd.as_deref())
                .is_some_and(|path| path.exists())
            {
                lines.push(Line::from(Span::styled(
                    "! File exists (Enter will overwrite)",
                    Style::default().fg(ink(app, WARNING)),
                )));
            }
            (FOCUS, EXPORT_CONFIG_HINTS)
        }
        crate::app::export::Phase::Exporting {
            rendered_frames,
            estimated_total_frames,
            sample_rate,
        } => {
            let secs = *rendered_frames as f64 / f64::from((*sample_rate).max(1));
            let elapsed = crate::ui::text::format_total_duration(crate::secs_to_duration(secs));
            if let Some(total) = estimated_total_frames.filter(|t| *t > 0) {
                let ratio = (*rendered_frames as f64 / total as f64).clamp(0.0, 1.0);
                let total_secs = total as f64 / f64::from((*sample_rate).max(1));
                let total_str =
                    crate::ui::text::format_total_duration(crate::secs_to_duration(total_secs));
                let bar_width = 24usize;
                let filled = ((ratio * bar_width as f64).round() as usize).min(bar_width);
                let (fill_ch, empty_ch) = if app.ascii_mode {
                    ("#", "-")
                } else {
                    ("█", "░")
                };
                let bar = format!(
                    "{}{}",
                    fill_ch.repeat(filled),
                    empty_ch.repeat(bar_width - filled)
                );
                let pct = (ratio * 100.0).round() as u32;
                lines.push(Line::from(vec![
                    Span::styled(bar, Style::default().fg(ink(app, PLAYING))),
                    Span::styled(
                        format!(" {pct:3}%  {elapsed} / {total_str}"),
                        Style::default().fg(ink(app, TEXT)),
                    ),
                ]));
            } else {
                lines.push(Line::from(Span::styled(
                    format!("Rendering... {elapsed} ({rendered_frames} frames)"),
                    Style::default().fg(ink(app, PLAYING)),
                )));
            }
            (PLAYING, EXPORT_RUNNING_HINTS)
        }
        crate::app::export::Phase::Done(summary) => {
            let secs = summary.total_frames as f64 / f64::from(summary.sample_rate.max(1));
            let size = format_byte_size(summary.data_bytes.saturating_add(44));
            lines.push(Line::from(Span::styled(
                format!(
                    "Exported {} frames ({secs:.2}s) at {} Hz ({size})",
                    summary.total_frames, summary.sample_rate
                ),
                Style::default()
                    .fg(ink(app, PLAYING))
                    .add_modifier(Modifier::BOLD),
            )));
            (PLAYING, EXPORT_DONE_HINTS)
        }
        crate::app::export::Phase::Error(err) => {
            lines.push(Line::from(Span::styled(
                format!("! ERROR {}", safe_text(err)),
                Style::default()
                    .fg(ink(app, ERROR))
                    .add_modifier(Modifier::BOLD),
            )));
            (ERROR, EXPORT_CONFIG_HINTS)
        }
    };

    render_styled_box(
        frame,
        app,
        main,
        74,
        11,
        "Export Audio",
        lines,
        border_role,
        hints,
    );
}

#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct ModalSizeSpec {
    pub width_pct: u16,
    pub height_pct: u16,
    pub min_width: u16,
    pub min_height: u16,
    pub max_width: u16,
    pub max_height: u16,
}

impl ModalSizeSpec {
    pub(in crate::ui) const fn picker() -> Self {
        Self {
            width_pct: 64,
            height_pct: 66,
            min_width: 68,
            min_height: 18,
            max_width: 144,
            max_height: 44,
        }
    }

    pub(in crate::ui) const fn info() -> Self {
        Self {
            width_pct: 60,
            height_pct: 64,
            min_width: 74,
            min_height: 22,
            max_width: 132,
            max_height: 42,
        }
    }

    pub(in crate::ui) fn prompt(base_width: u16, base_height: u16) -> Self {
        Self {
            width_pct: 52,
            height_pct: 0,
            min_width: base_width,
            min_height: base_height,
            max_width: base_width.max(112),
            max_height: base_height.saturating_add(4),
        }
    }
}

pub(in crate::ui) fn modal_size(
    main: Rect,
    spec: ModalSizeSpec,
    density: UiDensity,
    cell_px: crate::ui::kitty::CellPixelSize,
) -> (u16, u16) {
    let (mut w_pct, mut h_pct, min_w, min_h, mut max_w, mut max_h) = match density {
        UiDensity::Compact => (
            spec.width_pct.saturating_sub(4),
            spec.height_pct.saturating_sub(4),
            spec.min_width.saturating_sub(6).max(20),
            spec.min_height.saturating_sub(2).max(5),
            spec.max_width.saturating_sub(8).max(20),
            spec.max_height.saturating_sub(2).max(5),
        ),
        UiDensity::Normal => (
            spec.width_pct,
            spec.height_pct,
            spec.min_width,
            spec.min_height,
            spec.max_width,
            spec.max_height,
        ),
        UiDensity::Relaxed => (
            spec.width_pct.saturating_add(6),
            spec.height_pct.saturating_add(6),
            spec.min_width.saturating_add(8),
            spec.min_height.saturating_add(2),
            spec.max_width.saturating_add(14),
            spec.max_height.saturating_add(4),
        ),
    };

    if cell_px.is_valid() {
        let fine_cells = cell_px.width <= 9 || cell_px.height <= 18;
        let tall_aspect = u32::from(cell_px.height) > u32::from(cell_px.width).saturating_mul(2);
        if fine_cells {
            if w_pct > 0 {
                w_pct = w_pct.saturating_add(6);
            }
            if h_pct > 0 {
                h_pct = h_pct.saturating_add(6);
            }
            max_w = max_w.saturating_add(16);
            max_h = max_h.saturating_add(6);
        }
        if tall_aspect {
            if w_pct > 0 {
                w_pct = w_pct.saturating_add(4);
            }
            max_w = max_w.saturating_add(8);
        }
    }

    let max_w = max_w.max(min_w);
    let max_h = max_h.max(min_h);
    let target_w = if w_pct > 0 {
        u16::try_from(u32::from(main.width) * u32::from(w_pct) / 100).unwrap_or(u16::MAX)
    } else {
        min_w
    };
    let target_h = if h_pct > 0 {
        u16::try_from(u32::from(main.height) * u32::from(h_pct) / 100).unwrap_or(u16::MAX)
    } else {
        min_h
    };
    let w = target_w.clamp(min_w, max_w).min(main.width);
    let h = target_h.clamp(min_h, max_h).min(main.height);
    (w, h)
}

#[allow(clippy::too_many_arguments)]
pub(in crate::ui) fn render_styled_box(
    frame: &mut Frame<'_>,
    app: &mut App,
    main: Rect,
    max_width: u16,
    max_height: u16,
    title: &str,
    lines: Vec<Line<'static>>,
    border_role: ratatui::style::Color,
    hints: &[(&str, &str)],
) {
    let (adj_w, adj_h) = modal_size(
        main,
        ModalSizeSpec::prompt(max_width, max_height),
        app.ui_density,
        app.cell_px,
    );
    let area = centered_box(main, adj_w, adj_h);
    render_styled_box_in_area(frame, app, area, title, lines, border_role, hints);
}

pub(in crate::ui) fn modal_surface_style(app: &App) -> Style {
    if app.ascii_mode {
        Style::default()
    } else {
        Style::default().bg(RAISED).fg(TEXT)
    }
}

pub(in crate::ui) fn prepare_picker_surface(
    frame: &mut Frame<'_>,
    app: &App,
    main: Rect,
) -> Option<(Rect, Style)> {
    let (modal_w, modal_h) = modal_size(main, ModalSizeSpec::picker(), app.ui_density, app.cell_px);
    let area = centered_box(main, modal_w, modal_h);
    if area.width == 0 || area.height == 0 {
        return None;
    }
    let surface = modal_surface_style(app);
    frame.render_widget(Clear, area);
    frame.render_widget(ratatui::widgets::Block::default().style(surface), area);
    Some((area, surface))
}

pub(in crate::ui) fn render_styled_box_in_area(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    title: &str,
    lines: Vec<Line<'static>>,
    border_role: ratatui::style::Color,
    hints: &[(&str, &str)],
) {
    app.hit_map.overlay_box = Some(area);
    if area.width < 3 || area.height == 0 {
        return;
    }
    frame.render_widget(Clear, area);
    let surface = modal_surface_style(app);
    if area.height < 3 {
        let first = lines.first().map(|l| l.to_string()).unwrap_or_default();
        frame.render_widget(
            Paragraph::new(format!("{}\n{first}", safe_text(title))).style(surface),
            area,
        );
        return;
    }
    let mut block = rounded_block(app, Borders::ALL, border_role, true);
    if app.ui_density == UiDensity::Relaxed && area.width >= 30 && area.height >= 6 {
        block = block.padding(Padding::new(2, 2, 1, 1));
    }
    frame.render_widget(
        Paragraph::new(lines)
            .wrap(ratatui::widgets::Wrap { trim: false })
            .block(block)
            .style(surface),
        area,
    );
    render_border_chrome(
        frame.buffer_mut(),
        app.ascii_mode,
        area,
        &BorderChrome {
            top_left: &safe_text(title),
            top_right: None,
            left_bottom: None,
            center_bottom: None,
            density: app.ui_density,
            hints,
        },
    );
}

pub(in crate::ui) fn centered_box(main: Rect, max_width: u16, max_height: u16) -> Rect {
    let width = main.width.min(max_width);
    let height = main.height.min(max_height);
    Rect::new(
        main.x.saturating_add(main.width.saturating_sub(width) / 2),
        main.y
            .saturating_add(main.height.saturating_sub(height) / 2),
        width,
        height,
    )
}

#[allow(clippy::too_many_arguments)]
fn render_sized_box(
    frame: &mut Frame<'_>,
    app: &mut App,
    main: Rect,
    max_width: u16,
    max_height: u16,
    title: &str,
    body: &str,
    vertical: u16,
    horizontal: u16,
    hints: &[(&str, &str)],
) {
    let area = centered_box(main, max_width, max_height);
    app.hit_map.overlay_box = Some(area);
    if area.width < 3 || area.height == 0 {
        return;
    }
    frame.render_widget(Clear, area);
    let body = body
        .split('\n')
        .map(safe_text)
        .collect::<Vec<_>>()
        .join("\n");
    let surface = modal_surface_style(app);
    if area.height < 3 {
        frame.render_widget(
            Paragraph::new(format!(
                "{}\n{}",
                safe_text(title),
                body.lines().next().unwrap_or("")
            ))
            .style(surface),
            area,
        );
        return;
    }
    frame.render_widget(
        Paragraph::new(body.as_str())
            .scroll((vertical, horizontal))
            .block(rounded_block(app, Borders::ALL, FOCUS, true))
            .style(surface),
        area,
    );
    render_border_chrome(
        frame.buffer_mut(),
        app.ascii_mode,
        area,
        &BorderChrome {
            top_left: &safe_text(title),
            top_right: None,
            left_bottom: None,
            center_bottom: None,
            density: app.ui_density,
            hints,
        },
    );
    if area.height >= 4
        && main.height < 5
        && vertical == 0
        && horizontal == 0
        && let Some(error) = body.lines().nth(1).filter(|line| line.starts_with('!'))
    {
        frame.render_widget(
            Paragraph::new(error).style(if app.ascii_mode {
                Style::default().add_modifier(Modifier::BOLD)
            } else {
                Style::default()
                    .bg(RAISED)
                    .fg(ERROR)
                    .add_modifier(Modifier::BOLD)
            }),
            Rect {
                x: area.x + 1,
                y: area.y + 2,
                width: area.width.saturating_sub(2),
                height: 1,
            },
        );
    }
}

fn style_info_line(app: &App, raw: &str) -> Line<'static> {
    let clean = safe_text(raw);
    if clean.starts_with("! ERROR") {
        return Line::from(Span::styled(
            clean.into_owned(),
            Style::default()
                .fg(ink(app, ERROR))
                .add_modifier(Modifier::BOLD),
        ));
    }
    if let Some((left, right)) = clean.split_once("! PARTIAL") {
        return Line::from(vec![
            Span::styled(left.to_owned(), Style::default().fg(ink(app, TEXT))),
            Span::styled(
                "! PARTIAL",
                Style::default()
                    .fg(ink(app, WARNING))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(right.to_owned(), Style::default().fg(ink(app, TEXT))),
        ]);
    }
    if let Some((label, value)) = clean.split_once(": ") {
        let value_style = if label == "Title" {
            Style::default()
                .fg(ink(app, FOCUS))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(ink(app, TEXT))
        };
        return Line::from(vec![
            Span::styled(format!("{label}: "), Style::default().fg(ink(app, MUTED))),
            Span::styled(value.to_owned(), value_style),
        ]);
    }
    Line::from(Span::styled(
        clean.into_owned(),
        Style::default().fg(ink(app, TEXT)),
    ))
}

fn render_info_box(
    frame: &mut Frame<'_>,
    app: &mut App,
    main: Rect,
    vertical: u16,
    horizontal: u16,
) {
    let (box_w, box_h) = modal_size(main, ModalSizeSpec::info(), app.ui_density, app.cell_px);
    let area = centered_box(main, box_w, box_h);
    app.hit_map.overlay_box = Some(area);
    if area.width < 3 || area.height == 0 {
        return;
    }
    frame.render_widget(Clear, area);
    let info = information(app);
    if area.height < 3 {
        let first = safe_text(info.lines().next().unwrap_or(""));
        frame.render_widget(
            Paragraph::new(format!("Info\n{first}")).style(if app.ascii_mode {
                Style::default()
            } else {
                Style::default().bg(RAISED).fg(TEXT)
            }),
            area,
        );
        return;
    }
    let raw_lines: Vec<&str> = info.lines().collect();
    let total_lines = raw_lines.len();
    let block = rounded_block(app, Borders::ALL, FOCUS, true);
    let inner = crate::ui::density::panel_inner(block.inner(area), app.ui_density);
    let base_style = if app.ascii_mode {
        Style::default()
    } else {
        Style::default().bg(RAISED).fg(TEXT)
    };
    if info == "No song selected" {
        frame.render_widget(block.style(base_style), area);
        if inner.width > 0 && inner.height > 0 {
            let msg_area = Rect {
                x: inner.x,
                y: inner.y + inner.height / 2,
                width: inner.width,
                height: 1,
            };
            frame.render_widget(
                Paragraph::new("No song selected")
                    .alignment(ratatui::layout::Alignment::Center)
                    .style(if app.ascii_mode {
                        Style::default()
                    } else {
                        Style::default().bg(RAISED).fg(MUTED)
                    }),
                msg_area,
            );
        }
    } else {
        let viewport = usize::from(inner.height);
        frame.render_widget(block.style(base_style), area);
        let text_area = scroll::content_area(inner, total_lines, viewport);
        let lines: Vec<Line<'static>> = raw_lines
            .iter()
            .skip(usize::from(vertical))
            .take(viewport)
            .map(|line| style_info_line(app, line))
            .collect();
        frame.render_widget(
            Paragraph::new(lines)
                .scroll((0, horizontal))
                .style(base_style),
            text_area,
        );
    }
    let hints = match (app.vim_keys(), area.width >= 56) {
        (true, true) => INFO_WIDE_HINTS,
        (true, false) => INFO_HINTS,
        (false, true) => INFO_NORMAL_WIDE_HINTS,
        (false, false) => INFO_NORMAL_HINTS,
    };
    render_border_chrome(
        frame.buffer_mut(),
        app.ascii_mode,
        area,
        &BorderChrome {
            top_left: "Info",
            top_right: None,
            left_bottom: None,
            center_bottom: None,
            density: app.ui_density,
            hints,
        },
    );
    let viewport = usize::from(inner.height);
    if total_lines > viewport && inner.width > 2 {
        scroll::render_scrollbar(
            frame,
            inner,
            total_lines,
            viewport,
            usize::from(vertical),
            app.ascii_mode,
        );
    }
}

pub(crate) fn info_line_count(app: &App) -> usize {
    information(app).lines().count()
}

fn render_import_box(frame: &mut Frame<'_>, app: &mut App, main: Rect) {
    let Overlay::Import(dialog) = &app.overlay else {
        return;
    };
    let mode_label = dialog.mode.label();
    let title = format!("Add paths [{mode_label}]");
    let (box_w, box_h) = modal_size(main, ModalSizeSpec::picker(), app.ui_density, app.cell_px);
    let area = centered_box(main, box_w, box_h);
    if area.width < 3 || area.height == 0 {
        app.hit_map.overlay_box = Some(area);
        return;
    }
    frame.render_widget(Clear, area);
    if area.height < 3 {
        let preview = match dialog.phase {
            Phase::Edit => safe_text(&dialog.text),
            Phase::Waiting(_) => std::borrow::Cow::Borrowed("Validating..."),
            Phase::Preview => {
                std::borrow::Cow::Owned(format!("{} candidate(s)", dialog.candidates.len()))
            }
        };
        app.hit_map.overlay_box = Some(area);
        frame.render_widget(
            Paragraph::new(format!("{title}\n{preview}")).style(if app.ascii_mode {
                Style::default()
            } else {
                Style::default().bg(RAISED).fg(TEXT)
            }),
            area,
        );
        return;
    }

    let block = rounded_block(app, Borders::ALL, FOCUS, true);
    let inner = block.inner(area);
    frame.render_widget(
        block.style(if app.ascii_mode {
            Style::default()
        } else {
            Style::default().bg(RAISED).fg(TEXT)
        }),
        area,
    );

    let mut scroll_info: Option<(usize, usize, usize)> = None;
    let mut import_list_hit: Option<ListHit> = None;
    let hints: &[(&str, &str)] = match &dialog.phase {
        Phase::Edit => {
            let cur = dialog.text.floor_char_boundary(app.modal_cursor);
            let mut lines: Vec<Line<'static>> = Vec::new();
            let mut offset = 0usize;
            let mut cursor_row = 0usize;
            let mut cursor_col = 0usize;
            for raw_line in dialog.text.split('\n') {
                let line_end = offset + raw_line.len();
                if cur >= offset && cur <= line_end {
                    cursor_row = lines.len();
                    cursor_col = Line::from(safe_text(&raw_line[..cur - offset]).as_ref()).width();
                    let mut spans = Vec::new();
                    push_text_cursor_spans(
                        &mut spans,
                        app,
                        raw_line,
                        cur - offset,
                        Style::default().fg(ink(app, TEXT)),
                        Style::default().fg(ink(app, FOCUS)),
                    );
                    lines.push(Line::from(spans));
                } else {
                    lines.push(Line::from(Span::styled(
                        safe_text(raw_line).into_owned(),
                        Style::default().fg(ink(app, TEXT)),
                    )));
                }
                offset = line_end + 1;
            }
            if let Some(error) = &dialog.error {
                lines.push(Line::from(Span::styled(
                    format!("! ERROR {}", safe_text(error)),
                    Style::default()
                        .fg(ink(app, ERROR))
                        .add_modifier(Modifier::BOLD),
                )));
            }
            let scroll_x = cursor_col.saturating_sub(usize::from(inner.width).saturating_sub(1));
            let scroll_y = (cursor_row + 1).saturating_sub(usize::from(inner.height).max(1));
            frame.render_widget(
                Paragraph::new(lines).scroll((
                    u16::try_from(scroll_y).unwrap_or(u16::MAX),
                    u16::try_from(scroll_x).unwrap_or(u16::MAX),
                )),
                inner,
            );
            if area.width >= 60 {
                &[
                    ("F3", "mode"),
                    ("Ctrl+N", "newline"),
                    ("Enter", "preview"),
                    ("Esc", "cancel"),
                ]
            } else {
                &[("F3", "mode"), ("Enter", "preview"), ("Esc", "cancel")]
            }
        }
        Phase::Waiting(_) => {
            if inner.width > 0 && inner.height > 0 {
                let msg_area = Rect {
                    x: inner.x,
                    y: inner.y + inner.height / 2,
                    width: inner.width,
                    height: 1,
                };
                frame.render_widget(
                    Paragraph::new("Validating paths...")
                        .alignment(ratatui::layout::Alignment::Center)
                        .style(Style::default().fg(ink(app, MUTED))),
                    msg_area,
                );
            }
            &[("Esc", "cancel")]
        }
        Phase::Preview => {
            let mut files = 0usize;
            let mut dirs = 0usize;
            let mut errors = 0usize;
            for entry in &dialog.candidates {
                match entry.kind {
                    Kind::File => files += 1,
                    Kind::Directory => dirs += 1,
                    Kind::Error(_) => errors += 1,
                }
            }
            let total = dialog.candidates.len();
            let list_rect = if inner.height >= 4 {
                let summary = if total == 0 {
                    "No matching paths".to_owned()
                } else {
                    format!(
                        "{files} file(s), {dirs} dir(s), {errors} error(s)  [{}/{}]",
                        dialog.selected.min(total - 1) + 1,
                        total
                    )
                };
                frame.render_widget(
                    Paragraph::new(summary).style(Style::default().fg(ink(app, MUTED))),
                    Rect { height: 1, ..inner },
                );
                Rect {
                    y: inner.y + 1,
                    height: inner.height - 1,
                    ..inner
                }
            } else {
                inner
            };
            let visible = (usize::from(list_rect.height) / 2).max(1);
            let start = dialog
                .selected
                .saturating_sub(visible / 2)
                .min(total.saturating_sub(visible));
            let mut lines = Vec::new();
            for (index, entry) in dialog
                .candidates
                .iter()
                .enumerate()
                .skip(start)
                .take(visible)
            {
                let selected = index == dialog.selected;
                let marker = if selected { '>' } else { ' ' };
                let path_style = if selected {
                    Style::default()
                        .fg(ink(app, FOCUS))
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(ink(app, TEXT))
                };
                lines.push(Line::from(Span::styled(
                    format!("{marker} {}", safe_text(&entry.path.to_string_lossy())),
                    path_style,
                )));
                let (kind_text, kind_style) = match &entry.kind {
                    Kind::File => ("  FILE".to_owned(), Style::default().fg(ink(app, PLAYING))),
                    Kind::Directory => ("  DIR".to_owned(), Style::default().fg(ink(app, FOCUS))),
                    Kind::Error(error) => (
                        format!("  ! ERROR {}", safe_text(error)),
                        Style::default()
                            .fg(ink(app, ERROR))
                            .add_modifier(Modifier::BOLD),
                    ),
                };
                lines.push(Line::from(Span::styled(kind_text, kind_style)));
            }
            let content_rect = scroll::content_area(list_rect, total, visible);
            frame.render_widget(Paragraph::new(lines), content_rect);
            if total > visible && list_rect.width > 2 {
                scroll_info = Some((total, visible, start));
            }
            import_list_hit = Some(ListHit {
                area,
                rows_area: list_rect,
                offset: start,
                len: total,
            });
            if dirs > 0 && area.width >= 58 {
                &[
                    ("Enter", "add"),
                    ("e", "edit"),
                    ("l", "open dir"),
                    ("Esc", "cancel"),
                ]
            } else if area.width >= 44 {
                &[("Enter", "add"), ("e", "edit"), ("Esc", "cancel")]
            } else {
                DEFAULT_HINTS
            }
        }
    };

    render_border_chrome(
        frame.buffer_mut(),
        app.ascii_mode,
        area,
        &BorderChrome {
            top_left: &safe_text(&title),
            top_right: None,
            left_bottom: None,
            center_bottom: None,
            density: app.ui_density,
            hints,
        },
    );
    if let Some((total, visible, start)) = scroll_info {
        let list_rect = import_list_hit.map_or(inner, |hit| hit.rows_area);
        scroll::render_scrollbar(frame, list_rect, total, visible, start, app.ascii_mode);
    }
    app.hit_map.overlay_box = Some(area);
    app.hit_map.import_list = import_list_hit;
}

fn information(app: &App) -> String {
    let snapshot = app
        .controller
        .as_ref()
        .map(|controller| controller.current());
    let target = app.timeline.target.as_ref().map(|(path, _)| path);
    let path = app.selected_file_path_for_info();
    let Some(path) = path else {
        return "No song selected".to_owned();
    };
    let mut lines = vec![format!("Path: {}", safe_text(&path.to_string_lossy()))];
    if let Some(stats) = app
        .controller
        .as_ref()
        .and_then(|controller| controller.stats())
    {
        lines.push(format!(
            "Audio: xruns {}  underruns {}  stale {}",
            stats.xruns, stats.underruns, stats.stale_items
        ));
    }
    if !app.timeline_visible()
        && !app.library_mode
        && app.focus == Focus::Browser
        && app
            .browser
            .as_ref()
            .and_then(|browser| browser.selected())
            .is_some_and(|entry| entry.directory)
    {
        lines.push("Directory".to_owned());
        return lines.join("\n");
    }
    let current = snapshot.as_ref().filter(|snapshot| match &snapshot.track {
        Some(
            Track::Tracker { path: loaded, .. }
            | Track::Midi { path: loaded, .. }
            | Track::Chip { path: loaded, .. },
        ) => loaded == &path,
        None => false,
    });
    if let Some(engine) = current.and_then(|s| s.active_engine) {
        lines.push(format!("Engine: {}", engine.label()));
    }
    let loading =
        current.is_some_and(|snapshot| matches!(snapshot.state, State::Loading | State::Seeking));
    let cached_tracker = match app.file_info_cache.get(&path) {
        Some(Ok(crate::audio::InspectedFileInfo::Tracker { metadata, .. })) => Some(metadata),
        _ => None,
    };
    let cached_chip = match app.file_info_cache.get(&path) {
        Some(Ok(crate::audio::InspectedFileInfo::Chip { metadata, .. })) => Some(metadata),
        _ => None,
    };
    let tracker_meta = current
        .and_then(|snapshot| (!loading).then_some(snapshot))
        .and_then(|snapshot| snapshot.metadata.as_deref())
        .or(cached_tracker);
    let chip_meta = current
        .and_then(|snapshot| (!loading).then_some(snapshot))
        .and_then(|snapshot| snapshot.chip_metadata.as_deref())
        .or(cached_chip);

    if let Some(metadata) = tracker_meta {
        lines.push(format!("Title: {}", safe_text(&metadata.title)));
        lines.push(format!(
            "Format: {}  Channels: {}",
            safe_text(&metadata.format),
            metadata.channels
        ));
        if !metadata.extra.tracker.is_empty() {
            lines.push(format!("Tracker: {}", safe_text(&metadata.extra.tracker)));
        }
        if !metadata.extra.artist.is_empty() {
            lines.push(format!("Artist: {}", safe_text(&metadata.extra.artist)));
        }
        if !metadata.extra.date.is_empty() {
            lines.push(format!("Date: {}", safe_text(&metadata.extra.date)));
        }
        if !metadata.extra.container.is_empty() {
            lines.push(format!(
                "Container: {}",
                safe_text(&metadata.extra.container)
            ));
        }
        lines.push(format!(
            "Orders: {}  Patterns: {}  Subsongs: {}",
            metadata.orders,
            metadata.patterns,
            metadata.subsongs.len()
        ));
        lines.push(format!(
            "Samples: {}  Instruments: {}",
            metadata.samples.len(),
            metadata.instruments.len()
        ));
        if metadata.extra.initial_speed.is_some() || metadata.extra.initial_tempo.is_some() {
            let spd = metadata
                .extra
                .initial_speed
                .map_or_else(|| "-".to_owned(), |s| s.to_string());
            let bpm = metadata
                .extra
                .initial_tempo
                .map_or_else(|| "-".to_owned(), |t| t.to_string());
            lines.push(format!("Initial: Speed {spd}  Tempo {bpm} BPM"));
        }
        for (k, v) in &metadata.extra.format_specific {
            lines.push(format!("{k}: {}", safe_text(v)));
        }
        if let Some(position) = current.and_then(|snapshot| snapshot.tracker_position) {
            lines.push(format!(
                "Audible order {}  pattern {}  row {}  speed {}  tempo {}",
                position.order, position.pattern, position.row, position.speed, position.tempo
            ));
        }
        if !metadata.subsongs.is_empty() {
            let sub_name = metadata
                .subsongs
                .get(app.subsong_index)
                .map(String::as_str)
                .map(safe_text)
                .filter(|s| !s.is_empty());
            match sub_name {
                Some(name) => lines.push(format!(
                    "Subsong {}/{}: {name}",
                    app.subsong_index + 1,
                    metadata.subsongs.len()
                )),
                None => lines.push(format!(
                    "Subsong {}/{}",
                    app.subsong_index + 1,
                    metadata.subsongs.len()
                )),
            }
        }
        if !metadata.extra.message.is_empty() {
            lines.push("Message:".to_owned());
            for line in metadata.extra.message.lines().take(64) {
                lines.push(format!("  {}", safe_text(line)));
            }
        }
        for (index, name) in metadata.samples.iter().enumerate() {
            lines.push(format!("Sample {:02}: {}", index + 1, safe_text(name)));
        }
        for (index, name) in metadata.instruments.iter().enumerate() {
            lines.push(format!("Instrument {:02}: {}", index + 1, safe_text(name)));
        }
    } else if crate::library::import::is_midi_extension(&path) {
        lines.push("Format: MIDI SMF 0/1".to_owned());
        if let Some(Ok(crate::audio::InspectedFileInfo::Midi {
            format,
            tracks,
            ppqn,
            duration_seconds,
            events,
            channels,
            ..
        })) = app.file_info_cache.get(&path)
        {
            lines.push(format!(
                "SMF: Format {format}  Tracks: {tracks}  PPQN: {ppqn}"
            ));
            lines.push(format!(
                "Duration: {:.2}s  Events: {events}",
                duration_seconds
            ));
            if !channels.is_empty() {
                let chs: Vec<String> = channels.iter().map(u8::to_string).collect();
                lines.push(format!("Channels: {}", chs.join(", ")));
            }
        } else if target != Some(&path) {
            lines.push("Notes: not indexed".to_owned());
        } else if let Some(notes) = &app.timeline.notes {
            lines.push(format!(
                "Notes: {}  Score: {:.2}s{}",
                notes.notes().len(),
                notes.duration_seconds(),
                if notes.diagnostics().truncated {
                    "  ! PARTIAL"
                } else {
                    ""
                }
            ));
        } else {
            lines.push(
                app.timeline
                    .error
                    .as_ref()
                    .map_or("Notes: indexing...".to_owned(), |err| {
                        format!("! ERROR {}", safe_text(err))
                    }),
            );
        }
        let resolved_midi =
            crate::audio::registry::resolve_midi_engine(app.midi_engine, app.bank.is_some());
        match resolved_midi {
            Ok(crate::audio::MidiBackendId::YmfMidi) => {
                let bank_name = crate::audio::registry::opl_bank_name(app.opl_bank).map_or_else(
                    || format!("Bank {}", app.opl_bank),
                    |n| format!("{}: {n}", app.opl_bank),
                );
                lines.push(format!(
                    "MIDI Engine: ymfmidi (OPL3 FM)  OPL3 Bank: {bank_name}"
                ));
                if let Some(bank) = &app.bank {
                    lines.push(format!(
                        "SF2 (unused by ymfmidi): {}",
                        safe_text(&bank.to_string_lossy())
                    ));
                }
            }
            Ok(crate::audio::MidiBackendId::SoundFont) => {
                lines.push(format!(
                    "SF2: {}",
                    app.bank.as_ref().map_or_else(
                        || "not selected".to_owned(),
                        |bank| safe_text(&bank.to_string_lossy()).into_owned()
                    )
                ));
                if let Some(bank) = &app.pending_bank {
                    lines.push(format!(
                        "SF2 pending validation: {}",
                        safe_text(&bank.to_string_lossy())
                    ));
                }
                if app.bank.is_none() {
                    lines.push("No SF2 loaded. SoundFont playback unavailable.".to_owned());
                }
            }
            Ok(crate::audio::MidiBackendId::Hardware) => {
                let port = app.midi_out_port.as_deref().map_or_else(
                    || "First Available".to_owned(),
                    |p| safe_text(p).into_owned(),
                );
                lines.push(format!("MIDI Engine: Hardware MIDI Out  Port: {port}"));
            }
            Err(err) => {
                lines.push(format!("! ERROR {err}"));
            }
        }
    } else if let Some(meta) = chip_meta {
        lines.push(format!("Title: {}", safe_text(&meta.title)));
        let fmt = safe_text(&meta.format);
        let chip = safe_text(&meta.chip_name);
        if !chip.is_empty() {
            lines.push(format!("Format: {fmt}  Chip: {chip}"));
        } else {
            lines.push(format!("Format: {fmt}"));
        }
        if !meta.author.is_empty() {
            lines.push(format!("Author: {}", safe_text(&meta.author)));
        }
        if !meta.copyright.is_empty() {
            lines.push(format!("Copyright: {}", safe_text(&meta.copyright)));
        }
        lines.push(format!(
            "Voices: {}  Subsongs: {}",
            meta.voice_count,
            meta.subsongs.len()
        ));
        if meta.subsongs.len() > 1 {
            let active_idx = if current.is_some() {
                app.subsong_index
            } else {
                meta.default_subsong
            };
            let active = active_idx.min(meta.subsongs.len().saturating_sub(1)) + 1;
            lines.push(format!("Subsong: {active}/{}", meta.subsongs.len()));
        }
    } else if loading {
        lines.push("Tracker metadata loading / seeking...".to_owned());
    } else if let Some(Err(err)) = app.file_info_cache.get(&path) {
        lines.push(format!("! ERROR {}", safe_text(err)));
    } else {
        lines.push("Reading metadata...".to_owned());
    }
    lines.join("\n")
}

fn render_error_box(
    frame: &mut Frame<'_>,
    app: &mut App,
    main: Rect,
    dialog: &crate::app::ErrorDialog,
) {
    let mut lines = Vec::new();
    if let Some((label, value)) = &dialog.context {
        lines.push(Line::from(vec![
            Span::styled(
                format!("{}: ", safe_text(label)),
                Style::default().fg(ink(app, MUTED)),
            ),
            Span::styled(
                safe_text(value).into_owned(),
                Style::default()
                    .fg(ink(app, TEXT))
                    .add_modifier(Modifier::BOLD),
            ),
        ]));
        lines.push(Line::default());
    }
    lines.push(Line::from(Span::styled(
        safe_text(&dialog.detail).into_owned(),
        Style::default()
            .fg(ink(app, ERROR))
            .add_modifier(Modifier::BOLD),
    )));
    if let Some(hint) = &dialog.hint {
        lines.push(Line::default());
        lines.push(Line::from(Span::styled(
            safe_text(hint).into_owned(),
            Style::default().fg(ink(app, MUTED)),
        )));
    }
    render_styled_box(
        frame,
        app,
        main,
        68,
        12,
        &dialog.title,
        lines,
        ERROR,
        &[("Enter/Esc", "dismiss")],
    );
}
