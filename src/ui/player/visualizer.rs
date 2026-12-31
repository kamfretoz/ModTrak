use std::{
    cell::RefCell,
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    time::Instant,
};

use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::audio::tracker::CHANNEL_SCOPE_SAMPLES;
use crate::ui::{
    DIVIDER, ERROR, FOCUS, MUTED, PLAYING, WARNING,
    chassis::{ChassisLayout, LogoVariant},
    chrome::{PanelChrome, ink_flag, render_panel_frame},
    display_width,
    kitty::{GraphicPlacement, GraphicSlot},
    palette::theme_colors,
    pixel_canvas::{PixelCanvas, Rgba, draw_channel_scope_into},
    player::{SignalStatus, VisualState},
};
use crate::{app::Visual, persistence::UiDensity};

const VISUAL_MODES: [(Visual, &str, &str); 13] = [
    (Visual::Vfd, "VFD", "VFD"),
    (Visual::Dash, "Dashboard", "Dash"),
    (Visual::Scope, "Oscilloscope", "Scope"),
    (Visual::Levels, "Levels", "Lvl"),
    (Visual::AnalogVu, "Analog VU", "VU"),
    (Visual::Goniometer, "Goniometer", "Gonio"),
    (Visual::Spectrum, "Spectrum", "Spec"),
    (Visual::OctaveRta, "31-Band RTA", "RTA"),
    (Visual::Spectrogram, "Spectrogram", "Spectro"),
    (Visual::Chromagram, "Chromagram", "Chroma"),
    (Visual::NoteDots, "Pitch Roll", "Pitch"),
    (Visual::Keyboard, "88-Key Piano", "Keys"),
    (Visual::Demoscene, "Demoscene", "Demo"),
];

fn visible_modes(
    vfd_available: bool,
    hidden: &[Visual],
) -> Vec<(Visual, &'static str, &'static str)> {
    let mut modes: Vec<_> = VISUAL_MODES
        .into_iter()
        .filter(|(m, _, _)| (*m != Visual::Vfd || vfd_available) && !hidden.contains(m))
        .collect();
    if modes.is_empty() {
        modes.push((Visual::Spectrum, "Spectrum", "Spec"));
    }
    modes
}

const fn mode_group(mode: Visual) -> u8 {
    match mode {
        Visual::Vfd | Visual::Dash => 0,
        Visual::Scope | Visual::Levels | Visual::AnalogVu | Visual::Goniometer => 1,
        Visual::Spectrum | Visual::OctaveRta | Visual::Spectrogram | Visual::Chromagram => 2,
        Visual::NoteDots | Visual::Keyboard | Visual::Demoscene => 3,
    }
}

pub(in crate::ui) struct VisualizerView<'a> {
    pub ascii_mode: bool,
    pub vfd_available: bool,
    pub hidden_visuals: &'a [Visual],
    pub windowed: bool,
    pub density: UiDensity,
    pub visual: Visual,
    pub status: SignalStatus,
    pub now: Instant,
    pub left_bottom: Option<(&'a str, Color)>,
    pub hints: &'a [(&'a str, &'a str)],
    pub channel_scopes: &'a [[f32; CHANNEL_SCOPE_SAMPLES]],
    pub channel_vu: &'a [u8],
    pub muted_mask: u64,
    pub channel: Option<usize>,
    pub trigger: bool,
    pub safe_glyphs: bool,
    pub scale: u8,
    pub is_hardware_midi: bool,
    pub midi_notes: Option<&'a crate::audio::midi::score::midi::MidiTimeline>,
    pub tracker_note_dots: Option<super::spectrum::TrackerNoteDots<'a>>,
    pub playback_secs: f64,
    pub vfd_telemetry: Option<super::vfd::VfdTelemetry<'a>>,
    pub gfx: Option<&'a mut crate::ui::PixelTarget<'a>>,
}

#[derive(Default)]
pub(in crate::ui) struct VisualizerHits {
    pub modes: Vec<(Rect, Visual)>,
    pub split_toggle: Option<Rect>,
    pub dash_headers: Vec<(Rect, usize)>,
    pub plot: Option<Rect>,
    pub frozen_badge: Option<Rect>,
}

fn telemetry_badge(
    visual_state: &VisualState,
    view: &VisualizerView<'_>,
) -> Option<(String, Color)> {
    if visual_state.frozen || view.status != SignalStatus::Playing {
        return None;
    }
    let (_, _, clipping) = visual_state.telemetry()?;
    clipping.then(|| ("CLIP".to_owned(), ERROR))
}

