use std::{path::Path, time::Duration};

use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::ui::{
    DIVIDER, ERROR, FOCUS, INFO, MUTED, PLAYING, TEXT, WARNING, display_width, ink, scroll,
    text::{
        clip_ellipsis, format_bytes, format_ext, format_mmss, format_total_duration, safe_text,
        short_parent_dir,
    },
};
use crate::{
    app::App,
    audio::{
        InspectedFileInfo, State, Track,
        tracker::{SampleDetail, TrackerMetadata},
    },
    persistence::UiDensity,
    queue::Availability,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum InspectorTarget {
    Files,
    Queue,
    Playlists,
}

#[derive(Debug, Clone, Copy, Default)]
pub(in crate::ui) struct InfoPanelHit {
    pub close: Option<Rect>,
    pub area: Option<Rect>,
    pub max_scroll: usize,
}

pub(in crate::ui) fn split_for_inspector(
    area: Rect,
    enabled: bool,
    split_view: bool,
    density: UiDensity,
) -> (Rect, Option<Rect>) {
    if !enabled {
        return (area, None);
    }
    if !split_view && area.width >= 84 && area.height >= 6 {
        let panel_w = (area.width * 36 / 100).clamp(30, 46);
        let list_w = area.width.saturating_sub(panel_w + 1);
        if list_w >= 32 {
            return (
                Rect {
                    width: list_w,
                    ..area
                },
                Some(Rect {
                    x: area.x + list_w,
                    width: panel_w + 1,
                    ..area
                }),
            );
        }
    }
    let drawer_h: u16 = match density {
        UiDensity::Compact => 3,
        UiDensity::Normal => 4,
        UiDensity::Relaxed => {
            if area.height >= 16 {
                5
            } else {
                4
            }
        }
    };
    if area.height >= drawer_h + 8 && area.width >= 30 {
        return (
            Rect {
                height: area.height - drawer_h,
                ..area
            },
            Some(Rect {
                y: area.bottom() - drawer_h,
                height: drawer_h,
                ..area
            }),
        );
    }
    (area, None)
}

pub(in crate::ui) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    app: &App,
    target: InspectorTarget,
) -> InfoPanelHit {
    if area.width < 8 || area.height < 3 {
        return InfoPanelHit::default();
    }

    let bottom_drawer = area.height <= 6;
    let div_style = Style::default().fg(ink(app, DIVIDER));
    let buf = frame.buffer_mut();

    let content = if bottom_drawer {
        let h_ch = if app.ascii_mode { '-' } else { '─' };
        let line: String = std::iter::repeat_n(h_ch, usize::from(area.width)).collect();
        buf.set_stringn(area.x, area.y, &line, usize::from(area.width), div_style);
        Rect {
            y: area.y + 1,
            height: area.height.saturating_sub(1),
            ..area
        }
    } else {
        let v_ch = if app.ascii_mode { "|" } else { "│" };
        for y in area.y..area.bottom() {
            buf.set_stringn(area.x, y, v_ch, 1, div_style);
        }
        let pad: u16 = match app.ui_density {
            UiDensity::Compact => 0,
            UiDensity::Normal => u16::from(area.width >= 12),
            UiDensity::Relaxed => {
                if area.width >= 16 {
                    2
                } else {
                    1
                }
            }
        };
        let v_pad: u16 = if app.ui_density == UiDensity::Relaxed && area.height >= 10 {
            1
        } else {
            0
        };
        Rect {
            x: area.x + 1 + pad,
            y: area.y + v_pad,
            width: area.width.saturating_sub(1 + pad),
            height: area.height.saturating_sub(v_pad.saturating_mul(2)),
        }
    };

    if content.width < 6 || content.height < 2 {
        return InfoPanelHit::default();
    }

    let close_label = if app.ascii_mode { "[x]" } else { "[×]" };
    let close_w = display_width(close_label) as u16;
    let mut close_rect = None;

    let badge = target_badge(app, target);
    let badge_w = badge.as_deref().map_or(0, |b| display_width(b) + 1);
    let title_budget = usize::from(content.width.saturating_sub(close_w + 1));
    let header_title = clip_ellipsis("File Info", title_budget, app.ascii_mode);
    let header_w = display_width(&header_title);
    buf.set_stringn(
        content.x,
        content.y,
        &header_title,
        title_budget,
        Style::default()
            .fg(ink(app, WARNING))
            .add_modifier(Modifier::BOLD),
    );
    if let Some(badge_text) = &badge
        && header_w + badge_w <= title_budget
    {
        buf.set_stringn(
            content.x + header_w as u16 + 1,
            content.y,
            badge_text,
            badge_w,
            Style::default()
                .fg(ink(app, INFO))
                .add_modifier(Modifier::BOLD),
        );
    }
    if content.width >= close_w + 6 {
        let cx = content.right().saturating_sub(close_w);
        buf.set_stringn(
            cx,
            content.y,
            close_label,
            usize::from(close_w),
            Style::default().fg(ink(app, MUTED)),
        );
        close_rect = Some(Rect {
            x: cx,
            y: content.y,
            width: close_w,
            height: 1,
        });
    }

    let body = if !bottom_drawer && content.height >= 4 {
        let h_ch = if app.ascii_mode { '-' } else { '─' };
        let rule: String = std::iter::repeat_n(h_ch, usize::from(content.width)).collect();
        buf.set_stringn(
            content.x,
            content.y + 1,
            &rule,
            usize::from(content.width),
            div_style,
        );
        Rect {
            y: content.y + 2,
            height: content.height - 2,
            ..content
        }
    } else {
        Rect {
            y: content.y + 1,
            height: content.height.saturating_sub(1),
            ..content
        }
    };
    if body.width == 0 || body.height == 0 {
        return InfoPanelHit {
            close: close_rect,
            area: Some(area),
            max_scroll: 0,
        };
    }

    let current_target_key = target_key(app, target);
    {
        let mut prev = app.info_panel_target.borrow_mut();
        if *prev != current_target_key {
            *prev = current_target_key;
            app.info_panel_scroll.set(0);
        }
    }

    let body_width = usize::from(body.width);
    let body_height = usize::from(body.height);
    let mut lines = match target {
        InspectorTarget::Queue => queue_lines(app, body_width, bottom_drawer),
        InspectorTarget::Files => files_lines(app, body_width, bottom_drawer),
        InspectorTarget::Playlists => playlists_lines(app, body_width, body_height, bottom_drawer),
    };

    if bottom_drawer {
        lines.truncate(body_height);
        frame.render_widget(Paragraph::new(lines), body);
        return InfoPanelHit {
            close: close_rect,
            area: Some(area),
            max_scroll: 0,
        };
    }

    let needs_scroll = lines.len() > body_height && body.width > 2;
    let text_width = if needs_scroll {
        body_width.saturating_sub(2)
    } else {
        body_width
    };
    if needs_scroll && text_width < body_width {
        lines = match target {
            InspectorTarget::Queue => queue_lines(app, text_width, false),
            InspectorTarget::Files => files_lines(app, text_width, false),
            InspectorTarget::Playlists => playlists_lines(app, text_width, body_height, false),
        };
    }

    let total_lines = lines.len();
    let max_scroll = total_lines.saturating_sub(body_height);
    let offset = app.info_panel_scroll.get().min(max_scroll);
    app.info_panel_scroll.set(offset);

    let text_area = if needs_scroll {
        scroll::content_area(body, total_lines, body_height)
    } else {
        body
    };
    let visible: Vec<Line<'static>> = lines.into_iter().skip(offset).take(body_height).collect();
    frame.render_widget(Paragraph::new(visible), text_area);

    if needs_scroll {
        scroll::render_scrollbar(
            frame,
            body,
            total_lines,
            body_height,
            offset,
            app.ascii_mode,
        );
    }

    InfoPanelHit {
        close: close_rect,
        area: Some(area),
        max_scroll,
    }
}

