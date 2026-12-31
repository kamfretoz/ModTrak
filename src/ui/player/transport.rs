use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Borders, Paragraph},
};

use crate::ui::{
    DIVIDER, ERROR, FOCUS, INFO, MUTED, PLAYING, TEXT, WARNING,
    chrome::{HintsSpec, render_border_hints},
    clip_ellipsis, display_width, ink, rounded_block,
    text::format_total_duration,
};
use crate::{
    analysis::{amplitude_to_db, analyzer::Levels},
    app::App,
    audio::{Snapshot, State},
    persistence::UiDensity,
    queue::Repeat,
    ui::player::Transport,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum TransportState {
    Playing,
    Paused,
    Stopped,
    Loading,
    Seeking,
    Error,
}

impl TransportState {
    pub const fn from_snapshot(snapshot: Option<&Snapshot>, fault: bool) -> Self {
        if fault {
            return Self::Error;
        }
        let Some(snapshot) = snapshot else {
            return Self::Error;
        };
        match snapshot.state {
            State::Playing => Self::Playing,
            State::Paused => Self::Paused,
            State::Stopped => Self::Stopped,
            State::Loading => Self::Loading,
            State::Seeking => Self::Seeking,
            State::Error(_) => Self::Error,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Playing => "NOW PLAYING",
            Self::Paused => "PAUSED",
            Self::Stopped => "STOPPED",
            Self::Loading => "LOADING",
            Self::Seeking => "SEEKING",
            Self::Error => "ERROR",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Playing => "PLAY",
            Self::Paused => "PAUS",
            Self::Stopped => "STOP",
            Self::Loading => "LOAD",
            Self::Seeking => "SEEK",
            Self::Error => "ERR ",
        }
    }

    pub const fn color(self) -> Color {
        match self {
            Self::Playing => PLAYING,
            Self::Paused => WARNING,
            Self::Loading | Self::Seeking => INFO,
            Self::Stopped => MUTED,
            Self::Error => ERROR,
        }
    }
}

struct TransportReadout {
    total: Option<std::time::Duration>,
    elapsed_str: String,
    total_str: String,
    volume: Option<u32>,
    muted: bool,
}

pub(in crate::ui) struct TransportView<'a> {
    pub transport: Option<Transport>,
    pub levels: Option<Levels>,
    pub state: TransportState,
    pub title: &'a str,
    pub format_tag: Option<&'a str>,
    pub queue_pos: Option<(usize, usize)>,
    pub subsong: Option<(usize, usize)>,
    pub sample_rate: Option<u32>,
}

pub(in crate::ui) fn render(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    view: &TransportView<'_>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let elapsed = view
        .transport
        .map_or(std::time::Duration::ZERO, |v| v.elapsed);
    let total = view
        .transport
        .and_then(|v| v.total.filter(|d| !d.is_zero()));
    let open_ended = total.is_none()
        && matches!(
            view.state,
            TransportState::Playing | TransportState::Paused | TransportState::Seeking
        );
    let total_str = match total {
        None if open_ended => "--:--".to_owned(),
        None => String::new(),
        Some(d) if app.transport_remaining => {
            format!("-{}", format_total_duration(d.saturating_sub(elapsed)))
        }
        Some(d) => format_total_duration(d),
    };
    let readout = TransportReadout {
        total,
        elapsed_str: format_total_duration(elapsed),
        total_str,
        volume: view
            .transport
            .map(|v| (v.volume.clamp(0.0, 1.0) * 100.0).round() as u32),
        muted: view.transport.is_some_and(|t| t.muted),
    };

    if area.height == 1 {
        render_single_line(frame, app, area, view.state, &readout);
        return;
    }
    if area.height < 4 {
        render_compact(frame, app, area, view, &readout);
        return;
    }
    render_dock(frame, app, area, view, &readout);
}

fn render_single_line(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    state: TransportState,
    readout: &TransportReadout,
) {
    let label = state.short_label();
    let state_w = display_width(label).min(usize::from(area.width));
    if state_w > 0 {
        app.hit_map.play_toggle = Some(Rect::new(area.x, area.y, state_w as u16, 1));
    }
    let gain_str = match readout.volume {
        None => "Vol--".to_owned(),
        Some(v) if readout.muted => format!("MUTE {v}%"),
        Some(v) => format!("{v}%"),
    };
    let raw_line = format!("{label} {} {gain_str}", readout.elapsed_str);
    let line = clip_ellipsis(&raw_line, usize::from(area.width), app.ascii_mode);
    frame.render_widget(
        Paragraph::new(line.as_ref()).style(Style::default().fg(ink(app, TEXT))),
        area,
    );
}