pub(in crate::ui) fn render(
    visual_state: &mut VisualState,
    frame: &mut Frame<'_>,
    area: Rect,
    chassis: Option<ChassisLayout>,
    view: &mut VisualizerView<'_>,
) -> VisualizerHits {
    let mut hits = VisualizerHits::default();
    if area.width == 0 || area.height == 0 {
        return hits;
    }
    if view.status != SignalStatus::Playing {
        visual_state.clear_transitions();
    }

    let telemetry = telemetry_badge(visual_state, view);
    let telemetry_ref = telemetry
        .as_ref()
        .map(|(text, color)| (text.as_str(), *color));

    let top_right = match chassis {
        None => {
            if visual_state.frozen {
                Some(("FROZEN", WARNING))
            } else if area.width >= 56 {
                telemetry_ref
            } else {
                None
            }
        }
        Some(layout) if layout.logo != LogoVariant::None => telemetry_ref,
        Some(_) => None,
    };

    if visual_state.frozen {
        if let Some(layout) = chassis {
            let start_x = layout.area.x.saturating_add(2);
            let end_x = layout.top_x.saturating_sub(1);
            let badge_w = 8u16; // " FROZEN "
            if end_x.saturating_sub(start_x) >= badge_w {
                hits.frozen_badge = Some(Rect::new(end_x - badge_w, layout.area.y, badge_w, 1));
            }
        } else if view.windowed && area.width.saturating_sub(4) >= 8 {
            hits.frozen_badge = Some(Rect::new(area.right().saturating_sub(10), area.y, 8, 1));
        }
    }

    let border_title = if chassis.is_none() && view.windowed {
        let right_reserve = top_right.map_or(4, |(text, _)| crate::ui::display_width(text) + 6);
        let (title, spans, _split_span) = top_border_modes(
            view.visual,
            view.vfd_available,
            view.hidden_visuals,
            view.ascii_mode,
            usize::from(area.width).saturating_sub(right_reserve),
        );
        let title_x = area.x.saturating_add(3);
        let max_x = hits
            .frozen_badge
            .map_or(area.right().saturating_sub(2), |r| r.x.saturating_sub(1));
        for (off, w, mode) in spans {
            let rx = title_x.saturating_add(off);
            if rx < max_x {
                hits.modes
                    .push((Rect::new(rx, area.y, w.min(max_x - rx), 1), mode));
            }
        }
        title
    } else {
        String::new()
    };

    let plot = render_panel_frame(
        frame,
        area,
        chassis,
        view.ascii_mode,
        view.windowed,
        &PanelChrome {
            chassis_title: "Visualizer",
            top_left: &border_title,
            top_right,
            left_bottom: view.left_bottom,
            center_bottom: None,
            frozen: visual_state.frozen,
            focused: true,
            density: view.density,
            hints: view.hints,
        },
    );

    if let Some(layout) = chassis {
        let rule_badge = (layout.logo == LogoVariant::None)
            .then_some(telemetry_ref)
            .flatten();
        let sub_mode_label = match view.visual {
            Visual::Scope if visual_state.channel.is_none() => {
                Some(visual_state.scope_mode.label())
            }
            Visual::Spectrum if visual_state.channel.is_none() => {
                Some(visual_state.spectrum_mode.label())
            }
            Visual::Vfd => Some(visual_state.vfd_mode.label()),
            Visual::Levels => Some(visual_state.levels_mode.label()),
            Visual::Demoscene => Some(visual_state.demoscene_mode.label()),
            _ => None,
        };
        let (modes, split_toggle) = render_mode_rule(
            frame,
            layout.divider_left_rect(),
            view.ascii_mode,
            view.visual,
            view.vfd_available,
            view.hidden_visuals,
            sub_mode_label,
            view.density,
            rule_badge,
        );
        hits.modes = modes;
        hits.split_toggle = split_toggle;
    }

    let plot = crate::ui::density::panel_inner(plot, view.density);
    if plot.height == 0 || plot.width == 0 {
        return hits;
    }
    hits.plot = Some(plot);

    if view.is_hardware_midi {
        if let Some(notes) = view.midi_notes {
            crate::ui::player::midi_histogram(
                frame.buffer_mut(),
                plot,
                notes,
                view.playback_secs,
                view.status == SignalStatus::Playing,
                view.ascii_mode,
            );
        } else if plot.width >= 16 && plot.height >= 2 {
            crate::ui::chrome::render_centered_message(
                frame,
                plot,
                "External MIDI output (no PCM)",
                view.ascii_mode,
                Style::default().fg(ink_flag(view.ascii_mode, MUTED)),
            );
        }
    } else if let Some(channel) = view
        .channel
        .filter(|ch| view.channel_scopes.get(*ch).is_none())
    {
        // A source with no engine tap must say so rather than fall back to the mix.
        crate::ui::chrome::render_centered_message(
            frame,
            plot,
            &format!(
                "Channel {:02} analysis unavailable for this engine",
                channel + 1
            ),
            view.ascii_mode,
            Style::default().fg(ink_flag(view.ascii_mode, MUTED)),
        );
    } else if view.visual == Visual::Keyboard
        && let Some(midi) = view.midi_notes
    {
        let active: Vec<(u8, u8)> = midi
            .viewport(view.playback_secs - 0.05, view.playback_secs + 0.05)
            .filter(|n| {
                n.start_seconds <= view.playback_secs
                    && n.end_seconds >= view.playback_secs
                    && (view.muted_mask & (1_u64 << u64::from(n.channel.min(63)))) == 0
            })
            .map(|n| (n.pitch, n.channel))
            .collect();
        super::extras::render_keyboard(frame.buffer_mut(), plot, &active, view.ascii_mode);
    } else if view.visual == Visual::NoteDots
        && let Some(midi) = view.midi_notes
    {
        super::spectrum::note_dots_midi(
            frame.buffer_mut(),
            plot,
            midi,
            view.playback_secs,
            view.muted_mask,
            view.ascii_mode,
            view.safe_glyphs,
        );
    } else if view.visual == Visual::NoteDots
        && let Some(tracker) = view.tracker_note_dots.as_ref()
    {
        super::spectrum::note_dots_tracker(
            frame.buffer_mut(),
            plot,
            tracker,
            view.ascii_mode,
            view.safe_glyphs,
        );
    } else if view.visual == Visual::Scope
        && let Some(channel) = view.channel
    {
        render_isolated_channel(frame, plot, view, channel);
    } else if view.visual == Visual::Scope
        && visual_state.scope_mode == crate::app::ScopeMode::MultiScope
    {
        render_stacked_scopes(frame, plot, view);
    } else if view.visual == Visual::Vfd
        && let Some(telemetry) = view.vfd_telemetry.as_ref()
    {
        visual_state.render_vfd_plot(plot, telemetry, view.now, view.gfx.as_deref_mut());
    } else if visual_state.has_signal() && view.status != SignalStatus::NoData {
        if view.visual == Visual::Levels
            && !view.channel_vu.is_empty()
            && plot.height >= 10
            && plot.width >= 40
        {
            let main_plot = Rect {
                height: plot.height.saturating_sub(2),
                ..plot
            };
            let peak_row = Rect {
                y: plot.bottom().saturating_sub(2),
                height: 2,
                ..plot
            };
            visual_state.render_active_plot(
                frame,
                main_plot,
                view.status,
                view.now,
                view.gfx.as_deref_mut(),
            );
            render_channel_peaks_row(frame.buffer_mut(), peak_row, view);
        } else {
            visual_state.render_active_plot(
                frame,
                plot,
                view.status,
                view.now,
                view.gfx.as_deref_mut(),
            );
            if view.visual == Visual::Dash {
                hits.dash_headers = super::dash_header_hits(plot, visual_state.dash_panes);
            }
        }
    } else if plot.width >= 16 && plot.height >= 2 {
        crate::ui::chrome::render_centered_message(
            frame,
            plot,
            "No signal",
            view.ascii_mode,
            Style::default().fg(ink_flag(view.ascii_mode, MUTED)),
        );
    }
    hits
}