fn target_key(app: &App, target: InspectorTarget) -> Option<PathBufLike> {
    match target {
        InspectorTarget::Queue => app
            .queue
            .selected()
            .and_then(|id| app.queue.entries().iter().find(|e| e.id == id))
            .map(|e| e.path.clone()),
        InspectorTarget::Files => selected_files_entry(app).map(|e| e.path),
        InspectorTarget::Playlists => app
            .playlists
            .selected
            .as_ref()
            .map(|name| std::path::PathBuf::from(format!("playlist:{name}"))),
    }
}

type PathBufLike = std::path::PathBuf;

fn target_badge(app: &App, target: InspectorTarget) -> Option<String> {
    let path = match target {
        InspectorTarget::Queue => app
            .queue
            .selected()
            .and_then(|id| app.queue.entries().iter().find(|e| e.id == id))
            .map(|e| e.path.clone()),
        InspectorTarget::Files => selected_files_entry(app)
            .filter(|e| !e.directory && !e.parent)
            .map(|e| e.path),
        InspectorTarget::Playlists => return Some("[PLS]".to_owned()),
    }?;
    let ext = format_ext(&path);
    (!ext.is_empty() && ext != "FILE").then(|| format!("[{ext}]"))
}

struct SelectedFile {
    path: std::path::PathBuf,
    name: String,
    directory: bool,
    parent: bool,
    size: Option<u64>,
}

fn selected_files_entry(app: &App) -> Option<SelectedFile> {
    if app.library_mode {
        let entry = app.library.selected_entry()?;
        let name = entry
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| entry.title.clone());
        return Some(SelectedFile {
            path: entry.path.clone(),
            name,
            directory: false,
            parent: false,
            size: Some(entry.size),
        });
    }
    let entry = app.browser.as_ref()?.selected()?;
    Some(SelectedFile {
        path: entry.path.clone(),
        name: entry.name.clone(),
        directory: entry.directory,
        parent: entry.parent,
        size: entry.size,
    })
}

fn kv_line(
    app: &App,
    label: &str,
    value: &str,
    val_color: Color,
    max_width: usize,
) -> Line<'static> {
    let prefix = format!("{label}: ");
    let pw = display_width(&prefix);
    let clipped = clip_ellipsis(value, max_width.saturating_sub(pw), app.ascii_mode).into_owned();
    Line::from(vec![
        Span::styled(prefix, Style::default().fg(ink(app, MUTED))),
        Span::styled(clipped, Style::default().fg(ink(app, val_color))),
    ])
}

fn title_line(app: &App, text: &str, color: Color, max_width: usize) -> Line<'static> {
    let clipped = clip_ellipsis(text, max_width, app.ascii_mode).into_owned();
    Line::from(Span::styled(
        clipped,
        Style::default()
            .fg(ink(app, color))
            .add_modifier(Modifier::BOLD),
    ))
}

fn section_line(app: &App, label: &str, max_width: usize) -> Line<'static> {
    let text = if app.ascii_mode {
        format!("-- {label} --")
    } else {
        format!("── {label} ──")
    };
    let clipped = clip_ellipsis(&text, max_width, app.ascii_mode).into_owned();
    Line::from(Span::styled(
        clipped,
        Style::default()
            .fg(ink(app, DIVIDER))
            .add_modifier(Modifier::BOLD),
    ))
}

fn blank_line() -> Line<'static> {
    Line::from(Span::raw(""))
}