fn render_dock(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    view: &TransportView<'_>,
    readout: &TransportReadout,
) {
    let border_color = if view.state == TransportState::Error {
        ERROR
    } else {
        DIVIDER
    };
    let block = rounded_block(app, Borders::ALL, border_color, false);
    let inner = block.inner(area);
    frame.render_widget(block, area);

    render_dock_chrome(frame, app, area, view);

    if inner.height < 2 || inner.width == 0 {
        return;
    }

    let (row0_y, progress_y, progress_h) = match inner.height {
        2 => (inner.y, inner.y + 1, 1),
        3 => (inner.y, inner.y + 1, 2),
        4 => (inner.y, inner.y + 2, 2),
        _ => (inner.y + 1, inner.y + 3, 2),
    };
    let h_pad: u16 = if app.ui_density == UiDensity::Relaxed {
        if inner.width >= 76 {
            2
        } else if inner.width >= 54 {
            1
        } else {
            0
        }
    } else {
        0
    };
    let row_x = inner.x.saturating_add(h_pad);
    let row_w = inner.width.saturating_sub(h_pad.saturating_mul(2));
    if row_w == 0 {
        return;
    }

    let dot = if app.ascii_mode { "." } else { "·" };
    let row0 = Rect {
        x: row_x,
        y: row0_y,
        width: row_w,
        height: 1,
    };
    let (eq_spans, eq_w) = status_glyph_spans(app, view.state);

    let (btn_gap, badge_gap, vol_gap, slider_slots) = match app.ui_density {
        UiDensity::Compact => (1usize, 1usize, 2usize, 6usize),
        UiDensity::Normal => (1usize, 1usize, 3usize, 8usize),
        UiDensity::Relaxed => (
            2usize,
            2usize,
            4usize,
            if row0.width >= 84 { 12usize } else { 8usize },
        ),
    };

    let (shuf_text, shuf_style) = shuffle_badge(app);
    let (rep_text, rep_style) = repeat_badge(app);
    let with_slider = row0.width >= 60;
    let vol_spans = volume_spans(
        app,
        readout.volume,
        readout.muted,
        with_slider,
        slider_slots,
    );
    let vol_w: usize = vol_spans.iter().map(|s| s.width()).sum();
    let badge_w = display_width(&shuf_text) + badge_gap + display_width(&rep_text);
    let right_w = badge_w + vol_gap + vol_w + 1;

    let ctrl_buttons = transport_control_buttons(app, view.state, row0.width);
    let ctrl_w: usize = ctrl_buttons.as_ref().map_or(0, |(p, m, n)| {
        display_width(&p.0) + btn_gap + display_width(&m.0) + btn_gap + display_width(&n.0)
    });

    let title_full = match view.format_tag {
        Some(fmt) if !fmt.is_empty() => format!("{} {dot} {fmt}", view.title),
        _ => view.title.to_owned(),
    };
    let ctrl_reserve = if ctrl_w > 0 { ctrl_w + 4 } else { 0 };
    let mid_avail = usize::from(row0.width).saturating_sub(eq_w + ctrl_reserve + right_w + 2);
    let title_clipped = clip_ellipsis(&title_full, mid_avail, app.ascii_mode);
    let title_w = display_width(&title_clipped);

    let (left_pad, right_pad) = if ctrl_w > 0 {
        let total_free = usize::from(row0.width).saturating_sub(eq_w + title_w + ctrl_w + right_w);
        let lp = (total_free / 2).max(2).min(total_free);
        let rp = total_free.saturating_sub(lp);
        (lp, rp)
    } else {
        let pad = usize::from(row0.width).saturating_sub(eq_w + title_w + right_w);
        (pad, 0)
    };

    let mut cur_x = row0
        .x
        .saturating_add(u16::try_from(eq_w + title_w + left_pad).unwrap_or(u16::MAX));
    if let Some((prev_btn, play_btn, next_btn)) = &ctrl_buttons {
        let pw = display_width(&prev_btn.0);
        let mw = display_width(&play_btn.0);
        let nw = display_width(&next_btn.0);
        app.hit_map.prev_track = Some(Rect::new(cur_x, row0.y, pw as u16, 1));
        cur_x = cur_x.saturating_add(pw as u16 + btn_gap as u16);
        app.hit_map.play_toggle = Some(Rect::new(cur_x, row0.y, mw as u16, 1));
        cur_x = cur_x.saturating_add(mw as u16 + btn_gap as u16);
        app.hit_map.next_track = Some(Rect::new(cur_x, row0.y, nw as u16, 1));
        cur_x = cur_x.saturating_add(nw as u16);
    }

    let shuf_w = display_width(&shuf_text);
    let rep_w = display_width(&rep_text);
    let shuf_x = cur_x.saturating_add(u16::try_from(right_pad).unwrap_or(u16::MAX));
    let rep_x = shuf_x.saturating_add(u16::try_from(shuf_w + badge_gap).unwrap_or(u16::MAX));
    let vol_x = rep_x.saturating_add(u16::try_from(rep_w + vol_gap).unwrap_or(u16::MAX));
    let row0_right = row0.right();
    if shuf_x < row0_right {
        let w = u16::try_from(shuf_w)
            .unwrap_or(u16::MAX)
            .min(row0_right - shuf_x);
        app.hit_map.shuffle_badge = Some(Rect::new(shuf_x, row0.y, w, 1));
    }
    if rep_x < row0_right {
        let w = u16::try_from(rep_w)
            .unwrap_or(u16::MAX)
            .min(row0_right - rep_x);
        app.hit_map.repeat_badge = Some(Rect::new(rep_x, row0.y, w, 1));
    }
    if vol_x < row0_right {
        let vw = u16::try_from(vol_w)
            .unwrap_or(u16::MAX)
            .min(row0_right - vol_x);
        app.hit_map.volume_area = Some(Rect::new(vol_x, row0.y, vw, 1));
        if with_slider && readout.volume.is_some() && !readout.muted {
            let prefix_w = if app.ascii_mode { 5u16 } else { 4u16 };
            let slider_x = vol_x.saturating_add(prefix_w);
            let sw = slider_slots as u16;
            if slider_x.saturating_add(sw) <= vol_x.saturating_add(vw) {
                app.hit_map.volume_slider = Some(Rect::new(slider_x, row0.y, sw, 1));
            }
        }
    }

    let btn_gap_str = " ".repeat(btn_gap);
    let badge_gap_str = " ".repeat(badge_gap);
    let vol_gap_str = " ".repeat(vol_gap);
    let mut r0 = Vec::with_capacity(20);
    r0.extend(eq_spans);
    r0.push(Span::styled(
        title_clipped,
        Style::default()
            .fg(ink(app, TEXT))
            .add_modifier(Modifier::BOLD),
    ));
    r0.push(Span::raw(" ".repeat(left_pad)));
    if let Some((prev_btn, play_btn, next_btn)) = ctrl_buttons {
        r0.push(Span::styled(prev_btn.0, prev_btn.1));
        r0.push(Span::raw(btn_gap_str.clone()));
        r0.push(Span::styled(play_btn.0, play_btn.1));
        r0.push(Span::raw(btn_gap_str));
        r0.push(Span::styled(next_btn.0, next_btn.1));
        r0.push(Span::raw(" ".repeat(right_pad)));
    }
    r0.push(Span::styled(shuf_text, shuf_style));
    r0.push(Span::raw(badge_gap_str));
    r0.push(Span::styled(rep_text, rep_style));
    r0.push(Span::raw(vol_gap_str));
    r0.extend(vol_spans);
    r0.push(Span::raw(" "));
    frame.render_widget(Paragraph::new(Line::from(r0)), row0);

    let row1 = Rect {
        x: row_x,
        y: progress_y,
        width: row_w,
        height: progress_h,
    };
    render_progress_row(
        frame,
        app,
        row1,
        view.state,
        view.transport,
        readout.total,
        &readout.elapsed_str,
        &readout.total_str,
    );
}

