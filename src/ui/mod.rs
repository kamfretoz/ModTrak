use crate::{
    app::{ActiveTab, App},
    audio::{Snapshot, State},
};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Style},
    widgets::{Block, Borders, Paragraph},
};
use std::time::{Duration, Instant};

pub(crate) mod animations;
pub(crate) mod density;
pub(crate) mod graphics;
pub(crate) mod hit_map;
pub(crate) mod layout;
mod library;
pub(crate) mod modals;
pub mod patterns;
pub mod player;
pub(crate) mod shell;
pub mod terminal;
pub(crate) mod text;
pub(crate) mod theme;
mod views;
pub(crate) mod widgets;

pub(crate) use animations as fx;
pub(crate) use animations::motion;
pub use graphics::inline as kitty;
pub use graphics::inline::KittySupport;
pub(crate) use graphics::{
    inline::{CellPixelSize, GraphicSlot, GraphicsFrame, PixelTarget},
    pixel_canvas,
};
pub use patterns as timeline;
pub use terminal as presenter;
pub use theme::{ColorDepth, TerminalCapabilities, TerminalHints};
pub(crate) use theme::{builtin_palette, set_custom_palette};
pub use views::queue as playlist;
pub(crate) use views::{help, logs, settings};
pub(crate) use widgets::scroll;

pub(in crate::ui) use graphics::halfblock;
pub(in crate::ui) use layout as chassis;
pub(in crate::ui) use modals as overlays;
pub(in crate::ui) use shell as window;
pub(in crate::ui) use theme as palette;
pub(in crate::ui) use widgets::{
    breadcrumbs as browse_strip, filter_bar, frame as chrome, hints as legend,
};

pub(in crate::ui) use library::{sources as library_sources, split as library_windows};
pub(in crate::ui) use patterns::{frame as timeline_panel, inspector as timeline_inspector};
pub(in crate::ui) use player::{deck as player_deck, transport, visualizer as visualizer_panel};
pub(in crate::ui) use views::{files as browser, info as info_panel, playlists, soundfont};

pub(in crate::ui) use chrome::rounded_block_flags;
pub(in crate::ui) use palette::{
    DIVIDER, ERROR, FOCUS, INFO, MUTED, PLAYING, SIGNAL_LOW, SURFACE, TEXT, WARNING,
};
pub(in crate::ui) use text::{clip_ellipsis, display_width, safe_text};

pub(in crate::ui) fn rounded_block(
    app: &App,
    borders: Borders,
    color: Color,
    active: bool,
) -> Block<'static> {
    rounded_block_flags(app.ascii_mode, borders, color, active)
}

pub(in crate::ui) const fn is_plain_color(app: &App) -> bool {
    app.ascii_mode || matches!(app.color_depth, ColorDepth::Ansi16 | ColorDepth::Default)
}

pub(in crate::ui) const fn ink(app: &App, color: Color) -> Color {
    chrome::ink_flag(app.ascii_mode, color)
}

pub(in crate::ui) fn density_inner(area: Rect, density: crate::persistence::UiDensity) -> Rect {
    density::panel_inner(area, density)
}

pub(crate) fn info_line_count(app: &App) -> usize {
    overlays::info_line_count(app)
}

pub fn render(frame: &mut Frame<'_>, app: &mut App) {
    render_at(frame, app, Instant::now());
}

/// Renders a centered startup splash screen when cold-boot initialization exceeds the grace period.
pub fn render_startup_splash(frame: &mut Frame<'_>, app: &App, elapsed: Duration, status: &str) {
    use ratatui::text::{Line, Span};

    let area = frame.area();
    if area.width == 0 || area.height == 0 {
        return;
    }

    let transparent = app.transparent_bg && !is_plain_color(app);
    let base = if app.ascii_mode {
        Style::default()
    } else if transparent {
        Style::default().fg(TEXT)
    } else {
        Style::default().bg(SURFACE).fg(TEXT)
    };
    frame.render_widget(Block::default().style(base), area);

    let (logo_lines, logo_width, is_title_fallback): (&[&str], u16, bool) =
        if area.width >= chassis::FULL_LOGO_WIDTH.saturating_add(4) && area.height >= 13 {
            (&chassis::FULL_LOGO, chassis::FULL_LOGO_WIDTH, false)
        } else if area.width >= chassis::COMPACT_LOGO_WIDTH.saturating_add(4) && area.height >= 11 {
            (&chassis::COMPACT_LOGO, chassis::COMPACT_LOGO_WIDTH, false)
        } else if area.width >= 15 {
            (&["M O D T R A K"], 13, true)
        } else {
            (&["MODTRAK"], 7, true)
        };

    let logo_h = logo_lines.len() as u16;
    let show_gap = area.height >= logo_h.saturating_add(4);
    let show_status = area.height >= logo_h.saturating_add(2);
    let show_hint = area.height >= logo_h.saturating_add(5) && area.width >= 26;
    let total_h = logo_h + u16::from(show_gap) + u16::from(show_status) + u16::from(show_hint);

    let mut y = area
        .y
        .saturating_add(area.height.saturating_sub(total_h) / 2);
    let logo_style = if is_title_fallback {
        Style::default()
            .fg(ink(app, FOCUS))
            .add_modifier(ratatui::style::Modifier::BOLD)
    } else {
        Style::default().fg(ink(app, FOCUS))
    };

    let buf = frame.buffer_mut();
    let logo_x = area
        .x
        .saturating_add(area.width.saturating_sub(logo_width) / 2);
    for row in logo_lines {
        if y >= area.bottom() {
            break;
        }
        let clipped = clip_ellipsis(row, usize::from(area.width), app.ascii_mode);
        buf.set_string(logo_x, y, clipped, logo_style);
        y = y.saturating_add(1);
    }

    if show_gap {
        y = y.saturating_add(1);
    }

    if show_status && y < area.bottom() {
        let spinner = if app.visual_state.reduced_motion {
            if app.ascii_mode || app.safe_glyphs {
                "*"
            } else {
                "•"
            }
        } else if app.ascii_mode || app.safe_glyphs {
            const ASCII_SPIN: [&str; 4] = ["-", "\\", "|", "/"];
            ASCII_SPIN[((elapsed.as_millis() / 80) as usize) % ASCII_SPIN.len()]
        } else {
            const BRAILLE_SPIN: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
            BRAILLE_SPIN[((elapsed.as_millis() / 80) as usize) % BRAILLE_SPIN.len()]
        };
        let raw_status = format!("{spinner} {status}");
        let status_clipped = clip_ellipsis(&raw_status, usize::from(area.width), app.ascii_mode);
        let status_w = u16::try_from(display_width(&status_clipped)).unwrap_or(area.width);
        let status_x = area
            .x
            .saturating_add(area.width.saturating_sub(status_w) / 2);
        let spinner_prefix = format!("{spinner} ");
        let spinner_w = display_width(&spinner_prefix);
        if display_width(&status_clipped) > spinner_w {
            let line = Line::from(vec![
                Span::styled(spinner, Style::default().fg(ink(app, FOCUS))),
                Span::raw(" "),
                Span::styled(
                    clip_ellipsis(
                        status,
                        usize::from(area.width).saturating_sub(spinner_w),
                        app.ascii_mode,
                    ),
                    Style::default().fg(ink(app, TEXT)),
                ),
            ]);
            buf.set_line(status_x, y, &line, area.width);
        } else {
            buf.set_string(
                status_x,
                y,
                status_clipped,
                Style::default().fg(ink(app, TEXT)),
            );
        }
        y = y.saturating_add(1);
    }

    if show_hint && y < area.bottom() {
        let hint = "Press q or Ctrl+C to quit";
        let hint_w = u16::try_from(display_width(hint)).unwrap_or(area.width);
        let hint_x = area.x.saturating_add(area.width.saturating_sub(hint_w) / 2);
        buf.set_string(hint_x, y, hint, Style::default().fg(ink(app, MUTED)));
    }

    palette::apply_theme(frame, app.theme);
    app.color_depth.apply(frame);
    if app.safe_glyphs && !app.ascii_mode {
        palette::apply_safe_glyphs(frame);
    }
}

