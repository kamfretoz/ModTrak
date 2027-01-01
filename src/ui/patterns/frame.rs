use std::time::Instant;

use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
    widgets::Paragraph,
};

use crate::audio::tracker::CHANNEL_SCOPE_SAMPLES;
use crate::ui::{
    INFO, PLAYING, TEXT, WARNING,
    chassis::ChassisLayout,
    chrome::{PanelChrome, ink_flag, render_panel_frame},
    clip_ellipsis, display_width,
    hit_map::TimelineHit,
    safe_text,
    text::format_seconds_mmss,
    timeline::{
        AudiblePosition, TimelineSource, TimelineState, TimelineStyle, TrackerExtras,
        TrackerSubView, TrackerViewport,
    },
};
use crate::{
    audio::{Snapshot, State, tracker::TrackerMetadata},
    persistence::UiDensity,
};

pub(in crate::ui) struct TimelinePanelView<'a> {
    pub ascii_mode: bool,
    pub reduced_motion: bool,
    pub frozen: bool,
    pub windowed: bool,
    pub density: UiDensity,
    pub hex_rows: bool,
    pub rows_per_beat: u8,
    pub rows_per_bar: u8,
    pub now: Instant,
    pub audible: Option<AudiblePosition>,
    pub snapshot: Option<&'a Snapshot>,
    pub subsong_index: usize,
    pub title: &'a str,
    pub left_bottom: Option<(&'a str, Color)>,
    pub unavailable_status: Option<&'a str>,
    pub muted_mask: u64,
    pub solo_mask: u64,
    pub channel_mix: &'a [modtrak_audio_core::tracker::ChannelMixOverride],
    pub mute_presets: &'a [Option<u64>; 4],
    pub channel_scopes: &'a [[f32; CHANNEL_SCOPE_SAMPLES]],
    pub channel_telemetry: &'a [crate::audio::tracker::ChannelTelemetry],
    pub assets: Option<&'a modtrak_audio_core::assets::ModuleAssets>,
    pub muted_instruments: &'a [bool],
    pub bookmarks: &'a [crate::persistence::TrackBookmark],
    pub dsp: Option<&'a modtrak_audio_core::dsp::TrackerDspConfig>,
    pub engine_badge: Option<&'a str>,
    pub midi_backend: Option<modtrak_audio_core::MidiBackendId>,
    pub soundfont_info: Option<&'a modtrak_audio_core::midi::SoundFontInfo>,
    pub cached_viewports: &'a [std::sync::Arc<TrackerViewport>],
    pub audible_cursor: Option<super::TrackerCursor>,
    pub gfx: Option<&'a mut crate::ui::PixelTarget<'a>>,
}

struct TimelineChrome {
    top_left: String,
    hints: Vec<(&'static str, &'static str)>,
    default_status: Option<String>,
    center_bottom: Option<(String, Color)>,
    midi_subview_spans: Vec<(u16, u16, super::MidiSubView)>,
    subview_spans: Vec<(u16, u16, TrackerSubView)>,
}