fn loading_spinner(ascii: bool, reduced_motion: bool) -> &'static str {
    if reduced_motion {
        return if ascii { "*" } else { "⋯" };
    }
    let frame = (std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        / 90) as usize;
    if ascii {
        const FRAMES: [&str; 4] = ["|", "/", "-", "\\"];
        FRAMES[frame % FRAMES.len()]
    } else {
        const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        FRAMES[frame % FRAMES.len()]
    }
}

fn render_dock_chrome(frame: &mut Frame<'_>, app: &mut App, area: Rect, view: &TransportView<'_>) {
    let state = view.state;
    let levels = view.levels;
    let buf = frame.buffer_mut();
    let note = if matches!(state, TransportState::Loading | TransportState::Seeking) {
        loading_spinner(app.ascii_mode, app.visual_state.reduced_motion)
    } else if app.ascii_mode {
        "*"
    } else {
        "♪"
    };
    let state_label = state.label();

    let clip = levels.is_some_and(|v| v.peak.iter().any(|p| *p >= 1.0));
    let meter_text = if state == TransportState::Playing {
        levels.map(|v| {
            if clip {
                format!(
                    "L {:>2.0}  R {:>2.0}  CLIP",
                    amplitude_to_db(v.peak[0]),
                    amplitude_to_db(v.peak[1])
                )
            } else {
                format!(
                    "L {:>3.0}  R {:>3.0} dB",
                    amplitude_to_db(v.peak[0]),
                    amplitude_to_db(v.peak[1])
                )
            }
        })
    } else {
        None
    };

    let top_y = area.y;
    let bot_y = area.bottom().saturating_sub(1);
    let inset = crate::ui::density::transport_chrome_inset(app.ui_density, area.width);
    let avail = usize::from(area.width.saturating_sub(inset.saturating_mul(2)));
    let prefix = format!("[{note} ");
    let play_w = display_width(&prefix) + display_width(state_label) + 1;
    let prev_btn = if app.ascii_mode { "|<" } else { "⏮" };
    let next_btn = if app.ascii_mode { ">|" } else { "⏭" };
    let prev_w = display_width(prev_btn);
    let next_w = display_width(next_btn);
    let nav_w = prev_w + 1 + next_w + 1;
    let mut used_left_w = 0usize;

    if play_w <= avail {
        let mut x = area.x + inset;
        let div_style = Style::default().fg(ink(app, DIVIDER));
        if app.hit_map.play_toggle.is_none() {
            app.hit_map.play_toggle = Some(Rect::new(x, top_y, play_w as u16, 1));
        }
        let prefix_w = display_width(&prefix);
        buf.set_stringn(x, top_y, "[", 1, div_style);
        let note_w = display_width(note) + 1;
        buf.set_stringn(
            x + 1,
            top_y,
            &prefix[1..],
            note_w,
            Style::default()
                .fg(ink(app, FOCUS))
                .add_modifier(Modifier::BOLD),
        );
        x += prefix_w as u16;
        let label_w = display_width(state_label);
        let badge_color =
            if state == TransportState::Playing && app.ui_fx.beat_pulse > 0.01 && !app.ascii_mode {
                crate::ui::fx::lerp_color(state.color(), TEXT, app.ui_fx.beat_pulse * 0.45)
            } else {
                ink(app, state.color())
            };
        buf.set_stringn(
            x,
            top_y,
            state_label,
            label_w,
            Style::default()
                .fg(badge_color)
                .add_modifier(Modifier::BOLD),
        );
        x += label_w as u16;
        let has_row0_controls = area.width >= 58;
        let show_nav = !has_row0_controls && play_w + nav_w <= avail;
        buf.set_stringn(x, top_y, if show_nav { " " } else { "]" }, 1, div_style);
        x += 1;
        used_left_w = play_w;

        if show_nav {
            app.hit_map.prev_track = Some(Rect::new(x, top_y, prev_w as u16, 1));
            buf.set_stringn(
                x,
                top_y,
                prev_btn,
                prev_w,
                Style::default().fg(ink(app, MUTED)),
            );
            x += prev_w as u16;
            buf.set_stringn(x, top_y, " ", 1, div_style);
            x += 1;
            app.hit_map.next_track = Some(Rect::new(x, top_y, next_w as u16, 1));
            buf.set_stringn(
                x,
                top_y,
                next_btn,
                next_w,
                Style::default().fg(ink(app, MUTED)),
            );
            x += next_w as u16;
            buf.set_stringn(x, top_y, "]", 1, div_style);
            used_left_w += nav_w;
        }
    }

    let play_key = app.keymap.label(crate::keymap::Action::PlayPause);
    let track_keys = format!(
        "{}/{}",
        app.keymap.label(crate::keymap::Action::NextTrack),
        app.keymap.label(crate::keymap::Action::PrevTrack)
    );
    let vol_keys = format!(
        "{}/{}",
        app.keymap.label(crate::keymap::Action::VolumeDown),
        app.keymap.label(crate::keymap::Action::VolumeUp)
    );
    let mute_key = app.keymap.label(crate::keymap::Action::ToggleMute);
    let playback_hints: &[(&str, &str)] = &[
        (
            &play_key,
            if state == TransportState::Playing {
                "pause"
            } else {
                "play"
            },
        ),
        (&track_keys, "track"),
        (&vol_keys, "vol"),
        (&mute_key, "mute"),
    ];
    let hints_space = avail.saturating_sub(used_left_w + 1);
    if hints_space > 0 {
        render_border_hints(
            buf,
            app.ascii_mode,
            &HintsSpec {
                y: top_y,
                start_x: area.x + inset + used_left_w as u16 + 1,
                max_width: hints_space,
                right_align: true,
                right_edge: area.right().saturating_sub(inset),
                hint_gap: crate::ui::density::hint_gap(app.ui_density, hints_space),
                hints: playback_hints,
            },
        );
    }

    let meter_w = meter_text.as_ref().map_or(0, |m| display_width(m) + 2);
    let mut ctx_parts = Vec::with_capacity(3);
    if let Some((pos, len)) = view.queue_pos
        && len > 1
    {
        ctx_parts.push(format!("Track {pos}/{len}"));
    }
    if let Some((sub, subs)) = view.subsong
        && subs > 1
    {
        ctx_parts.push(format!("Subsong {sub}/{subs}"));
    }
    if let Some(sr) = view.sample_rate {
        if sr % 1000 == 0 {
            ctx_parts.push(format!("{}kHz", sr / 1000));
        } else {
            ctx_parts.push(format!("{:.1}kHz", f64::from(sr) / 1000.0));
        }
    }
    match app.ab_loop {
        (Some(a), Some(b)) => ctx_parts.push(format!(
            "A-B {:02}:{:02}-{:02}:{:02}",
            (a as u64) / 60,
            (a as u64) % 60,
            (b as u64) / 60,
            (b as u64) % 60
        )),
        (Some(a), None) => {
            ctx_parts.push(format!("A {:02}:{:02}", (a as u64) / 60, (a as u64) % 60))
        }
        _ => {}
    }
    if let Some((order, _)) = app.order_loop {
        ctx_parts.push(format!("PAT {order:02} LOOP"));
    } else if app.ab_loop == (None, None)
        && app.midi_loop_policy != modtrak_audio_core::MidiLoopPolicy::Off
        && let Some(notes) = app.timeline.notes.as_deref()
        && let Some(lp) = notes.loop_points()
    {
        let suffix = if app.midi_loop_policy == modtrak_audio_core::MidiLoopPolicy::Infinite
            || app.queue.repeat() == crate::queue::Repeat::One
        {
            " ∞"
        } else {
            " 2x"
        };
        ctx_parts.push(format!("LOOP:{}{suffix}", lp.kind.badge_label()));
    }
    let timer_fading =
        if let Some((badge, fading)) = app.sleep_timer.badge(std::time::Instant::now()) {
            ctx_parts.push(badge);
            fading
        } else {
            false
        };
    let div_style = Style::default().fg(ink(app, DIVIDER));
    if !ctx_parts.is_empty() {
        let sep = if app.ascii_mode { " . " } else { " · " };
        let ctx_budget = avail.saturating_sub(meter_w + if meter_w > 0 { 4 } else { 2 });
        if ctx_budget >= 5 {
            let joined = ctx_parts.join(sep);
            let clipped = clip_ellipsis(&joined, ctx_budget, app.ascii_mode);
            if !clipped.is_empty() {
                let cw = display_width(&clipped);
                let ctx_color = if timer_fading { WARNING } else { MUTED };
                crate::ui::chrome::write_bracketed(
                    buf,
                    area.x + inset,
                    bot_y,
                    &clipped,
                    cw,
                    Style::default().fg(ink(app, ctx_color)),
                    div_style,
                );
            }
        }
    }

    if let Some(ref meter) = meter_text
        && meter_w <= avail
    {
        let mx = area.right().saturating_sub(inset + meter_w as u16);
        let meter_color = if clip { ERROR } else { MUTED };
        let meter_style = if clip {
            Style::default()
                .fg(ink(app, meter_color))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(ink(app, meter_color))
        };
        let imw = display_width(meter);
        crate::ui::chrome::write_bracketed(buf, mx, bot_y, meter, imw, meter_style, div_style);
    }
}

