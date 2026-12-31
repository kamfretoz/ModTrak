use std::{
    cell::RefCell,
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    path::Path,
};

use ratatui::{
    Frame,
    buffer::Buffer,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::ui::{
    DIVIDER, FOCUS, MUTED, PLAYING, SIGNAL_LOW, TEXT, WARNING,
    chrome::{format_hint_key, ink_flag},
    clip_ellipsis, display_width,
    fx::{DeckCenterMode, RecentInstrument, render_subcell_bar},
    kitty::{GraphicPlacement, GraphicSlot, PixelTarget},
    legend::{Hint, MIN_SLOT_W},
    palette::{meter_lut, theme_colors},
    pixel_canvas::{PixelCanvas, Rgba},
    player::SignalStatus,
    safe_text,
    text::short_parent_dir,
};
use crate::{
    analysis::analyzer::{BANDS, Levels},
    app::ActiveTab,
    audio::midi::score::midi::MidiTimeline,
    audio::{Snapshot, Track},
    persistence::{DeckPanelPolicy, DeckScopeMode, UiDensity},
};

const BRAILLE_DOTS: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];

#[derive(Clone, Copy, Debug, Default)]
pub(in crate::ui) struct DeckHits {
    pub scope: Option<Rect>,
    pub center: Option<Rect>,
}

pub(in crate::ui) struct DeckView<'a> {
    pub active_tab: ActiveTab,
    pub deck_panel_policy: DeckPanelPolicy,
    pub deck_scope_mode: DeckScopeMode,
    pub density: UiDensity,
    pub mini_viz_scale: f32,
    pub mini_viz_render_mode: DeckCenterMode,
    pub bank: Option<&'a Path>,
    pub snapshot: Option<&'a Snapshot>,
    pub xy_samples: &'a [[f32; 2]],
    pub spectrum: &'a [f32; BANDS],
    pub levels: Option<Levels>,
    pub recent_instruments: &'a [RecentInstrument],
    pub active_channel_notes: &'a [Option<u8>; 64],
    pub midi_notes: Option<&'a MidiTimeline>,
    pub playback_secs: f64,
    pub status: SignalStatus,
    pub frozen: bool,
    pub reduced_motion: bool,
    pub safe_glyphs: bool,
    pub marquee_secs: f32,
    pub legend: &'a [Hint],
    pub engine_badge: Option<&'a str>,
    pub gfx: Option<&'a mut PixelTarget<'a>>,
}

/// Animated width of the center slot and whether the legend owns it.
fn center_slot(total_w: usize, ascii_mode: bool, view: &DeckView<'_>) -> (bool, usize) {
    let legend_mode = view.deck_panel_policy == DeckPanelPolicy::KeyHints;
    let (min_meta_w, min_center_w) = if legend_mode {
        (34, MIN_SLOT_W)
    } else {
        (34, 30)
    };
    let can_fit = (legend_mode || !ascii_mode) && total_w >= min_meta_w + min_center_w;
    let scale = view.mini_viz_scale.clamp(0.0, 1.0);
    let anim_rw = if can_fit && scale > 0.02 {
        ((full_center_width(total_w) as f32) * scale).round() as usize
    } else {
        0
    };
    (can_fit, anim_rw)
}

fn full_center_width(meta_w: usize) -> usize {
    let desired_left = (meta_w * 42 / 100).clamp(34, 42);
    meta_w.saturating_sub(desired_left).min(72)
}

/// Width the legend slot would get on a deck of this size, before animation.
pub(in crate::ui) fn legend_slot_width(area: Rect, density: UiDensity) -> usize {
    let inner = crate::ui::density::deck_inner(area, density);
    let (scope_w, left_pad, mid_gap) = crate::ui::density::deck_geometry(inner, density);
    let scope_w = scope_w.min(inner.width.saturating_sub(left_pad));
    let meta_w = usize::from(inner.width.saturating_sub(left_pad + scope_w + mid_gap));
    full_center_width(meta_w)
}

pub(in crate::ui) fn render_deck(
    frame: &mut Frame<'_>,
    area: Rect,
    ascii_mode: bool,
    view: &mut DeckView<'_>,
) -> DeckHits {
    if area.width < 20 || area.height < 4 {
        return DeckHits::default();
    }
    let inner = crate::ui::density::deck_inner(area, view.density);
    let (scope_w, left_pad, mid_gap) = crate::ui::density::deck_geometry(inner, view.density);
    let scope_area = Rect {
        x: inner.x + left_pad,
        y: inner.y,
        width: scope_w.min(inner.width.saturating_sub(left_pad)),
        height: inner.height,
    };
    let active =
        (view.status == SignalStatus::Playing || view.frozen) && !view.xy_samples.is_empty();
    let playing_live = view.status == SignalStatus::Playing && !view.frozen && !view.reduced_motion;
    if view.deck_scope_mode == DeckScopeMode::XyScope {
        let mut rendered_kitty = false;
        if !ascii_mode && let Some(target) = view.gfx.as_deref_mut() {
            rendered_kitty =
                render_xy_scope_kitty(scope_area, view.xy_samples, active, playing_live, target);
        }
        if !rendered_kitty {
            render_xy_scope(
                frame.buffer_mut(),
                scope_area,
                ascii_mode,
                view.xy_samples,
                active,
            );
        }
    } else {
        let scope_data = super::deck_scope::DeckScopeData {
            mode: view.deck_scope_mode,
            samples: view.xy_samples,
            spectrum: view.spectrum,
            levels: view.levels,
            playback_secs: view.playback_secs,
            duration_secs: view.snapshot.and_then(|s| s.duration),
            bpm: view
                .snapshot
                .and_then(|s| s.tracker_position.map(|tp| tp.tempo as f32))
                .filter(|b| *b > 0.0),
            sample_rate: view.snapshot.map_or(48_000, |s| s.sample_rate.max(1)),
            status: view.status,
            frozen: view.frozen,
            reduced_motion: view.reduced_motion,
        };
        let mut rendered_kitty = false;
        if !ascii_mode && let Some(target) = view.gfx.as_deref_mut() {
            rendered_kitty =
                super::deck_scope::render_deck_scope_kitty(scope_area, &scope_data, target);
        }
        if !rendered_kitty {
            super::deck_scope::render_deck_scope_cells(
                frame.buffer_mut(),
                scope_area,
                ascii_mode,
                &scope_data,
            );
        }
    }

    let meta_x = scope_area.right() + mid_gap;
    let mut center_hit = None;
    if meta_x < inner.right() {
        let meta_area = Rect {
            x: meta_x,
            y: inner.y,
            width: inner.right().saturating_sub(meta_x),
            height: inner.height,
        };
        center_hit = render_metadata(frame, meta_area, ascii_mode, view);
    }
    DeckHits {
        scope: Some(scope_area),
        center: center_hit,
    }
}

fn decay_phosphor(buf: &mut [f32], factor: f32, cutoff: f32) {
    for slot in buf {
        let v = *slot * factor;
        *slot = if v >= cutoff { v } else { 0.0 };
    }
}

#[derive(Default)]
struct XyPhosphorState {
    width: u32,
    height: u32,
    phosphor: Vec<f32>,
    canvas: PixelCanvas,
    cached_hash: u64,
    last_samples_hash: u64,
}

use crate::ui::palette::lerp_rgb;