fn queue_lines(app: &App, width: usize, compact: bool) -> Vec<Line<'static>> {
    let Some(sel_id) = app.queue.selected() else {
        return vec![Line::from(Span::styled(
            "No track selected",
            Style::default().fg(ink(app, MUTED)),
        ))];
    };
    let Some((idx, entry)) = app
        .queue
        .entries()
        .iter()
        .enumerate()
        .find(|(_, e)| e.id == sel_id)
    else {
        return vec![Line::from(Span::styled(
            "No track selected",
            Style::default().fg(ink(app, MUTED)),
        ))];
    };

    let snapshot = app.controller.as_ref().map(|c| c.current());
    let is_current = app.queue.current() == Some(entry.id);
    let paused = is_current
        && snapshot
            .as_ref()
            .is_some_and(|s| matches!(s.state, State::Paused));
    let playing = is_current
        && snapshot
            .as_ref()
            .is_some_and(|s| matches!(s.state, State::Playing | State::Loading | State::Seeking));

    let status: Option<(String, Color)> = match &entry.availability {
        Availability::Unavailable(reason) => Some((format!("! {}", safe_text(reason)), WARNING)),
        Availability::Available if playing => Some((
            if app.ascii_mode {
                "* Playing".to_owned()
            } else {
                "▸ Playing".to_owned()
            },
            PLAYING,
        )),
        Availability::Available if paused => Some((
            if app.ascii_mode {
                "= Paused".to_owned()
            } else {
                "‖ Paused".to_owned()
            },
            WARNING,
        )),
        Availability::Available => None,
    };

    let cached = app.file_info_cache.get(&entry.path);
    let cached_dur = cached.and_then(|res| match res {
        Ok(InspectedFileInfo::Tracker {
            duration_seconds, ..
        }) => *duration_seconds,
        Ok(InspectedFileInfo::Midi {
            duration_seconds, ..
        }) => Some(*duration_seconds),
        Ok(InspectedFileInfo::Chip { metadata, .. }) => metadata.duration_seconds,
        Err(_) => None,
    });
    let dur = entry
        .duration
        .or_else(|| {
            is_current
                .then(|| {
                    snapshot
                        .as_ref()
                        .and_then(|s| s.duration)
                        .map(crate::secs_to_duration)
                })
                .flatten()
        })
        .or_else(|| {
            cached_dur
                .filter(|d| d.is_finite() && *d > 0.0)
                .map(crate::secs_to_duration)
        });
    let dur_str = dur.map(format_mmss);
    let fmt = format_ext(&entry.path);
    let total = app.queue.entries().len();

    if compact {
        let mut meta_spans = vec![
            Span::styled(
                format!("#{}/{total}  ", idx + 1),
                Style::default().fg(ink(app, INFO)),
            ),
            Span::styled(
                match &dur_str {
                    Some(d) => format!("{fmt}  {d}  "),
                    None => format!("{fmt}  "),
                },
                Style::default().fg(ink(app, TEXT)),
            ),
        ];
        if let Some((status_label, status_color)) = &status {
            meta_spans.push(Span::styled(
                clip_ellipsis(status_label, width.saturating_sub(18), app.ascii_mode).into_owned(),
                Style::default().fg(ink(app, *status_color)),
            ));
        }
        let mut lines = vec![
            title_line(app, &safe_text(&entry.title), FOCUS, width),
            Line::from(meta_spans),
        ];
        append_compact_summary(app, &entry.path, snapshot.as_ref(), width, &mut lines);
        let folder = short_parent_dir(&entry.path);
        if !folder.is_empty() && lines.len() < 4 {
            lines.push(kv_line(app, "Folder", &folder, MUTED, width));
        }
        return lines;
    }

    let mut lines = vec![title_line(app, &safe_text(&entry.title), FOCUS, width)];
    let file_name = entry
        .path
        .file_name()
        .map(|n| safe_text(&n.to_string_lossy()).into_owned())
        .unwrap_or_default();
    if !file_name.is_empty() && file_name != safe_text(&entry.title) {
        lines.push(Line::from(Span::styled(
            clip_ellipsis(&file_name, width, app.ascii_mode).into_owned(),
            Style::default().fg(ink(app, MUTED)),
        )));
    }

    let mut summary_spans = vec![
        Span::styled(
            format!("#{} of {total}", idx + 1),
            Style::default().fg(ink(app, INFO)),
        ),
        Span::styled(format!("  {fmt}"), Style::default().fg(ink(app, TEXT))),
    ];
    if let Some(d) = &dur_str {
        summary_spans.push(Span::styled(
            format!("  {d}"),
            Style::default().fg(ink(app, TEXT)),
        ));
    }
    if let Some((status_label, status_color)) = &status {
        summary_spans.push(Span::styled(
            format!("  {status_label}"),
            Style::default().fg(ink(app, *status_color)),
        ));
    }
    lines.push(Line::from(summary_spans));

    append_track_details(
        app,
        &entry.path,
        snapshot.as_ref(),
        dur,
        None,
        width,
        &mut lines,
    );
    lines
}