fn render_compact(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    view: &TransportView<'_>,
    readout: &TransportReadout,
) {
    let h_pad: u16 = if app.ui_density == UiDensity::Relaxed {
        if area.width >= 76 {
            2
        } else if area.width >= 54 {
            1
        } else {
            0
        }
    } else {
        0
    };
    let inner_area = Rect {
        x: area.x.saturating_add(h_pad),
        width: area.width.saturating_sub(h_pad.saturating_mul(2)),
        ..area
    };
    if inner_area.width == 0 {
        return;
    }
    let gap = if app.ui_density == UiDensity::Relaxed {
        2usize
    } else {
        1usize
    };
    let (shuf_text, shuf_style) = shuffle_badge(app);
    let (rep_text, rep_style) = repeat_badge(app);
    let vol_text = match readout.volume {
        None => "Vol--".to_owned(),
        Some(v) if readout.muted => format!("MUTE {v}%"),
        Some(v) => format!("{v}%"),
    };
    let shuf_w = display_width(&shuf_text);
    let rep_w = display_width(&rep_text);
    let vol_w = display_width(&vol_text);
    let right_w = shuf_w + gap + rep_w + gap + vol_w;
    let short = view.state.short_label();
    let prefix = format!("{short} ");
    let prefix_w = display_width(&prefix);
    let title_avail = usize::from(inner_area.width).saturating_sub(prefix_w + right_w + 1);
    let clipped_title = clip_ellipsis(view.title, title_avail, app.ascii_mode);
    let title_w = display_width(&clipped_title);
    let pad = usize::from(inner_area.width).saturating_sub(prefix_w + title_w + right_w);

    let row0 = Rect {
        height: 1,
        ..inner_area
    };
    if prefix_w > 0 && row0.width >= prefix_w as u16 {
        app.hit_map.play_toggle = Some(Rect::new(row0.x, row0.y, display_width(short) as u16, 1));
    }
    let right_start = row0
        .x
        .saturating_add(u16::try_from(prefix_w + title_w + pad).unwrap_or(u16::MAX));
    let rep_x = right_start.saturating_add(u16::try_from(shuf_w + gap).unwrap_or(u16::MAX));
    let vol_x = rep_x.saturating_add(u16::try_from(rep_w + gap).unwrap_or(u16::MAX));
    if right_start.saturating_add(shuf_w as u16) <= row0.right() {
        app.hit_map.shuffle_badge = Some(Rect::new(right_start, row0.y, shuf_w as u16, 1));
    }
    if rep_x.saturating_add(rep_w as u16) <= row0.right() {
        app.hit_map.repeat_badge = Some(Rect::new(rep_x, row0.y, rep_w as u16, 1));
    }
    if vol_x.saturating_add(vol_w as u16) <= row0.right() {
        app.hit_map.volume_area = Some(Rect::new(vol_x, row0.y, vol_w as u16, 1));
    }

    let gap_str = " ".repeat(gap);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                prefix,
                Style::default()
                    .fg(ink(app, view.state.color()))
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(clipped_title, Style::default().fg(ink(app, TEXT))),
            Span::raw(" ".repeat(pad)),
            Span::styled(shuf_text, shuf_style),
            Span::raw(gap_str.clone()),
            Span::styled(rep_text, rep_style),
            Span::raw(gap_str),
            Span::styled(
                vol_text,
                Style::default().fg(ink(app, if readout.muted { WARNING } else { TEXT })),
            ),
        ])),
        row0,
    );

    if inner_area.height >= 2 {
        let row1 = Rect {
            y: inner_area.y + 1,
            height: 1,
            ..inner_area
        };
        render_progress_row(
            frame,
            app,
            row1,
            view.state,
            view.transport,
            readout.total,
            &readout.elapsed_str,
            &readout.total_str,
        );
    }
}