pub fn render_at(frame: &mut Frame<'_>, app: &mut App, now: Instant) {
    app.hit_map.clear();
    app.graphics_frame.clear();
    let effective_reduced_motion =
        app.visual_state.reduced_motion || app.low_bandwidth_console || app.load_degraded;
    app.ui_fx.sync_tab(app.active_tab);
    app.ui_fx.sync_theme(app.theme);
    use crate::persistence::DeckPanelPolicy;
    let want_mini_viz = app.deck_panel_policy == DeckPanelPolicy::KeyHints
        || (!app.ascii_mode
            && match app.deck_panel_policy {
                DeckPanelPolicy::Auto => {
                    app.deck_center_mode != fx::DeckCenterMode::Off
                        && !matches!(app.active_tab, ActiveTab::Visualizer | ActiveTab::Timeline)
                }
                DeckPanelPolicy::MiniVisualizer => true,
                DeckPanelPolicy::KeyHints | DeckPanelPolicy::Telemetry | DeckPanelPolicy::Off => {
                    false
                }
            });
    app.ui_fx.sync_mini_viz(want_mini_viz, app.deck_center_mode);
    app.ui_fx.tick(
        now,
        effective_reduced_motion,
        app.ascii_mode,
        app.visual_deck,
        app.split_view,
    );
    let emphasis = app.border_motion.advance(
        app.active_tab,
        app.split_view,
        app.split_source,
        app.focus,
        now,
        effective_reduced_motion
            || app.ascii_mode
            || !matches!(app.color_depth, ColorDepth::TrueColor | ColorDepth::Ansi256),
    );
    let area = frame.area();
    let transparent = app.transparent_bg && !is_plain_color(app);
    let base = if app.ascii_mode {
        Style::default()
    } else if transparent {
        Style::default().fg(TEXT)
    } else {
        Style::default().bg(SURFACE).fg(TEXT)
    };
    frame.render_widget(Block::default().style(base), area);
    let snapshot = app
        .controller
        .as_ref()
        .map(|controller| controller.current());
    let fault = app
        .controller
        .as_ref()
        .and_then(|c| c.stats())
        .is_some_and(|s| s.fault.is_some());
    let transport_state = transport::TransportState::from_snapshot(snapshot.as_ref(), fault);
    let error = snapshot_error(snapshot.as_ref(), fault).unwrap_or_else(|| app.message.clone());

    if area.width < 20 || area.height < 3 {
        render_micro_screen(frame, app, area, transport_state.label());
        return;
    }
    if app.mini_mode || area.height < 6 {
        render_mini_player(frame, app, area, snapshot.as_ref(), transport_state.label());
        if !matches!(app.overlay, crate::app::Overlay::None) {
            modals::render(frame, app, area);
        }
        palette::apply_theme(frame, app.theme);
        app.color_depth.apply(frame);
        if app.safe_glyphs && !app.ascii_mode {
            palette::apply_safe_glyphs(frame);
        }
        return;
    }

    let title = track_title(app, snapshot.as_ref());
    let (footer_msg, status_color) =
        build_footer_status(app, snapshot.as_ref(), fault, &error, now);
    let left_bottom = (!footer_msg.is_empty()).then_some((footer_msg.as_str(), status_color));

    legend::begin_frame(app.deck_panel_policy == DeckPanelPolicy::KeyHints);
    let shell = window::render(frame, app, &footer_msg);

    let elapsed = snapshot.as_ref().map_or(Duration::ZERO, |s| {
        crate::secs_to_duration(s.song_frame as f64 / f64::from(s.sample_rate))
    });
    let total = snapshot
        .as_ref()
        .and_then(|s| s.duration)
        .map(crate::secs_to_duration);
    let transport_data = player::Transport {
        elapsed,
        total,
        volume: snapshot.as_ref().map_or(0.0, |s| s.gain),
        muted: snapshot.as_ref().is_some_and(|s| s.muted),
    };
    let signal = app.signal_status();
    let levels = if app.dsp.is_some() {
        (!transport_data.muted
            && matches!(
                signal,
                player::SignalStatus::Playing | player::SignalStatus::Paused
            ))
        .then_some(app.dsp_levels)
        .filter(|values| values.peak.iter().any(|value| *value > 0.0))
    } else {
        app.analyzer
            .as_ref()
            .filter(|_| {
                !transport_data.muted
                    && matches!(
                        signal,
                        player::SignalStatus::Playing | player::SignalStatus::Paused
                    )
            })
            .map(|analyzer| analyzer.levels())
            .filter(|values| values.peak.iter().any(|value| *value > 0.0))
    };
    let mini_eq = app.visual_state.mini_eq(signal);
    app.ui_fx.sync_audio(
        signal == player::SignalStatus::Playing,
        snapshot
            .as_ref()
            .filter(|s| s.track.is_some())
            .map(|s| s.generation.0),
        levels,
        mini_eq,
    );

    let timeline_chip_active = app.active_tab == ActiveTab::Timeline
        && app
            .timeline
            .target
            .as_ref()
            .is_some_and(|(p, _)| crate::library::import::is_chip_extension(p));
    let deck_chip_pianoroll = app.visual_deck
        && app.deck_panel_policy != crate::persistence::DeckPanelPolicy::Off
        && app.deck_center_mode == fx::DeckCenterMode::PianoRoll
        && snapshot
            .as_ref()
            .and_then(|s| s.track.as_ref())
            .is_some_and(|t| crate::library::import::is_chip_extension(t.path()));
    let scopes_wanted = timeline_chip_active
        || deck_chip_pianoroll
        || (app.active_tab == ActiveTab::Visualizer
            && (matches!(
                app.visual,
                crate::app::Visual::NoteDots | crate::app::Visual::Keyboard
            ) || (app.visual == crate::app::Visual::Scope
                && app.visual_scope_mode == crate::app::ScopeMode::MultiScope)))
        || (app.animating_allowed()
            && ((app.active_tab == ActiveTab::Visualizer
                && matches!(
                    app.visual,
                    crate::app::Visual::Scope
                        | crate::app::Visual::Spectrum
                        | crate::app::Visual::Spectrogram
                )
                && app.visual_channel.is_some())
                || (app.active_tab == ActiveTab::Timeline
                    && (app.timeline.state.show_scopes
                        || app.timeline.state.layout == timeline::TrackerLayout::Detailed
                        || matches!(
                            app.timeline.state.subview,
                            timeline::TrackerSubView::Channels | timeline::TrackerSubView::Pitch
                        )))));
    if let Some(c) = app.controller.as_ref() {
        c.set_scopes_wanted(scopes_wanted);
    }

    match app.active_tab {
        ActiveTab::Library => {
            library_windows::render(
                frame,
                shell.content,
                shell.chassis,
                app,
                now,
                shell.windowed,
                left_bottom,
            );
        }
        ActiveTab::Visualizer => {
            app.visual_state.show_gauges = false;
            app.visual_state.scale = app.visual_scale;
            app.visual_state.scope_mode = app.visual_scope_mode;
            app.visual_state.spectrum_mode = app.visual_spectrum_mode;
            app.visual_state.vfd_mode = app.visual_vfd_mode;
            app.visual_state.levels_mode = app.visual_levels_mode;
            app.visual_state.demoscene_mode = app.visual_demoscene_mode;
            app.visual_state.dash_panes = app.dash_panes;
            app.visual_state.spectrum_bands = app
                .visual_range
                .bands(snapshot.as_ref().map_or(48_000, |s| s.sample_rate));
            let mut viz_hints = vec![
                ("←/→ or v", "mode"),
                (
                    "c/0",
                    if app.visual_channel.is_some() {
                        "channel"
                    } else {
                        "isolate"
                    },
                ),
            ];
            let has_scope = app.visual == crate::app::Visual::Scope
                || (app.visual == crate::app::Visual::Dash
                    && app
                        .dash_panes
                        .iter()
                        .any(|p| matches!(p, crate::persistence::DashPane::Scope)));
            if has_scope {
                viz_hints.push((
                    "t",
                    if app.visual_trigger {
                        "trigger on"
                    } else {
                        "trigger off"
                    },
                ));
            }
            if app.visual == crate::app::Visual::Scope {
                viz_hints.push((
                    "S",
                    match app.visual_scale {
                        2 => "scale 2x",
                        4 => "scale 4x",
                        _ => "scale 1x",
                    },
                ));
            }
            if shell.chassis.is_none() {
                match app.visual {
                    crate::app::Visual::Scope if app.visual_channel.is_none() => {
                        viz_hints.push(("L", app.visual_scope_mode.label()));
                    }
                    crate::app::Visual::Spectrum if app.visual_channel.is_none() => {
                        viz_hints.push(("L", app.visual_spectrum_mode.label()));
                    }
                    crate::app::Visual::Vfd => {
                        viz_hints.push(("L", "layout"));
                    }
                    crate::app::Visual::Levels => {
                        viz_hints.push(("L", app.visual_levels_mode.label()));
                    }
                    crate::app::Visual::Demoscene => {
                        viz_hints.push(("L", app.visual_demoscene_mode.label()));
                    }
                    _ => {}
                }
            }
            viz_hints.extend([
                ("↑/↓", app.visual_range.label()),
                (
                    "d",
                    if app.visual_deck {
                        "hide deck"
                    } else {
                        "show deck"
                    },
                ),
                (
                    "x",
                    if app.visual_state.frozen {
                        "unfreeze"
                    } else {
                        "freeze"
                    },
                ),
                ("?", "help"),
            ]);
            let mut muted_mask = 0_u64;
            for (ch, ov) in app.live_mix.channels.iter().enumerate() {
                if ov.muted && ch < 64 {
                    muted_mask |= 1_u64 << ch;
                }
            }
            let pos = snapshot.as_ref().and_then(|s| s.tracker_position);
            let vu_slice = pos.as_ref().map_or(&[][..], |p| {
                &p.channel_vu[..usize::from(p.channel_vu_len).min(64)]
            });
            let kitty_support = app.effective_kitty_support();
            let kitty_active = app.kitty_graphics_active()
                && (kitty_support.is_kitty() || !app.ui_fx.is_body_graphics_suppressed());
            let vfd_available = app.vfd_available();
            let cell_px = app.cell_px;
            let theme = app.theme;
            let transparent_bg = app.transparent_bg;
            if app.visual == crate::app::Visual::NoteDots
                && let Some(snap) = snapshot.as_ref()
                && matches!(snap.track, Some(crate::audio::Track::Tracker { .. }))
            {
                app.request_note_dots_viewport(snap);
            }
            let scope_frame = app
                .controller
                .as_mut()
                .and_then(|c| c.latest_tracker_scopes());
            let mut gfx_target = kitty_active.then_some(PixelTarget {
                cell_px,
                kitty_support,
                quality: app.graphics_quality,
                theme,
                transparent_bg,
                scale_pct: app.gfx_scale_pct,
                slot: GraphicSlot::MainPlot,
                budget_div: 1,
                frame_gfx: &mut app.graphics_frame,
            });
            // A selected channel analyses its own tap; everything else stays on the mix.
            let channel_tap: Option<&[f32]> = app.visual_channel.and_then(|ch| {
                matches!(
                    app.visual,
                    crate::app::Visual::Spectrum | crate::app::Visual::Spectrogram
                )
                .then(|| {
                    scope_frame
                        .as_ref()
                        .and_then(|f| f.scopes.get(ch))
                        .map(|s| &s[..])
                })
                .flatten()
            });
            if matches!(
                app.visual,
                crate::app::Visual::Spectrum | crate::app::Visual::Spectrogram
            ) {
                app.visual_state.channel = app.visual_channel.filter(|_| channel_tap.is_some());
                let rate = snapshot.as_ref().map_or(48_000, |s| s.sample_rate);
                app.visual_state.update_channel(channel_tap, rate, now);
            } else {
                app.visual_state.channel = None;
            }
            let tracker_note_dots = if app.visual == crate::app::Visual::NoteDots
                && let Some(snap) = snapshot.as_ref()
                && matches!(snap.track, Some(crate::audio::Track::Tracker { .. }))
            {
                let row_frac = app.timeline.note_dots_row_frac(
                    snap,
                    now,
                    signal == player::SignalStatus::Playing && !app.visual_state.frozen,
                );
                app.timeline.note_dots_rows(snap).map(
                    |(cur_row, prev_orders, cur_rows, next_orders)| player::TrackerNoteDots {
                        cur_row,
                        row_frac,
                        prev_orders,
                        cur_rows,
                        next_orders,
                        muted_mask,
                    },
                )
            } else {
                None
            };
            if matches!(
                app.visual,
                crate::app::Visual::NoteDots | crate::app::Visual::Keyboard
            ) && signal == player::SignalStatus::Playing
                && !app.visual_state.frozen
                && app.timeline.notes.is_none()
                && tracker_note_dots.is_none()
            {
                let mut frame_notes: Vec<(u8, u8, u8)> = Vec::new();
                if let Some(sf) = scope_frame {
                    if let Some(ref chip) = sf.chip_telemetry {
                        for (idx, v) in chip.voices.iter().take(chip.voice_count).enumerate() {
                            if v.gate && !v.muted && v.midi_note > 0 {
                                frame_notes.push((idx as u8, v.midi_note, v.volume));
                            }
                        }
                    } else {
                        for (idx, ch) in sf.telemetry.iter().take(sf.telemetry_len).enumerate() {
                            let muted = (muted_mask & (1_u64 << idx.min(63))) != 0;
                            if ch.active
                                && !muted
                                && let Some(note) = ch.note.filter(|&n| n > 0)
                            {
                                frame_notes.push((idx as u8, note, ch.volume.saturating_mul(4)));
                            }
                        }
                    }
                }
                if !frame_notes.is_empty() || app.visual == crate::app::Visual::Keyboard {
                    app.visual_state.push_note_dots(&frame_notes);
                }
            }
            let playback_secs = snapshot.as_ref().map_or(0.0, |s| {
                s.song_frame as f64 / f64::from(s.sample_rate.max(1))
            });
            let vfd_telemetry =
                (app.visual == crate::app::Visual::Vfd).then(|| player::vfd::VfdTelemetry {
                    track_title: &title,
                    engine_label: snapshot
                        .as_ref()
                        .and_then(|s| s.active_engine.map(|e| e.label())),
                    master_dsp: &app.master_dsp,
                    gain: snapshot.as_ref().map_or(1.0, |s| s.gain),
                    muted: snapshot.as_ref().is_some_and(|s| s.muted),
                    playback_secs,
                    sample_rate: snapshot.as_ref().map_or(48_000, |s| s.sample_rate),
                    tracker_order: pos.and_then(|p| usize::try_from(p.order).ok()),
                    tracker_row: pos.and_then(|p| usize::try_from(p.row).ok()),
                    tracker_bpm: pos
                        .and_then(|p| u16::try_from(p.tempo).ok())
                        .filter(|&t| t > 0),
                    repeat: app.queue.repeat(),
                    shuffle: app.queue.shuffle(),
                    ab_loop: matches!(app.ab_loop, (Some(_), Some(_))),
                    order_loop: app.order_loop.is_some(),
                    sleep_active: app.sleep_timer.is_active(),
                    track_override: app.track_override_active,
                    recording: app.recording_path.is_some(),
                    status: signal,
                    frozen: app.visual_state.frozen,
                    reduced_motion: app.visual_state.reduced_motion,
                    mode: app.visual_vfd_mode,
                });
            let hits = visualizer_panel::render(
                &mut app.visual_state,
                frame,
                shell.content,
                shell.chassis,
                &mut visualizer_panel::VisualizerView {
                    ascii_mode: app.ascii_mode,
                    vfd_available,
                    hidden_visuals: &app.hidden_visuals,
                    windowed: shell.windowed,
                    density: app.ui_density,
                    visual: app.visual,
                    status: signal,
                    now,
                    left_bottom,
                    hints: &viz_hints,
                    channel_scopes: scope_frame.map_or(&[], |f| &f.scopes[..f.scopes_len]),
                    channel_vu: vu_slice,
                    muted_mask,
                    channel: app.visual_channel,
                    trigger: app.visual_trigger,
                    safe_glyphs: app.safe_glyphs,
                    scale: app.visual_scale,
                    is_hardware_midi: snapshot.as_ref().and_then(|s| s.active_engine)
                        == Some(crate::audio::ActiveEngine::Midi(
                            crate::audio::MidiBackendId::Hardware,
                        )),
                    midi_notes: app.timeline.notes.as_deref(),
                    tracker_note_dots,
                    playback_secs,
                    vfd_telemetry,
                    gfx: gfx_target.as_mut(),
                },
            );
            app.hit_map.visual_modes = hits.modes;
            app.hit_map.visual_split_toggle = hits.split_toggle;
            app.hit_map.dash_headers = hits.dash_headers;
            app.hit_map.visual_plot = hits.plot;
            app.hit_map.frozen_badge = hits.frozen_badge;
        }
        ActiveTab::Timeline => {
            app.timeline.state.channel_hit = app.ui_fx.channel_hit;
            app.timeline.state.channel_peak = app.ui_fx.channel_peak;
            app.timeline.state.beat_pulse = app.ui_fx.beat_pulse;
            render_timeline_tab(
                frame,
                app,
                &shell,
                snapshot.as_ref(),
                &title,
                now,
                left_bottom,
            );
            if let Some(order) = app.timeline.state.last_order_selected
                && let Some(grid) = app.timeline.state.last_order_grid
            {
                app.ui_fx
                    .notify_order(order, grid, app.timeline.state.last_order_live_rollover);
            }
            if signal == player::SignalStatus::Playing
                && let Some(view) = app.timeline.viewport.as_ref()
                && let Some(cursor) = app.timeline.audible_cursor.or(view.audible)
            {
                let cells = view
                    .rows
                    .iter()
                    .find(|r| r.order == cursor.order && r.row == cursor.row)
                    .map(|r| r.cells.as_slice());
                let pos = snapshot.as_ref().and_then(|s| s.tracker_position);
                let chan_vu = pos.as_ref().map_or(&[][..], |p| {
                    &p.channel_vu[..usize::from(p.channel_vu_len).min(64)]
                });
                let meta = snapshot.as_ref().and_then(|s| s.metadata.as_ref());
                let inst_names = meta.map_or(&[][..], |m| m.instruments.as_slice());
                let sample_names = meta.map_or(&[][..], |m| m.samples.as_slice());
                let hex_instruments =
                    meta.is_some_and(|m| m.engine != crate::audio::TrackerBackendId::OpenMpt);
                app.ui_fx.notify_tracker_row(
                    cursor.order,
                    cursor.row,
                    cells,
                    view.request.first_channel,
                    chan_vu,
                    inst_names,
                    sample_names,
                    hex_instruments,
                );
            }
        }
        ActiveTab::Settings => {
            let (list_hit, filter_hit, nav_hit) = settings::render(
                frame,
                shell.content,
                shell.chassis,
                app,
                shell.windowed,
                left_bottom,
            );
            app.hit_map.settings = list_hit;
            app.hit_map.settings_nav = nav_hit;
            if let Some(hit) = filter_hit {
                app.hit_map.filter_bars.push(hit);
            }
        }
    }

    // Keep Deck center mode (Instruments / PianoRoll / Telemetry Sample) and beat pulse live on non-Timeline tabs.
    if app.active_tab != ActiveTab::Timeline
        && shell.chassis.is_some()
        && app.deck_panel_policy != crate::persistence::DeckPanelPolicy::Off
        && signal == player::SignalStatus::Playing
        && let Some(snap) = snapshot.as_ref()
        && let Some(track) = snap.track.as_ref()
    {
        if crate::library::import::is_midi_extension(track.path()) {
            let needs_midi_notes = app.deck_center_mode == fx::DeckCenterMode::PianoRoll
                || (app.active_tab == ActiveTab::Visualizer
                    && matches!(
                        app.visual,
                        crate::app::Visual::NoteDots | crate::app::Visual::Keyboard
                    ));
            if needs_midi_notes && app.timeline.notes.is_none() {
                app.refresh_timeline();
            }
        } else if crate::library::import::is_chip_extension(track.path()) {
            if let Some(tele) = app
                .controller
                .as_mut()
                .and_then(|c| c.latest_tracker_scopes())
                .and_then(|f| f.chip_telemetry.as_ref())
            {
                let n = tele.voice_count.min(tele.voices.len()).min(64);
                for (slot, voice) in app
                    .ui_fx
                    .active_channel_notes
                    .iter_mut()
                    .take(n)
                    .zip(&tele.voices[..n])
                {
                    *slot = (voice.gate && !voice.muted && voice.midi_note > 0)
                        .then_some(voice.midi_note);
                }
                for slot in app.ui_fx.active_channel_notes.iter_mut().skip(n) {
                    *slot = None;
                }
            }
        } else if let Some(pos) = snap.tracker_position {
            let order = usize::try_from(pos.order.max(0)).unwrap_or(0);
            let row = usize::try_from(pos.row.max(0)).unwrap_or(0);
            let chan_vu = &pos.channel_vu[..usize::from(pos.channel_vu_len).min(64)];
            let meta = snap.metadata.as_ref();
            let inst_names = meta.map_or(&[][..], |m| m.instruments.as_slice());
            let sample_names = meta.map_or(&[][..], |m| m.samples.as_slice());
            let hex_instruments =
                meta.is_some_and(|m| m.engine != crate::audio::TrackerBackendId::OpenMpt);
            app.ui_fx.notify_tracker_triggers(
                order,
                row,
                snap.tracker_triggers,
                chan_vu,
                inst_names,
                sample_names,
                hex_instruments,
            );
        }
    }

    if app.frozen && app.hit_map.frozen_badge.is_none() {
        if let Some(layout) = shell.chassis {
            let start_x = layout.area.x.saturating_add(2);
            let end_x = layout.top_x.saturating_sub(1);
            let badge_w = 8u16;
            if end_x.saturating_sub(start_x) >= badge_w {
                app.hit_map.frozen_badge =
                    Some(Rect::new(end_x - badge_w, layout.area.y, badge_w, 1));
            }
        } else if shell.windowed && shell.content.width.saturating_sub(4) >= 8 {
            app.hit_map.frozen_badge = Some(Rect::new(
                shell.content.right().saturating_sub(10),
                shell.content.y,
                8,
                1,
            ));
        }
    }

    if let Some(layout) = shell.chassis {
        let (spectrum, _peaks) = app.visual_state.bands_and_peaks();
        let legend_hints = legend::take();
        let kitty_support = app.effective_kitty_support();
        let engine_badge = app.engine_ab_badge();
        let mut deck_gfx = (app.kitty_graphics_active()
            && (kitty_support.is_kitty() || !app.ui_fx.is_deck_graphics_suppressed()))
        .then_some(PixelTarget {
            cell_px: app.cell_px,
            kitty_support,
            quality: app.graphics_quality,
            theme: app.theme,
            transparent_bg: app.transparent_bg,
            scale_pct: app.gfx_scale_pct,
            slot: GraphicSlot::MainPlot,
            budget_div: 1,
            frame_gfx: &mut app.graphics_frame,
        });
        let hits = player_deck::render_deck(
            frame,
            layout.deck,
            app.ascii_mode,
            &mut player_deck::DeckView {
                active_tab: app.active_tab,
                deck_panel_policy: app.deck_panel_policy,
                deck_scope_mode: app.deck_scope_mode,
                density: app.ui_density,
                mini_viz_scale: app.ui_fx.mini_viz_scale(),
                mini_viz_render_mode: if app.deck_center_mode == fx::DeckCenterMode::Off {
                    app.ui_fx.mini_viz_mode()
                } else {
                    app.deck_center_mode
                },
                bank: app.bank.as_deref(),
                snapshot: snapshot.as_ref(),
                xy_samples: app.visual_state.xy_samples(),
                spectrum,
                levels,
                recent_instruments: &app.ui_fx.recent_instruments,
                active_channel_notes: &app.ui_fx.active_channel_notes,
                midi_notes: app.timeline.notes.as_deref(),
                playback_secs: snapshot.as_ref().map_or(0.0, |s| {
                    s.song_frame as f64 / f64::from(s.sample_rate.max(1))
                }),
                status: signal,
                frozen: app.visual_state.frozen,
                reduced_motion: effective_reduced_motion,
                safe_glyphs: app.safe_glyphs,
                marquee_secs: app.ui_fx.marquee_secs,
                legend: &legend_hints,
                engine_badge: engine_badge.as_deref(),
                gfx: deck_gfx.as_mut(),
            },
        );
        app.hit_map.deck_scope = hits.scope;
        app.hit_map.deck_center = hits.center;
    }
    app.hit_map.hint_buttons = legend::take_hits();

    let format_tag = shell
        .chassis
        .is_none()
        .then(|| {
            snapshot.as_ref().and_then(|s| {
                s.metadata
                    .as_ref()
                    .map(|m| m.format.as_str())
                    .or_else(|| s.chip_metadata.as_ref().map(|c| c.format.as_str()))
            })
        })
        .flatten();
    let q_entries = app.queue.entries();
    let queue_pos = app.queue.current().and_then(|id| {
        q_entries
            .iter()
            .position(|entry| entry.id == id)
            .map(|idx| (idx + 1, q_entries.len()))
    });
    let subsong = snapshot.as_ref().and_then(|s| {
        let len = s
            .metadata
            .as_ref()
            .map(|m| m.subsongs.len())
            .or_else(|| s.chip_metadata.as_ref().map(|c| c.subsongs.len()))
            .unwrap_or(0);
        (len > 1).then(|| ((app.subsong_index + 1).min(len), len))
    });
    let sample_rate = snapshot
        .as_ref()
        .filter(|s| s.track.is_some())
        .map(|s| s.sample_rate);
    let safe_title = safe_text(&title);
    transport::render(
        frame,
        app,
        shell.transport,
        &transport::TransportView {
            transport: snapshot.as_ref().map(|_| transport_data),
            levels,
            state: transport_state,
            title: &safe_title,
            format_tag,
            queue_pos,
            subsong,
            sample_rate,
        },
    );

    if !shell.windowed {
        window::compact_status_bar(frame, app, shell.status, &footer_msg);
        window::emergency_footer(frame, app, shell.footer);
    }

    let modal_area = if matches!(app.overlay, crate::app::Overlay::Help { .. }) {
        Rect {
            x: shell.content.x + u16::from(shell.windowed),
            y: shell.content.y,
            width: shell
                .content
                .width
                .saturating_sub(2 * u16::from(shell.windowed)),
            height: shell.transport.y.saturating_sub(shell.content.y),
        }
    } else if shell.content.height < 4 && !matches!(app.overlay, crate::app::Overlay::None) {
        Rect {
            height: shell.content.bottom().saturating_sub(area.y),
            ..area
        }
    } else {
        shell.content
    };
    overlays::render(frame, app, modal_area);
    let overlay_open = !matches!(app.overlay, crate::app::Overlay::None);
    app.ui_fx
        .sync_overlay(overlay_open, app.hit_map.overlay_box);
    if let Some(layout) = shell.chassis {
        chassis::paint_slant_pulse(
            frame.buffer_mut(),
            layout,
            app.ui_fx.beat_pulse,
            app.ascii_mode,
        );
    }
    let body_rect = shell.chassis.map_or_else(
        || {
            if shell.windowed && shell.content.width > 2 && shell.content.height > 2 {
                Rect {
                    x: shell.content.x + 1,
                    y: shell.content.y + 1,
                    width: shell.content.width - 2,
                    height: shell.content.height - 2,
                }
            } else {
                shell.content
            }
        },
        |c| c.body,
    );
    let order_grid_rect = (app.active_tab == ActiveTab::Timeline)
        .then_some(app.timeline.state.last_order_grid)
        .flatten();
    app.ui_fx.apply_post_fx(
        frame,
        app.color_depth,
        body_rect,
        order_grid_rect,
        overlay_open,
        app.hit_map.overlay_box,
        shell.chassis.and_then(|c| c.logo_rect()),
        shell.chassis.map(|c| c.meta_rect()),
        app.hit_map.deck_scope,
        signal == player::SignalStatus::Playing,
        transparent,
    );
    let (prev_theme, wipe_t) = app.ui_fx.theme_wipe();
    palette::apply_post_passes(
        frame,
        app.theme,
        prev_theme,
        wipe_t,
        emphasis,
        app.color_depth,
        app.safe_glyphs && !app.ascii_mode,
    );

    if !app.kitty_graphics_active() {
        app.graphics_frame.clear();
    } else {
        let is_kitty = app.effective_kitty_support().is_kitty();
        if !app.ascii_mode
            && !overlay_open
            && let Some(layout) = shell.chassis
            && !matches!(layout.logo, chassis::LogoVariant::None)
        {
            render_chamfer_kitty(frame.buffer_mut(), layout, app);
        }
        // Kitty/Ghostty layer images below INT32_MIN/2 (behind both text and cell backgrounds),
        // so opaque modals cleanly occlude inline graphics while default-bg cells reveal them.
        if !is_kitty {
            let suppress_body = app.ui_fx.is_body_graphics_suppressed();
            let suppress_deck = app.ui_fx.is_deck_graphics_suppressed();
            if suppress_body || suppress_deck {
                app.graphics_frame.retain(|p| match p.slot {
                    GraphicSlot::DeckXyScope
                    | GraphicSlot::DeckCenter
                    | GraphicSlot::ChassisChamfer => !suppress_deck,
                    GraphicSlot::MainPlot
                    | GraphicSlot::ChannelGrid
                    | GraphicSlot::Inspector
                    | GraphicSlot::DashPane0
                    | GraphicSlot::DashPane1
                    | GraphicSlot::DashPane2
                    | GraphicSlot::DashPane3
                    | GraphicSlot::CropTop
                    | GraphicSlot::CropBottom
                    | GraphicSlot::CropLeft
                    | GraphicSlot::CropRight => !suppress_body,
                });
            }
            if overlay_open {
                match app.hit_map.overlay_box {
                    Some(boxed) => crop_placements_around(&mut app.graphics_frame, boxed),
                    None => app.graphics_frame.clear(),
                }
            }
        }
    }
    if !app.graphics_frame.is_empty() {
        let occ = overlay_open.then_some(app.hit_map.overlay_box).flatten();
        let [sr, sg, sb] = palette::theme_colors(app.theme).surface;
        let modal_bg = Color::Rgb(sr, sg, sb);
        let buf = frame.buffer_mut();
        for placement in &app.graphics_frame {
            let preserve_text = matches!(
                placement.slot,
                GraphicSlot::ChannelGrid | GraphicSlot::ChassisChamfer
            );
            for y in placement.area.y..placement.area.bottom() {
                for x in placement.area.x..placement.area.right() {
                    if occ.is_some_and(|b| x >= b.x && x < b.right() && y >= b.y && y < b.bottom())
                    {
                        if let Some(cell) = buf.cell_mut((x, y))
                            && cell.bg == Color::Reset
                        {
                            cell.set_bg(modal_bg);
                        }
                        continue;
                    }
                    if let Some(cell) = buf.cell_mut((x, y)) {
                        if preserve_text {
                            cell.set_bg(Color::Reset);
                        } else {
                            cell.set_symbol(" ")
                                .set_fg(Color::Reset)
                                .set_bg(Color::Reset);
                        }
                    }
                }
            }
        }
    }
}