/// Renders one engine-provided channel tap. Other modes cannot isolate a channel from a
/// short waveform tap, so they say so instead of falling back to the master mix.
fn render_isolated_channel(
    frame: &mut Frame<'_>,
    plot: Rect,
    view: &VisualizerView<'_>,
    channel: usize,
) {
    let label = format!("CH{:02}", channel + 1);
    let muted = (view.muted_mask & (1_u64 << channel.min(63))) != 0;
    let Some(tap) = view.channel_scopes.get(channel) else {
        crate::ui::chrome::render_centered_message(
            frame,
            plot,
            &format!(
                "Channel {:02} waveform unavailable for this engine",
                channel + 1
            ),
            view.ascii_mode,
            Style::default().fg(ink_flag(view.ascii_mode, MUTED)),
        );
        return;
    };
    let header = if muted {
        format!("{label} [MUTED]")
    } else {
        label
    };
    frame.buffer_mut().set_stringn(
        plot.x,
        plot.y,
        &header,
        usize::from(plot.width),
        Style::default().fg(ink_flag(view.ascii_mode, if muted { MUTED } else { FOCUS })),
    );
    let body = Rect {
        y: plot.y + u16::from(plot.height > 2),
        height: plot.height.saturating_sub(1),
        ..plot
    };
    if body.height == 0 {
        return;
    }
    let raw = crate::analysis::scope_trigger::scope_window(tap);
    let mut window = [0.0_f32; 224];
    let target = (usize::from(body.width) * 2).clamp(8, 224);
    let len = if view.trigger {
        crate::analysis::scope_trigger::stabilize_scope_window_into(&raw, target, &mut window)
    } else {
        window[..target].copy_from_slice(&raw[raw.len() - target..]);
        target
    };
    crate::ui::player::scope_mono(
        frame.buffer_mut(),
        body,
        &window[..len],
        view.ascii_mode,
        view.safe_glyphs,
        view.scale,
    );
}