type TransportControlGroup = ((String, Style), (String, Style), (String, Style));

fn transport_control_buttons(
    app: &App,
    state: TransportState,
    row_width: u16,
) -> Option<TransportControlGroup> {
    if row_width < 56 {
        return None;
    }
    let wide = match app.ui_density {
        UiDensity::Compact => row_width >= 104,
        UiDensity::Normal => row_width >= 82,
        UiDensity::Relaxed => row_width >= 70,
    };
    let roomy = app.ui_density == UiDensity::Relaxed && wide && row_width >= 96 && !app.ascii_mode;
    let plain = crate::ui::is_plain_color(app);
    let pill_bg = (!app.ascii_mode && !plain).then(|| ink(app, crate::ui::palette::RAISED));

    let mut nav_style = Style::default().fg(ink(app, TEXT));
    if let Some(bg) = pill_bg {
        nav_style = nav_style.bg(bg);
    }

    let play_fg = match state {
        TransportState::Playing => PLAYING,
        TransportState::Paused => WARNING,
        TransportState::Loading | TransportState::Seeking => INFO,
        TransportState::Error => ERROR,
        _ => FOCUS,
    };
    let mut play_style = Style::default()
        .fg(ink(app, play_fg))
        .add_modifier(Modifier::BOLD);
    if let Some(bg) = pill_bg {
        play_style = play_style.bg(bg);
    }

    let spin = loading_spinner(app.ascii_mode, app.visual_state.reduced_motion);
    let (prev, play, next) = if app.ascii_mode {
        let play_lbl = match (state, wide) {
            (TransportState::Loading, true) => format!("[ {spin} Load ]"),
            (TransportState::Loading, false) => format!("[ {spin} ]"),
            (TransportState::Playing, true) => "[ || Pause ]".to_owned(),
            (TransportState::Playing, false) => "[ || ]".to_owned(),
            (_, true) => "[ > Play ]".to_owned(),
            (_, false) => "[ > ]".to_owned(),
        };
        (
            if wide { "[ |< ]" } else { "[|<]" }.to_owned(),
            play_lbl,
            if wide { "[ >| ]" } else { "[>|]" }.to_owned(),
        )
    } else if roomy {
        let play_lbl = match state {
            TransportState::Loading => format!("  {spin} Loading  "),
            TransportState::Playing => "  ⏸ Pause  ".to_owned(),
            _ => "  ▶ Play  ".to_owned(),
        };
        ("  ⏮  ".to_owned(), play_lbl, "  ⏭  ".to_owned())
    } else {
        let play_lbl = match (state, wide) {
            (TransportState::Loading, true) => format!(" {spin} Loading "),
            (TransportState::Loading, false) => format!(" {spin} "),
            (TransportState::Playing, true) => " ⏸ Pause ".to_owned(),
            (TransportState::Playing, false) => " ⏸ ".to_owned(),
            (_, true) => " ▶ Play ".to_owned(),
            (_, false) => " ▶ ".to_owned(),
        };
        (
            if wide { " ⏮ " } else { "[⏮]" }.to_owned(),
            play_lbl,
            if wide { " ⏭ " } else { "[⏭]" }.to_owned(),
        )
    };

    Some(((prev, nav_style), (play, play_style), (next, nav_style)))
}