fn render_micro_screen(frame: &mut Frame<'_>, app: &App, area: Rect, state_label: &str) {
    use ratatui::text::{Line, Span};
    let cursor = if app.ascii_mode { "_" } else { "▌" };
    let state_color = match state_label {
        "PLAYING" => PLAYING,
        "ERROR" => ERROR,
        "PAUSED" | "LOADING" | "SEEKING" => WARNING,
        _ => MUTED,
    };
    let mut lines = vec![Line::from(Span::styled(
        state_label.to_owned(),
        Style::default()
            .fg(ink(app, state_color))
            .add_modifier(ratatui::style::Modifier::BOLD),
    ))];
    let (guidance, body_color) = match &app.overlay {
        crate::app::Overlay::None => (
            "Space Toggle\nResize for UI\nq Quit  ? Help".to_owned(),
            TEXT,
        ),
        crate::app::Overlay::Bank(dialog) => (
            format!(
                "{}: {}{cursor}\nEnter OK Esc Cancel",
                dialog.kind.spec().short,
                safe_text(&dialog.text)
            ),
            TEXT,
        ),
        crate::app::Overlay::Seek { text } => (
            format!("Seek: {}{cursor}\nEnter OK Esc Cancel", safe_text(text)),
            TEXT,
        ),
        crate::app::Overlay::SettingText { text, masked, .. } => {
            let shown = if *masked {
                std::borrow::Cow::Owned("*".repeat(text.chars().count()))
            } else {
                safe_text(text)
            };
            (format!("Value: {shown}{cursor}\nEnter OK Esc Cancel"), TEXT)
        }
        crate::app::Overlay::Clear => ("Clear queue?\ny Yes Esc Cancel".to_owned(), WARNING),
        crate::app::Overlay::Playlist { text, save } => (
            format!(
                "{}: {}{cursor}\nEnter OK Esc Cancel",
                if *save { "Save" } else { "Load" },
                safe_text(text)
            ),
            TEXT,
        ),
        crate::app::Overlay::RenamePlaylist { text, .. } => (
            format!("Rename: {}{cursor}\nEnter OK Esc Cancel", safe_text(text)),
            TEXT,
        ),
        crate::app::Overlay::DeletePlaylist { name } => (
            format!("Delete {}?\ny Yes Esc Cancel", safe_text(name)),
            ERROR,
        ),
        crate::app::Overlay::Overwrite { .. } => {
            ("Overwrite playlist?\ny Yes Esc Cancel".to_owned(), WARNING)
        }
        crate::app::Overlay::Recovery { .. } => {
            ("Corrupt state\ny Reset Esc Keep".to_owned(), WARNING)
        }
        crate::app::Overlay::OutputRecovery => (
            "Output lost\nEnter/R Retry Esc Cancel\nCtrl+C Quit".to_owned(),
            ERROR,
        ),
        crate::app::Overlay::Error(dialog) => (
            format!(
                "{}\n{}\nEnter/Esc Dismiss",
                safe_text(&dialog.title),
                safe_text(&dialog.detail),
            ),
            ERROR,
        ),
        crate::app::Overlay::Export(dialog) => (
            format!(
                "Export Audio\n{}{cursor}\nEnter OK Esc Cancel",
                safe_text(&dialog.output_text)
            ),
            TEXT,
        ),
        crate::app::Overlay::Import(dialog) => (
            format!(
                "Add paths [{}]\n{}{cursor}\nEnter OK Esc Cancel",
                dialog.mode.label(),
                safe_text(&dialog.text)
            ),
            TEXT,
        ),
        crate::app::Overlay::Help { .. } => ("Help: Esc Close\nq Quit Ctrl+C".to_owned(), TEXT),
        crate::app::Overlay::Info { .. } => ("Info: b SF2\nEsc Close".to_owned(), TEXT),
        crate::app::Overlay::LibrarySources(_) => ("Library Folders\nEsc Close".to_owned(), TEXT),
        crate::app::Overlay::Logs(_) => ("Logs Modal\nEsc Close".to_owned(), TEXT),
        crate::app::Overlay::Bookmarks { .. } => (
            "Bookmarks & Loops\nEnter Jump  b Pin\nEsc Close".to_owned(),
            TEXT,
        ),
        crate::app::Overlay::SettingPicker { setting, .. } => (
            format!(
                "{}\nEnter Select  Esc Close",
                crate::ui::settings::setting_label(*setting)
            ),
            TEXT,
        ),
        crate::app::Overlay::Subsongs(_) => (
            "Subsong Picker\n/ Filter  Enter Play\nEsc Close".to_owned(),
            TEXT,
        ),
        crate::app::Overlay::CommandPalette { query, .. } => (
            format!("Cmd: {}{cursor}\nEnter Run  Esc Close", safe_text(query)),
            TEXT,
        ),
        crate::app::Overlay::Abx(st) => (
            format!("ABX {}/{}\n1/2/3 Listen  a/b Guess", st.correct, st.trials),
            TEXT,
        ),
        crate::app::Overlay::Stats => ("Library Stats\nEsc Close".to_owned(), TEXT),
    };
    for line in guidance.lines() {
        lines.push(Line::from(Span::styled(
            line.to_owned(),
            Style::default().fg(ink(app, body_color)),
        )));
    }
    frame.render_widget(
        Paragraph::new(lines).wrap(ratatui::widgets::Wrap { trim: true }),
        area,
    );
    palette::apply_theme(frame, app.theme);
    app.color_depth.apply(frame);
    if app.safe_glyphs && !app.ascii_mode {
        palette::apply_safe_glyphs(frame);
    }
}