fn files_lines(app: &App, width: usize, compact: bool) -> Vec<Line<'static>> {
    let Some(entry) = selected_files_entry(app) else {
        return vec![Line::from(Span::styled(
            "No file selected",
            Style::default().fg(ink(app, MUTED)),
        ))];
    };

    if entry.parent {
        return vec![
            title_line(app, "../", FOCUS, width),
            kv_line(
                app,
                "Path",
                &safe_text(&entry.path.to_string_lossy()),
                MUTED,
                width,
            ),
        ];
    }

    if entry.directory {
        let dir_title = format!("{}/", safe_text(&entry.name));
        return vec![
            title_line(app, &dir_title, FOCUS, width),
            kv_line(app, "Type", "Directory", MUTED, width),
            kv_line(
                app,
                "Path",
                &safe_text(&entry.path.to_string_lossy()),
                MUTED,
                width,
            ),
        ];
    }

    let snapshot = app.controller.as_ref().map(|c| c.current());
    let is_playing = snapshot.as_ref().is_some_and(|s| {
        matches!(s.state, State::Playing | State::Paused | State::Loading | State::Seeking)
            && matches!(&s.track, Some(Track::Tracker { path: p, .. } | Track::Midi { path: p, .. } | Track::Chip { path: p, .. }) if p == &entry.path)
    });
    let in_queue = app.queue.contains_path(&entry.path);
    let status: Option<(&str, Color)> = if is_playing {
        let paused = snapshot
            .as_ref()
            .is_some_and(|s| matches!(s.state, State::Paused));
        if paused {
            Some((
                if app.ascii_mode {
                    "= Paused"
                } else {
                    "‖ Paused"
                },
                WARNING,
            ))
        } else {
            Some((
                if app.ascii_mode {
                    "* Playing"
                } else {
                    "▸ Playing"
                },
                PLAYING,
            ))
        }
    } else if in_queue {
        Some((
            if app.ascii_mode {
                "+ In queue"
            } else {
                "✓ In queue"
            },
            PLAYING,
        ))
    } else {
        None
    };

    let fmt = format_ext(&entry.path);
    let size_str = entry.size.map(format_bytes);

    if compact {
        let mut meta_spans = vec![Span::styled(
            match &size_str {
                Some(sz) => format!("{fmt}  {sz}  "),
                None => format!("{fmt}  "),
            },
            Style::default().fg(ink(app, TEXT)),
        )];
        if let Some((status_label, status_color)) = status {
            meta_spans.push(Span::styled(
                status_label,
                Style::default().fg(ink(app, status_color)),
            ));
        }
        let mut lines = vec![
            title_line(app, &safe_text(&entry.name), FOCUS, width),
            Line::from(meta_spans),
        ];
        append_compact_summary(app, &entry.path, snapshot.as_ref(), width, &mut lines);
        let folder = short_parent_dir(&entry.path);
        if !folder.is_empty() && lines.len() < 4 {
            lines.push(kv_line(app, "Folder", &folder, MUTED, width));
        }
        return lines;
    }

    let mut lines = vec![title_line(app, &safe_text(&entry.name), FOCUS, width)];
    let mut summary_spans = vec![Span::styled(fmt, Style::default().fg(ink(app, INFO)))];
    if let Some(sz) = &size_str {
        summary_spans.push(Span::styled(
            format!("  {sz}"),
            Style::default().fg(ink(app, TEXT)),
        ));
    }
    if let Some((status_label, status_color)) = status {
        summary_spans.push(Span::styled(
            format!("  {status_label}"),
            Style::default().fg(ink(app, status_color)),
        ));
    }
    lines.push(Line::from(summary_spans));

    append_track_details(
        app,
        &entry.path,
        snapshot.as_ref(),
        None,
        entry.size,
        width,
        &mut lines,
    );
    lines
}

type ResolvedTrackInfo<'a> = (
    Option<crate::audio::ActiveEngine>,
    Option<&'a TrackerMetadata>,
    Option<f64>,
    Option<&'a InspectedFileInfo>,
    Option<&'a str>,
);

fn resolve_tracker_and_midi<'a>(
    app: &'a App,
    path: &Path,
    snapshot: Option<&'a crate::audio::Snapshot>,
) -> ResolvedTrackInfo<'a> {
    let loaded = snapshot.filter(|s| {
        !matches!(s.state, State::Loading | State::Seeking)
            && matches!(&s.track, Some(Track::Tracker { path: p, .. } | Track::Midi { path: p, .. } | Track::Chip { path: p, .. }) if p == path)
    });
    if let Some(snap) = loaded
        && let Some(meta) = snap.metadata.as_ref()
    {
        return (
            snap.active_engine,
            Some(meta),
            snap.duration.or(meta.extra.duration_seconds),
            None,
            None,
        );
    }
    match app.file_info_cache.get(path) {
        Some(Ok(InspectedFileInfo::Tracker {
            metadata,
            duration_seconds,
            ..
        })) => (
            loaded.and_then(|s| s.active_engine),
            Some(metadata),
            duration_seconds.or(metadata.extra.duration_seconds),
            None,
            None,
        ),
        Some(Ok(info @ (InspectedFileInfo::Midi { .. } | InspectedFileInfo::Chip { .. }))) => (
            loaded.and_then(|s| s.active_engine),
            None,
            None,
            Some(info),
            None,
        ),
        Some(Err(err)) => (
            loaded.and_then(|s| s.active_engine),
            None,
            None,
            None,
            Some(err.as_str()),
        ),
        None => (loaded.and_then(|s| s.active_engine), None, None, None, None),
    }
}

fn append_compact_summary(
    app: &App,
    path: &Path,
    snapshot: Option<&crate::audio::Snapshot>,
    width: usize,
    lines: &mut Vec<Line<'static>>,
) {
    let (_, tracker_meta, dur_secs, midi_info, _) = resolve_tracker_and_midi(app, path, snapshot);
    if let Some(meta) = tracker_meta {
        let mut parts = vec![format!(
            "{}ch  {}ord  {}pat",
            meta.channels, meta.orders, meta.patterns
        )];
        if let (Some(spd), Some(bpm)) = (meta.extra.initial_speed, meta.extra.initial_tempo) {
            parts.push(format!("{bpm}bpm/{spd}"));
        }
        if !meta.extra.tracker.is_empty() {
            parts.push(safe_text(&meta.extra.tracker).into_owned());
        } else if let Some(d) = dur_secs.filter(|d| d.is_finite() && *d > 0.0) {
            parts.push(format_mmss(crate::secs_to_duration(d)));
        }
        lines.push(Line::from(Span::styled(
            clip_ellipsis(&parts.join("  "), width, app.ascii_mode).into_owned(),
            Style::default().fg(ink(app, INFO)),
        )));
    } else if let Some(InspectedFileInfo::Midi {
        format,
        tracks,
        ppqn,
        duration_seconds,
        ..
    }) = midi_info
    {
        let text = format!(
            "SMF{format}  {tracks}trk  {ppqn}ppqn  {}",
            format_mmss(crate::secs_to_duration(*duration_seconds))
        );
        lines.push(Line::from(Span::styled(
            clip_ellipsis(&text, width, app.ascii_mode).into_owned(),
            Style::default().fg(ink(app, INFO)),
        )));
    } else if let Some(InspectedFileInfo::Chip { metadata: meta, .. }) = midi_info {
        let text = format!(
            "{}  {}v  {}sub",
            safe_text(&meta.chip_name),
            meta.voice_count,
            meta.subsongs.len()
        );
        lines.push(Line::from(Span::styled(
            clip_ellipsis(&text, width, app.ascii_mode).into_owned(),
            Style::default().fg(ink(app, INFO)),
        )));
    }
}