/// Stacked multi-channel trigger-locked oscilloscopes (Corrscope / SidWiz style).
/// Uses a single vertical column when lanes fit comfortably, or splits into two
/// columns on wide terminals for high-channel-count modules.
fn render_stacked_scopes(frame: &mut Frame<'_>, area: Rect, view: &mut VisualizerView<'_>) {
    let ch_total = view.channel_scopes.len().min(64);
    if ch_total == 0 {
        crate::ui::chrome::render_centered_message(
            frame,
            area,
            "Multi-Scope requires per-channel PCM taps from the active engine",
            view.ascii_mode,
            Style::default().fg(ink_flag(view.ascii_mode, MUTED)),
        );
        return;
    }
    if area.width < 12 || area.height < 2 {
        return;
    }

    let min_lane_h: u16 = if area.height >= 12 { 2 } else { 1 };
    let rows_per_col = usize::from(area.height / min_lane_h).max(1);
    let cols: usize = if ch_total > rows_per_col && area.width >= 96 {
        2
    } else {
        1
    };
    let max_lanes = cols * rows_per_col;
    let show = ch_total.min(max_lanes);
    let vis_rows = show.div_ceil(cols).max(1);
    let col_w = area.width / cols as u16;
    let lane_h = (area.height / vis_rows as u16).max(1);

    let div_style = Style::default().fg(ink_flag(view.ascii_mode, DIVIDER));
    let v_line = if view.ascii_mode { "|" } else { "│" };
    let h_line = if view.ascii_mode { "-" } else { "─" };
    if cols == 2 {
        let bx = area.x + col_w;
        if bx < area.right() {
            for ry in area.y..area.bottom() {
                frame.buffer_mut().set_stringn(bx, ry, v_line, 1, div_style);
            }
        }
    }

    let kitty_target = (!view.ascii_mode)
        .then_some(view.gfx.as_deref_mut())
        .flatten();
    type MultiScopeSlot = (Rect, [f32; 224], usize, bool);
    thread_local! {
        static MULTI_SLOTS: RefCell<Vec<MultiScopeSlot>> = const { RefCell::new(Vec::new()) };
    }
    let mut kitty_hasher = DefaultHasher::new();
    if kitty_target.is_some() {
        "multi_scope".hash(&mut kitty_hasher);
        (area.x, area.y, area.width, area.height, show, view.trigger).hash(&mut kitty_hasher);
    }

    MULTI_SLOTS.with(|slots_cell| {
        let mut kitty_slots = slots_cell.borrow_mut();
        kitty_slots.clear();

    for ch in 0..show {
        let col = ch / vis_rows;
        let row = ch % vis_rows;
        let x = area.x + (col as u16) * col_w + u16::from(col > 0);
        let y = area.y + (row as u16) * lane_h;
        let right_edge = if col + 1 == cols {
            area.right()
        } else {
            area.x + ((col + 1) as u16) * col_w
        };
        let bottom_edge = if row + 1 == vis_rows {
            area.bottom()
        } else {
            (y + lane_h).min(area.bottom())
        };
        let inner_w = right_edge.saturating_sub(x);
        let inner_h = bottom_edge.saturating_sub(y);
        if inner_w < 8 || inner_h == 0 {
            continue;
        }

        let has_divider = inner_h >= 3 && row + 1 < vis_rows;
        let scope_h = inner_h.saturating_sub(u16::from(has_divider));
        let muted = (view.muted_mask & (1_u64 << ch.min(63))) != 0;
        let vu = view.channel_vu.get(ch).copied().unwrap_or(0);
        let tap = &view.channel_scopes[ch];
        let ch_active = {
            let mean = tap.iter().copied().sum::<f32>() / (tap.len() as f32);
            tap.iter().any(|&v| (v - mean).abs() > 1e-4)
        } || vu > 0;

        let label = if muted {
            format!("CH{:02} M", ch + 1)
        } else {
            format!("CH{:02}  ", ch + 1)
        };
        let gutter_w: u16 = 7;
        let lbl_style = Style::default()
            .fg(ink_flag(
                view.ascii_mode,
                if muted || !ch_active { MUTED } else { FOCUS },
            ))
            .add_modifier(if !muted && ch_active {
                Modifier::BOLD
            } else {
                Modifier::empty()
            });
        frame.buffer_mut().set_stringn(
            x,
            y + (scope_h / 2),
            &label,
            usize::from(gutter_w.min(inner_w)),
            lbl_style,
        );

        let plot_x = x + gutter_w;
        let plot_w = right_edge.saturating_sub(plot_x);
        if plot_w >= 4 && scope_h >= 1 {
            let raw = crate::analysis::scope_trigger::scope_window(tap);
            let target = (usize::from(plot_w) * 2).clamp(8, 224);
            let mut trig = [0.0_f32; 224];
            let trig_len = if view.trigger {
                crate::analysis::scope_trigger::stabilize_scope_window_into(&raw, target, &mut trig)
            } else {
                trig[..target].copy_from_slice(&raw[raw.len() - target..]);
                target
            };
            let plot_rect = Rect::new(plot_x, y, plot_w, scope_h);
            let active_sig = !muted && ch_active;
            if kitty_target.is_some() {
                active_sig.hash(&mut kitty_hasher);
                for s in trig[..trig_len].iter().step_by(8) {
                    s.to_bits().hash(&mut kitty_hasher);
                }
                kitty_slots.push((plot_rect, trig, trig_len, active_sig));
            } else {
                let col_ink = ink_flag(view.ascii_mode, if active_sig { PLAYING } else { DIVIDER });
                crate::analysis::scope_trigger::render_mini_scope(
                    frame,
                    plot_rect,
                    &trig[..trig_len],
                    col_ink,
                    view.ascii_mode,
                );
            }
        }

        if has_divider {
            let dy = y + scope_h;
            for rx in x..right_edge {
                frame.buffer_mut().set_stringn(rx, dy, h_line, 1, div_style);
            }
        }
    }

    if let Some(target) = kitty_target
        && !kitty_slots.is_empty()
        && let Some((pw, ph)) = target.plot_pixel_dims(area)
        && pw >= 8
        && ph >= 8
    {
        (target.theme as u8).hash(&mut kitty_hasher);
        target.transparent_bg.hash(&mut kitty_hasher);
        (pw, ph).hash(&mut kitty_hasher);
        let content_hash = kitty_hasher.finish();

        thread_local! {
            static MULTI_CACHE: RefCell<(u64, PixelCanvas)> =
                RefCell::new((0, PixelCanvas::default()));
        }

        let rgba = MULTI_CACHE.with(|cell| {
            let mut cache = cell.borrow_mut();
            if cache.0 != content_hash || cache.1.width != pw || cache.1.height != ph {
                let tc = theme_colors(target.theme);
                let bg = if target.transparent_bg {
                    Rgba::TRANSPARENT
                } else {
                    Rgba::rgb(tc.surface)
                };
                cache.1.resize_clear(pw, ph, bg);
                let area_w = u32::from(area.width).max(1);
                let area_h = u32::from(area.height).max(1);
                let zero_col = Rgba::with_alpha(tc.divider, 90);
                for (rect, trig, trig_len, active_sig) in kitty_slots.iter() {
                    let rx = u32::from(rect.x.saturating_sub(area.x));
                    let ry = u32::from(rect.y.saturating_sub(area.y));
                    let x0 = rx * pw / area_w;
                    let y0 = ry * ph / area_h;
                    let x1 = (rx + u32::from(rect.width)) * pw / area_w;
                    let y1 = (ry + u32::from(rect.height)) * ph / area_h;
                    let w = x1.saturating_sub(x0);
                    let h = y1.saturating_sub(y0);
                    let col = if *active_sig {
                        Rgba::rgb(tc.playing)
                    } else {
                        Rgba::with_alpha(tc.divider, 180)
                    };
                    draw_channel_scope_into(
                        &mut cache.1,
                        x0,
                        y0,
                        w,
                        h,
                        &trig[..*trig_len],
                        col,
                        zero_col,
                    );
                }
                cache.0 = content_hash;
                cache.1.commit_shared()
            } else {
                cache.1.share_unchanged()
            }
        });

        target.frame_gfx.push(GraphicPlacement {
            slot: GraphicSlot::ChannelGrid,
            area,
            content_hash,
            width: pw,
            height: ph,
            opaque: !target.transparent_bg,
            rgba,
        });
    }
    });
}