fn render_mini_player(
    frame: &mut Frame<'_>,
    app: &App,
    area: Rect,
    snapshot: Option<&Snapshot>,
    state_label: &str,
) {
    use ratatui::style::Modifier;
    use ratatui::text::{Line, Span};

    let state_color = match state_label {
        "PLAYING" => PLAYING,
        "ERROR" => ERROR,
        "PAUSED" | "LOADING" | "SEEKING" => WARNING,
        _ => MUTED,
    };
    let state_glyph = match (state_label, app.ascii_mode) {
        ("PLAYING", true) => ">",
        ("PLAYING", false) => "▶",
        ("PAUSED", true) => "||",
        ("PAUSED", false) => "⏸",
        ("LOADING" | "SEEKING", true) => "..",
        ("LOADING" | "SEEKING", false) => "⋯",
        ("ERROR", _) => "!",
        (_, true) => "[]",
        (_, false) => "■",
    };

    let title = track_title(app, snapshot);
    let vol_pct = app
        .controller
        .as_ref()
        .map_or(100u16, |c| (c.gain() * 100.0).round() as u16);
    let muted = app.controller.as_ref().is_some_and(|c| c.muted());
    let vol_str = if muted {
        "MUTE".to_owned()
    } else {
        format!("{vol_pct:3}%")
    };
    let rec_badge = app.recording_path.is_some();

    let elapsed = snapshot.as_ref().map_or(Duration::ZERO, |s| {
        crate::secs_to_duration(s.song_frame as f64 / f64::from(s.sample_rate))
    });
    let total = snapshot
        .as_ref()
        .and_then(|s| s.duration)
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(crate::secs_to_duration);
    let time_str = match total {
        Some(dur) => format!(
            "{} / {}",
            text::format_total_duration(elapsed),
            text::format_total_duration(dur)
        ),
        None => text::format_total_duration(elapsed),
    };
    let progress = total
        .filter(|d| !d.is_zero())
        .map_or(0.0, |d| (elapsed.as_secs_f64() / d.as_secs_f64()).clamp(0.0, 1.0));

    let width = area.width as usize;
    let mut lines: Vec<Line<'static>> = Vec::with_capacity(area.height as usize);

    // Line 1: State + Title + REC + Volume
    let right_reserved = vol_str.len() + if rec_badge { 7 } else { 2 };
    let title_budget = width.saturating_sub(state_glyph.len() + right_reserved + 4);
    let clipped_title = clip_ellipsis(&safe_text(&title), title_budget, app.ascii_mode).into_owned();
    let mut line1 = vec![
        Span::styled(
            format!(" {state_glyph} "),
            Style::default()
                .fg(ink(app, state_color))
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            clipped_title,
            Style::default()
                .fg(ink(app, TEXT))
                .add_modifier(Modifier::BOLD),
        ),
    ];
    if rec_badge {
        line1.push(Span::styled(
            " [REC]",
            Style::default()
                .fg(ink(app, ERROR))
                .add_modifier(Modifier::BOLD),
        ));
    }
    line1.push(Span::styled(
        format!("  {vol_str}"),
        Style::default().fg(ink(app, if muted { WARNING } else { INFO })),
    ));
    lines.push(Line::from(line1));

    // Line 2: Progress bar + elapsed/total + repeat/shuffle
    if area.height >= 2 {
        let flags = format!(
            "{}{}",
            match app.queue.repeat() {
                crate::queue::Repeat::Off => "",
                crate::queue::Repeat::All => " R:ALL",
                crate::queue::Repeat::One => " R:ONE",
            },
            if app.queue.shuffle() { " SHF" } else { "" }
        );
        let bar_w = width
            .saturating_sub(time_str.len() + flags.len() + 6)
            .clamp(6, 48);
        let filled = ((progress * bar_w as f64).round() as usize).min(bar_w);
        let (fill_ch, empty_ch) = if app.ascii_mode { ('#', '-') } else { ('━', '─') };
        let bar_done: String = std::iter::repeat_n(fill_ch, filled).collect();
        let bar_rem: String = std::iter::repeat_n(empty_ch, bar_w.saturating_sub(filled)).collect();
        lines.push(Line::from(vec![
            Span::raw(" "),
            Span::styled(bar_done, Style::default().fg(ink(app, FOCUS))),
            Span::styled(bar_rem, Style::default().fg(ink(app, MUTED))),
            Span::styled(format!("  {time_str}"), Style::default().fg(ink(app, TEXT))),
            Span::styled(flags, Style::default().fg(ink(app, INFO))),
        ]));
    }

    // Line 3: Stereo VU strip + quick hints
    if area.height >= 3 {
        let meter_w = 10usize;
        let l_fill = ((app.dsp_levels.peak[0].clamp(0.0, 1.0) * meter_w as f32).round() as usize)
            .min(meter_w);
        let r_fill = ((app.dsp_levels.peak[1].clamp(0.0, 1.0) * meter_w as f32).round() as usize)
            .min(meter_w);
        let (on_ch, off_ch) = if app.ascii_mode { ('=', '.') } else { ('█', '░') };
        let l_bar: String = std::iter::repeat_n(on_ch, l_fill)
            .chain(std::iter::repeat_n(off_ch, meter_w - l_fill))
            .collect();
        let r_bar: String = std::iter::repeat_n(on_ch, r_fill)
            .chain(std::iter::repeat_n(off_ch, meter_w - r_fill))
            .collect();
        let mut line3 = vec![
            Span::styled(" L ", Style::default().fg(ink(app, MUTED))),
            Span::styled(l_bar, Style::default().fg(ink(app, PLAYING))),
            Span::styled(" R ", Style::default().fg(ink(app, MUTED))),
            Span::styled(r_bar, Style::default().fg(ink(app, PLAYING))),
        ];
        if width >= 54 {
            line3.push(Span::styled(
                "  Space Play  n/p Track  Ctrl+P Cmd  Ctrl+M Full",
                Style::default().fg(ink(app, MUTED)),
            ));
        }
        lines.push(Line::from(line3));
    }

    // Line 4 (when height >= 4): Status / notice message
    if area.height >= 4 && !app.message.is_empty() {
        let msg_color = if app.message.starts_with('!') {
            ERROR
        } else {
            MUTED
        };
        lines.push(Line::from(Span::styled(
            format!(
                " {}",
                clip_ellipsis(&safe_text(&app.message), width.saturating_sub(2), app.ascii_mode)
            ),
            Style::default().fg(ink(app, msg_color)),
        )));
    }

    frame.render_widget(Paragraph::new(lines), area);
}