pub(in crate::ui) fn render<'a>(
    frame: &mut Frame<'_>,
    area: Rect,
    chassis: Option<ChassisLayout>,
    state: &mut TimelineState,
    source: TimelineSource<'_>,
    view: &'a mut TimelinePanelView<'a>,
) -> TimelineHit {
    let mut hit = TimelineHit::default();
    if area.width == 0 || area.height == 0 {
        return hit;
    }

    let pos = view.snapshot.and_then(|s| s.tracker_position);
    let meta = view.snapshot.and_then(|s| s.metadata.as_ref());
    let vu_slice = pos.as_ref().map_or(&[][..], |p| {
        &p.channel_vu[..usize::from(p.channel_vu_len).min(64)]
    });
    let playing = view
        .snapshot
        .is_some_and(|s| matches!(s.state, State::Playing));
    let paused = view
        .snapshot
        .is_some_and(|s| matches!(s.state, State::Paused));
    state.update_vu(
        vu_slice,
        playing,
        paused || view.frozen,
        view.reduced_motion || view.ascii_mode,
        view.now,
    );

    let body_hint = chassis.map_or_else(
        || {
            if view.windowed {
                Rect {
                    x: area.x.saturating_add(1),
                    y: area.y.saturating_add(1),
                    width: area.width.saturating_sub(2),
                    height: area.height.saturating_sub(2),
                }
            } else {
                area
            }
        },
        |l| l.body,
    );

    let has_timeline = !matches!(source, TimelineSource::Unavailable);
    let show_follow = has_timeline && !matches!(source, TimelineSource::Chip(_));
    let follow_badge = if state.follow { "FOLLOW" } else { "BROWSE" };
    let track_name = safe_text(view.title);
    let chrome = build_chrome(source, area, body_hint, chassis, state, view, &track_name);
    let badge_color = if state.follow { PLAYING } else { WARNING };
    let bot_owned = view
        .left_bottom
        .map(|(s, c)| (s.to_owned(), c))
        .or_else(|| chrome.default_status.map(|text| (text, crate::ui::MUTED)));

    if show_follow && (view.windowed || chassis.is_some()) && area.width >= 20 && area.height >= 2 {
        let bw =
            (display_width(follow_badge) + 2).min(usize::from(area.width.saturating_sub(4))) as u16;
        if bw > 0 {
            let bx = area.right().saturating_sub(2 + bw);
            let by = chassis.map_or(area.y, |c| c.divider_y);
            hit.follow_badge = Some(Rect::new(bx, by, bw, 1));
        }
    }

    if !chrome.midi_subview_spans.is_empty() && (view.windowed || chassis.is_some()) {
        let bar_y = chassis.map_or(area.y, |c| c.divider_y);
        let limit = chassis.map_or(area.right().saturating_sub(2), |c| {
            c.bend_x
                .saturating_sub(1)
                .min(area.right().saturating_sub(2))
        });
        for &(off, w, subview) in &chrome.midi_subview_spans {
            let mx = area.x.saturating_add(3).saturating_add(off);
            if mx < limit {
                hit.midi_subview_tabs
                    .push((Rect::new(mx, bar_y, w.min(limit - mx), 1), subview));
            }
        }
    }
    if !chrome.subview_spans.is_empty() && (view.windowed || chassis.is_some()) {
        let bar_y = chassis.map_or(area.y, |c| c.divider_y);
        let limit = chassis.map_or(area.right().saturating_sub(2), |c| {
            c.bend_x
                .saturating_sub(1)
                .min(area.right().saturating_sub(2))
        });
        for &(off, w, subview) in &chrome.subview_spans {
            let mx = area.x.saturating_add(3).saturating_add(off);
            if mx < limit {
                hit.subview_tabs
                    .push((Rect::new(mx, bar_y, w.min(limit - mx), 1), subview));
            }
        }
    }

    let inner = render_panel_frame(
        frame,
        area,
        chassis,
        view.ascii_mode,
        view.windowed,
        &PanelChrome {
            chassis_title: "Patterns",
            top_left: &chrome.top_left,
            top_right: if show_follow {
                Some((follow_badge, badge_color))
            } else if has_timeline {
                None
            } else {
                view.engine_badge.map(|b| (b, INFO))
            },
            left_bottom: bot_owned.as_ref().map(|(s, c)| (s.as_str(), *c)),
            center_bottom: chrome.center_bottom.as_ref().map(|(s, c)| (s.as_str(), *c)),
            frozen: view.frozen,
            focused: true,
            density: view.density,
            hints: &chrome.hints,
        },
    );
    let inner = crate::ui::density::panel_inner(inner, view.density);
    hit.body = inner;

    let vu_left_slice = pos.as_ref().map_or(&[][..], |p| {
        let len = usize::from(p.channel_vu_len).min(p.channel_vu_left.len());
        &p.channel_vu_left[..len]
    });
    let vu_right_slice = pos.as_ref().map_or(&[][..], |p| {
        let len = usize::from(p.channel_vu_len).min(p.channel_vu_right.len());
        &p.channel_vu_right[..len]
    });
    let extras = TrackerExtras {
        tempo: pos.map_or(0, |p| p.tempo.max(0)),
        speed: pos.map_or(0, |p| p.speed.max(0)),
        total_channels: meta.map_or(0, |m| m.channels),
        pattern_count: meta.map_or(0, |m| m.patterns),
        subsong_index: view.subsong_index,
        subsong_count: meta.map_or(1, |m| m.subsongs.len().max(1)),
        channel_vu: vu_slice,
        channel_vu_left: vu_left_slice,
        channel_vu_right: vu_right_slice,
        has_stereo_vu: pos.is_some_and(|p| p.has_stereo_vu),
        muted_mask: view.muted_mask,
        solo_mask: view.solo_mask,
        format_short: meta.map_or("", |m| m.extra.format_short.as_str()),
        channel_scopes: view.channel_scopes,
        channel_telemetry: view.channel_telemetry,
        instrument_names: meta.map_or(&[][..], |m| m.instruments.as_slice()),
        sample_names: meta.map_or(&[][..], |m| m.samples.as_slice()),
        channel_names: meta.map_or(&[][..], |m| m.channel_names.as_slice()),
        pattern_names: meta.map_or(&[][..], |m| m.pattern_names.as_slice()),
        bookmarks: view.bookmarks,
        dsp: view.dsp,
        global_volume: pos.and_then(|p| p.global_volume),
        midi_backend: view.midi_backend,
        soundfont_info: view.soundfont_info,
        cached_viewports: view.cached_viewports,
        audible_cursor: view.audible_cursor,
        is_playing: playing,
    };

    if matches!(source, TimelineSource::Unavailable) {
        state.last_order_hits.clear();
        state.last_channel_hits.clear();
        if let Some(status) = view.unavailable_status.filter(|s| !s.is_empty()) {
            render_unavailable(frame, inner, view.ascii_mode, status);
        }
    } else if matches!(source, TimelineSource::Tracker(_))
        && state.subview == TrackerSubView::Mixer
    {
        state.last_order_hits.clear();
        state.last_channel_hits.clear();
        super::mixer::render(
            frame,
            inner,
            state,
            &super::mixer::MixerView {
                ascii: view.ascii_mode,
                total_channels: meta.map_or(0, |m| m.channels),
                channel_mix: view.channel_mix,
                solo_mask: view.solo_mask,
                mute_presets: view.mute_presets,
                extras: &extras,
            },
        );
    } else if matches!(source, TimelineSource::Tracker(_))
        && state.subview == TrackerSubView::Channels
    {
        state.last_order_hits.clear();
        state.last_channel_hits.clear();
        let mut ch_view = crate::ui::visualizer_panel::TrackerChannelsView {
            ascii_mode: view.ascii_mode,
            channel_scopes: view.channel_scopes,
            channel_vu: vu_slice,
            total_channels: meta.map_or(0, |m| m.channels),
            muted_mask: view.muted_mask,
            gfx: view.gfx.as_deref_mut(),
        };
        crate::ui::visualizer_panel::render_channel_scopes_grid(frame, inner, &mut ch_view);
    } else if matches!(source, TimelineSource::Tracker(_)) && state.subview == TrackerSubView::Pitch
    {
        state.last_order_hits.clear();
        state.last_channel_hits.clear();
        crate::ui::visualizer_panel::render_pitch_lanes(
            frame,
            inner,
            view.channel_telemetry,
            view.muted_mask,
            state.channel.map(usize::from),
            view.ascii_mode,
        );
    } else if matches!(source, TimelineSource::Tracker(_))
        && state.subview != TrackerSubView::Pattern
    {
        state.last_order_hits.clear();
        state.last_channel_hits.clear();
        crate::ui::timeline_inspector::render_inspector(
            frame,
            inner,
            state,
            view.assets,
            view.muted_instruments,
            view.channel_telemetry,
            view.ascii_mode,
            view.gfx.as_deref_mut(),
            &mut hit,
        );
    } else {
        state.render_inner_with_extras(
            frame,
            inner,
            crate::ui::timeline::TimelineRenderParams {
                source,
                audible: view.audible,
                extras: Some(&extras),
                flags: TimelineStyle {
                    ascii: view.ascii_mode,
                    reduced_motion: view.reduced_motion,
                    density: view.density,
                    hex_rows: view.hex_rows,
                    rows_per_beat: view.rows_per_beat,
                    rows_per_bar: view.rows_per_bar,
                },
                gfx: view.gfx.as_deref_mut(),
            },
        );
        hit.orders = state.last_order_hits.clone();
        hit.channel_headers = state.last_channel_hits.clone();
    }
    hit
}