/// One lane per channel, marker at the note the engine reports for that channel.
pub(in crate::ui) struct TrackerChannelsView<'a, 'b> {
    pub ascii_mode: bool,
    pub channel_scopes: &'a [[f32; CHANNEL_SCOPE_SAMPLES]],
    pub channel_vu: &'a [u8],
    pub total_channels: usize,
    pub muted_mask: u64,
    pub gfx: Option<&'b mut crate::ui::PixelTarget<'b>>,
}

pub(in crate::ui) fn render_pitch_lanes(
    frame: &mut Frame<'_>,
    plot: Rect,
    channel_notes: &[crate::audio::tracker::ChannelTelemetry],
    muted_mask: u64,
    channel_focus: Option<usize>,
    ascii_mode: bool,
) {
    if channel_notes.is_empty() {
        crate::ui::chrome::render_centered_message(
            frame,
            plot,
            "Pitch lanes need channel note telemetry from the engine",
            ascii_mode,
            Style::default().fg(ink_flag(ascii_mode, MUTED)),
        );
        return;
    }
    let lanes = channel_notes.len().min(usize::from(plot.height)).max(1);
    let label_w = 5u16;
    let note_w = if plot.width >= 60 { 5 } else { 0 };
    let axis_w = plot.width.saturating_sub(label_w + note_w + 1);
    if axis_w < 8 {
        return;
    }
    let marker = if ascii_mode { 'o' } else { '●' };
    let line_ch = if ascii_mode { '-' } else { '·' };
    for (channel, telemetry) in channel_notes.iter().enumerate().take(lanes) {
        let y = plot.y + u16::try_from(channel).unwrap_or(0);
        let muted = (muted_mask & (1_u64 << channel.min(63))) != 0;
        let color = if muted {
            MUTED
        } else if Some(channel) == channel_focus {
            FOCUS
        } else {
            PLAYING
        };
        let fg_style = Style::default().fg(ink_flag(ascii_mode, color));
        frame.buffer_mut().set_stringn(
            plot.x,
            y,
            format!("CH{:02}", channel + 1),
            usize::from(label_w),
            fg_style,
        );
        let note = telemetry.note.filter(|_| telemetry.active && !muted);
        let marker_col = note.map(|pitch| {
            usize::from(axis_w.saturating_sub(1)) * usize::from(pitch.min(127)) / 127
        });
        let buf = frame.buffer_mut();
        for col in 0..usize::from(axis_w) {
            if let Some(cell) = buf.cell_mut((plot.x + label_w + col as u16, y)) {
                cell.set_char(if marker_col == Some(col) {
                    marker
                } else {
                    line_ch
                })
                .set_style(fg_style);
            }
        }
        if note_w > 0 {
            let name = note.map_or_else(String::new, |pitch| {
                format!(
                    "{}{}",
                    crate::ui::timeline::PITCHES[usize::from(pitch % 12)],
                    pitch / 12
                )
            });
            buf.set_stringn(
                plot.x + label_w + axis_w,
                y,
                &name,
                usize::from(note_w),
                fg_style,
            );
        }
    }
}