fn append_track_details(
    app: &App,
    path: &Path,
    snapshot: Option<&crate::audio::Snapshot>,
    known_dur: Option<Duration>,
    size_bytes: Option<u64>,
    width: usize,
    lines: &mut Vec<Line<'static>>,
) {
    let (engine, tracker_meta, probed_dur, midi_info, probe_err) =
        resolve_tracker_and_midi(app, path, snapshot);

    lines.push(blank_line());
    lines.push(section_line(app, "Overview", width));

    if let Some(meta) = tracker_meta {
        if !meta.title.is_empty() {
            lines.push(kv_line(app, "Title", &safe_text(&meta.title), TEXT, width));
        }
        if !meta.format.is_empty() {
            lines.push(kv_line(
                app,
                "Format",
                &safe_text(&meta.format),
                INFO,
                width,
            ));
        }
        if let Some(eng) = engine {
            lines.push(kv_line(app, "Engine", eng.label(), INFO, width));
        } else {
            lines.push(kv_line(app, "Decoder", meta.engine.label(), MUTED, width));
        }
        let dur = known_dur.or_else(|| {
            probed_dur
                .filter(|d| d.is_finite() && *d > 0.0)
                .map(crate::secs_to_duration)
        });
        if let Some(d) = dur {
            lines.push(kv_line(app, "Duration", &format_mmss(d), TEXT, width));
        }
        if let Some(sz) = size_bytes {
            lines.push(kv_line(app, "File Size", &format_bytes(sz), MUTED, width));
        }
        if !meta.extra.tracker.is_empty() {
            lines.push(kv_line(
                app,
                "Tracker",
                &safe_text(&meta.extra.tracker),
                TEXT,
                width,
            ));
        }
        if !meta.extra.artist.is_empty() {
            lines.push(kv_line(
                app,
                "Artist",
                &safe_text(&meta.extra.artist),
                TEXT,
                width,
            ));
        }
        if !meta.extra.date.is_empty() {
            lines.push(kv_line(
                app,
                "Date",
                &safe_text(&meta.extra.date),
                MUTED,
                width,
            ));
        }
        if !meta.extra.container.is_empty() {
            lines.push(kv_line(
                app,
                "Container",
                &safe_text(&meta.extra.container),
                MUTED,
                width,
            ));
        }
        if !meta.extra.original_format.is_empty() {
            lines.push(kv_line(
                app,
                "Original",
                &safe_text(&meta.extra.original_format),
                MUTED,
                width,
            ));
        }
        let folder = short_parent_dir(path);
        if !folder.is_empty() {
            lines.push(kv_line(app, "Folder", &folder, MUTED, width));
        }

        lines.push(blank_line());
        lines.push(section_line(app, "Structure", width));
        lines.push(kv_line(
            app,
            "Layout",
            &format!(
                "{} ch  {} ord  {} pat",
                meta.channels, meta.orders, meta.patterns
            ),
            INFO,
            width,
        ));
        let mut counts = format!("{} samples", meta.samples.len());
        if !meta.instruments.is_empty() {
            counts.push_str(&format!("  {} instruments", meta.instruments.len()));
        }
        if meta.subsongs.len() > 1 {
            counts.push_str(&format!("  {} subsongs", meta.subsongs.len()));
        }
        lines.push(kv_line(app, "Assets", &counts, TEXT, width));

        if meta.extra.initial_speed.is_some() || meta.extra.initial_tempo.is_some() {
            let mut timing = Vec::new();
            if let Some(spd) = meta.extra.initial_speed {
                timing.push(format!("Speed {spd}"));
            }
            if let Some(bpm) = meta.extra.initial_tempo {
                timing.push(format!("{bpm} BPM"));
            }
            lines.push(kv_line(app, "Initial", &timing.join("  "), TEXT, width));
        }
        if meta.extra.global_volume.is_some()
            || meta.extra.mix_volume.is_some()
            || meta.extra.pan_separation.is_some()
        {
            let mut mix = Vec::new();
            if let Some(gv) = meta.extra.global_volume {
                mix.push(format!("GV {gv}"));
            }
            if let Some(mv) = meta.extra.mix_volume {
                mix.push(format!("MV {mv}"));
            }
            if let Some(ps) = meta.extra.pan_separation {
                mix.push(format!("PanSep {ps}"));
            }
            lines.push(kv_line(app, "Mixing", &mix.join("  "), MUTED, width));
        }

        if let Some(pos) = snapshot
            .filter(|s| matches!(&s.track, Some(Track::Tracker { path: p, .. }) if p == path))
            .and_then(|s| s.tracker_position)
        {
            lines.push(kv_line(
                app,
                "Playback",
                &format!(
                    "Ord {}  Pat {}  Row {:02}  {}/{}",
                    pos.order, pos.pattern, pos.row, pos.speed, pos.tempo
                ),
                PLAYING,
                width,
            ));
        }

        if !meta.extra.format_specific.is_empty() {
            lines.push(blank_line());
            let fmt_label = if meta.extra.format_short.is_empty() {
                "Format Details".to_owned()
            } else {
                format!("{} Details", meta.extra.format_short)
            };
            lines.push(section_line(app, &fmt_label, width));
            for (k, v) in &meta.extra.format_specific {
                lines.push(kv_line(app, k, &safe_text(v), TEXT, width));
            }
        }

        if !meta.extra.warnings.is_empty() {
            lines.push(blank_line());
            lines.push(section_line(app, "Warnings", width));
            for w in meta.extra.warnings.lines() {
                let w = w.trim();
                if !w.is_empty() {
                    lines.push(Line::from(Span::styled(
                        crate::ui::text::safe_clip_ellipsis(w, width, app.ascii_mode).into_owned(),
                        Style::default().fg(ink(app, WARNING)),
                    )));
                }
            }
        }

        if !meta.extra.message.is_empty() {
            lines.push(blank_line());
            lines.push(section_line(app, "Song Message", width));
            for msg_line in meta.extra.message.lines().take(64) {
                let clean = safe_text(msg_line);
                if clean.is_empty() {
                    lines.push(blank_line());
                } else {
                    lines.push(Line::from(Span::styled(
                        clip_ellipsis(&clean, width, app.ascii_mode).into_owned(),
                        Style::default().fg(ink(app, TEXT)),
                    )));
                }
            }
        }

        if meta.subsongs.len() > 1 {
            lines.push(blank_line());
            lines.push(section_line(
                app,
                &format!("Subsongs ({})", meta.subsongs.len()),
                width,
            ));
            for (i, sub) in meta.subsongs.iter().enumerate() {
                let label = if sub.trim().is_empty() {
                    format!("Subsong {}", i + 1)
                } else {
                    safe_text(sub).into_owned()
                };
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{:02} ", i + 1),
                        Style::default().fg(ink(app, INFO)),
                    ),
                    Span::styled(
                        clip_ellipsis(&label, width.saturating_sub(3), app.ascii_mode).into_owned(),
                        Style::default().fg(ink(app, TEXT)),
                    ),
                ]));
            }
        }

        if !meta.instruments.is_empty() {
            lines.push(blank_line());
            lines.push(section_line(
                app,
                &format!("Instruments ({})", meta.instruments.len()),
                width,
            ));
            for (i, ins) in meta.instruments.iter().enumerate() {
                let clean = safe_text(ins);
                let display = if clean.trim().is_empty() {
                    String::new()
                } else {
                    clean.into_owned()
                };
                let color = if ins.trim().is_empty() { MUTED } else { TEXT };
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{:02} ", i + 1),
                        Style::default().fg(ink(app, INFO)),
                    ),
                    Span::styled(
                        clip_ellipsis(&display, width.saturating_sub(3), app.ascii_mode)
                            .into_owned(),
                        Style::default().fg(ink(app, color)),
                    ),
                ]));
            }
        }

        if !meta.samples.is_empty() || !meta.extra.sample_details.is_empty() {
            let count = meta.samples.len().max(meta.extra.sample_details.len());
            lines.push(blank_line());
            let art_tag = if app.info_sample_art {
                " [a] Art: ON"
            } else {
                " [a] Art: OFF"
            };
            lines.push(section_line(
                app,
                &format!("Samples ({count}){art_tag}"),
                width,
            ));
            for i in 0..count {
                let name = meta
                    .samples
                    .get(i)
                    .filter(|s| !s.trim().is_empty())
                    .or_else(|| meta.extra.sample_details.get(i).map(|d| &d.name))
                    .map(|s| safe_text(s))
                    .unwrap_or_default();
                if app.info_sample_art {
                    let raw_line = name.as_ref();
                    let color = if raw_line.trim().is_empty() {
                        MUTED
                    } else {
                        TEXT
                    };
                    lines.push(Line::from(Span::styled(
                        clip_ellipsis(raw_line, width, app.ascii_mode).into_owned(),
                        Style::default().fg(ink(app, color)),
                    )));
                    continue;
                }
                let detail = meta.extra.sample_details.get(i);
                let suffix = detail.map(format_sample_suffix).unwrap_or_default();
                let is_empty_slot = name.trim().is_empty() && suffix.is_empty();
                let text = if name.trim().is_empty() {
                    if suffix.is_empty() {
                        String::new()
                    } else {
                        format!("(unnamed){suffix}")
                    }
                } else {
                    format!("{name}{suffix}")
                };
                lines.push(Line::from(vec![
                    Span::styled(
                        format!("{:02} ", i + 1),
                        Style::default().fg(ink(app, INFO)),
                    ),
                    Span::styled(
                        clip_ellipsis(&text, width.saturating_sub(3), app.ascii_mode).into_owned(),
                        Style::default().fg(ink(app, if is_empty_slot { MUTED } else { TEXT })),
                    ),
                ]));
            }
        }
        return;
    }

    if crate::library::import::is_chip_extension(path) {
        if let Some(InspectedFileInfo::Chip {
            metadata: meta,
            stil,
            buglist,
            nfo,
        }) = midi_info
        {
            lines.push(kv_line(
                app,
                "Chip",
                &safe_text(&meta.chip_name),
                INFO,
                width,
            ));
            lines.push(kv_line(
                app,
                "Format",
                &safe_text(&meta.format),
                INFO,
                width,
            ));
            if let Some(eng) = engine {
                lines.push(kv_line(app, "Engine", eng.label(), INFO, width));
            }
            if !meta.author.is_empty() {
                lines.push(kv_line(
                    app,
                    "Author",
                    &safe_text(&meta.author),
                    TEXT,
                    width,
                ));
            }
            if !meta.copyright.is_empty() {
                lines.push(kv_line(
                    app,
                    "Copyright",
                    &safe_text(&meta.copyright),
                    MUTED,
                    width,
                ));
            }
            lines.push(kv_line(
                app,
                "Voices",
                &meta.voice_count.to_string(),
                TEXT,
                width,
            ));
            lines.push(kv_line(
                app,
                "Subsongs",
                &meta.subsongs.len().to_string(),
                TEXT,
                width,
            ));
            if let Some(d) = meta.duration_seconds.filter(|d| d.is_finite() && *d > 0.0) {
                lines.push(kv_line(
                    app,
                    "Duration",
                    &format_mmss(crate::secs_to_duration(d)),
                    TEXT,
                    width,
                ));
            }
            if let Some(stil) = stil {
                lines.push(blank_line());
                lines.push(section_line(app, "HVSC STIL.txt", width));
                for raw in stil.lines().take(32) {
                    lines.push(Line::from(Span::styled(
                        clip_ellipsis(&safe_text(raw), width, app.ascii_mode).into_owned(),
                        Style::default().fg(ink(app, TEXT)),
                    )));
                }
            }
            if let Some(buglist) = buglist {
                lines.push(blank_line());
                lines.push(section_line(app, "HVSC BUGlist.txt", width));
                for raw in buglist.lines().take(32) {
                    lines.push(Line::from(Span::styled(
                        clip_ellipsis(&safe_text(raw), width, app.ascii_mode).into_owned(),
                        Style::default().fg(ink(app, TEXT)),
                    )));
                }
            }
            if let Some((nfo_name, nfo_text)) = nfo {
                push_nfo_section(app, lines, nfo_name, nfo_text, width);
            }
        }
        return;
    }

    if crate::library::import::is_midi_extension(path) {
        lines.push(kv_line(app, "Format", "Standard MIDI File", INFO, width));
        if let Some(eng) = engine {
            lines.push(kv_line(app, "Engine", eng.label(), INFO, width));
        }
        if let Some(sz) = size_bytes {
            lines.push(kv_line(app, "File Size", &format_bytes(sz), MUTED, width));
        }
        let folder = short_parent_dir(path);
        if !folder.is_empty() {
            lines.push(kv_line(app, "Folder", &folder, MUTED, width));
        }

        lines.push(blank_line());
        lines.push(section_line(app, "MIDI Details", width));
        if let Some(InspectedFileInfo::Midi {
            format,
            tracks,
            ppqn,
            duration_seconds,
            events,
            channels,
            ..
        }) = midi_info
        {
            lines.push(kv_line(
                app,
                "SMF Type",
                &format!("Format {format}"),
                TEXT,
                width,
            ));
            lines.push(kv_line(
                app,
                "Tracks",
                &format!("{tracks}  ({ppqn} PPQN)"),
                TEXT,
                width,
            ));
            lines.push(kv_line(
                app,
                "Duration",
                &format_mmss(crate::secs_to_duration(*duration_seconds)),
                TEXT,
                width,
            ));
            lines.push(kv_line(app, "Events", &events.to_string(), MUTED, width));
            if !channels.is_empty() {
                let ch_list: Vec<String> = channels.iter().map(u8::to_string).collect();
                lines.push(kv_line(app, "Channels", &ch_list.join(", "), INFO, width));
            }
        } else if app.timeline.target.as_ref().is_some_and(|(p, _)| p == path) {
            if let Some(notes) = &app.timeline.notes {
                lines.push(kv_line(
                    app,
                    "Notes",
                    &format!("{} ({:.1}s)", notes.notes().len(), notes.duration_seconds()),
                    INFO,
                    width,
                ));
            }
        } else if let Some(err) = probe_err {
            lines.push(kv_line(app, "Error", &safe_text(err), ERROR, width));
        } else {
            lines.push(Line::from(Span::styled(
                "Reading MIDI metadata...",
                Style::default().fg(ink(app, MUTED)),
            )));
        }

        let resolved_midi =
            crate::audio::registry::resolve_midi_engine(app.midi_engine, app.bank.is_some());
        match resolved_midi {
            Ok(crate::audio::MidiBackendId::YmfMidi) => {
                let bank_name = crate::audio::registry::opl_bank_name(app.opl_bank).map_or_else(
                    || format!("Bank {}", app.opl_bank),
                    |n| format!("{}: {n}", app.opl_bank),
                );
                lines.push(kv_line(
                    app,
                    "MIDI Engine",
                    "ymfmidi (OPL3)",
                    PLAYING,
                    width,
                ));
                lines.push(kv_line(app, "OPL3 Bank", &bank_name, MUTED, width));
            }
            Ok(crate::audio::MidiBackendId::SoundFont) => {
                let sf2 = app.bank.as_deref().and_then(|p| p.file_name()).map_or_else(
                    || "None".to_owned(),
                    |n| safe_text(&n.to_string_lossy()).into_owned(),
                );
                let sf2_color = if app.bank.is_some() { PLAYING } else { WARNING };
                lines.push(kv_line(app, "SF2 Bank", &sf2, sf2_color, width));
            }
            Ok(crate::audio::MidiBackendId::Hardware) => {
                let port = app.midi_out_port.as_deref().map_or_else(
                    || "First Available".to_owned(),
                    |p| safe_text(p).into_owned(),
                );
                lines.push(kv_line(
                    app,
                    "MIDI Engine",
                    "Hardware MIDI Out",
                    PLAYING,
                    width,
                ));
                lines.push(kv_line(app, "MIDI Out", &port, MUTED, width));
            }
            Err(err) => {
                lines.push(kv_line(
                    app,
                    "MIDI Engine",
                    &safe_text(&err.to_string()),
                    ERROR,
                    width,
                ));
            }
        }
        if app.timeline.target.as_ref().is_some_and(|(p, _)| p == path)
            && let Some(notes) = &app.timeline.notes
        {
            let tracks = notes.track_names();
            if !tracks.is_empty() {
                lines.push(blank_line());
                lines.push(section_line(
                    app,
                    &format!("SMF Track Roster ({})", tracks.len()),
                    width,
                ));
                for (t_idx, name) in tracks.iter().take(24) {
                    lines.push(kv_line(
                        app,
                        &format!("T{:02}", t_idx),
                        &safe_text(name),
                        TEXT,
                        width,
                    ));
                }
            }
            let lyrics = notes.lyrics();
            if !lyrics.is_empty() {
                lines.push(blank_line());
                lines.push(section_line(
                    app,
                    &format!("Karaoke Lyrics ({})", lyrics.len()),
                    width,
                ));
                let pos = snapshot.map_or(0.0, |s| s.seconds);
                let cur_idx = lyrics
                    .partition_point(|l| l.seconds <= pos)
                    .saturating_sub(1);
                let start = cur_idx.saturating_sub(3);
                let end = (start + 12).min(lyrics.len());
                for (i, item) in lyrics.iter().enumerate().take(end).skip(start) {
                    let active = i == cur_idx && pos >= item.seconds;
                    let prefix = if active { "> " } else { "  " };
                    let ts = format_mmss(crate::secs_to_duration(item.seconds));
                    let row = format!("{prefix}{ts} {}", safe_text(&item.text));
                    lines.push(Line::from(Span::styled(
                        clip_ellipsis(&row, width, app.ascii_mode).into_owned(),
                        Style::default().fg(ink(app, if active { PLAYING } else { MUTED })),
                    )));
                }
            }
        }
        return;
    }

    let folder = short_parent_dir(path);
    if !folder.is_empty() {
        lines.push(kv_line(app, "Folder", &folder, MUTED, width));
    }
    if let Some(err) = probe_err {
        lines.push(kv_line(app, "Error", &safe_text(err), ERROR, width));
    } else if app
        .file_info_pending
        .as_ref()
        .is_some_and(|(_, p)| p == path)
    {
        lines.push(Line::from(Span::styled(
            "Reading tracker metadata...",
            Style::default().fg(ink(app, MUTED)),
        )));
    }
    if let Some(Ok(info)) = app.file_info_cache.get(path)
        && let Some((nfo_name, nfo_text)) = info.nfo()
    {
        push_nfo_section(app, lines, nfo_name, nfo_text, width);
    }
}