fn track_title(app: &App, snapshot: Option<&Snapshot>) -> String {
    if app.timeline.state.gd3_prefer_jp
        && let Some(jp) = snapshot
            .and_then(|s| s.chip_metadata.as_ref())
            .and_then(|m| m.title_jp.as_deref())
            .filter(|s| !s.is_empty())
    {
        return jp.to_owned();
    }
    let playing_title = snapshot.and_then(|s| s.track.as_ref()).map(|track| {
        let path = track.path();
        path.file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned()
    });
    playing_title.unwrap_or_else(|| {
        app.queue
            .current()
            .and_then(|id| app.queue.entries().iter().find(|entry| entry.id == id))
            .map(|entry| entry.title.clone())
            .unwrap_or_default()
    })
}

fn snapshot_error(snapshot: Option<&Snapshot>, fault: bool) -> Option<String> {
    if fault {
        Some("! ERROR output lost; R retry".to_owned())
    } else if let Some(State::Error(reason)) = snapshot.map(|s| &s.state) {
        Some(format!("! ERROR {}", safe_text(reason)))
    } else {
        None
    }
}

fn build_footer_status(
    app: &App,
    snapshot: Option<&Snapshot>,
    fault: bool,
    error: &str,
    now: Instant,
) -> (String, Color) {
    let footer_msg = if matches!(&app.overlay, crate::app::Overlay::Bank(dialog)
        if matches!(&dialog.phase, crate::app::soundfont::Phase::Error(reason) if reason == error))
    {
        snapshot_error(snapshot, fault).unwrap_or_default()
    } else {
        error.to_owned()
    };
    let added = app.add_highlight.is_some_and(|(_, until)| {
        now < until
            && !app.visual_state.reduced_motion
            && !app.message.starts_with('!')
            && !fault
            && !matches!(snapshot.map(|s| &s.state), Some(State::Error(_)))
    });
    let status_color = if footer_msg.starts_with('!') {
        WARNING
    } else if added {
        INFO
    } else {
        MUTED
    };
    (footer_msg, status_color)
}