pub(in crate::ui) fn render_channel_scopes_grid(
    frame: &mut Frame<'_>,
    area: Rect,
    view: &mut TrackerChannelsView<'_, '_>,
) {
    let ch_total = view.channel_scopes.len().max(view.total_channels).min(64);
    if ch_total == 0 {
        crate::ui::chrome::render_centered_message(
            frame,
            area,
            "Play a tracker module for per-channel oscilloscopes",
            view.ascii_mode,
            Style::default().fg(ink_flag(view.ascii_mode, MUTED)),
        );
        return;
    }
    let cols = if ch_total <= 4 && area.width >= 72 && area.height >= 14 {
        2
    } else if area.width >= 120 {
        4
    } else if area.width >= 72
        || (area.width >= 44 && ch_total > usize::from(area.height / 3).max(1))
    {
        2
    } else {
        1
    };
    let rows = ch_total.div_ceil(cols).max(1);
    let cell_w = area.width / cols as u16;
    // Rows after the first reserve 1 row for the horizontal divider, so each slot
    // needs at least 3 rows (1 divider + 1 header + 1 scope) to avoid `inner_h < 2`.
    let cell_h = (area.height / rows as u16).max(3);
    let max_cells = cols * usize::from(area.height / cell_h).max(1);
    let show = ch_total.min(max_cells);
    let has_pcm = !view.channel_scopes.is_empty();
    let div_style = Style::default().fg(ink_flag(view.ascii_mode, DIVIDER));
    let v_line = if view.ascii_mode { "|" } else { "│" };
    let h_line = if view.ascii_mode { "-" } else { "─" };
    let cross = if view.ascii_mode { "+" } else { "┼" };
    let vis_rows = show.div_ceil(cols);

    for col in 1..cols {
        let bx = area.x + (col as u16) * cell_w;
        if bx < area.right() {
            for ry in area.y..area.bottom() {
                frame.buffer_mut().set_stringn(bx, ry, v_line, 1, div_style);
            }
        }
    }
    for row in 1..vis_rows {
        let by = area.y + (row as u16) * cell_h;
        if by < area.bottom() {
            for rx in area.x..area.right() {
                let is_cross = (1..cols).any(|c| area.x + (c as u16) * cell_w == rx);
                frame.buffer_mut().set_stringn(
                    rx,
                    by,
                    if is_cross { cross } else { h_line },
                    1,
                    div_style,
                );
            }
        }
    }

    let kitty_target = (!view.ascii_mode && has_pcm)
        .then_some(view.gfx.as_deref_mut())
        .flatten();
    let mut kitty_slots: Vec<(Rect, [f32; 224], usize, bool)> = Vec::new();
    let mut kitty_hasher = DefaultHasher::new();
    if kitty_target.is_some() {
        "ch_grid".hash(&mut kitty_hasher);
        (area.x, area.y, area.width, area.height, show).hash(&mut kitty_hasher);
    }

    for ch in 0..show {
        let col = ch % cols;
        let row = ch / cols;
        let x = area.x + (col as u16) * cell_w + u16::from(col > 0);
        let y = area.y + (row as u16) * cell_h + u16::from(row > 0);
        let right_edge = if col + 1 == cols {
            area.right()
        } else {
            area.x + ((col + 1) as u16) * cell_w
        };
        let bottom_edge = if row + 1 == vis_rows {
            area.bottom()
        } else {
            area.y + ((row + 1) as u16) * cell_h
        };
        let inner_w = right_edge.saturating_sub(x);
        let inner_h = bottom_edge.saturating_sub(y);
        if inner_w < 4 || inner_h < 2 {
            break;
        }

        let muted = (view.muted_mask & (1_u64 << ch)) != 0;
        let vu = view.channel_vu.get(ch).copied().unwrap_or(0);
        let ch_active = if has_pcm {
            view.channel_scopes.get(ch).is_some_and(|s| {
                let mean = s.iter().copied().sum::<f32>() / (s.len() as f32);
                s.iter().any(|&v| (v - mean).abs() > 1e-4)
            }) || vu > 0
        } else {
            vu > 0
        };
        let hdr_color = if muted || !ch_active { MUTED } else { FOCUS };
        let label = if muted {
            format!("Ch{:02} [M]", ch + 1)
        } else {
            format!("Ch{:02}", ch + 1)
        };
        frame.buffer_mut().set_stringn(
            x + 1,
            y,
            &label,
            usize::from(inner_w.saturating_sub(2)),
            Style::default().fg(ink_flag(view.ascii_mode, hdr_color)),
        );
        let label_end = x + 1 + (label.len() as u16) + 1;
        let vu_w = right_edge.saturating_sub(label_end + 1).min(12);
        if vu_w >= 4 {
            let frac = if muted { 0.0 } else { f32::from(vu) / 255.0 };
            crate::ui::fx::render_subcell_bar(
                frame.buffer_mut(),
                label_end,
                y,
                vu_w,
                frac,
                None,
                view.ascii_mode,
            );
        }

        let plot_h = inner_h.saturating_sub(1);
        let plot_w = inner_w.saturating_sub(2);
        if plot_w >= 4 && plot_h >= 1 {
            if has_pcm {
                if let Some(raw) = view.channel_scopes.get(ch) {
                    let mut trig = [0.0_f32; 224];
                    let trig_len = crate::analysis::scope_trigger::stabilize_scope_window_into(
                        &crate::analysis::scope_trigger::scope_window(raw),
                        usize::from(plot_w) * 2,
                        &mut trig,
                    );
                    if kitty_target.is_some() {
                        let plot_rect = Rect::new(x + 1, y + 1, plot_w, plot_h);
                        let active_sig = !muted && ch_active;
                        active_sig.hash(&mut kitty_hasher);
                        for s in trig[..trig_len].iter().step_by(8) {
                            s.to_bits().hash(&mut kitty_hasher);
                        }
                        kitty_slots.push((plot_rect, trig, trig_len, active_sig));
                    } else {
                        let col_ink = ink_flag(
                            view.ascii_mode,
                            if muted || !ch_active {
                                DIVIDER
                            } else {
                                crate::ui::PLAYING
                            },
                        );
                        crate::analysis::scope_trigger::render_mini_scope(
                            frame,
                            Rect::new(x + 1, y + 1, plot_w, plot_h),
                            &trig[..trig_len],
                            col_ink,
                            view.ascii_mode,
                        );
                    }
                }
            } else {
                let frac = f32::from(vu) / 255.0;
                crate::ui::fx::render_subcell_bar(
                    frame.buffer_mut(),
                    x + 1,
                    y + 1,
                    plot_w.min(16),
                    frac,
                    None,
                    view.ascii_mode,
                );
            }
        }
    }

    if let Some(target) = kitty_target
        && !kitty_slots.is_empty()
        && let Some((pw, ph)) = target.plot_pixel_dims(area)
        && pw >= 8
        && ph >= 8
    {
        (target.theme as u8).hash(&mut kitty_hasher);
        target.transparent_bg.hash(&mut kitty_hasher);
        (pw, ph).hash(&mut kitty_hasher);
        let content_hash = kitty_hasher.finish();

        thread_local! {
            static CACHE: RefCell<(u64, PixelCanvas)> = RefCell::new((0, PixelCanvas::default()));
        }

        let rgba = CACHE.with(|cell| {
            let mut cache = cell.borrow_mut();
            if cache.0 != content_hash || cache.1.width != pw || cache.1.height != ph {
                let tc = theme_colors(target.theme);
                let bg = if target.transparent_bg {
                    Rgba::TRANSPARENT
                } else {
                    Rgba::rgb(tc.surface)
                };
                cache.1.resize_clear(pw, ph, bg);
                let area_w = u32::from(area.width).max(1);
                let area_h = u32::from(area.height).max(1);
                let zero_col = Rgba::with_alpha(tc.divider, 90);
                for (rect, trig, trig_len, active_sig) in kitty_slots.iter() {
                    let rx = u32::from(rect.x.saturating_sub(area.x));
                    let ry = u32::from(rect.y.saturating_sub(area.y));
                    let x0 = rx * pw / area_w;
                    let y0 = ry * ph / area_h;
                    let x1 = (rx + u32::from(rect.width)) * pw / area_w;
                    let y1 = (ry + u32::from(rect.height)) * ph / area_h;
                    let w = x1.saturating_sub(x0);
                    let h = y1.saturating_sub(y0);
                    let col = if *active_sig {
                        Rgba::rgb(tc.playing)
                    } else {
                        Rgba::with_alpha(tc.divider, 180)
                    };
                    draw_channel_scope_into(
                        &mut cache.1,
                        x0,
                        y0,
                        w,
                        h,
                        &trig[..*trig_len],
                        col,
                        zero_col,
                    );
                }
                cache.0 = content_hash;
                cache.1.commit_shared()
            } else {
                cache.1.share_unchanged()
            }
        });

        target.frame_gfx.push(GraphicPlacement {
            slot: GraphicSlot::ChannelGrid,
            area,
            content_hash,
            width: pw,
            height: ph,
            opaque: !target.transparent_bg,
            rgba,
        });
    }
}