fn render_unavailable(frame: &mut Frame<'_>, area: Rect, ascii_mode: bool, status: &str) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let ink = |c| ink_flag(ascii_mode, c);
    let safe_status = safe_text(status);
    let status_color = if safe_status.starts_with('!') || safe_status.contains("unavailable") {
        WARNING
    } else {
        TEXT
    };

    if area.height < 3 || area.width < 24 {
        frame.render_widget(
            Paragraph::new(clip_ellipsis(
                &safe_status,
                usize::from(area.width),
                ascii_mode,
            ))
            .style(Style::default().fg(ink(WARNING))),
            Rect { height: 1, ..area },
        );
        return;
    }

    crate::ui::chrome::render_centered_message(
        frame,
        area,
        &safe_status,
        ascii_mode,
        Style::default()
            .fg(ink(status_color))
            .add_modifier(Modifier::BOLD),
    );
}

fn build_chrome(
    source: TimelineSource<'_>,
    area: Rect,
    inner: Rect,
    chassis: Option<ChassisLayout>,
    state: &TimelineState,
    view: &TimelinePanelView<'_>,
    track_name: &str,
) -> TimelineChrome {
    let dot = if view.ascii_mode { "." } else { "·" };
    let pos = view.snapshot.and_then(|s| s.tracker_position);
    let meta = view.snapshot.and_then(|s| s.metadata.as_ref());
    let mut center_bottom: Option<(String, Color)> = None;
    let follow_hint = if state.follow { "browse" } else { "follow" };
    match source {
        TimelineSource::Tracker(vp) => {
            let tall_header = inner.height >= 20 && inner.width >= 70;
            let tabs = [
                (TrackerSubView::Pattern, "Pat"),
                (TrackerSubView::Mixer, "Mix"),
                (TrackerSubView::Channels, "Ch"),
                (TrackerSubView::Pitch, "Pitch"),
                (TrackerSubView::Samples, "Smp"),
                (TrackerSubView::Instruments, "Ins"),
                (TrackerSubView::Message, "Msg"),
            ];
            let full_tabs_len: usize = tabs
                .iter()
                .enumerate()
                .map(|(i, (t, _))| {
                    let base = display_width(t.label()) + if *t == state.subview { 2 } else { 0 };
                    base + if i > 0 { 3 } else { 0 }
                })
                .sum();
            let full_prefix = if tall_header {
                "Tracker".to_owned()
            } else {
                let ord = pos.map_or(state.order, |p| {
                    usize::try_from(p.order.max(0)).unwrap_or(0)
                });
                let pat = pos.map_or(0, |p| p.pattern.max(0));
                let bpm = pos.map_or(0, |p| p.tempo.max(0));
                let spd = pos.map_or(0, |p| p.speed.max(0));
                format!(
                    "Tracker {dot} POS {ord:02}/{:02} {dot} PAT {pat:02} {dot} BPM {bpm} {dot} SPD {spd:02}",
                    vp.order_count
                )
            };
            // Respect the chamfered deck's left-edge width so tabs never clip behind "...".
            let max_title_w = chassis.map_or(usize::from(area.width.saturating_sub(14)), |c| {
                usize::from(c.bend_x.saturating_sub(area.x + 6))
            });
            let use_short_tabs = display_width("Tracker") + 3 + full_tabs_len > max_title_w;
            let tab_sep = if view.ascii_mode { " | " } else { " · " };
            let mut prefix = if !use_short_tabs
                && display_width(&full_prefix) + 3 + full_tabs_len <= max_title_w
            {
                format!("{full_prefix}  ")
            } else {
                "Tracker  ".to_owned()
            };
            let mut subview_spans = Vec::new();
            if area.width >= 60 {
                for (i, (tab, short_lbl)) in tabs.iter().enumerate() {
                    if i > 0 {
                        prefix.push_str(tab_sep);
                    }
                    let off = display_width(&prefix) as u16;
                    let lbl = if use_short_tabs {
                        *short_lbl
                    } else {
                        tab.label()
                    };
                    let tok = if *tab == state.subview {
                        format!("[{lbl}]")
                    } else {
                        lbl.to_owned()
                    };
                    let w = display_width(&tok) as u16;
                    prefix.push_str(&tok);
                    subview_spans.push((off, w, *tab));
                }
            }
            let top_left = prefix;
            let row_c = vp.row_count.unwrap_or(0);
            let total_ch = meta
                .map_or(0, |m| m.channels)
                .max(vp.request.first_channel + vp.request.channels);
            let vis_ch = vp.request.channels.max(1);
            let ch_end = (state.first_channel + vis_ch).min(total_ch.max(state.first_channel + 1));
            let wide = area.width >= 100;
            let has_volume = super::tracker_view::format_has_volume_column(
                meta.map_or("", |m| m.extra.format_short.as_str()),
            );
            let has_pane_content = !view.channel_telemetry.is_empty()
                || !view.channel_scopes.is_empty()
                || meta.is_some_and(|m| {
                    m.instruments
                        .iter()
                        .chain(&m.samples)
                        .any(|s| !s.trim().is_empty())
                });
            let sidebar_shown = super::tracker_view::sidebar_visible(
                state.layout,
                view.density,
                inner.width,
                has_pane_content,
                total_ch,
                has_volume,
            );
            if !state.follow
                && !sidebar_shown
                && state.subview == TrackerSubView::Pattern
                && let Some((idx, name)) =
                    row_sample_readout(vp, state.order, state.row, meta.map(|v| &**v))
            {
                let prefix = if wide { "Sample" } else { "Smp" };
                center_bottom = Some((format!("{prefix} {idx:02}: {}", safe_text(name)), INFO));
            }
            if center_bottom.is_none()
                && let Some(badge) = view.engine_badge
            {
                center_bottom = Some((badge.to_owned(), INFO));
            }
            let mut status_parts = Vec::with_capacity(3);
            if state.subview == TrackerSubView::Pattern {
                status_parts.push(state.layout.label().to_owned());
                if state.channel_fold && total_ch > 8 {
                    status_parts.push("Fold".to_owned());
                }
            }
            if state.subview == TrackerSubView::Pattern
                && (!tall_header || view.density == UiDensity::Compact)
            {
                status_parts.push(format!("Row {}/{row_c}", state.row));
            }
            if state.subview == TrackerSubView::Pattern
                && (total_ch > vis_ch || state.first_channel > 0)
            {
                status_parts.push(format!(
                    "Ch {}-{ch_end}/{total_ch}",
                    state.first_channel + 1
                ));
            }
            let default_status =
                (!status_parts.is_empty()).then(|| status_parts.join(&format!(" {dot} ")));
            let mut hints = vec![("Tab/F6", "view"), ("t", follow_hint)];
            match state.subview {
                TrackerSubView::Pattern => {
                    if !state.follow {
                        hints.push(("↵", "seek"));
                    }
                    hints.push(("←/→", if wide { "channels" } else { "ch" }));
                    hints.push(("PgUp/Dn", "order"));
                    hints.push(("F", "layout"));
                    if wide {
                        hints.push(("O", "scopes"));
                        hints.push(("M/S", "mute"));
                    }
                    if total_ch > 8 {
                        hints.push(("Alt+F", if state.channel_fold { "unfold" } else { "fold" }));
                    }
                }
                TrackerSubView::Mixer => {
                    hints.push(("←/→", "ch"));
                    hints.push(("↑/↓", "vol"));
                    hints.push(("[/]", "pan"));
                    hints.push(("M/S", "mute"));
                    hints.push(("1-4", "preset"));
                }
                TrackerSubView::Channels | TrackerSubView::Pitch => {}
                TrackerSubView::Samples => {
                    hints.push(("↵", "audition"));
                    hints.push(("e", "rip"));
                    hints.push(("M", "mute"));
                }
                TrackerSubView::Instruments => {
                    hints.push(("v/p/f", "env"));
                    hints.push(("↵", "audition"));
                    hints.push(("M", "mute"));
                }
                TrackerSubView::Message => {
                    hints.push(("↑/↓", "scroll"));
                }
            }
            hints.push(("?", "help"));
            TimelineChrome {
                top_left,
                hints,
                default_status,
                center_bottom,
                midi_subview_spans: Vec::new(),
                subview_spans,
            }
        }
        TimelineSource::Midi { notes, .. } => {
            let wide = area.width >= 100;
            let tab_sep = if view.ascii_mode { " | " } else { " · " };
            let tabs = [
                (super::MidiSubView::Roll, "Roll"),
                (super::MidiSubView::Notes, "Notes"),
                (super::MidiSubView::Matrix, "Matrix"),
            ];
            let mut top_left = "MIDI  ".to_owned();
            let mut midi_subview_spans = Vec::with_capacity(tabs.len());
            for (i, (tab, lbl)) in tabs.iter().enumerate() {
                if i > 0 {
                    top_left.push_str(tab_sep);
                }
                let off = display_width(&top_left) as u16;
                let tok = if *tab == state.midi_subview {
                    format!("[{lbl}]")
                } else {
                    (*lbl).to_owned()
                };
                let w = display_width(&tok) as u16;
                top_left.push_str(&tok);
                midi_subview_spans.push((off, w, *tab));
            }
            let now_secs = view
                .audible
                .and_then(AudiblePosition::seconds)
                .unwrap_or(0.0);
            let poly = notes.active_polyphony_at(now_secs);
            let mode_tag = notes
                .midi_mode()
                .map(|m| format!(" {dot} {}", m.label()))
                .unwrap_or_default();
            let ch_str = state
                .channel
                .map_or_else(|| "All".to_owned(), |c| format!("{}", c + 1));
            let ch_label = if wide { "Channel" } else { "Ch" };
            let start = format_seconds_mmss(state.start_seconds);
            let end = format_seconds_mmss(state.start_seconds + state.window_seconds());
            let density_tag = if state.compact_pitch && !view.ascii_mode {
                " 2x"
            } else {
                ""
            };
            let default_status = Some(format!(
                "{ch_label} {ch_str} {dot} Poly {poly:02} {dot} {:.0}s{density_tag} {dot} {start}-{end}{mode_tag}",
                state.window_seconds()
            ));
            let f6_label = match state.midi_subview {
                super::MidiSubView::Roll => "notes",
                super::MidiSubView::Notes => "matrix",
                super::MidiSubView::Matrix => "roll",
            };
            let mut hints = vec![
                ("Tab/F6", f6_label),
                ("Z/X", "zoom"),
                ("c", "channel"),
                ("M/S/U", "mute"),
            ];
            if state.midi_subview == super::MidiSubView::Roll && wide && !view.ascii_mode {
                hints.push(("H", "2x"));
            }
            if state.channel.is_some() && wide {
                hints.push(("0", "all"));
            }
            hints.push(("t", follow_hint));
            hints.push(("?", "help"));
            TimelineChrome {
                top_left,
                hints,
                default_status,
                center_bottom,
                midi_subview_spans,
                subview_spans: Vec::new(),
            }
        }
        TimelineSource::Chip(tele) => {
            let sub_info = if tele.subsong_count > 1 {
                format!(" {dot} Sub {}/{}", tele.subsong + 1, tele.subsong_count)
            } else {
                String::new()
            };
            let clock = safe_text(&tele.clock_label);
            let clock_info = if clock.is_empty() {
                String::new()
            } else {
                format!(" {dot} {clock}")
            };
            let top_left = format!(
                "CHIP {dot} {track_name} {dot} {}{clock_info}{sub_info}",
                safe_text(&tele.chip_name),
            );
            let mut hints = vec![("M", "mute"), ("S", "solo"), ("U", "unmute")];
            if tele.voice_count > 1 {
                hints.push(("↑/↓", "voice"));
            }
            if !tele.fm_details.is_empty() {
                hints.push(("d", "dump fm"));
            }
            if matches!(
                tele.system,
                modtrak_audio_core::chip::ChipSystemTelemetry::Vgm {
                    gd3_has_jp: true,
                    ..
                }
            ) {
                hints.push(("Alt+G", if state.gd3_prefer_jp { "EN" } else { "JP" }));
            }
            if tele.subsong_count > 1 {
                hints.push((",/.", "subsong"));
            }
            hints.push(("?", "help"));
            TimelineChrome {
                top_left,
                hints,
                default_status: Some(safe_text(&tele.filter_summary).into_owned()),
                center_bottom,
                midi_subview_spans: Vec::new(),
                subview_spans: Vec::new(),
            }
        }
        TimelineSource::Unavailable => TimelineChrome {
            top_left: format!("Patterns {dot} {track_name}"),
            hints: vec![("?", "help")],
            default_status: view.engine_badge.map(str::to_owned),
            center_bottom: None,
            midi_subview_spans: Vec::new(),
            subview_spans: Vec::new(),
        },
    }
}

fn row_sample_readout<'a>(
    view: &TrackerViewport,
    ord: usize,
    row_idx: usize,
    meta: Option<&'a TrackerMetadata>,
) -> Option<(usize, &'a str)> {
    let meta = meta?;
    let row = view
        .rows
        .iter()
        .find(|r| r.order == ord && r.row == row_idx)?;
    for cell in &row.cells {
        let Some(inst_tok) = cell.split_whitespace().nth(1) else {
            continue;
        };
        let Ok(idx) = inst_tok.parse::<usize>() else {
            continue;
        };
        if idx == 0 {
            continue;
        }
        if let Some(name) = meta
            .instruments
            .get(idx - 1)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
        {
            return Some((idx, name));
        }
        if let Some(name) = meta
            .samples
            .get(idx - 1)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
        {
            return Some((idx, name));
        }
    }
    None
}