fn render_timeline_tab(
    frame: &mut Frame<'_>,
    app: &mut App,
    shell: &window::Shell,
    snapshot: Option<&Snapshot>,
    title: &str,
    now: Instant,
    left_bottom: Option<(&str, Color)>,
) {
    let timeline_viewport_area = shell.chassis.map_or_else(
        || density::panel_inner(shell.content, app.ui_density),
        |c| {
            let body = density::panel_inner(c.body, app.ui_density);
            Rect {
                x: body.x.saturating_sub(1),
                y: body.y.saturating_sub(1),
                width: body.width.saturating_add(2),
                height: body.height.saturating_add(2),
            }
        },
    );
    if let Some(snapshot) = snapshot {
        app.request_timeline_viewport(timeline_viewport_area, snapshot);
        app.refresh_viewport_cursor(snapshot);
    }
    if matches!(
        app.timeline.state.subview,
        timeline::TrackerSubView::Samples
            | timeline::TrackerSubView::Instruments
            | timeline::TrackerSubView::Message
    ) && app.timeline.assets.is_none()
    {
        app.ensure_module_assets();
    }
    let timeline_engine_badge = app.engine_ab_badge();
    let live_chip_tele = app
        .controller
        .as_mut()
        .and_then(|c| c.latest_tracker_scopes())
        .and_then(|f| f.chip_telemetry.clone());
    if let Some(tele) = live_chip_tele {
        app.timeline.state.last_chip_tele = Some(tele);
        app.timeline.state.chip_tele_live = true;
    } else {
        app.timeline.state.chip_tele_live = false;
    }
    let chip_tele = app.timeline.state.last_chip_tele.clone();
    let source = match (
        &app.timeline.target,
        &app.timeline.notes,
        &app.timeline.viewport,
    ) {
        (Some((path, generation)), Some(notes), _)
            if crate::library::import::is_midi_extension(path) =>
        {
            timeline::TimelineSource::Midi {
                notes,
                generation: generation.unwrap_or(0),
            }
        }
        (Some((path, _)), _, _) if crate::library::import::is_chip_extension(path) => {
            if let Some(ref tele) = chip_tele {
                timeline::TimelineSource::Chip(tele)
            } else {
                timeline::TimelineSource::Unavailable
            }
        }
        (Some((path, _)), _, Some(view)) if !crate::library::import::is_midi_extension(path) => {
            timeline::TimelineSource::Tracker(view)
        }
        _ => timeline::TimelineSource::Unavailable,
    };
    let unavailable = matches!(source, timeline::TimelineSource::Unavailable);
    let audible = app.timeline_audible(snapshot);
    let unavailable_status = unavailable.then(|| {
        app.timeline
            .error
            .as_deref()
            .unwrap_or_else(|| match &app.timeline.target {
                None => "Select a song for its timeline",
                Some((path, _)) if crate::library::import::is_midi_extension(path) => {
                    "Indexing MIDI notes..."
                }
                Some((path, _)) if crate::library::import::is_chip_extension(path) => {
                    "Play or load a chiptune to inspect chip registers"
                }
                Some(_) if snapshot.and_then(|s| s.metadata.as_ref()).is_some() => {
                    "Requesting tracker rows..."
                }
                Some(_) => "Play or load a tracker module to view patterns",
            })
    });
    if shell.content.height < 4 && unavailable {
        let status = if app.timeline.target.is_none() {
            "Select song"
        } else {
            "Timeline loading"
        };
        frame.render_widget(
            Paragraph::new(format!("TIMELINE\n{status}"))
                .style(Style::default().fg(ink(app, WARNING))),
            shell.content,
        );
    } else {
        let mut muted_mask = 0_u64;
        for (ch, ov) in app.live_mix.channels.iter().enumerate() {
            if ov.muted {
                muted_mask |= 1_u64 << ch;
            }
        }
        let kitty_support = app.effective_kitty_support();
        let kitty_active = app.kitty_graphics_active()
            && (kitty_support.is_kitty() || !app.ui_fx.is_body_graphics_suppressed());
        let cell_px = app.cell_px;
        let theme = app.theme;
        let transparent_bg = app.transparent_bg;
        let scope_frame = app
            .controller
            .as_mut()
            .and_then(|c| c.latest_tracker_scopes());
        let mut gfx_target = kitty_active.then_some(PixelTarget {
            cell_px,
            kitty_support,
            quality: app.graphics_quality,
            theme,
            transparent_bg,
            scale_pct: app.gfx_scale_pct,
            slot: GraphicSlot::MainPlot,
            budget_div: 1,
            frame_gfx: &mut app.graphics_frame,
        });
        let midi_backend = snapshot.as_ref().and_then(|s| match s.active_engine {
            Some(crate::audio::ActiveEngine::Midi(id)) => Some(id),
            _ => None,
        });
        let hit = timeline_panel::render(
            frame,
            shell.content,
            shell.chassis,
            &mut app.timeline.state,
            source,
            &mut timeline_panel::TimelinePanelView {
                ascii_mode: app.ascii_mode,
                reduced_motion: app.visual_state.reduced_motion,
                frozen: app.visual_state.frozen,
                windowed: shell.windowed,
                density: app.ui_density,
                hex_rows: app.pattern_hex_rows,
                rows_per_beat: app.pattern_rows_per_beat,
                rows_per_bar: app.pattern_rows_per_bar,
                now,
                audible,
                snapshot,
                subsong_index: app.subsong_index,
                title,
                left_bottom,
                unavailable_status,
                muted_mask,
                solo_mask: app.live_mix.solo_mask,
                channel_mix: &app.live_mix.channels,
                mute_presets: &app.mute_presets,
                channel_scopes: scope_frame.map_or(&[], |f| &f.scopes[..f.scopes_len]),
                channel_telemetry: scope_frame.map_or(&[], |f| &f.telemetry[..f.telemetry_len]),
                assets: app.timeline.assets.as_deref(),
                muted_instruments: &app.live_mix.muted_instruments,
                bookmarks: &app.track_bookmarks,
                dsp: Some(&app.live_mix.dsp),
                engine_badge: timeline_engine_badge.as_deref(),
                midi_backend,
                soundfont_info: app.soundfont_info.as_ref(),
                cached_viewports: &app.timeline.viewport_cache,
                audible_cursor: app.timeline.audible_cursor,
                gfx: gfx_target.as_mut(),
            },
        );
        app.hit_map.timeline = Some(hit);
    }
}