fn status_glyph_spans(app: &App, state: TransportState) -> (Vec<Span<'static>>, usize) {
    let (glyph, color, bold) = if app.ascii_mode {
        match state {
            TransportState::Playing => (">", PLAYING, true),
            TransportState::Paused => ("|", WARNING, true),
            TransportState::Stopped => ("#", MUTED, false),
            TransportState::Loading | TransportState::Seeking => ("*", INFO, true),
            TransportState::Error => ("!", ERROR, true),
        }
    } else {
        match state {
            TransportState::Playing => ("▶", PLAYING, true),
            TransportState::Paused => ("⏸", WARNING, true),
            TransportState::Stopped => ("■", MUTED, false),
            TransportState::Loading | TransportState::Seeking => ("◉", INFO, true),
            TransportState::Error => ("!", ERROR, true),
        }
    };
    let mut style = Style::default().fg(ink(app, color));
    if bold {
        style = style.add_modifier(Modifier::BOLD);
    }
    let width = display_width(glyph) + 2;
    (
        vec![Span::raw(" "), Span::styled(glyph, style), Span::raw(" ")],
        width,
    )
}

fn shuffle_badge(app: &App) -> (String, Style) {
    if app.queue.shuffle() {
        let text = if app.ascii_mode { "[S]" } else { "[⇄]" };
        (
            text.to_owned(),
            Style::default()
                .fg(ink(app, PLAYING))
                .add_modifier(Modifier::BOLD),
        )
    } else {
        let text = if app.ascii_mode { "S-" } else { "⇄" };
        (text.to_owned(), Style::default().fg(ink(app, MUTED)))
    }
}

fn repeat_badge(app: &App) -> (String, Style) {
    match app.queue.repeat() {
        Repeat::Off => {
            let text = if app.ascii_mode { "R-" } else { "↻" };
            (text.to_owned(), Style::default().fg(ink(app, MUTED)))
        }
        Repeat::One => {
            let text = if app.ascii_mode { "[R1]" } else { "[↻1]" };
            (
                text.to_owned(),
                Style::default()
                    .fg(ink(app, FOCUS))
                    .add_modifier(Modifier::BOLD),
            )
        }
        Repeat::All => {
            let text = if app.ascii_mode { "[RA]" } else { "[↻A]" };
            (
                text.to_owned(),
                Style::default()
                    .fg(ink(app, PLAYING))
                    .add_modifier(Modifier::BOLD),
            )
        }
    }
}

fn volume_spans(
    app: &App,
    volume: Option<u32>,
    muted: bool,
    with_slider: bool,
    slots: usize,
) -> Vec<Span<'static>> {
    let Some(vol) = volume else {
        return vec![Span::styled("Vol --", Style::default().fg(ink(app, MUTED)))];
    };
    if muted {
        return vec![Span::styled(
            format!("MUTE {vol:>3}%"),
            Style::default()
                .fg(ink(app, WARNING))
                .add_modifier(Modifier::BOLD),
        )];
    }
    if !with_slider {
        return vec![Span::styled(
            format!("Vol {vol:>3}%"),
            Style::default().fg(ink(app, FOCUS)),
        )];
    }
    let slots = slots.max(4);
    let thumb = ((f32::from(vol as u16) / 100.0) * (slots - 1) as f32).round() as usize;
    let thumb = thumb.min(slots - 1);
    if app.ascii_mode {
        let left = "=".repeat(thumb);
        let right = "-".repeat(slots - 1 - thumb);
        return vec![
            Span::raw("vol ["),
            Span::raw(format!("{left}o{right}")),
            Span::raw(format!("] {vol:>3}%")),
        ];
    }
    let left = "━".repeat(thumb);
    let right = "─".repeat(slots - 1 - thumb);
    vec![
        Span::styled("vol ", Style::default().fg(ink(app, MUTED))),
        Span::styled(left, Style::default().fg(ink(app, FOCUS))),
        Span::styled("●", Style::default().fg(ink(app, TEXT))),
        Span::styled(right, Style::default().fg(ink(app, DIVIDER))),
        Span::styled(format!(" {vol:>3}%"), Style::default().fg(ink(app, TEXT))),
    ]
}

