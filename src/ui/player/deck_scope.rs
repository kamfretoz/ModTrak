use std::{
    cell::RefCell,
    collections::hash_map::DefaultHasher,
    f32::consts::{FRAC_PI_2, PI, TAU},
    hash::{Hash, Hasher},
};

use ratatui::{buffer::Buffer, layout::Rect, style::Style};
use tiny_skia::{LineCap, LineJoin, PathBuilder};

use crate::{
    analysis::{
        amplitude_to_db,
        analyzer::{BANDS, Levels},
    },
    persistence::DeckScopeMode,
    ui::{
        DIVIDER, ERROR, FOCUS, PLAYING, SIGNAL_LOW, WARNING,
        kitty::{GraphicPlacement, GraphicSlot, PixelTarget},
        palette::{lerp_rgb, theme_colors},
        pixel_canvas::{PixelCanvas, Rgba},
        player::SignalStatus,
    },
};

const BRAILLE_DOTS: [[u8; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
const RADIAL_BARS: usize = 24;

pub(super) struct DeckScopeData<'a> {
    pub mode: DeckScopeMode,
    pub samples: &'a [[f32; 2]],
    pub spectrum: &'a [f32; BANDS],
    pub levels: Option<Levels>,
    pub playback_secs: f64,
    pub duration_secs: Option<f64>,
    pub bpm: Option<f32>,
    pub status: SignalStatus,
    pub frozen: bool,
    pub reduced_motion: bool,
}

#[derive(Default)]
struct ScopePixelState {
    width: u32,
    height: u32,
    canvas: PixelCanvas,
    cached_hash: u64,
    crt_phosphor: Vec<f32>,
    last_samples_hash: u64,
    vu_peaks: [f32; 2],
    radial_peaks: [f32; RADIAL_BARS],
}

fn amp_to_norm(amp: f32) -> f32 {
    if !amp.is_finite() || amp <= 1e-4 {
        return 0.0;
    }
    ((amplitude_to_db(amp) + 42.0) / 42.0).clamp(0.0, 1.0)
}

fn samples_fingerprint(samples: &[[f32; 2]], active: bool) -> u64 {
    let mut h = DefaultHasher::new();
    active.hash(&mut h);
    if active {
        samples.len().hash(&mut h);
        for s in samples.iter().step_by((samples.len() / 32).max(1)) {
            (s[0].to_bits(), s[1].to_bits()).hash(&mut h);
        }
    }
    h.finish()
}

/// Renders the non-XY deck scope modes (`TapeReel`, `ArcVu`, `CrtScope`, `RadialSpectrum`)
/// to an inline Kitty/Sixel/iTerm2 pixel placement.
pub(super) fn render_deck_scope_kitty(
    area: Rect,
    data: &DeckScopeData<'_>,
    target: &mut PixelTarget<'_>,
) -> bool {
    let Some((pw, ph)) = target.cell_px.pixel_dims(area) else {
        return false;
    };
    if pw < 16 || ph < 16 {
        return false;
    }

    let playing_live = data.status == SignalStatus::Playing && !data.frozen && !data.reduced_motion;
    let active = data.status == SignalStatus::Playing || data.frozen;
    let tc = theme_colors(target.theme);

    thread_local! {
        static STATE: RefCell<ScopePixelState> = RefCell::new(ScopePixelState::default());
    }

    let (content_hash, rgba) = STATE.with(|cell| {
        let mut st_guard = cell.borrow_mut();
        let st = &mut *st_guard;
        let size_changed = st.width != pw || st.height != ph;
        if size_changed {
            st.width = pw;
            st.height = ph;
            st.crt_phosphor.resize((pw as usize) * (ph as usize), 0.0);
            st.crt_phosphor.fill(0.0);
        }

        // Quantize dynamic inputs into a content hash so idle/paused frames reuse cached RGBA.
        let mut h = DefaultHasher::new();
        data.mode.hash(&mut h);
        (target.theme as u8).hash(&mut h);
        target.transparent_bg.hash(&mut h);
        (area.x, area.y, area.width, area.height, pw, ph).hash(&mut h);
        active.hash(&mut h);
        playing_live.hash(&mut h);

        match data.mode {
            DeckScopeMode::TapeReel => {
                // Quantize angle to ~1/120 rad and progress to 1/120 for crisp 60fps spin + idle cache.
                let rpm_scale = data.bpm.map_or(1.0, |b| (b / 120.0).clamp(0.5, 2.0));
                let angle_q =
                    ((data.playback_secs as f32 * 1.65 * rpm_scale) * 120.0).round() as i32;
                let prog_q = data
                    .duration_secs
                    .filter(|d| d.is_finite() && *d > 0.0)
                    .map_or(-1_i32, |d| {
                        ((data.playback_secs / d).clamp(0.0, 1.0) * 120.0).round() as i32
                    });
                let rms_q = data.levels.map_or(0_u8, |lv| {
                    (amp_to_norm((lv.rms[0] + lv.rms[1]) * 0.5) * 32.0) as u8
                });
                angle_q.hash(&mut h);
                prog_q.hash(&mut h);
                rms_q.hash(&mut h);
            }
            DeckScopeMode::ArcVu => {
                let (l, r) = if active {
                    data.levels.map_or((0.0, 0.0), |lv| {
                        (amp_to_norm(lv.peak[0]), amp_to_norm(lv.peak[1]))
                    })
                } else {
                    (0.0, 0.0)
                };
                if playing_live {
                    st.vu_peaks[0] = (st.vu_peaks[0] - 0.015).max(l);
                    st.vu_peaks[1] = (st.vu_peaks[1] - 0.015).max(r);
                } else if !active {
                    st.vu_peaks = [0.0, 0.0];
                } else {
                    st.vu_peaks[0] = st.vu_peaks[0].max(l);
                    st.vu_peaks[1] = st.vu_peaks[1].max(r);
                }
                ((l * 64.0) as u8, (r * 64.0) as u8).hash(&mut h);
                ((st.vu_peaks[0] * 64.0) as u8, (st.vu_peaks[1] * 64.0) as u8).hash(&mut h);
            }
            DeckScopeMode::CrtScope => {
                let s_hash = samples_fingerprint(data.samples, active && !data.samples.is_empty());
                if !active || data.samples.is_empty() {
                    st.crt_phosphor.fill(0.0);
                } else if playing_live || st.last_samples_hash != s_hash || size_changed {
                    update_crt_phosphor(&mut st.crt_phosphor, pw, ph, data.samples, playing_live);
                    st.last_samples_hash = s_hash;
                }
                s_hash.hash(&mut h);
                if playing_live {
                    let sum: u32 = st
                        .crt_phosphor
                        .iter()
                        .step_by(17)
                        .map(|v| (v * 255.0) as u32)
                        .sum();
                    sum.hash(&mut h);
                }
            }
            DeckScopeMode::RadialSpectrum => {
                let mut vals = [0.0_f32; RADIAL_BARS];
                if active {
                    sample_radial_bars(data.spectrum, &mut vals);
                }
                for (i, &v) in vals.iter().enumerate() {
                    if playing_live {
                        st.radial_peaks[i] = (st.radial_peaks[i] - 0.018).max(v);
                    } else if !active {
                        st.radial_peaks[i] = 0.0;
                    } else {
                        st.radial_peaks[i] = st.radial_peaks[i].max(v);
                    }
                    ((v * 48.0) as u8, (st.radial_peaks[i] * 48.0) as u8).hash(&mut h);
                }
            }
            DeckScopeMode::XyScope => {}
        }

        let content_hash = h.finish();
        if st.cached_hash != content_hash || st.canvas.width != pw || st.canvas.height != ph {
            let bg = if target.transparent_bg {
                Rgba::TRANSPARENT
            } else {
                Rgba::rgb(tc.surface)
            };
            st.canvas.resize_clear(pw, ph, bg);

            match data.mode {
                DeckScopeMode::TapeReel => draw_tape_reel_px(&mut st.canvas, data, &tc, active),
                DeckScopeMode::ArcVu => {
                    draw_arc_vu_px(&mut st.canvas, data, &tc, active, st.vu_peaks);
                }
                DeckScopeMode::CrtScope => {
                    draw_crt_scope_px(&mut st.canvas, &st.crt_phosphor, &tc);
                }
                DeckScopeMode::RadialSpectrum => {
                    let mut vals = [0.0_f32; RADIAL_BARS];
                    if active {
                        sample_radial_bars(data.spectrum, &mut vals);
                    }
                    draw_radial_spectrum_px(&mut st.canvas, &vals, &st.radial_peaks, &tc);
                }
                DeckScopeMode::XyScope => {}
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

fn draw_tape_reel_px(
    canvas: &mut PixelCanvas,
    data: &DeckScopeData<'_>,
    tc: &crate::ui::palette::ThemeColors,
    active: bool,
) {
    let cx = (canvas.width as f32 - 1.0) * 0.5;
    let cy = (canvas.height as f32 - 1.0) * 0.5;
    let radius = (cx.min(cy) * 0.92).max(4.0);
    let stroke_w = (radius * 0.055).clamp(1.2, 2.8);

    // 1. Outer segmented circular track-progress ring (32 VFD segments).
    let segs = 32_usize;
    let progress = data
        .duration_secs
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|d| (data.playback_secs / d).clamp(0.0, 1.0) as f32);
    let lit_segs = progress.map_or(0, |p| (p * segs as f32).round() as usize);
    let r_prog = radius * 0.94;
    let seg_step = TAU / segs as f32;
    let seg_gap = seg_step * 0.24;
    let dim_seg = Rgba::with_alpha(tc.divider, 85);
    let lit_seg = Rgba::with_alpha(tc.focus, 235);
    for i in 0..segs {
        let a0 = -FRAC_PI_2 + i as f32 * seg_step + seg_gap * 0.5;
        let a1 = -FRAC_PI_2 + (i + 1) as f32 * seg_step - seg_gap * 0.5;
        let col = if active && i < lit_segs {
            lit_seg
        } else {
            dim_seg
        };
        canvas.draw_arc_stroke((cx, cy), r_prog, a0, a1, stroke_w * 0.9, col);
    }

    // 2. Inner reel rim & center hub.
    let rms = if active {
        data.levels
            .map_or(0.0, |lv| amp_to_norm((lv.rms[0] + lv.rms[1]) * 0.5))
    } else {
        0.0
    };
    let reel_r = radius * 0.72;
    let hub_r = radius * 0.22;
    let rim_rgb = lerp_rgb(tc.signal_low, tc.playing, 0.45 + rms * 0.55);
    canvas.draw_arc_stroke(
        (cx, cy),
        reel_r,
        0.0,
        TAU,
        stroke_w * 0.85,
        Rgba::with_alpha(rim_rgb, if active { 220 } else { 110 }),
    );
    canvas.draw_arc_stroke(
        (cx, cy),
        hub_r,
        0.0,
        TAU,
        stroke_w * 0.8,
        Rgba::with_alpha(tc.focus, if active { 230 } else { 100 }),
    );

    // 3. Three rotating VFD reel spokes (120 deg apart) with subtle phosphor glow.
    let rpm_scale = data.bpm.map_or(1.0, |b| (b / 120.0).clamp(0.5, 2.0));
    let base_angle = if data.reduced_motion {
        0.0
    } else {
        (data.playback_secs as f32) * 1.65 * rpm_scale
    };
    let spoke_rgb = lerp_rgb(tc.playing, tc.focus, rms * 0.7);
    let spoke_col = Rgba::with_alpha(spoke_rgb, if active { 235 } else { 120 });
    let r_inner = hub_r + stroke_w * 0.6;
    let r_outer = reel_r - stroke_w * 0.9;
    let half_w_inner = 0.16_f32;
    let half_w_outer = 0.26_f32;

    for s in 0..3 {
        let a = base_angle + (s as f32) * (TAU / 3.0);
        let mut pb = PathBuilder::new();
        let p0 = (
            cx + (a - half_w_inner).cos() * r_inner + 0.5,
            cy + (a - half_w_inner).sin() * r_inner + 0.5,
        );
        let p1 = (
            cx + (a - half_w_outer).cos() * r_outer + 0.5,
            cy + (a - half_w_outer).sin() * r_outer + 0.5,
        );
        let p2 = (
            cx + (a + half_w_outer).cos() * r_outer + 0.5,
            cy + (a + half_w_outer).sin() * r_outer + 0.5,
        );
        let p3 = (
            cx + (a + half_w_inner).cos() * r_inner + 0.5,
            cy + (a + half_w_inner).sin() * r_inner + 0.5,
        );
        pb.move_to(p0.0, p0.1);
        pb.line_to(p1.0, p1.1);
        pb.line_to(p2.0, p2.1);
        pb.line_to(p3.0, p3.1);
        pb.close();
        if let Some(path) = pb.finish() {
            canvas.stroke_path(
                &path,
                stroke_w * 0.75,
                spoke_col,
                LineJoin::Round,
                LineCap::Round,
            );
        }
    }

    // Center spindle dot.
    canvas.draw_disc_aa(
        cx,
        cy,
        (radius * 0.08).max(1.5),
        Rgba::with_alpha(tc.focus, if active { 245 } else { 120 }),
    );
}

fn draw_arc_vu_px(
    canvas: &mut PixelCanvas,
    data: &DeckScopeData<'_>,
    tc: &crate::ui::palette::ThemeColors,
    active: bool,
    peaks: [f32; 2],
) {
    let w = canvas.width as f32;
    let h = canvas.height as f32;
    let cx = (w - 1.0) * 0.5;
    // Place arc pivot slightly below vertical center so a 210 deg fan fills the bay cleanly.
    let cy = h * 0.62;
    let max_r = (cx * 0.92).min(cy * 0.90).max(5.0);

    let (lv_l, lv_r) = if active {
        data.levels.map_or((0.0, 0.0), |lv| {
            (amp_to_norm(lv.peak[0]), amp_to_norm(lv.peak[1]))
        })
    } else {
        (0.0, 0.0)
    };

    // Sweep from -195 deg (left-bottom) through -90 deg (top) to +15 deg (right-bottom).
    let a_start = -PI - PI / 12.0;
    let a_span = PI + PI / 6.0;
    let segs = 18_usize;
    let stroke_w = (max_r * 0.08).clamp(1.3, 3.4);

    let channels = [
        (max_r * 0.94, max_r * 0.74, lv_l, peaks[0]), // Outer arc = Left
        (max_r * 0.64, max_r * 0.46, lv_r, peaks[1]), // Inner arc = Right
    ];

    for (r_out, r_in, level, peak) in channels {
        let lit = (level * segs as f32).round() as usize;
        let peak_idx = if peak > 0.03 {
            Some(((peak * segs as f32).round() as usize).clamp(1, segs) - 1)
        } else {
            None
        };

        for i in 0..segs {
            let frac = i as f32 / (segs - 1).max(1) as f32;
            let a = a_start + frac * a_span;
            let is_lit = active && i < lit;
            let is_peak = active && peak_idx == Some(i);

            let base_rgb = if frac >= 0.85 {
                tc.error
            } else if frac >= 0.68 {
                tc.warning
            } else {
                lerp_rgb(tc.signal_low, tc.playing, frac / 0.68)
            };

            let col = if is_peak {
                Rgba::with_alpha(tc.focus, 255)
            } else if is_lit {
                Rgba::with_alpha(base_rgb, 240)
            } else {
                Rgba::with_alpha(base_rgb, 45)
            };

            let x0 = cx + a.cos() * r_in;
            let y0 = cy + a.sin() * r_in;
            let x1 = cx + a.cos() * r_out;
            let y1 = cy + a.sin() * r_out;
            let mut pb = PathBuilder::new();
            pb.move_to(x0 + 0.5, y0 + 0.5);
            pb.line_to(x1 + 0.5, y1 + 0.5);
            if let Some(path) = pb.finish() {
                canvas.stroke_path(
                    &path,
                    if is_peak { stroke_w * 1.15 } else { stroke_w },
                    col,
                    LineJoin::Round,
                    LineCap::Round,
                );
            }
        }
    }

    // Subtle VFD pivot arc at the base.
    canvas.draw_arc_stroke(
        (cx, cy),
        max_r * 0.24,
        a_start,
        a_start + a_span,
        (max_r * 0.04).clamp(1.0, 2.0),
        Rgba::with_alpha(tc.warning, if active { 170 } else { 75 }),
    );
}

fn update_crt_phosphor(
    phosphor: &mut [f32],
    pw: u32,
    ph: u32,
    samples: &[[f32; 2]],
    playing_live: bool,
) {
    if playing_live {
        for slot in phosphor.iter_mut() {
            let v = *slot * 0.68;
            *slot = if v >= 0.01 { v } else { 0.0 };
        }
    } else {
        phosphor.fill(0.0);
    }

    if samples.len() < 4 {
        return;
    }

    let cx = (pw as f32 - 1.0) * 0.5;
    let cy = (ph as f32 - 1.0) * 0.5;
    let radius = (cx.min(cy) * 0.90).max(2.0);
    let r2 = radius * radius;

    // Find rising-edge zero-crossing in first half of samples for stable CRT trigger.
    let half = samples.len() / 2;
    let mut start = 0_usize;
    for i in 1..half {
        let prev = (samples[i - 1][0] + samples[i - 1][1]) * 0.5;
        let curr = (samples[i][0] + samples[i][1]) * 0.5;
        if prev <= 0.0 && curr > 0.0 {
            start = i;
            break;
        }
    }
    let window = &samples[start..(start + half).min(samples.len())];
    if window.len() < 2 {
        return;
    }

    let mut splat = |fx: f32, fy: f32, energy: f32| {
        let dx_c = fx - cx;
        let dy_c = fy - cy;
        if dx_c * dx_c + dy_c * dy_c > r2 {
            return;
        }
        let ix = fx.round() as i32;
        let iy = fy.round() as i32;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let px = ix + dx;
                let py = iy + dy;
                if px >= 0 && py >= 0 && px < pw as i32 && py < ph as i32 {
                    let w = if dx == 0 && dy == 0 { 1.0 } else { 0.35 };
                    let idx = (py as usize) * (pw as usize) + (px as usize);
                    phosphor[idx] = (phosphor[idx] + energy * w).min(1.0);
                }
            }
        }
    };

    let span_x = radius * 1.92;
    let x_left = cx - span_x * 0.5;
    let n = (window.len() - 1) as f32;
    let mut prev: Option<(f32, f32)> = None;
    for (i, &[l, r]) in window.iter().enumerate() {
        let mono = ((l + r) * 0.5).clamp(-1.0, 1.0);
        if !mono.is_finite() {
            prev = None;
            continue;
        }
        let fx = x_left + (i as f32 / n) * span_x;
        let fy = cy - mono * radius * 0.82;
        if let Some((px0, py0)) = prev {
            let dist = ((fx - px0).powi(2) + (fy - py0).powi(2)).sqrt();
            let steps = (dist.ceil() as usize).clamp(1, 24);
            for s in 0..=steps {
                let t = s as f32 / steps as f32;
                splat(px0 + (fx - px0) * t, py0 + (fy - py0) * t, 0.52);
            }
        } else {
            splat(fx, fy, 0.65);
        }
        prev = Some((fx, fy));
    }
}

fn draw_crt_scope_px(
    canvas: &mut PixelCanvas,
    phosphor: &[f32],
    tc: &crate::ui::palette::ThemeColors,
) {
    let pw = canvas.width;
    let ph = canvas.height;
    let cx = (pw as f32 - 1.0) * 0.5;
    let cy = (ph as f32 - 1.0) * 0.5;
    let radius = (cx.min(cy) * 0.90).max(2.0);

    // Circular CRT graticule with subtle division ticks.
    canvas.draw_circle_aa(cx, cy, radius, Rgba::with_alpha(tc.divider, 115));
    canvas.draw_hline(
        (cx - radius).round() as i32,
        (cx + radius).round() as i32,
        cy.round() as i32,
        Rgba::with_alpha(tc.divider, 80),
    );
    canvas.draw_vline(
        cx.round() as i32,
        (cy - radius).round() as i32,
        (cy + radius).round() as i32,
        Rgba::with_alpha(tc.divider, 65),
    );
    let tick = (radius * 0.08).clamp(1.5, 3.5);
    for k in [-2, -1, 1, 2] {
        let tx = cx + (k as f32 * 0.35) * radius;
        canvas.draw_vline(
            tx.round() as i32,
            (cy - tick).round() as i32,
            (cy + tick).round() as i32,
            Rgba::with_alpha(tc.divider, 95),
        );
    }

    for py in 0..ph as usize {
        for px in 0..pw as usize {
            let e = phosphor[py * (pw as usize) + px];
            if e <= 0.02 {
                continue;
            }
            let rgb = if e < 0.45 {
                lerp_rgb(tc.signal_low, tc.playing, e / 0.45)
            } else {
                lerp_rgb(tc.playing, tc.focus, (e - 0.45) / 0.55)
            };
            let alpha = (e.sqrt() * 255.0).round().clamp(30.0, 255.0) as u8;
            canvas.blend_pixel(px as i32, py as i32, Rgba::with_alpha(rgb, alpha));
        }
    }
}

fn sample_radial_bars(spectrum: &[f32; BANDS], out: &mut [f32; RADIAL_BARS]) {
    let step = BANDS as f32 / RADIAL_BARS as f32;
    for (i, slot) in out.iter_mut().enumerate() {
        let lo = (i as f32 * step).floor() as usize;
        let hi = (((i + 1) as f32 * step).ceil() as usize).clamp(lo + 1, BANDS);
        let mut peak_db = f32::NEG_INFINITY;
        for &v in &spectrum[lo..hi] {
            if v.is_finite() {
                peak_db = peak_db.max(v);
            }
        }
        *slot = if peak_db.is_finite() {
            ((peak_db + 80.0) / 80.0).clamp(0.0, 1.0)
        } else {
            0.0
        };
    }
}

fn draw_radial_spectrum_px(
    canvas: &mut PixelCanvas,
    bars: &[f32; RADIAL_BARS],
    peaks: &[f32; RADIAL_BARS],
    tc: &crate::ui::palette::ThemeColors,
) {
    let cx = (canvas.width as f32 - 1.0) * 0.5;
    let cy = (canvas.height as f32 - 1.0) * 0.5;
    let radius = (cx.min(cy) * 0.94).max(4.0);
    let r_inner = radius * 0.34;
    let r_span = radius - r_inner;
    let stroke_w = (radius * 0.075).clamp(1.2, 3.0);

    // Subtle inner VFD ring glowing with bass energy.
    let bass = (bars[0] + bars[1] + bars[2]) / 3.0;
    let ring_rgb = lerp_rgb(tc.divider, tc.playing, 0.35 + bass * 0.65);
    canvas.draw_arc_stroke(
        (cx, cy),
        r_inner * 0.88,
        0.0,
        TAU,
        (stroke_w * 0.65).max(1.0),
        Rgba::with_alpha(ring_rgb, 175),
    );

    for i in 0..RADIAL_BARS {
        let a = -FRAC_PI_2 + (i as f32 / RADIAL_BARS as f32) * TAU;
        let cos_a = a.cos();
        let sin_a = a.sin();

        // Dim unlit radial track.
        let mut bg_pb = PathBuilder::new();
        bg_pb.move_to(cx + cos_a * r_inner + 0.5, cy + sin_a * r_inner + 0.5);
        bg_pb.line_to(cx + cos_a * radius + 0.5, cy + sin_a * radius + 0.5);
        if let Some(path) = bg_pb.finish() {
            canvas.stroke_path(
                &path,
                stroke_w * 0.75,
                Rgba::with_alpha(tc.divider, 45),
                LineJoin::Round,
                LineCap::Round,
            );
        }

        // Lit radial bar.
        let v = bars[i];
        if v > 0.02 {
            let r_end = r_inner + v * r_span;
            let bar_rgb = if v > 0.80 {
                tc.warning
            } else {
                lerp_rgb(tc.signal_low, tc.playing, (v / 0.80).clamp(0.0, 1.0))
            };
            let mut pb = PathBuilder::new();
            pb.move_to(cx + cos_a * r_inner + 0.5, cy + sin_a * r_inner + 0.5);
            pb.line_to(cx + cos_a * r_end + 0.5, cy + sin_a * r_end + 0.5);
            if let Some(path) = pb.finish() {
                canvas.stroke_path(
                    &path,
                    stroke_w,
                    Rgba::with_alpha(bar_rgb, 240),
                    LineJoin::Round,
                    LineCap::Round,
                );
            }
        }

        // Peak-hold dot.
        let p = peaks[i];
        if p > 0.06 {
            let r_pk = (r_inner + p * r_span).min(radius);
            canvas.draw_disc_aa(
                cx + cos_a * r_pk,
                cy + sin_a * r_pk,
                (stroke_w * 0.52).max(1.0),
                Rgba::with_alpha(tc.focus, 250),
            );
        }
    }
}

/// Cell / Braille fallback renderer for the non-XY deck scope modes when inline
/// pixel graphics are unavailable or ASCII mode is active.
pub(super) fn render_deck_scope_cells(
    buf: &mut Buffer,
    area: Rect,
    ascii_mode: bool,
    data: &DeckScopeData<'_>,
) {
    if area.width < 4 || area.height < 3 {
        return;
    }
    let w = usize::from(area.width);
    let h = usize::from(area.height);
    let px_w = w * 2;
    let px_h = h * 4;
    let cx = (px_w as f32 - 1.0) * 0.5;
    let cy = (px_h as f32 - 1.0) * 0.5;
    let rx = (px_w as f32 * 0.45).max(1.0);
    let ry = (px_h as f32 * 0.45).max(1.0);
    let active = data.status == SignalStatus::Playing || data.frozen;

    let mut ring_mask = vec![0_u8; w * h];
    let mut sig_mask = vec![0_u8; w * h];
    let mut hot_mask = vec![0_u8; w * h];

    let plot = |mask: &mut [u8], px: isize, py: isize| {
        if px < 0 || py < 0 || px >= px_w as isize || py >= px_h as isize {
            return;
        }
        let cx_i = (px / 2) as usize;
        let cy_i = (py / 4) as usize;
        let idx = cy_i * w + cx_i;
        mask[idx] |= BRAILLE_DOTS[(px % 2) as usize][(py % 4) as usize];
    };

    match data.mode {
        DeckScopeMode::TapeReel => {
            for step in 0..48 {
                let a = (step as f32 / 48.0) * TAU;
                plot(
                    &mut ring_mask,
                    (cx + a.cos() * rx).round() as isize,
                    (cy + a.sin() * ry).round() as isize,
                );
            }
            let base = if data.reduced_motion {
                0.0
            } else {
                (data.playback_secs as f32) * 1.65
            };
            for s in 0..3 {
                let a = base + (s as f32) * (TAU / 3.0);
                for k in 2..=10 {
                    let frac = k as f32 / 11.0;
                    plot(
                        &mut sig_mask,
                        (cx + a.cos() * rx * frac).round() as isize,
                        (cy + a.sin() * ry * frac).round() as isize,
                    );
                }
            }
            plot(&mut hot_mask, cx.round() as isize, cy.round() as isize);
        }
        DeckScopeMode::ArcVu => {
            let (l, r) = if active {
                data.levels.map_or((0.0, 0.0), |lv| {
                    (amp_to_norm(lv.peak[0]), amp_to_norm(lv.peak[1]))
                })
            } else {
                (0.0, 0.0)
            };
            let a_start = -PI - PI / 12.0;
            let a_span = PI + PI / 6.0;
            let piv_y = px_h as f32 * 0.65;
            for (scale, lv) in [(0.95_f32, l), (0.62_f32, r)] {
                for i in 0..24 {
                    let frac = i as f32 / 23.0;
                    let a = a_start + frac * a_span;
                    let px = (cx + a.cos() * rx * scale).round() as isize;
                    let py = (piv_y + a.sin() * ry * scale).round() as isize;
                    if active && frac <= lv {
                        if frac >= 0.78 {
                            plot(&mut hot_mask, px, py);
                        } else {
                            plot(&mut sig_mask, px, py);
                        }
                    } else {
                        plot(&mut ring_mask, px, py);
                    }
                }
            }
        }
        DeckScopeMode::CrtScope => {
            for step in 0..48 {
                let a = (step as f32 / 48.0) * TAU;
                plot(
                    &mut ring_mask,
                    (cx + a.cos() * rx).round() as isize,
                    (cy + a.sin() * ry).round() as isize,
                );
            }
            if active && !data.samples.is_empty() {
                let n = data.samples.len().min(64);
                for (i, &[l, r]) in data.samples.iter().take(n).enumerate() {
                    let frac = i as f32 / (n - 1).max(1) as f32;
                    let mono = ((l + r) * 0.5).clamp(-1.0, 1.0);
                    let px = (cx - rx * 0.9 + frac * rx * 1.8).round() as isize;
                    let py = (cy - mono * ry * 0.75).round() as isize;
                    plot(&mut sig_mask, px, py);
                }
            }
        }
        DeckScopeMode::RadialSpectrum => {
            let mut vals = [0.0_f32; RADIAL_BARS];
            if active {
                sample_radial_bars(data.spectrum, &mut vals);
            }
            for (i, &v) in vals.iter().enumerate() {
                let a = -FRAC_PI_2 + (i as f32 / RADIAL_BARS as f32) * TAU;
                let steps = ((v * 8.0).round() as usize).max(1);
                for k in 0..steps {
                    let frac = 0.32 + (k as f32 / 8.0) * 0.66;
                    let px = (cx + a.cos() * rx * frac).round() as isize;
                    let py = (cy + a.sin() * ry * frac).round() as isize;
                    if v > 0.75 && k + 1 == steps {
                        plot(&mut hot_mask, px, py);
                    } else if active && v > 0.04 {
                        plot(&mut sig_mask, px, py);
                    } else {
                        plot(&mut ring_mask, px, py);
                    }
                }
            }
        }
        DeckScopeMode::XyScope => return,
    }

    for row in 0..h {
        for col in 0..w {
            let idx = row * w + col;
            let combined = ring_mask[idx] | sig_mask[idx] | hot_mask[idx];
            if combined == 0 {
                continue;
            }
            let fg = if hot_mask[idx] != 0 {
                if data.mode == DeckScopeMode::ArcVu {
                    ERROR
                } else {
                    FOCUS
                }
            } else if sig_mask[idx] != 0 {
                if active { PLAYING } else { SIGNAL_LOW }
            } else if data.mode == DeckScopeMode::ArcVu {
                WARNING
            } else {
                DIVIDER
            };
            let Some(cell) = buf.cell_mut((area.x + col as u16, area.y + row as u16)) else {
                continue;
            };
            if ascii_mode {
                let sym = if hot_mask[idx] != 0 {
                    "#"
                } else if sig_mask[idx] != 0 {
                    "*"
                } else {
                    "."
                };
                cell.set_symbol(sym).set_style(Style::default().fg(fg));
            } else {
                let ch = char::from_u32(0x2800 + u32::from(combined)).unwrap_or(' ');
                let mut tmp = [0_u8; 4];
                cell.set_symbol(ch.encode_utf8(&mut tmp))
                    .set_style(Style::default().fg(fg));
            }
        }
    }
}