fn render_xy_scope_kitty(
    area: Rect,
    samples: &[[f32; 2]],
    active: bool,
    playing_live: bool,
    target: &mut PixelTarget<'_>,
) -> bool {
    let Some((pw, ph)) = target.cell_px.pixel_dims(area) else {
        return false;
    };
    if pw < 16 || ph < 16 {
        return false;
    }

    let mut s_hasher = DefaultHasher::new();
    active.hash(&mut s_hasher);
    if active {
        samples.len().hash(&mut s_hasher);
        for s in samples.iter().step_by((samples.len() / 32).max(1)) {
            (s[0].to_bits(), s[1].to_bits()).hash(&mut s_hasher);
        }
    }
    let samples_hash = s_hasher.finish();

    thread_local! {
        static STATE: RefCell<XyPhosphorState> = RefCell::new(XyPhosphorState::default());
    }

    let (content_hash, rgba) = STATE.with(|cell| {
        let mut st = cell.borrow_mut();
        let size_changed = st.width != pw || st.height != ph;
        if size_changed {
            st.width = pw;
            st.height = ph;
            st.phosphor.resize((pw as usize) * (ph as usize), 0.0);
            st.phosphor.fill(0.0);
        }

        if !active {
            st.phosphor.fill(0.0);
        } else if playing_live || st.last_samples_hash != samples_hash || size_changed {
            if playing_live {
                decay_phosphor(&mut st.phosphor, 0.72, 0.01);
            } else {
                st.phosphor.fill(0.0);
            }

            let cx = (pw as f32 - 1.0) * 0.5;
            let cy = (ph as f32 - 1.0) * 0.5;
            let radius = (cx.min(cy) * 0.90).max(2.0);
            let inv_sqrt2 = std::f32::consts::FRAC_1_SQRT_2;

            let mut splat = |fx: f32, fy: f32, energy: f32| {
                let ix = fx.round() as i32;
                let iy = fy.round() as i32;
                for dy in -1..=1 {
                    for dx in -1..=1 {
                        let px = ix + dx;
                        let py = iy + dy;
                        if px >= 0 && py >= 0 && px < pw as i32 && py < ph as i32 {
                            let w = if dx == 0 && dy == 0 { 1.0 } else { 0.35 };
                            let idx = (py as usize) * (pw as usize) + (px as usize);
                            st.phosphor[idx] = (st.phosphor[idx] + energy * w).min(1.0);
                        }
                    }
                }
            };

            let mut prev: Option<(f32, f32)> = None;
            for &[left, right] in samples {
                if !left.is_finite() || !right.is_finite() {
                    prev = None;
                    continue;
                }
                let x = ((left - right) * inv_sqrt2).clamp(-1.0, 1.0);
                let y = ((left + right) * inv_sqrt2).clamp(-1.0, 1.0);
                let fx = cx + x * radius;
                let fy = cy - y * radius;
                if let Some((px0, py0)) = prev {
                    let dist = ((fx - px0).powi(2) + (fy - py0).powi(2)).sqrt();
                    let steps = (dist.ceil() as usize).clamp(1, 32);
                    for s in 0..=steps {
                        let t = s as f32 / steps as f32;
                        splat(px0 + (fx - px0) * t, py0 + (fy - py0) * t, 0.45);
                    }
                } else {
                    splat(fx, fy, 0.55);
                }
                prev = Some((fx, fy));
            }
            st.last_samples_hash = samples_hash;
        }

        let tc = theme_colors(target.theme);
        let mut h = DefaultHasher::new();
        "xy".hash(&mut h);
        samples_hash.hash(&mut h);
        playing_live.hash(&mut h);
        (target.theme as u8).hash(&mut h);
        target.transparent_bg.hash(&mut h);
        (area.x, area.y, area.width, area.height, pw, ph).hash(&mut h);
        // Include a coarse phosphor checksum so decaying frames update cleanly while paused frames cache.
        if playing_live {
            let energy_sum: u32 = st
                .phosphor
                .iter()
                .step_by(17)
                .map(|v| (v * 255.0) as u32)
                .sum();
            energy_sum.hash(&mut h);
        }
        let content_hash = h.finish();

        if st.cached_hash != content_hash || st.canvas.width != pw || st.canvas.height != ph {
            let bg = if target.transparent_bg {
                Rgba::TRANSPARENT
            } else {
                Rgba::rgb(tc.surface)
            };
            st.canvas.resize_clear(pw, ph, bg);

            let cx = (pw as f32 - 1.0) * 0.5;
            let cy = (ph as f32 - 1.0) * 0.5;
            let radius = (cx.min(cy) * 0.90).max(2.0);
            let grat = Rgba::with_alpha(tc.divider, 110);
            st.canvas.draw_circle_aa(cx, cy, radius, grat);
            st.canvas.draw_hline(
                (cx - radius).round() as i32,
                (cx + radius).round() as i32,
                cy.round() as i32,
                Rgba::with_alpha(tc.divider, 75),
            );
            st.canvas.draw_vline(
                cx.round() as i32,
                (cy - radius).round() as i32,
                (cy + radius).round() as i32,
                Rgba::with_alpha(tc.divider, 75),
            );

            for py in 0..ph as usize {
                for px in 0..pw as usize {
                    let e = st.phosphor[py * (pw as usize) + px];
                    if e <= 0.02 {
                        continue;
                    }
                    let rgb = if e < 0.45 {
                        lerp_rgb(tc.signal_low, tc.playing, e / 0.45)
                    } else {
                        lerp_rgb(tc.playing, tc.focus, (e - 0.45) / 0.55)
                    };
                    let alpha = (e.sqrt() * 255.0).round().clamp(30.0, 255.0) as u8;
                    st.canvas
                        .blend_pixel(px as i32, py as i32, Rgba::with_alpha(rgb, alpha));
                }
            }
            st.cached_hash = content_hash;
            (content_hash, st.canvas.commit_shared())
        } else {
            (content_hash, st.canvas.share_unchanged())
        }
    });

    target.frame_gfx.push(GraphicPlacement {
        slot: GraphicSlot::DeckXyScope,
        area,
        content_hash,
        width: pw,
        height: ph,
        opaque: !target.transparent_bg,
        rgba,
    });
    true
}

#[derive(Default)]
struct XyScopeScratch {
    cached_size: (usize, usize),
    ring_mask: Vec<u8>,
    sig_mask: Vec<u8>,
    hits: Vec<u16>,
}

fn render_xy_scope(
    buf: &mut Buffer,
    area: Rect,
    ascii_mode: bool,
    samples: &[[f32; 2]],
    active: bool,
) {
    if area.width < 4 || area.height < 3 {
        return;
    }
    let w = usize::from(area.width);
    let h = usize::from(area.height);
    let len = w * h;
    let px_w = w * 2;
    let px_h = h * 4;
    let cx = (px_w as f32 - 1.0) * 0.5;
    let cy = (px_h as f32 - 1.0) * 0.5;
    let rx = (px_w as f32 * 0.45).max(1.0);
    let ry = (px_h as f32 * 0.45).max(1.0);

    std::thread_local! {
        static XY_SCRATCH: std::cell::RefCell<XyScopeScratch> =
            std::cell::RefCell::new(XyScopeScratch::default());
    }

    XY_SCRATCH.with(|cell| {
        let mut sc = cell.borrow_mut();
        if sc.cached_size != (w, h) {
            sc.cached_size = (w, h);
            sc.ring_mask.resize(len, 0);
            sc.ring_mask.fill(0);
            for step in 0..64 {
                let angle = (step as f32 / 64.0) * std::f32::consts::TAU;
                let px = (cx + angle.cos() * rx).round() as isize;
                let py = (cy + angle.sin() * ry).round() as isize;
                plot_dot(&mut sc.ring_mask, None, w, h, px, py);
            }
            for px in 0..px_w as isize {
                if px % 2 == 0 {
                    plot_dot(&mut sc.ring_mask, None, w, h, px, cy.round() as isize);
                }
            }
            for py in 0..px_h as isize {
                if py % 2 == 0 {
                    plot_dot(&mut sc.ring_mask, None, w, h, cx.round() as isize, py);
                }
            }
        }
        sc.sig_mask.resize(len, 0);
        sc.sig_mask.fill(0);
        sc.hits.resize(len, 0);
        sc.hits.fill(0);

        let XyScopeScratch {
            ring_mask,
            sig_mask,
            hits,
            ..
        } = &mut *sc;

        if active {
            let mut coords = [[0_i32; 2]; 512];
            for chunk in samples.chunks(coords.len()) {
                let count =
                    crate::analysis::simd::project_xy_scope(chunk, cx, cy, rx, ry, &mut coords);
                for &[px, py] in &coords[..count] {
                    plot_dot(sig_mask, Some(hits), w, h, px as isize, py as isize);
                }
            }
        }

        for row in 0..h {
            for col in 0..w {
                let idx = row * w + col;
                let count = hits[idx];
                let s_bits = sig_mask[idx];
                let r_bits = ring_mask[idx];
                if s_bits == 0 && r_bits == 0 {
                    continue;
                }
                let color = if count >= 7 {
                    FOCUS
                } else if count >= 3 {
                    PLAYING
                } else if count >= 1 {
                    SIGNAL_LOW
                } else {
                    DIVIDER
                };
                if ascii_mode {
                    let sym = if count >= 7 {
                        "#"
                    } else if count >= 3 {
                        "*"
                    } else if count >= 1 {
                        "+"
                    } else {
                        "."
                    };
                    if let Some(cell) = buf.cell_mut((area.x + col as u16, area.y + row as u16)) {
                        cell.set_symbol(sym)
                            .set_style(Style::default().fg(ink_flag(ascii_mode, color)));
                    }
                } else {
                    let bits = if s_bits != 0 { s_bits } else { r_bits };
                    let ch = char::from_u32(0x2800 + u32::from(bits)).unwrap_or(' ');
                    if let Some(cell) = buf.cell_mut((area.x + col as u16, area.y + row as u16)) {
                        let mut tmp = [0u8; 4];
                        cell.set_symbol(ch.encode_utf8(&mut tmp))
                            .set_style(Style::default().fg(ink_flag(ascii_mode, color)));
                    }
                }
            }
        }
    });
}