fn push_nfo_section(
    app: &App,
    lines: &mut Vec<Line<'static>>,
    nfo_name: &str,
    nfo_text: &str,
    width: usize,
) {
    lines.push(blank_line());
    lines.push(section_line(
        app,
        &format!("Release Info ({})", safe_text(nfo_name)),
        width,
    ));
    for raw in nfo_text.lines().take(64) {
        lines.push(Line::from(Span::styled(
            clip_ellipsis(&safe_text(raw), width, app.ascii_mode).into_owned(),
            Style::default().fg(ink(app, TEXT)),
        )));
    }
}

fn format_sample_suffix(detail: &SampleDetail) -> String {
    let mut tags = Vec::new();
    if let Some(len) = detail.length_bytes.filter(|&l| l > 0) {
        tags.push(format_bytes(u64::from(len)));
    }
    if let Some(bits) = detail.bits
        && detail.length_bytes.unwrap_or(0) > 0
    {
        tags.push(format!("{bits}b"));
    }
    if detail.channels == Some(2) {
        tags.push("ST".to_owned());
    }
    if detail.compressed {
        tags.push("cmp".to_owned());
    }
    if detail.sustain_loop {
        tags.push("SL".to_owned());
    } else if detail.looped {
        tags.push("L".to_owned());
    }
    if tags.is_empty() {
        String::new()
    } else {
        format!(" [{}]", tags.join(" "))
    }
}