fn render_channel_peaks_row(
    buf: &mut ratatui::buffer::Buffer,
    area: Rect,
    view: &VisualizerView<'_>,
) {
    if area.height < 2 || area.width < 12 || view.channel_vu.is_empty() {
        return;
    }
    let div_ch = if view.ascii_mode { "-" } else { "─" };
    let div_style = Style::default().fg(ink_flag(view.ascii_mode, DIVIDER));
    for x in area.x..area.right() {
        if let Some(c) = buf.cell_mut((x, area.y)) {
            c.set_symbol(div_ch).set_style(div_style);
        }
    }
    let y = area.y + 1;
    let hdr = "CH PEAKS ";
    buf.set_stringn(
        area.x,
        y,
        hdr,
        usize::from(area.width),
        Style::default().fg(ink_flag(view.ascii_mode, MUTED)),
    );
    let mut x = area.x + hdr.len() as u16;
    let bars = if view.ascii_mode {
        ['.', ':', '-', '=', '+', '*', '#']
    } else {
        ['·', '▁', '▂', '▄', '▅', '▆', '█']
    };
    for (ch, &vu) in view.channel_vu.iter().enumerate() {
        if x + 4 > area.right() {
            break;
        }
        let muted = ch < 64 && (view.muted_mask & (1_u64 << ch)) != 0;
        let glyph = if muted {
            'M'
        } else {
            let idx = (usize::from(vu) * (bars.len() - 1) / 255).min(bars.len() - 1);
            bars[idx]
        };
        let slot = format!("{:02}{glyph} ", ch + 1);
        let color = if muted {
            DIVIDER
        } else if vu >= 220 {
            WARNING
        } else if vu > 0 {
            PLAYING
        } else {
            MUTED
        };
        buf.set_stringn(
            x,
            y,
            &slot,
            usize::from(area.right().saturating_sub(x)),
            Style::default().fg(ink_flag(view.ascii_mode, color)),
        );
        x += 4;
    }
}

fn mode_strip_width(
    modes: &[(Visual, &str, &str)],
    visual: Visual,
    compact: bool,
    gap: usize,
    show_groups: bool,
) -> usize {
    let mut w = 2usize; // leading "─ "
    for (idx, (mode, full, short)) in modes.iter().enumerate() {
        if idx > 0 {
            let prev = modes[idx - 1].0;
            w += if show_groups && mode_group(*mode) != mode_group(prev) {
                gap + 1 + gap
            } else {
                gap
            };
        }
        let label = if compact { *short } else { *full };
        w += display_width(label) + if visual == *mode { 2 } else { 0 };
    }
    w
}