#[allow(clippy::too_many_arguments)]
fn render_progress_row(
    frame: &mut Frame<'_>,
    app: &mut App,
    area: Rect,
    state: TransportState,
    transport: Option<Transport>,
    total: Option<std::time::Duration>,
    elapsed_str: &str,
    total_str: &str,
) {
    let (left, right) = match app.ui_density {
        UiDensity::Compact => (
            format!("{elapsed_str} "),
            if total_str.is_empty() {
                " ".to_owned()
            } else {
                format!(" {total_str}")
            },
        ),
        UiDensity::Normal => (
            format!(" {elapsed_str} "),
            if total_str.is_empty() {
                " ".to_owned()
            } else {
                format!(" {total_str} ")
            },
        ),
        UiDensity::Relaxed => {
            if area.width >= 50 {
                (
                    format!("  {elapsed_str}  "),
                    if total_str.is_empty() {
                        "  ".to_owned()
                    } else {
                        format!("  {total_str}  ")
                    },
                )
            } else {
                (
                    format!(" {elapsed_str} "),
                    if total_str.is_empty() {
                        " ".to_owned()
                    } else {
                        format!(" {total_str} ")
                    },
                )
            }
        }
    };
    let left_w = display_width(&left);
    let right_w = display_width(&right);
    let bar_w = usize::from(area.width).saturating_sub(left_w + right_w);
    let open_ended = total.is_none()
        && matches!(
            state,
            TransportState::Playing | TransportState::Paused | TransportState::Seeking
        );
    let tall = area.height >= 2;
    let bar_h = if tall { 2 } else { 1 };
    let base_y = if tall { area.y + 1 } else { area.y };
    if bar_w > 0 && !open_ended {
        app.hit_map.seek_bar = Some(Rect::new(
            area.x
                .saturating_add(u16::try_from(left_w).unwrap_or(u16::MAX)),
            area.y,
            u16::try_from(bar_w).unwrap_or(u16::MAX),
            bar_h,
        ));
    }
    if total.is_some() && right_w > 0 && right_w <= usize::from(area.width) {
        app.hit_map.time_toggle = Some(Rect::new(
            area.right()
                .saturating_sub(u16::try_from(right_w).unwrap_or(u16::MAX)),
            area.y,
            u16::try_from(right_w).unwrap_or(u16::MAX),
            bar_h,
        ));
    } else if left_w > 0 && left_w <= usize::from(area.width) {
        app.hit_map.time_toggle = Some(Rect::new(
            area.x,
            area.y,
            u16::try_from(left_w).unwrap_or(u16::MAX),
            bar_h,
        ));
    }
    let mut top_spans: Vec<Span<'static>> = if tall {
        vec![Span::raw(" ".repeat(left_w))]
    } else {
        Vec::new()
    };
    let mut spans = vec![Span::styled(left, Style::default().fg(ink(app, TEXT)))];
    if bar_w > 0 {
        let ratio = match (transport, total) {
            (Some(v), Some(d)) => Some((v.elapsed.as_secs_f64() / d.as_secs_f64()).clamp(0.0, 1.0)),
            _ => None,
        };
        if state == TransportState::Loading && bar_w >= 4 {
            let inner_w = if app.ascii_mode {
                bar_w.saturating_sub(2)
            } else {
                bar_w
            };
            let seg_w = (inner_w / 5).clamp(3, 10).min(inner_w);
            let travel = inner_w.saturating_sub(seg_w);
            let start = if travel == 0 {
                0
            } else if app.visual_state.reduced_motion {
                travel / 2
            } else {
                let step = (std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis()
                    / 55) as usize;
                let cycle = travel * 2;
                let m = step % cycle;
                if m <= travel { m } else { cycle - m }
            };
            let after = inner_w.saturating_sub(start + seg_w);
            if app.ascii_mode {
                spans.push(Span::raw(format!(
                    "[{}{}{}]",
                    "-".repeat(start),
                    "=".repeat(seg_w),
                    "-".repeat(after)
                )));
            } else {
                if start > 0 {
                    spans.push(Span::styled(
                        "─".repeat(start),
                        Style::default().fg(ink(app, DIVIDER)),
                    ));
                }
                spans.push(Span::styled(
                    "━".repeat(seg_w),
                    Style::default().fg(ink(app, INFO)),
                ));
                if after > 0 {
                    spans.push(Span::styled(
                        "─".repeat(after),
                        Style::default().fg(ink(app, DIVIDER)),
                    ));
                }
            }
        } else if app.ascii_mode {
            if let Some(r) = ratio {
                let inner_w = bar_w.saturating_sub(2);
                if inner_w > 0 {
                    let pos = ((r * (inner_w - 1) as f64).round() as usize).min(inner_w - 1);
                    spans.push(Span::raw(format!(
                        "[{}o{}]",
                        "=".repeat(pos),
                        "-".repeat(inner_w - 1 - pos)
                    )));
                } else {
                    spans.push(Span::raw("-".repeat(bar_w)));
                }
            } else if open_ended {
                if bar_w >= 2 {
                    spans.push(Span::raw(format!("[{}]", "=".repeat(bar_w - 2))));
                } else {
                    spans.push(Span::raw("=".repeat(bar_w)));
                }
            } else if bar_w >= 2 {
                spans.push(Span::raw(format!("[{}]", "-".repeat(bar_w - 2))));
            } else {
                spans.push(Span::raw("-".repeat(bar_w)));
            }
        } else if let Some(r) = ratio {
            // Single unified coordinate mapping shared with `playback_tick.rs`:
            // `pos = floor(r * bar_w)` and column `col` owns exact buckets `[b_start..b_end)`
            // where `(b * bar_w) / SCRUBBER_BUCKETS == col`. Live peaks at `floor(r * N)` can
            // mathematically never land in `col > pos`.
            let pos = ((r * bar_w as f64).floor() as usize).min(bar_w - 1);
            let dur_secs = total.map_or(0.0, |d| d.as_secs_f64());
            let loop_a_col = app.ab_loop.0.filter(|_| dur_secs > 0.0).map(|s| {
                (((s / dur_secs).clamp(0.0, 1.0) * (bar_w - 1) as f64).round() as usize)
                    .min(bar_w - 1)
            });
            let loop_b_col = app.ab_loop.1.filter(|_| dur_secs > 0.0).map(|s| {
                (((s / dur_secs).clamp(0.0, 1.0) * (bar_w - 1) as f64).round() as usize)
                    .min(bar_w - 1)
            });
            let mut bm_cols = Vec::new();
            if dur_secs > 0.0 {
                for bm in &app.track_bookmarks {
                    if let Some(secs) = bm.seconds.filter(|s| s.is_finite() && *s >= 0.0) {
                        let col = (((secs / dur_secs).clamp(0.0, 1.0) * (bar_w - 1) as f64).round()
                            as usize)
                            .min(bar_w - 1);
                        bm_cols.push(col);
                    }
                }
            }
            const WAVE_GLYPHS: [char; 8] = ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
            for col in 0..bar_w {
                if col == pos {
                    if tall {
                        top_spans.push(Span::styled("│", Style::default().fg(ink(app, TEXT))));
                    }
                    spans.push(Span::styled("●", Style::default().fg(ink(app, TEXT))));
                } else if loop_a_col == Some(col) {
                    if tall {
                        top_spans.push(Span::styled(
                            "A",
                            Style::default()
                                .fg(ink(app, WARNING))
                                .add_modifier(Modifier::BOLD),
                        ));
                        spans.push(Span::styled("│", Style::default().fg(ink(app, WARNING))));
                    } else {
                        spans.push(Span::styled(
                            "A",
                            Style::default()
                                .fg(ink(app, WARNING))
                                .add_modifier(Modifier::BOLD),
                        ));
                    }
                } else if loop_b_col == Some(col) {
                    if tall {
                        top_spans.push(Span::styled(
                            "B",
                            Style::default()
                                .fg(ink(app, WARNING))
                                .add_modifier(Modifier::BOLD),
                        ));
                        spans.push(Span::styled("│", Style::default().fg(ink(app, WARNING))));
                    } else {
                        spans.push(Span::styled(
                            "B",
                            Style::default()
                                .fg(ink(app, WARNING))
                                .add_modifier(Modifier::BOLD),
                        ));
                    }
                } else if bm_cols.contains(&col) {
                    if tall {
                        top_spans.push(Span::styled("◆", Style::default().fg(ink(app, INFO))));
                        spans.push(Span::styled("│", Style::default().fg(ink(app, INFO))));
                    } else {
                        spans.push(Span::styled("◆", Style::default().fg(ink(app, INFO))));
                    }
                } else {
                    let env = scrubber_column_peak(&app.scrubber_envelope, col, bar_w);
                    let in_loop = match (loop_a_col, loop_b_col) {
                        (Some(a), Some(b)) => col >= a.min(b) && col <= a.max(b),
                        _ => false,
                    };
                    if env > 0 {
                        let color = if in_loop {
                            WARNING
                        } else if col < pos {
                            PLAYING
                        } else {
                            MUTED
                        };
                        let style = Style::default().fg(ink(app, color));
                        if tall {
                            let level = ((usize::from(env) * 15) / 255) + 1; // 1..=16
                            if level > 8 {
                                top_spans.push(Span::styled(
                                    WAVE_GLYPHS[(level - 9).min(7)].to_string(),
                                    style,
                                ));
                                spans.push(Span::styled("█", style));
                            } else {
                                top_spans.push(Span::raw(" "));
                                spans.push(Span::styled(
                                    WAVE_GLYPHS[(level - 1).min(7)].to_string(),
                                    style,
                                ));
                            }
                        } else {
                            let idx = ((usize::from(env) * 7) / 255).min(7);
                            spans.push(Span::styled(WAVE_GLYPHS[idx].to_string(), style));
                        }
                    } else {
                        if tall {
                            top_spans.push(Span::raw(" "));
                        }
                        if col < pos {
                            spans.push(Span::styled(
                                "━",
                                Style::default()
                                    .fg(ink(app, if in_loop { WARNING } else { PLAYING })),
                            ));
                        } else {
                            spans.push(Span::styled(
                                "─",
                                Style::default()
                                    .fg(ink(app, if in_loop { WARNING } else { DIVIDER })),
                            ));
                        }
                    }
                }
            }
        } else if open_ended {
            spans.push(Span::styled(
                "━".repeat(bar_w),
                Style::default().fg(ink(app, MUTED)),
            ));
        } else {
            spans.push(Span::styled(
                "─".repeat(bar_w),
                Style::default().fg(ink(app, DIVIDER)),
            ));
        }
    }
    let right_color = if app.transport_remaining && total.is_some() {
        INFO
    } else {
        MUTED
    };
    spans.push(Span::styled(
        right,
        Style::default().fg(ink(app, right_color)),
    ));
    if tall {
        let top_rect = Rect {
            x: area.x,
            y: area.y,
            width: area.width,
            height: 1,
        };
        if top_spans.len() > 1 {
            frame.render_widget(Paragraph::new(Line::from(top_spans)), top_rect);
        }
    }
    let base_rect = Rect {
        x: area.x,
        y: base_y,
        width: area.width,
        height: 1,
    };
    frame.render_widget(Paragraph::new(Line::from(spans)), base_rect);
}