fn plot_dot(
    mask: &mut [u8],
    mut hits: Option<&mut [u16]>,
    w: usize,
    h: usize,
    px: isize,
    py: isize,
) {
    if px < 0 || py < 0 {
        return;
    }
    let ux = px as usize;
    let uy = py as usize;
    let col = ux / 2;
    let row = uy / 4;
    if col >= w || row >= h {
        return;
    }
    let idx = row * w + col;
    mask[idx] |= BRAILLE_DOTS[ux % 2][uy % 4];
    if let Some(ref mut h_vec) = hits {
        h_vec[idx] = h_vec[idx].saturating_add(1);
    }
}

fn render_metadata(
    frame: &mut Frame<'_>,
    area: Rect,
    ascii_mode: bool,
    view: &mut DeckView<'_>,
) -> Option<Rect> {
    let bank = view.bank;
    let snapshot = view.snapshot;
    let Some(track) = snapshot.and_then(|s| s.track.as_ref()) else {
        let (_, rw) = center_slot(usize::from(area.width), ascii_mode, view);
        let legend_w = if view.deck_panel_policy == DeckPanelPolicy::KeyHints && rw >= 12 {
            u16::try_from(rw).unwrap_or(0).min(area.width)
        } else {
            0
        };
        let left_w = area.width.saturating_sub(legend_w);
        if area.height > 0 && left_w > 0 {
            frame.render_widget(
                Paragraph::new(Line::from(Span::styled(
                    clip_ellipsis("No track loaded", usize::from(left_w), ascii_mode),
                    Style::default().fg(ink_flag(ascii_mode, MUTED)),
                ))),
                Rect {
                    height: 1,
                    width: left_w,
                    ..area
                },
            );
        }
        if legend_w > 0 {
            let slot = Rect {
                x: area.x + left_w,
                width: legend_w,
                ..area
            };
            render_center_panel(frame.buffer_mut(), slot, ascii_mode, view);
        }
        return None;
    };

    let track_path = track.path();
    let is_midi = matches!(track, Track::Midi { .. });
    let file_title = track_path
        .file_name()
        .map(|n| safe_text(&n.to_string_lossy()).into_owned())
        .unwrap_or_default();
    let location = track_path
        .parent()
        .map(|_| short_parent_dir(track_path))
        .filter(|s| !s.is_empty());

    let meta = snapshot.and_then(|s| s.metadata.as_ref());
    let chip_meta = snapshot.and_then(|s| s.chip_metadata.as_ref());
    let pos = snapshot.and_then(|s| s.tracker_position);
    let title = meta
        .map(|m| safe_text(&m.title).into_owned())
        .filter(|t| !t.is_empty())
        .or_else(|| {
            chip_meta
                .map(|m| safe_text(&m.title).into_owned())
                .filter(|t| !t.is_empty())
        })
        .unwrap_or(file_title);
    let dot = if ascii_mode { "|" } else { "·" };

    let mut left_rows: Vec<(&'static str, String)> = Vec::with_capacity(5);
    if !title.is_empty() {
        left_rows.push(("Title", title));
    }
    if let Some(m) = meta {
        left_rows.push((
            "Format",
            format!("{} ({} ch)", safe_text(&m.format), m.channels),
        ));
        if view.active_tab != ActiveTab::Timeline {
            left_rows.push((
                "Orders",
                format!("{:02} orders {dot} {:02} patterns", m.orders, m.patterns),
            ));
        }
    } else if let Some(cm) = chip_meta {
        let fmt = safe_text(&cm.format);
        let chip = safe_text(&cm.chip_name);
        let fmt_line = match (!chip.is_empty(), cm.voice_count > 0) {
            (true, true) => format!("{fmt} {dot} {chip} ({} ch)", cm.voice_count),
            (true, false) => format!("{fmt} {dot} {chip}"),
            (false, true) => format!("{fmt} ({} ch)", cm.voice_count),
            (false, false) => fmt.into_owned(),
        };
        if !fmt_line.is_empty() {
            left_rows.push(("Format", fmt_line));
        }
        let author = safe_text(&cm.author);
        if !author.is_empty() {
            left_rows.push(("Author", author.into_owned()));
        }
    } else if is_midi {
        left_rows.push(("Format", "MIDI".to_owned()));
    }
    if let Some(loc) = location {
        left_rows.push(("Location", loc));
    }
    if let Some(m) = meta {
        let smp_str = if m.instruments.is_empty() {
            format!("{} samples", m.samples.len())
        } else {
            format!(
                "{} samples {dot} {} instruments",
                m.samples.len(),
                m.instruments.len()
            )
        };
        left_rows.push(("Samples", smp_str));
    } else if let Some(cm) = chip_meta {
        let copyright = safe_text(&cm.copyright);
        let subsong_count = cm.subsongs.len();
        if !copyright.is_empty() && subsong_count > 1 {
            left_rows.push((
                "Info",
                format!("{copyright} {dot} {subsong_count} subsongs"),
            ));
        } else if !copyright.is_empty() {
            left_rows.push(("Released", copyright.into_owned()));
        } else if subsong_count > 1 {
            left_rows.push(("Subsongs", format!("{subsong_count} subsongs")));
        }
    }

    let mut right_rows: Vec<(&'static str, String)> = Vec::with_capacity(5);
    if let Some(engine_label) = snapshot
        .and_then(|s| s.active_engine.map(|e| e.label()))
        .or_else(|| meta.map(|m| m.engine.label()))
    {
        let value = match view.engine_badge {
            Some(badge) => format!("{engine_label} {badge}"),
            None => engine_label.to_owned(),
        };
        right_rows.push(("Engine", value));
    } else if let Some(badge) = view.engine_badge {
        right_rows.push(("Engine", badge.to_owned()));
    }
    if let Some(p) = pos {
        if view.active_tab != ActiveTab::Timeline || ascii_mode {
            right_rows.push((
                "Tempo",
                format!("{} BPM {dot} speed {:02}", p.tempo, p.speed),
            ));
        }
        if let Some(m) = meta {
            let active = p.playing_channels.max(0) as usize;
            let active_text = if active > m.channels && m.channels > 0 {
                format!("{active} voices ({} ch)", m.channels)
            } else if view.active_tab == ActiveTab::Timeline {
                format!("{active}/{} active", m.channels)
            } else {
                format!("{active}/{}", m.channels)
            };
            let label = if view.active_tab == ActiveTab::Timeline {
                "Voices"
            } else {
                "Active"
            };
            right_rows.push((label, active_text));
        }
    }
    if is_midi {
        if let Some(notes) = view.midi_notes {
            let bpm = notes.tempo_at(view.playback_secs);
            let (num, den) = notes.time_sig_at(view.playback_secs);
            right_rows.push(("Tempo", format!("{bpm:.0} BPM {dot} {num}/{den}")));
        }
        if let Some(bank_path) = bank {
            let sf2 = bank_path
                .file_name()
                .map(|n| safe_text(&n.to_string_lossy()).into_owned())
                .unwrap_or_else(|| "None".to_owned());
            right_rows.push(("SF2", sf2));
        } else if let Some(crate::audio::ActiveEngine::Midi(id)) =
            snapshot.and_then(|s| s.active_engine)
            && id != crate::audio::MidiBackendId::Hardware
        {
            right_rows.push(("Synth", id.label().to_owned()));
        }
    } else if let Some(recent) = view.recent_instruments.first() {
        let name = safe_text(&recent.name).into_owned();
        let sample_text = if name.is_empty() {
            format!("#{:02}", recent.inst)
        } else {
            format!("#{:02} {name}", recent.inst)
        };
        right_rows.push(("Sample", sample_text));
    }
    if view.status == SignalStatus::Playing {
        if let Some(corr) = stereo_correlation(view.xy_samples) {
            let tag = if corr >= 0.95 {
                "Mono"
            } else if corr >= 0.25 {
                "Stereo"
            } else if corr >= -0.25 {
                "Wide"
            } else {
                "Out-of-phase"
            };
            right_rows.push(("Stereo", format!("{corr:+.2} {tag}")));
        }
        if let Some(levels) = view.levels {
            right_rows.push(("RMS", format_rms(levels)));
        }
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum RightPane {
        MiniViz,
        Telemetry,
        Hidden,
    }

    let total_w = usize::from(area.width);
    let two_col = total_w >= 54;
    let (can_fit_center_geom, anim_center_rw) = center_slot(total_w, ascii_mode, view);
    let mini_viz_scale = view.mini_viz_scale.clamp(0.0, 1.0);
    let right_pane = if anim_center_rw >= 12 {
        RightPane::MiniViz
    } else if can_fit_center_geom && mini_viz_scale > 0.02 {
        // Collapsing below 12 cols: finish sliding out before snapping in telemetry.
        RightPane::Hidden
    } else {
        match view.deck_panel_policy {
            DeckPanelPolicy::Off | DeckPanelPolicy::KeyHints => RightPane::Hidden,
            DeckPanelPolicy::Telemetry
            | DeckPanelPolicy::MiniVisualizer
            | DeckPanelPolicy::Auto => {
                if two_col {
                    RightPane::Telemetry
                } else {
                    RightPane::Hidden
                }
            }
        }
    };

    let use_center = right_pane == RightPane::MiniViz;
    let show_telemetry = right_pane == RightPane::Telemetry;
    let (left_w, right_w) = match right_pane {
        RightPane::MiniViz => (total_w.saturating_sub(anim_center_rw), anim_center_rw),
        RightPane::Telemetry => {
            let rw = (total_w * 42 / 100)
                .clamp(24, 38)
                .min(total_w.saturating_sub(30));
            (total_w.saturating_sub(rw), rw)
        }
        RightPane::Hidden => (total_w.saturating_sub(anim_center_rw), anim_center_rw),
    };

    let left_label_w = match view.density {
        UiDensity::Compact => 9usize,
        UiDensity::Normal => 10usize,
        UiDensity::Relaxed => 12usize,
    };
    let right_label_w = match view.density {
        UiDensity::Compact => 7usize,
        UiDensity::Normal => 8usize,
        UiDensity::Relaxed => 10usize,
    };
    let rows_len = if show_telemetry {
        left_rows.len().max(right_rows.len())
    } else {
        left_rows.len()
    };
    for idx in 0..rows_len {
        if idx >= usize::from(area.height) {
            break;
        }
        let mut spans = Vec::new();
        let left_used = if let Some((k, v)) = left_rows.get(idx) {
            let label = format!("{:<left_label_w$}", format!("{k}:"));
            let clipped_v = marquee_text(
                v,
                left_w.saturating_sub(left_label_w + 1),
                view.marquee_secs,
                view.reduced_motion,
                ascii_mode,
            );
            let used = left_label_w + display_width(&clipped_v);
            spans.push(Span::styled(
                label,
                Style::default().fg(ink_flag(ascii_mode, MUTED)),
            ));
            spans.push(Span::styled(
                clipped_v,
                Style::default().fg(ink_flag(ascii_mode, TEXT)),
            ));
            used
        } else {
            0
        };
        if show_telemetry && let Some((rk, rv)) = right_rows.get(idx) {
            let pad = left_w.saturating_sub(left_used);
            let rlabel = format!("{:<right_label_w$}", format!("{rk}:"));
            spans.push(Span::raw(" ".repeat(pad)));
            spans.push(Span::styled(
                rlabel,
                Style::default().fg(ink_flag(ascii_mode, MUTED)),
            ));
            spans.push(Span::styled(
                marquee_text(
                    rv,
                    right_w.saturating_sub(right_label_w),
                    view.marquee_secs,
                    view.reduced_motion,
                    ascii_mode,
                ),
                Style::default().fg(ink_flag(ascii_mode, TEXT)),
            ));
        }
        frame.render_widget(
            Paragraph::new(Line::from(spans)),
            Rect {
                x: area.x,
                y: area.y + idx as u16,
                width: u16::try_from(if use_center { left_w } else { total_w })
                    .unwrap_or(area.width),
                height: 1,
            },
        );
    }

    if use_center && right_w >= 12 {
        let center_rect = Rect {
            x: area.x.saturating_add(u16::try_from(left_w).unwrap_or(0)),
            y: area.y,
            width: u16::try_from(right_w).unwrap_or(0).min(area.width),
            height: area.height,
        };
        render_center_panel(frame.buffer_mut(), center_rect, ascii_mode, view);
        return (view.deck_panel_policy != DeckPanelPolicy::KeyHints).then_some(center_rect);
    }
    None
}

fn render_center_panel(buf: &mut Buffer, area: Rect, ascii: bool, view: &mut DeckView<'_>) {
    if area.width < 12 || area.height < 3 {
        return;
    }
    let sep = if ascii { "|" } else { "│" };
    let div_style = Style::default().fg(ink_flag(ascii, DIVIDER));
    for y in area.y..area.bottom() {
        buf.set_stringn(area.x, y, sep, 1, div_style);
    }
    let pad_left: u16 = match view.density {
        UiDensity::Compact => 1,
        UiDensity::Normal => 2,
        UiDensity::Relaxed => {
            if area.width >= 24 {
                3
            } else {
                2
            }
        }
    };
    let inner = Rect {
        x: area.x.saturating_add(pad_left),
        y: area.y,
        width: area.width.saturating_sub(pad_left),
        height: area.height,
    };
    if inner.width < 8 || inner.height < 2 {
        return;
    }

    if view.deck_panel_policy == DeckPanelPolicy::KeyHints {
        render_center_legend(buf, inner, ascii, view);
        return;
    }

    let mode = view.mini_viz_render_mode;
    let is_hw_midi = view.snapshot.and_then(|s| s.active_engine)
        == Some(crate::audio::ActiveEngine::Midi(
            crate::audio::MidiBackendId::Hardware,
        ));
    let title = if mode == DeckCenterMode::Spectrum && is_hw_midi {
        "MIDI Ext [!] Panic"
    } else {
        mode.label()
    };
    buf.set_stringn(
        inner.x,
        inner.y,
        title,
        usize::from(inner.width),
        Style::default().fg(ink_flag(ascii, crate::ui::INFO)),
    );

    let body = Rect {
        x: inner.x,
        y: inner.y.saturating_add(1),
        width: inner.width,
        height: inner.height.saturating_sub(1),
    };
    if body.height == 0 {
        return;
    }

    match mode {
        DeckCenterMode::Spectrum if is_hw_midi => {
            if let Some(notes) = view.midi_notes {
                crate::ui::player::midi_histogram(
                    buf,
                    body,
                    notes,
                    view.playback_secs,
                    view.status == SignalStatus::Playing,
                    ascii,
                );
            }
        }
        DeckCenterMode::Spectrum => render_center_spectrum(buf, body, ascii, view),
        DeckCenterMode::Instruments => render_center_instruments(buf, body, ascii, view),
        DeckCenterMode::PianoRoll => render_center_piano(buf, body, ascii, view),
        DeckCenterMode::Clock => render_center_clock(buf, body, ascii, view),
        DeckCenterMode::Off => {}
    }
}

fn tab_label(tab: ActiveTab) -> &'static str {
    match tab {
        ActiveTab::Library => "Library",
        ActiveTab::Visualizer => "Visualizer",
        ActiveTab::Timeline => "Patterns",
        ActiveTab::Settings => "Settings",
    }
}

/// Key/label pairs flowed column by column. `? help` stays when the list is cut.
fn render_center_legend(buf: &mut Buffer, inner: Rect, ascii: bool, view: &DeckView<'_>) {
    let col_gap: usize = match view.density {
        UiDensity::Compact => 2,
        UiDensity::Normal => 3,
        UiDensity::Relaxed => 4,
    };
    buf.set_stringn(
        inner.x,
        inner.y,
        tab_label(view.active_tab),
        usize::from(inner.width),
        Style::default().fg(ink_flag(ascii, crate::ui::INFO)),
    );

    let rows = usize::from(inner.height - 1);
    let width = usize::from(inner.width);
    let keys: Vec<_> = view
        .legend
        .iter()
        .map(|(k, _)| format_hint_key(k, ascii))
        .collect();
    let key_w = keys.iter().map(|k| display_width(k)).max().unwrap_or(0);
    let label_w = view
        .legend
        .iter()
        .map(|(_, l)| display_width(l))
        .max()
        .unwrap_or(0);
    let col_w = key_w + 1 + label_w;
    let cols = ((width + col_gap) / (col_w + col_gap)).max(1);
    let capacity = rows * cols;

    let mut shown: Vec<usize> = (0..keys.len()).collect();
    if shown.len() > capacity && capacity > 0 {
        let help = view
            .legend
            .last()
            .is_some_and(|(k, l)| k == "?" && l == "help");
        shown.truncate(capacity - usize::from(help));
        if help {
            shown.push(keys.len() - 1);
        }
    }

    let key_style = Style::default()
        .fg(ink_flag(ascii, WARNING))
        .add_modifier(Modifier::BOLD);
    let label_style = Style::default().fg(ink_flag(ascii, MUTED));
    for (slot, &idx) in shown.iter().take(capacity).enumerate() {
        let x = usize::from(inner.x) + (slot / rows) * (col_w + col_gap);
        let y = inner.y + 1 + (slot % rows) as u16;
        let avail = usize::from(inner.right()).saturating_sub(x);
        let key = &keys[idx];
        buf.set_stringn(x as u16, y, key, avail, key_style);
        let label_x = key_w + 1;
        if avail > label_x {
            let lbl = &view.legend[idx].1;
            buf.set_stringn(
                x as u16 + label_x as u16,
                y,
                lbl,
                avail - label_x,
                label_style,
            );
            let drawn_w = (label_x + display_width(lbl)).min(avail) as u16;
            crate::ui::legend::record_hit(Rect::new(x as u16, y, drawn_w, 1), &view.legend[idx].0);
        }
    }
}

fn render_center_spectrum(buf: &mut Buffer, area: Rect, ascii: bool, view: &DeckView<'_>) {
    let cols = usize::from(area.width);
    let rows = usize::from(area.height);
    if cols == 0 || rows == 0 {
        return;
    }
    let active = view.status == SignalStatus::Playing || view.frozen;
    if !active {
        let y = area.bottom().saturating_sub(1);
        let baseline = if ascii { "-" } else { "─" };
        let style = Style::default().fg(ink_flag(ascii, DIVIDER));
        for col in 0..area.width {
            buf.set_stringn(area.x + col, y, baseline, 1, style);
        }
        return;
    }

    let lut = meter_lut();
    if ascii || view.safe_glyphs {
        let bins = cols;
        let half_rows = rows * 2;
        for col in 0..bins {
            let band_idx = (col * BANDS / bins.max(1)).min(BANDS - 1);
            let level = f64::from(((view.spectrum[band_idx] + 80.0) / 80.0).clamp(0.0, 1.0));
            let filled_steps = if ascii {
                (level * rows as f64).round() as usize
            } else {
                (level * half_rows as f64).round() as usize
            };
            for row in 0..rows {
                let from_bottom = rows - 1 - row;
                let sym = if ascii {
                    if from_bottom < filled_steps {
                        "#"
                    } else {
                        continue;
                    }
                } else {
                    let bottom_half = from_bottom * 2;
                    if bottom_half >= filled_steps {
                        continue;
                    }
                    if bottom_half + 1 < filled_steps {
                        "█"
                    } else {
                        "▄"
                    }
                };
                let lut_idx = (((from_bottom + 1) as f32 / rows as f32) * 255.0).round() as usize;
                if let Some(cell) = buf.cell_mut((area.x + col as u16, area.y + row as u16)) {
                    cell.set_symbol(sym)
                        .set_fg(ink_flag(ascii, lut[lut_idx.min(255)]));
                }
            }
        }
        return;
    }

    // Zero-alloc Braille bar graph: 2 sub-columns per terminal column, 4 dots per row.
    const LEFT_FILL: [u8; 5] = [0x00, 0x40, 0x44, 0x46, 0x47];
    const RIGHT_FILL: [u8; 5] = [0x00, 0x80, 0xA0, 0xB0, 0xB8];
    let bins = cols * 2;
    let sub_rows = rows * 4;
    let mut tmp = [0_u8; 4];
    for col in 0..cols {
        let l_band = ((col * 2) * BANDS / bins.max(1)).min(BANDS - 1);
        let r_band = ((col * 2 + 1) * BANDS / bins.max(1)).min(BANDS - 1);
        let l_dots = (((view.spectrum[l_band] + 80.0) / 80.0).clamp(0.0, 1.0) * sub_rows as f32)
            .round() as usize;
        let r_dots = (((view.spectrum[r_band] + 80.0) / 80.0).clamp(0.0, 1.0) * sub_rows as f32)
            .round() as usize;
        for row in 0..rows {
            let from_bottom = rows - 1 - row;
            let base_dot = from_bottom * 4;
            let ld = l_dots.saturating_sub(base_dot).min(4);
            let rd = r_dots.saturating_sub(base_dot).min(4);
            let bits = LEFT_FILL[ld] | RIGHT_FILL[rd];
            if bits == 0 {
                continue;
            }
            let lut_idx = (((from_bottom + 1) as f32 / rows as f32) * 255.0).round() as usize;
            let ch = char::from_u32(0x2800 + u32::from(bits)).unwrap_or(' ');
            if let Some(cell) = buf.cell_mut((area.x + col as u16, area.y + row as u16)) {
                cell.set_symbol(ch.encode_utf8(&mut tmp))
                    .set_fg(lut[lut_idx.min(255)]);
            }
        }
    }
}

fn render_center_instruments(buf: &mut Buffer, area: Rect, ascii: bool, view: &DeckView<'_>) {
    if view.recent_instruments.is_empty() {
        let msg = if view
            .snapshot
            .and_then(|s| s.track.as_ref())
            .is_some_and(|t| matches!(t, Track::Midi { .. }))
        {
            "MIDI track"
        } else {
            "No active voices"
        };
        buf.set_stringn(
            area.x,
            area.y,
            clip_ellipsis(msg, usize::from(area.width), ascii),
            usize::from(area.width),
            Style::default().fg(ink_flag(ascii, MUTED)),
        );
        return;
    }
    let tracker_pos = view.snapshot.and_then(|s| s.tracker_position);
    let chan_vu = tracker_pos.as_ref().map_or(&[][..], |p| {
        &p.channel_vu[..usize::from(p.channel_vu_len).min(64)]
    });
    for (idx, item) in view
        .recent_instruments
        .iter()
        .take(usize::from(area.height))
        .enumerate()
    {
        let y = area.y + idx as u16;
        let prefix = format!("{:<2} {:<3} ", item.inst, item.note);
        buf.set_stringn(
            area.x,
            y,
            &prefix,
            7,
            Style::default().fg(ink_flag(ascii, FOCUS)),
        );
        let bar_w = 5u16.min(area.width.saturating_sub(8));
        let vu = f32::from(chan_vu.get(item.channel).copied().unwrap_or(0)) / 255.0;
        render_subcell_bar(buf, area.x + 7, y, bar_w, vu, None, ascii);
        let name_x = area.x + 7 + bar_w + 1;
        let avail = usize::from(area.right().saturating_sub(name_x));
        if avail > 0 {
            buf.set_stringn(
                name_x,
                y,
                clip_ellipsis(&item.name, avail, ascii),
                avail,
                Style::default().fg(ink_flag(ascii, TEXT)),
            );
        }
    }
}

pub(super) fn clock_glyph_wide(ch: char) -> [&'static str; 3] {
    match ch {
        '0' => ["█▀▀▀█", "█   █", "█▄▄▄█"],
        '1' => ["   ▀█", "    █", "    █"],
        '2' => ["▀▀▀▀█", "█▀▀▀▀", "█▄▄▄▄"],
        '3' => ["▀▀▀▀█", "▀▀▀▀█", "▄▄▄▄█"],
        '4' => ["█   █", "▀▀▀▀█", "    █"],
        '5' => ["█▀▀▀▀", "▀▀▀▀█", "▄▄▄▄█"],
        '6' => ["█▀▀▀▀", "█▀▀▀█", "█▄▄▄█"],
        '7' => ["▀▀▀▀█", "    █", "    █"],
        '8' => ["█▀▀▀█", "█▀▀▀█", "█▄▄▄█"],
        '9' => ["█▀▀▀█", "▀▀▀▀█", "▄▄▄▄█"],
        ':' => ["▄", " ", "▀"],
        '.' => [" ", " ", "▄"],
        '-' => ["     ", "▀▀▀▀▀", "     "],
        _ => [" ", " ", " "],
    }
}

pub(super) fn clock_glyph_narrow(ch: char) -> [&'static str; 3] {
    match ch {
        '0' => ["█▀█", "█ █", "█▄█"],
        '1' => ["  █", "  █", "  █"],
        '2' => ["▀▀█", "█▀▀", "█▄▄"],
        '3' => ["▀▀█", "▀▀█", "▄▄█"],
        '4' => ["█ █", "▀▀█", "  █"],
        '5' => ["█▀▀", "▀▀█", "▄▄█"],
        '6' => ["█▀▀", "█▀█", "█▄█"],
        '7' => ["▀▀█", "  █", "  █"],
        '8' => ["█▀█", "█▀█", "█▄█"],
        '9' => ["█▀█", "▀▀█", "▄▄█"],
        ':' => ["▄", " ", "▀"],
        '.' => [" ", " ", "▄"],
        '-' => ["   ", "▀▀▀", "   "],
        _ => [" ", " ", " "],
    }
}

pub(super) fn big_digits_width(text: &str, digit_w: usize) -> usize {
    let mut w = 0usize;
    for (i, ch) in text.chars().enumerate() {
        if i > 0 {
            w += 1;
        }
        w += if matches!(ch, ':' | '.') { 1 } else { digit_w };
    }
    w
}

pub(super) fn draw_big_digits(
    buf: &mut Buffer,
    area: Rect,
    x: u16,
    y: u16,
    text: &str,
    narrow: bool,
    style: Style,
) {
    let mut cx = x;
    for (i, ch) in text.chars().enumerate() {
        if i > 0 {
            cx = cx.saturating_add(1);
        }
        let rows = if narrow {
            clock_glyph_narrow(ch)
        } else {
            clock_glyph_wide(ch)
        };
        let gw = if matches!(ch, ':' | '.') {
            1
        } else if narrow {
            3
        } else {
            5
        };
        if cx >= area.right() {
            break;
        }
        let avail = usize::from(area.right().saturating_sub(cx));
        for (ri, row_str) in rows.iter().enumerate() {
            let ry = y.saturating_add(ri as u16);
            if ry < area.bottom() {
                buf.set_stringn(cx, ry, *row_str, avail, style);
            }
        }
        cx = cx.saturating_add(gw);
    }
}

fn clock_display_width(text: &str, digit_w: usize) -> usize {
    let mut w = 0usize;
    for (i, ch) in text.chars().enumerate() {
        if i > 0 {
            w += 1;
        }
        w += if ch == ':' { 1 } else { digit_w };
    }
    w
}

fn clock_spec_line(view: &DeckView<'_>, snapshot: &Snapshot) -> String {
    let khz = format!("{:.1}KHZ", snapshot.sample_rate as f32 / 1000.0);
    let ch = snapshot.metadata.as_ref().map(|m| m.channels).or_else(|| {
        snapshot
            .chip_metadata
            .as_ref()
            .map(|cm| cm.voice_count)
            .filter(|&v| v > 0)
    });
    let bpm = snapshot
        .tracker_position
        .map(|p| p.tempo)
        .filter(|&t| t > 0)
        .or_else(|| {
            matches!(snapshot.track.as_ref(), Some(Track::Midi { .. }))
                .then(|| {
                    view.midi_notes
                        .map(|n| n.tempo_at(view.playback_secs).round() as i32)
                })
                .flatten()
                .filter(|&t| t > 0)
        });

    let mut parts = Vec::with_capacity(3);
    if let Some(bpm) = bpm {
        parts.push(format!("{bpm} BPM"));
    }
    if let Some(ch) = ch {
        parts.push(format!("{ch}CH"));
    }
    parts.push(khz);
    parts.join(" · ")
}

fn render_clock_meter_row(
    buf: &mut Buffer,
    row: Rect,
    label: &str,
    level: Option<f32>,
    clipping: bool,
    ascii: bool,
) {
    let width = usize::from(row.width);
    if width < 10 {
        return;
    }
    buf.set_stringn(
        row.x,
        row.y,
        label,
        1,
        Style::default().fg(ink_flag(ascii, MUTED)),
    );
    let db_str = match level {
        Some(v) if v > 1e-4 => {
            let db = (20.0 * v.log10()).round().clamp(-60.0, 0.0) as i32;
            format!("{db:>3}")
        }
        Some(_) => " -∞".to_owned(),
        None => " --".to_owned(),
    };
    let bar_w = width.saturating_sub(6).min(16);
    let bar_x = row.x.saturating_add(2);
    let filled = match level {
        Some(v) if v > 1e-4 => {
            let db = (20.0 * v.log10()).clamp(-48.0, 0.0);
            let frac = ((db + 48.0) / 48.0).clamp(0.0, 1.0);
            (frac * bar_w as f32).round() as usize
        }
        _ => 0,
    };
    let lut = meter_lut();
    for i in 0..bar_w {
        let ch = "▪";
        let color = if i < filled {
            let t = (i + 1) as f32 / bar_w.max(1) as f32;
            let idx = ((t * (lut.len() - 1) as f32).round() as usize).min(lut.len() - 1);
            if clipping && i + 1 == bar_w {
                crate::ui::ERROR
            } else {
                lut[idx]
            }
        } else {
            DIVIDER
        };
        buf.set_stringn(
            bar_x.saturating_add(i as u16),
            row.y,
            ch,
            1,
            Style::default().fg(ink_flag(ascii, color)),
        );
    }
    let db_x = bar_x.saturating_add(bar_w as u16 + 1);
    let db_color = if clipping {
        crate::ui::ERROR
    } else if level.is_some() {
        MUTED
    } else {
        DIVIDER
    };
    buf.set_stringn(
        db_x,
        row.y,
        &db_str,
        width.saturating_sub(bar_w + 3),
        Style::default().fg(ink_flag(ascii, db_color)),
    );
}

fn render_center_clock(buf: &mut Buffer, area: Rect, ascii: bool, view: &DeckView<'_>) {
    let now = chrono::Local::now();
    render_center_clock_at(buf, area, ascii, view, now.naive_local());
}

fn render_center_clock_at(
    buf: &mut Buffer,
    area: Rect,
    ascii: bool,
    view: &DeckView<'_>,
    now: chrono::NaiveDateTime,
) {
    use chrono::{Datelike, Timelike};

    if area.width == 0 || area.height == 0 {
        return;
    }

    let has_track = view.snapshot.and_then(|s| s.track.as_ref()).is_some();
    let time_text = format!("{:02}:{:02}", now.hour(), now.minute());
    let secs_text = format!(":{:02}", now.second());
    let weekday = match now.weekday() {
        chrono::Weekday::Mon => "MON",
        chrono::Weekday::Tue => "TUE",
        chrono::Weekday::Wed => "WED",
        chrono::Weekday::Thu => "THU",
        chrono::Weekday::Fri => "FRI",
        chrono::Weekday::Sat => "SAT",
        chrono::Weekday::Sun => "SUN",
    };
    let date_text = format!(
        "{weekday} {:04}-{:02}-{:02}",
        now.year(),
        now.month(),
        now.day()
    );

    let digit_color = match view.status {
        SignalStatus::Playing => PLAYING,
        SignalStatus::Paused => WARNING,
        SignalStatus::Stopped | SignalStatus::NoData => MUTED,
    };
    let digit_style = Style::default()
        .fg(ink_flag(ascii, digit_color))
        .add_modifier(Modifier::BOLD);
    let status_tag = match view.status {
        SignalStatus::Playing => "PLAY",
        SignalStatus::Paused => "PAUSE",
        SignalStatus::Stopped | SignalStatus::NoData => "STOP",
    };

    let wide_w = clock_display_width(&time_text, 5);
    let narrow_w = clock_display_width(&time_text, 3);
    let (digit_w, blocky_w) = if !ascii && area.height >= 3 && wide_w <= usize::from(area.width) {
        (5usize, wide_w)
    } else if !ascii && area.height >= 3 && narrow_w <= usize::from(area.width) {
        (3usize, narrow_w)
    } else {
        (0usize, 0usize)
    };

    if digit_w == 0 {
        let line = format!("{time_text}{secs_text}  {date_text}");
        buf.set_stringn(
            area.x,
            area.y,
            clip_ellipsis(&line, usize::from(area.width), ascii),
            usize::from(area.width),
            digit_style,
        );
        return;
    }

    for row in 0..3u16 {
        let mut x = area.x;
        for (i, ch) in time_text.chars().enumerate() {
            if i > 0 {
                x = x.saturating_add(1);
            }
            let glyph = if digit_w == 5 {
                clock_glyph_wide(ch)[usize::from(row)]
            } else {
                clock_glyph_narrow(ch)[usize::from(row)]
            };
            let gw = if ch == ':' { 1 } else { digit_w };
            buf.set_stringn(x, area.y + row, glyph, gw, digit_style);
            x = x.saturating_add(gw as u16);
        }
    }

    let div_style = Style::default().fg(ink_flag(ascii, DIVIDER));
    let sub_style = Style::default().fg(ink_flag(ascii, TEXT));

    let side_gap = 3usize;
    let right_avail = usize::from(area.width).saturating_sub(blocky_w + side_gap);
    let show_side = has_track && area.height >= 4 && right_avail >= 16;

    if area.height >= 4 {
        let sy = area.y + 3;
        let pad = blocky_w.saturating_sub(date_text.len()) / 2;
        let sx = area.x.saturating_add(pad as u16);
        let max_x = area.x.saturating_add(blocky_w as u16).min(area.right());
        let rem = usize::from(max_x.saturating_sub(sx));
        if rem > 0 {
            buf.set_stringn(
                sx,
                sy,
                clip_ellipsis(&date_text, rem, ascii),
                rem,
                sub_style,
            );
        }
    } else if !show_side {
        let side_x = area.x.saturating_add(blocky_w as u16 + 1);
        let rem = usize::from(area.right().saturating_sub(side_x));
        if rem >= secs_text.len() {
            buf.set_stringn(side_x, area.y + 2, &secs_text, rem, div_style);
        }
    }

    if show_side && let Some(snapshot) = view.snapshot {
        let rx = area.x.saturating_add((blocky_w + side_gap) as u16);
        let rw = usize::from(area.right().saturating_sub(rx));

        // Row 0: Lit/dim hardware status flags.
        let mut fx = rx;
        let max_fx = area.right();
        let flag_style = if view.status == SignalStatus::Playing {
            Style::default()
                .fg(ink_flag(ascii, PLAYING))
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(ink_flag(ascii, digit_color))
        };
        if fx.saturating_add(status_tag.len() as u16) <= max_fx {
            buf.set_stringn(fx, area.y, status_tag, status_tag.len(), flag_style);
            fx = fx.saturating_add(status_tag.len() as u16 + 2);
        }
        if let (Some(pos), Some(meta)) = (snapshot.tracker_position, snapshot.metadata.as_ref()) {
            let ord = format!("ORD {:02}/{:02}", pos.order, meta.orders);
            if fx.saturating_add(ord.len() as u16) <= max_fx {
                buf.set_stringn(
                    fx,
                    area.y,
                    &ord,
                    ord.len(),
                    Style::default().fg(ink_flag(ascii, crate::ui::INFO)),
                );
                fx = fx.saturating_add(ord.len() as u16 + 2);
            }
        }
        if fx.saturating_add(4) <= max_fx {
            let mute_style = if snapshot.muted {
                Style::default()
                    .fg(ink_flag(ascii, WARNING))
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(ink_flag(ascii, DIVIDER))
            };
            buf.set_stringn(fx, area.y, "MUTE", 4, mute_style);
        }

        // Row 1: Technical spec line (BPM when available, channels, sample rate).
        let spec = clock_spec_line(view, snapshot);
        buf.set_stringn(
            rx,
            area.y + 1,
            clip_ellipsis(&spec, rw, ascii),
            rw,
            Style::default().fg(ink_flag(ascii, TEXT)),
        );

        // Rows 2..3: L / R segmented dBFS meters.
        let active_levels = (view.status == SignalStatus::Playing)
            .then_some(view.levels)
            .flatten();
        let rw_u16 = u16::try_from(rw).unwrap_or(0);
        render_clock_meter_row(
            buf,
            Rect::new(rx, area.y + 2, rw_u16, 1),
            "L",
            active_levels.map(|l| l.peak[0]),
            active_levels.is_some_and(|l| l.clipping[0]),
            ascii,
        );
        render_clock_meter_row(
            buf,
            Rect::new(rx, area.y + 3, rw_u16, 1),
            "R",
            active_levels.map(|l| l.peak[1]),
            active_levels.is_some_and(|l| l.clipping[1]),
            ascii,
        );
    }
}

fn render_center_piano(buf: &mut Buffer, area: Rect, ascii: bool, view: &mut DeckView<'_>) {
    let mut active_pitches = [false; 128];
    let is_midi = view
        .snapshot
        .and_then(|s| s.track.as_ref())
        .is_some_and(|t| matches!(t, Track::Midi { .. }));
    if is_midi {
        if let Some(notes) = view.midi_notes {
            let sec = view.playback_secs.max(0.0);
            for note in notes.viewport((sec - 0.05).max(0.0), sec) {
                if usize::from(note.pitch) < 128 {
                    active_pitches[usize::from(note.pitch)] = true;
                }
            }
        }
    } else {
        for pitch in view.active_channel_notes.iter().flatten() {
            if usize::from(*pitch) < 128 {
                active_pitches[usize::from(*pitch)] = true;
            }
        }
    }

    // Up to 48-semitone keyboard window: C3 (48) .. B6 (95)
    let start_pitch = 48u8;
    let keys = usize::from(area.width).min(48);
    let key_rows = usize::from(area.height.saturating_sub(1)).clamp(1, 2);
    let mut rendered_kitty = false;
    if !ascii
        && !view.safe_glyphs
        && keys >= 12
        && let Some(target) = view.gfx.as_deref_mut()
    {
        let piano_rect = Rect::new(area.x, area.y, keys as u16, key_rows as u16);
        rendered_kitty =
            render_center_piano_kitty(piano_rect, start_pitch, keys, &active_pitches, target);
    }
    if !rendered_kitty {
        for row in 0..key_rows {
            let y = area.y + row as u16;
            for k in 0..keys {
                let pitch = start_pitch + k as u8;
                let semi = pitch % 12;
                let is_sharp = matches!(semi, 1 | 3 | 6 | 8 | 10);
                let lit = active_pitches[usize::from(pitch)];
                let (sym, color) = if lit {
                    (
                        if ascii { "#" } else { "█" },
                        if is_sharp { PLAYING } else { FOCUS },
                    )
                } else if is_sharp {
                    (
                        if ascii {
                            "^"
                        } else {
                            if row == 0 { "▀" } else { " " }
                        },
                        DIVIDER,
                    )
                } else {
                    (if ascii { "_" } else { "▄" }, MUTED)
                };
                buf.set_stringn(
                    area.x + k as u16,
                    y,
                    sym,
                    1,
                    Style::default().fg(ink_flag(ascii, color)),
                );
            }
        }
    }

    let info_y = area.y + key_rows as u16;
    if info_y < area.bottom() {
        let summary = if is_midi {
            let count = active_pitches.iter().filter(|&&b| b).count();
            Some(format!("MIDI · {count} active voices"))
        } else if !view.recent_instruments.is_empty() {
            Some(
                view.recent_instruments
                    .iter()
                    .take(2)
                    .map(|r| format!("{}: {}", r.inst, r.name))
                    .collect::<Vec<_>>()
                    .join(" · "),
            )
        } else {
            None
        };
        if let Some(summary) = summary {
            buf.set_stringn(
                area.x,
                info_y,
                marquee_text(
                    &summary,
                    usize::from(area.width),
                    view.marquee_secs,
                    view.reduced_motion,
                    ascii,
                ),
                usize::from(area.width),
                Style::default().fg(ink_flag(ascii, MUTED)),
            );
        }
    }
}

fn render_center_piano_kitty(
    piano_rect: Rect,
    start_pitch: u8,
    keys: usize,
    active_pitches: &[bool; 128],
    target: &mut PixelTarget<'_>,
) -> bool {
    let Some((pw, ph)) = target.cell_px.pixel_dims(piano_rect) else {
        return false;
    };
    if pw < 24 || ph < 8 {
        return false;
    }

    let mut active_mask: u64 = 0;
    for k in 0..keys.min(64) {
        if active_pitches[usize::from(start_pitch) + k] {
            active_mask |= 1_u64 << k;
        }
    }

    let mut hasher = DefaultHasher::new();
    "deck_piano".hash(&mut hasher);
    (start_pitch, keys, active_mask).hash(&mut hasher);
    (target.theme as u8).hash(&mut hasher);
    target.transparent_bg.hash(&mut hasher);
    (
        piano_rect.x,
        piano_rect.y,
        piano_rect.width,
        piano_rect.height,
        pw,
        ph,
    )
        .hash(&mut hasher);
    let content_hash = hasher.finish();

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

            let key_w = pw as f32 / keys as f32;
            let black_h = ((ph as f32) * 0.60).round() as i32;
            let white_idle = Rgba::rgb(lerp_rgb(tc.raised, tc.muted, 0.45));
            let white_lit = Rgba::rgb(tc.focus);
            let black_idle = Rgba::rgb(tc.surface);
            let black_border = Rgba::rgb(tc.divider);
            let black_lit = Rgba::rgb(tc.playing);
            let sep_col = Rgba::rgb(tc.surface);

            for k in 0..keys {
                let pitch = start_pitch + k as u8;
                let semi = pitch % 12;
                let is_sharp = matches!(semi, 1 | 3 | 6 | 8 | 10);
                let lit = active_pitches[usize::from(pitch)];
                let x0 = (k as f32 * key_w).round() as i32;
                let x1 = (((k + 1) as f32 * key_w).round() as i32).max(x0 + 1);
                if is_sharp {
                    let col = if lit { black_lit } else { black_idle };
                    cache.1.fill_rect(x0, 0, x1, black_h, col);
                    if !lit && x1 - x0 >= 3 {
                        cache.1.draw_hline(x0, x1 - 1, black_h - 1, black_border);
                    }
                    cache.1.fill_rect(
                        x0,
                        black_h,
                        x1,
                        ph as i32,
                        if lit { white_lit } else { white_idle },
                    );
                } else {
                    let col = if lit { white_lit } else { white_idle };
                    cache.1.fill_rect(x0, 0, x1, ph as i32, col);
                }
                if x1 - x0 >= 3 {
                    cache.1.draw_vline(x0, 0, ph as i32 - 1, sep_col);
                }
            }
            cache.0 = content_hash;
            cache.1.commit_shared()
        } else {
            cache.1.share_unchanged()
        }
    });

    target.frame_gfx.push(GraphicPlacement {
        slot: GraphicSlot::DeckCenter,
        area: piano_rect,
        content_hash,
        width: pw,
        height: ph,
        opaque: !target.transparent_bg,
        rgba,
    });
    true
}