/// Renders a smooth anti-aliased diagonal chamfer over the chassis slant divider when inline
/// pixel graphics are active, falling back cleanly to `╰╮` box-drawing otherwise.
fn render_chamfer_kitty(
    buf: &mut ratatui::buffer::Buffer,
    layout: chassis::ChassisLayout,
    app: &mut App,
) {
    let cell_px = app.cell_px;
    if cell_px.width == 0 || cell_px.height == 0 {
        return;
    }
    let y_top = layout.area.y;
    let y_bot = layout.divider_y;
    if y_bot <= y_top {
        return;
    }
    let rows = y_bot.saturating_sub(y_top);
    let x_start = layout.top_x;
    let right_edge = layout.area.right().saturating_sub(1);
    let x_end = layout.bend_x.min(right_edge);
    if x_end <= x_start {
        return;
    }
    let chamfer_area = Rect::new(
        x_start,
        y_top,
        x_end.saturating_sub(x_start).saturating_add(1),
        rows.saturating_add(1),
    );
    let pw = u32::from(chamfer_area.width) * u32::from(cell_px.width);
    let ph = u32::from(chamfer_area.height) * u32::from(cell_px.height);
    if pw < 4 || ph < 4 || pw > 2048 || ph > 2048 {
        return;
    }

    let is_slant_glyph = |s: &str| matches!(s, "╰" | "╮" | "└" | "┐");
    for y in y_top..=y_bot {
        let row_xs: [u16; 2] = if y == y_top {
            [layout.top_x, layout.top_x]
        } else if y == y_bot {
            [layout.bend_x, layout.bend_x]
        } else {
            let step = y.saturating_sub(y_top.saturating_add(1));
            [
                layout.top_x.saturating_add(step),
                layout.top_x.saturating_add(step).saturating_add(1),
            ]
        };
        for sx in row_xs {
            if sx <= right_edge
                && let Some(c) = buf.cell_mut((sx, y))
                && is_slant_glyph(c.symbol())
            {
                c.set_symbol(" ");
            }
        }
    }

    let tc = palette::theme_colors(app.theme);
    let pulse = (app.ui_fx.beat_pulse.clamp(0.0, 1.0) * 12.0).round() / 12.0;
    let blend = (pulse * 0.65).clamp(0.0, 1.0);
    let rgb = [
        (f32::from(tc.focus[0]) + (f32::from(tc.text[0]) - f32::from(tc.focus[0])) * blend).round()
            as u8,
        (f32::from(tc.focus[1]) + (f32::from(tc.text[1]) - f32::from(tc.focus[1])) * blend).round()
            as u8,
        (f32::from(tc.focus[2]) + (f32::from(tc.text[2]) - f32::from(tc.focus[2])) * blend).round()
            as u8,
    ];

    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    use std::hash::{Hash, Hasher};
    "chamfer".hash(&mut hasher);
    (
        chamfer_area.x,
        chamfer_area.y,
        chamfer_area.width,
        chamfer_area.height,
        pw,
        ph,
    )
        .hash(&mut hasher);
    let bg = if app.transparent_bg {
        pixel_canvas::Rgba::TRANSPARENT
    } else {
        pixel_canvas::Rgba::rgb(tc.surface)
    };
    rgb.hash(&mut hasher);
    [bg.r, bg.g, bg.b, bg.a].hash(&mut hasher);
    let content_hash = hasher.finish();

    thread_local! {
        static CACHE: std::cell::RefCell<(u64, pixel_canvas::PixelCanvas)> =
            std::cell::RefCell::new((0, pixel_canvas::PixelCanvas::default()));
    }
    let rgba = CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.0 != content_hash || cache.1.width != pw || cache.1.height != ph {
            cache.1.resize_clear(pw, ph, bg);
            let cw = f32::from(cell_px.width);
            let ch = f32::from(cell_px.height);
            let x0 = 0.0;
            let y0 = ch * 0.5;
            let x1 = pw as f32 - cw * 0.5;
            let y1 = ph as f32 - ch * 0.5;
            let col = pixel_canvas::Rgba::rgb(rgb);
            let mut pb = pixel_canvas::PathBuilder::new();
            pb.move_to(x0 + 0.5, y0 + 0.5);
            pb.line_to(x1 + 0.5, y1 + 0.5);
            pb.line_to(pw as f32, y1 + 0.5);
            if let Some(path) = pb.finish() {
                cache.1.stroke_path(
                    &path,
                    if cell_px.height >= 12 { 1.6 } else { 1.1 },
                    col,
                    pixel_canvas::LineJoin::Miter,
                    pixel_canvas::LineCap::Butt,
                );
            }
            cache.0 = content_hash;
            cache.1.commit_shared()
        } else {
            cache.1.share_unchanged()
        }
    });

    app.graphics_frame.push(kitty::GraphicPlacement {
        slot: kitty::GraphicSlot::ChassisChamfer,
        area: chamfer_area,
        content_hash,
        width: pw,
        height: ph,
        opaque: !app.transparent_bg,
        rgba,
    });
}