fn playlists_lines(
    app: &App,
    width: usize,
    max_height: usize,
    compact: bool,
) -> Vec<Line<'static>> {
    let selected = app.playlists.selected.as_deref();
    let Some(entry) = selected
        .and_then(|sel| app.playlists.filtered_entries().find(|e| e.name == sel))
        .or_else(|| app.playlists.filtered_entries().next())
    else {
        return vec![Line::from(Span::styled(
            "No playlist selected",
            Style::default().fg(ink(app, MUTED)),
        ))];
    };

    let is_active = app.playlists.active.as_deref() == Some(entry.name.as_str());
    let status: Option<(&str, Color)> = if entry.error.is_some() {
        Some(("! Corrupt", ERROR))
    } else if is_active {
        Some((
            if app.ascii_mode {
                "* Loaded"
            } else {
                "▸ Loaded"
            },
            PLAYING,
        ))
    } else {
        None
    };

    let tracks_str = entry
        .tracks
        .map(|n| format!("{n} track{}", if n == 1 { "" } else { "s" }));
    let dur_str = entry.duration.map(format_total_duration);
    let summary = match (&tracks_str, &dur_str) {
        (Some(t), Some(d)) => Some(format!("{t}  ({d})")),
        (Some(t), None) => Some(t.clone()),
        (None, Some(d)) => Some(d.clone()),
        (None, None) => None,
    };

    if compact {
        let mut meta_spans = Vec::new();
        if let Some(s) = &summary {
            meta_spans.push(Span::styled(
                format!("{s}  "),
                Style::default().fg(ink(app, TEXT)),
            ));
        }
        if let Some((status_label, status_color)) = status {
            meta_spans.push(Span::styled(
                status_label,
                Style::default().fg(ink(app, status_color)),
            ));
        }
        let mut lines = vec![title_line(app, &safe_text(&entry.name), FOCUS, width)];
        if !meta_spans.is_empty() {
            lines.push(Line::from(meta_spans));
        }
        if let Some(err) = &entry.error {
            lines.push(kv_line(app, "Error", &safe_text(err), ERROR, width));
        } else if !entry.preview.is_empty() {
            let joined = entry
                .preview
                .iter()
                .take(4)
                .map(|t| safe_text(t))
                .collect::<Vec<_>>()
                .join(", ");
            lines.push(kv_line(app, "Tracks", &joined, MUTED, width));
        }
        return lines;
    }

    let mut lines = vec![title_line(app, &safe_text(&entry.name), FOCUS, width)];
    if let Some((status_label, status_color)) = status {
        lines.push(kv_line(app, "Status", status_label, status_color, width));
    }
    if entry.error.is_none()
        && let Some(s) = &summary
    {
        lines.push(kv_line(app, "Summary", s, TEXT, width));
    }
    if let Some(err) = &entry.error {
        lines.push(kv_line(app, "Error", &safe_text(err), ERROR, width));
        return lines;
    }
    if entry.preview.is_empty() {
        lines.push(Line::from(Span::styled(
            "Empty playlist",
            Style::default().fg(ink(app, MUTED)),
        )));
        return lines;
    }

    lines.push(blank_line());
    lines.push(section_line(app, "Tracks", width));
    let total_tracks = entry.tracks.unwrap_or(entry.preview.len());
    for (idx, title) in entry.preview.iter().enumerate() {
        let row_text = format!("{:02} {}", idx + 1, safe_text(title));
        lines.push(Line::from(Span::styled(
            clip_ellipsis(&row_text, width, app.ascii_mode).into_owned(),
            Style::default().fg(ink(app, TEXT)),
        )));
    }
    let remaining = total_tracks.saturating_sub(entry.preview.len());
    if remaining > 0 {
        lines.push(Line::from(Span::styled(
            format!("+{remaining} more"),
            Style::default().fg(ink(app, INFO)),
        )));
    }
    let _ = max_height;
    lines
}