/// Scrolls overflowing text horizontally with a pause-scroll loop when motion is enabled,
/// or falls back to ellipsis clipping in reduced-motion / ASCII modes.
fn marquee_text(
    text: &str,
    max_w: usize,
    elapsed_secs: f32,
    reduced_motion: bool,
    ascii_mode: bool,
) -> String {
    if max_w == 0 {
        return String::new();
    }
    if display_width(text) <= max_w {
        return text.to_owned();
    }
    if reduced_motion || ascii_mode || max_w < 4 {
        return clip_ellipsis(text, max_w, ascii_mode).into_owned();
    }

    let mut cycle: Vec<char> = text.chars().collect();
    cycle.extend("   ·   ".chars());
    let cycle_len = cycle.len();
    let hold_secs = 2.0_f32;
    let step_secs = 0.18_f32;
    let period = hold_secs + cycle_len as f32 * step_secs;
    let t = elapsed_secs.rem_euclid(period);
    let offset = if t < hold_secs {
        0
    } else {
        (((t - hold_secs) / step_secs) as usize) % cycle_len
    };

    let mut out = String::new();
    let mut used = 0_usize;
    for i in 0..cycle_len {
        let ch = cycle[(offset + i) % cycle_len];
        let mut buf = [0_u8; 4];
        let cw = display_width(ch.encode_utf8(&mut buf));
        if used + cw > max_w {
            break;
        }
        out.push(ch);
        used += cw;
    }
    out
}

fn stereo_correlation(samples: &[[f32; 2]]) -> Option<f32> {
    let mut ll = 0.0_f64;
    let mut rr = 0.0_f64;
    let mut lr = 0.0_f64;
    for &[l, r] in samples {
        let l = f64::from(l);
        let r = f64::from(r);
        ll += l * l;
        rr += r * r;
        lr += l * r;
    }
    let denom = (ll * rr).sqrt();
    if denom <= 1e-12 {
        return None;
    }
    Some((lr / denom).clamp(-1.0, 1.0) as f32)
}

fn format_rms(levels: Levels) -> String {
    let to_db = |v: f32| -> String {
        if v <= 1e-4 {
            "-inf".to_owned()
        } else {
            let db = (20.0 * v.log10()).round().clamp(-80.0, 0.0) as i32;
            format!("{db}")
        }
    };
    let clip = if levels.clipping[0] || levels.clipping[1] {
        " CLIP!"
    } else {
        ""
    };
    format!(
        "{} / {} dB{clip}",
        to_db(levels.rms[0]),
        to_db(levels.rms[1])
    )
}