/// Returns the peak value for seekbar column `col` over its exact owned bucket interval
/// `b` where `(b * bar_w) / N == col`.
fn scrubber_column_peak(envelope: &[u8], col: usize, bar_w: usize) -> u8 {
    let n = envelope.len();
    if n == 0 || bar_w == 0 {
        return 0;
    }
    let b_start = (col * n).div_ceil(bar_w);
    let b_end = ((col + 1) * n).div_ceil(bar_w).min(n);
    if b_start < b_end {
        envelope[b_start..b_end].iter().copied().max().unwrap_or(0)
    } else {
        envelope[((col * n) / bar_w).min(n - 1)]
    }
}

#[cfg(test)]
mod scrubber_tests {
    use super::*;

    #[test]
    fn live_peak_bucket_never_bleeds_ahead_of_thumb_for_any_width() {
        let n = crate::app::SCRUBBER_BUCKETS;
        for bar_w in [20usize, 80, 128, 199, 200, 317, 512] {
            for step in 0..1000 {
                let r = (step as f64) / 1000.0;
                let pos = ((r * bar_w as f64).floor() as usize).min(bar_w - 1);
                let live_b = ((r * n as f64) as usize).min(n - 1);
                let mut env = vec![0u8; n];
                env[live_b] = 255;
                if pos + 1 < bar_w {
                    assert_eq!(
                        scrubber_column_peak(&env, pos + 1, bar_w),
                        0,
                        "bleed at bar_w={bar_w}, r={r}, pos={pos}, live_b={live_b}"
                    );
                }
            }
        }
    }
}