/// Crops non-Kitty (`Sixel` / `iTerm2`) placements around an occluding modal rectangle so
/// visible side/top/bottom regions stay rendered without painting over the modal text.
fn crop_placements_around(frame: &mut kitty::GraphicsFrame, occ: Rect) {
    let mut out = Vec::with_capacity(frame.len());
    let mut used_crop = [false; 4];

    for p in frame.drain(..) {
        if !p.area.intersects(occ) {
            out.push(p);
            continue;
        }
        let ix0 = p.area.x.max(occ.x);
        let iy0 = p.area.y.max(occ.y);
        let ix1 = p.area.right().min(occ.right());
        let iy1 = p.area.bottom().min(occ.bottom());
        if ix0 >= ix1 || iy0 >= iy1 || p.area.width == 0 || p.area.height == 0 {
            out.push(p);
            continue;
        }

        let candidates = [
            (
                0usize,
                kitty::GraphicSlot::CropTop,
                Rect::new(p.area.x, p.area.y, p.area.width, iy0 - p.area.y),
            ),
            (
                1usize,
                kitty::GraphicSlot::CropBottom,
                Rect::new(p.area.x, iy1, p.area.width, p.area.bottom() - iy1),
            ),
            (
                2usize,
                kitty::GraphicSlot::CropLeft,
                Rect::new(p.area.x, iy0, ix0 - p.area.x, iy1 - iy0),
            ),
            (
                3usize,
                kitty::GraphicSlot::CropRight,
                Rect::new(ix1, iy0, p.area.right() - ix1, iy1 - iy0),
            ),
        ];

        for (idx, crop_slot, sub) in candidates {
            if sub.width == 0 || sub.height == 0 || used_crop[idx] {
                continue;
            }
            let sx0 = (u32::from(sub.x - p.area.x) * p.width) / u32::from(p.area.width);
            let sx1 = (u32::from(sub.right() - p.area.x) * p.width) / u32::from(p.area.width);
            let sy0 = (u32::from(sub.y - p.area.y) * p.height) / u32::from(p.area.height);
            let sy1 = (u32::from(sub.bottom() - p.area.y) * p.height) / u32::from(p.area.height);
            let cw = sx1.saturating_sub(sx0).min(p.width.saturating_sub(sx0));
            let ch = sy1.saturating_sub(sy0).min(p.height.saturating_sub(sy0));
            if cw == 0 || ch == 0 {
                continue;
            }
            let mut rgba = Vec::with_capacity((cw as usize) * (ch as usize) * 4);
            let src_stride = (p.width as usize) * 4;
            let row_bytes = (cw as usize) * 4;
            for row in sy0..sy0 + ch {
                let start = (row as usize) * src_stride + (sx0 as usize) * 4;
                rgba.extend_from_slice(&p.rgba[start..start + row_bytes]);
            }
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (
                p.content_hash,
                crop_slot.id(),
                sub.x,
                sub.y,
                sub.width,
                sub.height,
            )
                .hash(&mut h);
            used_crop[idx] = true;
            out.push(kitty::GraphicPlacement {
                slot: crop_slot,
                area: sub,
                content_hash: h.finish(),
                width: cw,
                height: ch,
                opaque: p.opaque,
                rgba: std::sync::Arc::new(rgba),
            });
        }
    }

    *frame = out;
}