#[allow(clippy::too_many_arguments)]
fn render_mode_rule(
    frame: &mut Frame<'_>,
    area: Rect,
    ascii_mode: bool,
    visual: Visual,
    vfd_available: bool,
    hidden_visuals: &[Visual],
    sub_mode_label: Option<&str>,
    density: UiDensity,
    badge: Option<(&str, Color)>,
) -> (Vec<(Rect, Visual)>, Option<Rect>) {
    let modes = visible_modes(vfd_available, hidden_visuals);
    let mut hits = Vec::new();
    if area.width == 0 || area.height == 0 {
        return (hits, None);
    }
    let avail = usize::from(area.width);
    let badge_text = badge.map(|(text, color)| (format!(" {text} "), color));
    let badge_w = badge_text.as_ref().map_or(0, |(t, _)| display_width(t));
    let badge_reserve = if badge_w > 0 { badge_w + 3 } else { 1 };
    let sub_text = sub_mode_label.map(|lbl| format!(" [L: {lbl}] "));
    let sub_w = sub_text.as_ref().map_or(0, |t| display_width(t));
    let sub_reserve = if sub_w > 0 { sub_w + 2 } else { 0 };

    let base_gap = match density {
        UiDensity::Compact => 1usize,
        UiDensity::Normal => 2usize,
        UiDensity::Relaxed => {
            if area.width >= 110 {
                2
            } else {
                1
            }
        }
    };

    let budget_with_sub = avail.saturating_sub(badge_reserve + sub_reserve);
    let (compact, mode_gap, show_groups) =
        if mode_strip_width(&modes, visual, false, base_gap, true) <= budget_with_sub {
            (false, base_gap, true)
        } else if mode_strip_width(&modes, visual, false, 1, true) <= budget_with_sub {
            (false, 1, true)
        } else if mode_strip_width(&modes, visual, false, 1, false) <= budget_with_sub {
            (false, 1, false)
        } else if mode_strip_width(&modes, visual, true, base_gap, true) <= budget_with_sub {
            (true, base_gap, true)
        } else if mode_strip_width(&modes, visual, true, 1, true) <= budget_with_sub {
            (true, 1, true)
        } else {
            (true, 1, false)
        };

    let mode_gap_str = " ".repeat(mode_gap);
    let sep_char = if ascii_mode { "|" } else { "·" };
    let sep_str = format!("{mode_gap_str}{sep_char}{mode_gap_str}");
    let rule_ch = if ascii_mode { "-" } else { "─" };
    let mut spans = vec![Span::styled(
        format!("{rule_ch} "),
        Style::default().fg(ink_flag(ascii_mode, DIVIDER)),
    )];
    let mut used = 2usize;

    for (idx, (mode, full, short)) in modes.iter().enumerate() {
        if idx > 0 {
            let prev = modes[idx - 1].0;
            if show_groups && mode_group(*mode) != mode_group(prev) {
                spans.push(Span::styled(
                    sep_str.clone(),
                    Style::default().fg(ink_flag(ascii_mode, DIVIDER)),
                ));
                used += mode_gap + 1 + mode_gap;
            } else {
                spans.push(Span::raw(mode_gap_str.clone()));
                used += mode_gap;
            }
        }
        let label = if compact { *short } else { *full };
        let start_x = area
            .x
            .saturating_add(u16::try_from(used).unwrap_or(u16::MAX));
        let w = if visual == *mode {
            let pill = format!("[{label}]");
            let w = display_width(&pill);
            used += w;
            spans.push(Span::styled(
                pill,
                Style::default()
                    .fg(ink_flag(ascii_mode, FOCUS))
                    .add_modifier(Modifier::BOLD),
            ));
            w
        } else {
            let w = display_width(label);
            used += w;
            spans.push(Span::styled(
                label,
                Style::default().fg(ink_flag(ascii_mode, MUTED)),
            ));
            w
        };
        if start_x < area.right() {
            hits.push((
                Rect::new(
                    start_x,
                    area.y,
                    u16::try_from(w)
                        .unwrap_or(u16::MAX)
                        .min(area.right().saturating_sub(start_x)),
                    1,
                ),
                *mode,
            ));
        }
    }

    let mut split_hit = None;
    let mut rem = avail.saturating_sub(used);

    let draw_sub = sub_w > 0 && rem > sub_w + badge_reserve;
    let right_reserve = if draw_sub {
        sub_w + if badge_w > 0 { badge_w + 2 } else { 1 }
    } else if badge_w > 0 {
        badge_w + 2
    } else {
        0
    };

    if right_reserve > 0 && rem > right_reserve {
        let fill = rem.saturating_sub(right_reserve + 1);
        spans.push(Span::raw(" "));
        used += 1;
        if fill > 0 {
            spans.push(Span::styled(
                rule_ch.repeat(fill),
                Style::default().fg(ink_flag(ascii_mode, DIVIDER)),
            ));
            used += fill;
        }
        if draw_sub && let Some(text) = sub_text {
            let sx = area
                .x
                .saturating_add(u16::try_from(used).unwrap_or(u16::MAX));
            let sw = display_width(&text);
            spans.push(Span::styled(
                text,
                Style::default()
                    .fg(ink_flag(ascii_mode, PLAYING))
                    .add_modifier(Modifier::BOLD),
            ));
            split_hit = Some(Rect::new(
                sx,
                area.y,
                u16::try_from(sw)
                    .unwrap_or(u16::MAX)
                    .min(area.right().saturating_sub(sx)),
                1,
            ));
            used += sw;
        }
        if let Some((text, color)) = badge_text {
            spans.push(Span::styled(
                text,
                Style::default()
                    .fg(ink_flag(ascii_mode, color))
                    .add_modifier(Modifier::BOLD),
            ));
            used += badge_w;
        }
        rem = avail.saturating_sub(used);
        if rem > 0 {
            spans.push(Span::styled(
                rule_ch.repeat(rem),
                Style::default().fg(ink_flag(ascii_mode, DIVIDER)),
            ));
        }
    } else if rem > 1 {
        spans.push(Span::raw(" "));
        spans.push(Span::styled(
            rule_ch.repeat(rem - 1),
            Style::default().fg(ink_flag(ascii_mode, DIVIDER)),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), area);
    (hits, split_hit)
}

type TopBorderModes = (String, Vec<(u16, u16, Visual)>, Option<(u16, u16)>);

fn top_border_modes(
    visual: Visual,
    vfd_available: bool,
    hidden_visuals: &[Visual],
    _ascii_mode: bool,
    width: usize,
) -> TopBorderModes {
    let modes = visible_modes(vfd_available, hidden_visuals);
    let full_needed = modes
        .iter()
        .map(|(m, full, _)| display_width(full) + if visual == *m { 2 } else { 0 })
        .sum::<usize>()
        + (modes.len().saturating_sub(1)) * 2;
    let compact = full_needed > width;
    let mut offset = 0usize;
    let mut parts = Vec::with_capacity(modes.len() + 1);
    let mut spans = Vec::with_capacity(modes.len());
    for (idx, (m, full, short)) in modes.iter().enumerate() {
        if idx > 0 {
            offset += 2;
        }
        let l = if compact { *short } else { *full };
        let part = if visual == *m {
            format!("[{l}]")
        } else {
            l.to_owned()
        };
        let w = display_width(&part);
        spans.push((
            u16::try_from(offset).unwrap_or(u16::MAX),
            u16::try_from(w).unwrap_or(u16::MAX),
            *m,
        ));
        offset += w;
        parts.push(part);
    }
    (parts.join("  "), spans, None)
}
