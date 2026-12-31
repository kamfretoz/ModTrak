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
const RADAR_RINGS: usize = 6;
const CIRCLE_OF_FIFTHS: [usize; 12] = [0, 7, 2, 9, 4, 11, 6, 1, 8, 3, 10, 5];

pub(super) struct DeckScopeData<'a> {
    pub mode: DeckScopeMode,
    pub samples: &'a [[f32; 2]],
    pub spectrum: &'a [f32; BANDS],
    pub levels: Option<Levels>,
    pub playback_secs: f64,
    pub duration_secs: Option<f64>,
    pub bpm: Option<f32>,
    pub sample_rate: u32,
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
    phase_bal: f32,
    phase_corr: f32,
    ripples: [(f32, f32); 5],
    last_rms: f32,
    last_beat_idx: i64,
    radar_blips: [[f32; RADAR_RINGS]; RADIAL_BARS],
    last_radar_sector: Option<usize>,
    chroma_peaks: [f32; 12],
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
            DeckScopeMode::Vinyl => {
                let angle_q = if data.reduced_motion {
                    0_i32
                } else {
                    ((data.playback_secs as f32 * 3.49) * 90.0).round() as i32
                };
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
            DeckScopeMode::PolarWave => {
                let s_hash = samples_fingerprint(data.samples, active && !data.samples.is_empty());
                s_hash.hash(&mut h);
            }
            DeckScopeMode::PhaseRadar => {
                let (bal, corr) = if active && !data.samples.is_empty() {
                    stereo_balance_and_phase(data.samples)
                } else {
                    (0.0, 1.0)
                };
                if playing_live {
                    st.phase_bal += (bal - st.phase_bal) * 0.25;
                    st.phase_corr += (corr - st.phase_corr) * 0.20;
                } else if !active {
                    st.phase_bal = 0.0;
                    st.phase_corr = 1.0;
                } else {
                    st.phase_bal = bal;
                    st.phase_corr = corr;
                }
                let rms_q = data.levels.map_or(0_u8, |lv| {
                    (amp_to_norm((lv.rms[0] + lv.rms[1]) * 0.5) * 48.0) as u8
                });
                ((st.phase_bal * 64.0) as i8, (st.phase_corr * 64.0) as i8, rms_q).hash(&mut h);
            }
            DeckScopeMode::BeatRipples => {
                let rms = if active {
                    data.levels
                        .map_or(0.0, |lv| amp_to_norm((lv.rms[0] + lv.rms[1]) * 0.5))
                } else {
                    0.0
                };
                if playing_live {
                    let bpm = data.bpm.unwrap_or(120.0).clamp(40.0, 240.0);
                    let beat_idx = (data.playback_secs * f64::from(bpm) / 60.0).floor() as i64;
                    let beat_edge = beat_idx != st.last_beat_idx;
                    st.last_beat_idx = beat_idx;
                    let transient = rms - st.last_rms > 0.11 && rms > 0.24;
                    st.last_rms = rms;
                    for slot in &mut st.ripples {
                        if slot.1 > 0.0 {
                            slot.0 += 0.022;
                            if slot.0 >= 1.0 {
                                *slot = (0.0, 0.0);
                            }
                        }
                    }
                    if beat_edge || transient {
                        let strength = (0.55 + rms * 0.45).clamp(0.45, 1.0);
                        // Reuse an empty slot or the oldest/outermost ring.
                        let target_idx = st
                            .ripples
                            .iter()
                            .position(|s| s.1 <= 0.0)
                            .unwrap_or_else(|| {
                                st.ripples
                                    .iter()
                                    .enumerate()
                                    .max_by(|a, b| a.1.0.total_cmp(&b.1.0))
                                    .map_or(0, |(i, _)| i)
                            });
                        st.ripples[target_idx] = (0.08, strength);
                    }
                } else if !active {
                    st.ripples = [(0.0, 0.0); 5];
                    st.last_rms = 0.0;
                }
                for &(r, inten) in &st.ripples {
                    ((r * 64.0) as u8, (inten * 32.0) as u8).hash(&mut h);
                }
                ((rms * 48.0) as u8).hash(&mut h);
            }
            DeckScopeMode::RadarSweep => {
                let sweep_a = radar_sweep_angle(data);
                let sector = (((sweep_a.rem_euclid(TAU)) / TAU) * RADIAL_BARS as f32) as usize
                    % RADIAL_BARS;
                if playing_live {
                    for sector_blips in &mut st.radar_blips {
                        for cell in sector_blips {
                            *cell *= 0.94;
                            if *cell < 0.03 {
                                *cell = 0.0;
                            }
                        }
                    }
                    if st.last_radar_sector != Some(sector) {
                        st.last_radar_sector = Some(sector);
                        let mut ring_vals = [0.0_f32; RADAR_RINGS];
                        sample_radar_rings(data.spectrum, &mut ring_vals);
                        for (r, &v) in ring_vals.iter().enumerate() {
                            st.radar_blips[sector][r] = st.radar_blips[sector][r].max(v);
                        }
                    }
                } else if !active {
                    st.radar_blips = [[0.0; RADAR_RINGS]; RADIAL_BARS];
                    st.last_radar_sector = None;
                }
                ((sweep_a * 90.0) as i32).hash(&mut h);
                for sector_blips in st.radar_blips.iter().step_by(2) {
                    for &v in sector_blips {
                        ((v * 32.0) as u8).hash(&mut h);
                    }
                }
            }
            DeckScopeMode::ChromaWheel => {
                let chroma = if active {
                    crate::analysis::chroma::chroma_from_bands_db(data.spectrum, data.sample_rate)
                } else {
                    [0.0; 12]
                };
                for (i, &v) in chroma.iter().enumerate() {
                    if playing_live {
                        st.chroma_peaks[i] = (st.chroma_peaks[i] * 0.88).max(v);
                    } else if !active {
                        st.chroma_peaks[i] = 0.0;
                    } else {
                        st.chroma_peaks[i] = st.chroma_peaks[i].max(v);
                    }
                    ((st.chroma_peaks[i] * 48.0) as u8).hash(&mut h);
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
                DeckScopeMode::Vinyl => draw_vinyl_px(&mut st.canvas, data, &tc, active),
                DeckScopeMode::PolarWave => draw_polar_wave_px(&mut st.canvas, data, &tc, active),
                DeckScopeMode::PhaseRadar => {
                    draw_phase_radar_px(
                        &mut st.canvas,
                        data,
                        &tc,
                        active,
                        st.phase_bal,
                        st.phase_corr,
                    );
                }
                DeckScopeMode::BeatRipples => {
                    draw_beat_ripples_px(&mut st.canvas, data, &tc, active, &st.ripples);
                }
                DeckScopeMode::RadarSweep => {
                    draw_radar_sweep_px(&mut st.canvas, data, &tc, active, &st.radar_blips);
                }
                DeckScopeMode::ChromaWheel => {
                    draw_chroma_wheel_px(&mut st.canvas, &st.chroma_peaks, &tc, active);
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

fn stereo_balance_and_phase(samples: &[[f32; 2]]) -> (f32, f32) {
    let mut sum_l2 = 0.0_f32;
    let mut sum_r2 = 0.0_f32;
    let mut sum_lr = 0.0_f32;
    for &[l, r] in samples {
        if l.is_finite() && r.is_finite() {
            sum_l2 += l * l;
            sum_r2 += r * r;
            sum_lr += l * r;
        }
    }
    let rms_l = sum_l2.sqrt();
    let rms_r = sum_r2.sqrt();
    let denom_bal = rms_l + rms_r;
    let bal = if denom_bal > 1e-5 {
        ((rms_r - rms_l) / denom_bal).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    let denom_corr = (sum_l2 * sum_r2).sqrt();
    let corr = if denom_corr > 1e-6 {
        (sum_lr / denom_corr).clamp(-1.0, 1.0)
    } else {
        1.0
    };
    (bal, corr)
}

fn radar_sweep_angle(data: &DeckScopeData<'_>) -> f32 {
    if data.reduced_motion {
        -FRAC_PI_2
    } else {
        let rate = data.bpm.map_or(1.8, |b| (b / 60.0) * PI * 0.5);
        -FRAC_PI_2 + (data.playback_secs as f32) * rate
    }
}

fn sample_radar_rings(spectrum: &[f32; BANDS], out: &mut [f32; RADAR_RINGS]) {
    for (i, slot) in out.iter_mut().enumerate() {
        let b0 = i * BANDS / RADAR_RINGS;
        let b1 = ((i + 1) * BANDS / RADAR_RINGS).max(b0 + 1).min(BANDS);
        let mut peak_db = f32::NEG_INFINITY;
        for &db in &spectrum[b0..b1] {
            if db > peak_db {
                peak_db = db;
            }
        }
        *slot = if peak_db.is_finite() {
            ((peak_db + 74.0) / 74.0).clamp(0.0, 1.0)
        } else {
            0.0
        };
    }
}

fn draw_vinyl_px(
    canvas: &mut PixelCanvas,
    data: &DeckScopeData<'_>,
    tc: &crate::ui::palette::ThemeColors,
    active: bool,
) {
    let cx = (canvas.width as f32 - 1.0) * 0.5;
    let cy = (canvas.height as f32 - 1.0) * 0.5;
    let radius = (cx.min(cy) * 0.93).max(4.0);
    let stroke_w = (radius * 0.05).clamp(1.1, 2.5);
    let rms = if active {
        data.levels
            .map_or(0.0, |lv| amp_to_norm((lv.rms[0] + lv.rms[1]) * 0.5))
    } else {
        0.0
    };

    // Outer platter rim & concentric vinyl grooves.
    canvas.draw_arc_stroke(
        (cx, cy),
        radius * 0.94,
        0.0,
        TAU,
        stroke_w * 0.95,
        Rgba::with_alpha(tc.divider, if active { 190 } else { 110 }),
    );
    for frac in [0.80_f32, 0.67, 0.54, 0.42] {
        canvas.draw_arc_stroke(
            (cx, cy),
            radius * frac,
            0.0,
            TAU,
            (stroke_w * 0.45).max(0.8),
            Rgba::with_alpha(tc.divider, 60),
        );
    }

    // Rotating specular vinyl sheen (two opposing curved highlights).
    let spin = if data.reduced_motion {
        0.35
    } else {
        (data.playback_secs as f32) * 3.49
    };
    let gleam_col = Rgba::with_alpha(
        lerp_rgb(tc.signal_low, tc.playing, 0.4 + rms * 0.6),
        if active { 145 } else { 65 },
    );
    for offset in [0.0_f32, PI] {
        let a = spin + offset;
        for frac in [0.74_f32, 0.58] {
            canvas.draw_arc_stroke(
                (cx, cy),
                radius * frac,
                a - 0.32,
                a + 0.32,
                stroke_w * 0.75,
                gleam_col,
            );
        }
    }

    // Center record label + spindle.
    let label_r = radius * 0.30;
    let label_rgb = lerp_rgb(tc.playing, tc.focus, 0.35 + rms * 0.65);
    canvas.draw_disc_aa(cx, cy, label_r, Rgba::with_alpha(label_rgb, if active { 195 } else { 95 }));
    canvas.draw_arc_stroke(
        (cx, cy),
        label_r,
        0.0,
        TAU,
        stroke_w * 0.7,
        Rgba::with_alpha(tc.focus, if active { 235 } else { 115 }),
    );
    canvas.draw_disc_aa(
        cx,
        cy,
        (radius * 0.07).max(1.4),
        Rgba::with_alpha(tc.surface, 255),
    );

    // Tonearm pivoting from top-right across the record grooves by song progress.
    let progress = data
        .duration_secs
        .filter(|d| d.is_finite() && *d > 0.0)
        .map_or(0.35_f32, |d| (data.playback_secs / d).clamp(0.0, 1.0) as f32);
    let pivot_x = cx + radius * 0.80;
    let pivot_y = cy - radius * 0.76;
    let tip_r = radius * (0.82 - progress * 0.44);
    let tip_a = 0.58 + progress * 0.28;
    let tip_x = cx + tip_a.cos() * tip_r;
    let tip_y = cy + tip_a.sin() * tip_r;

    let mut arm_pb = PathBuilder::new();
    arm_pb.move_to(pivot_x + 0.5, pivot_y + 0.5);
    arm_pb.line_to(tip_x + 0.5, tip_y + 0.5);
    if let Some(path) = arm_pb.finish() {
        canvas.stroke_path(
            &path,
            stroke_w * 1.1,
            Rgba::with_alpha(tc.focus, if active { 245 } else { 150 }),
            LineJoin::Round,
            LineCap::Round,
        );
    }
    canvas.draw_disc_aa(
        pivot_x,
        pivot_y,
        (stroke_w * 1.35).max(2.0),
        Rgba::with_alpha(tc.warning, 235),
    );
    canvas.draw_disc_aa(
        tip_x,
        tip_y,
        (stroke_w * 0.95).max(1.6),
        Rgba::with_alpha(tc.playing, 250),
    );
}

fn draw_polar_wave_px(
    canvas: &mut PixelCanvas,
    data: &DeckScopeData<'_>,
    tc: &crate::ui::palette::ThemeColors,
    active: bool,
) {
    let cx = (canvas.width as f32 - 1.0) * 0.5;
    let cy = (canvas.height as f32 - 1.0) * 0.5;
    let radius = (cx.min(cy) * 0.93).max(4.0);
    let stroke_w = (radius * 0.055).clamp(1.2, 2.6);
    let r_base = radius * 0.62;

    canvas.draw_arc_stroke(
        (cx, cy),
        radius * 0.94,
        0.0,
        TAU,
        (stroke_w * 0.6).max(1.0),
        Rgba::with_alpha(tc.divider, 90),
    );
    canvas.draw_arc_stroke(
        (cx, cy),
        r_base,
        0.0,
        TAU,
        (stroke_w * 0.45).max(0.8),
        Rgba::with_alpha(tc.divider, 55),
    );

    if !active || data.samples.is_empty() {
        return;
    }

    let pts = 96_usize;
    let n = data.samples.len();
    let start = data
        .samples
        .windows(2)
        .take(n / 2)
        .position(|w| (w[0][0] + w[0][1]) <= 0.0 && (w[1][0] + w[1][1]) > 0.0)
        .unwrap_or(0);
    let span = n.saturating_sub(start).max(1);
    let mut pb = PathBuilder::new();
    let mut peak = 0.0_f32;
    for i in 0..=pts {
        let idx = start + ((i % pts) * span / pts).min(span - 1);
        let [l, r] = data.samples[idx];
        let mono = if l.is_finite() && r.is_finite() {
            ((l + r) * 0.5).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        peak = peak.max(mono.abs());
        let a = -FRAC_PI_2 + (i as f32 / pts as f32) * TAU;
        let rad = (r_base + mono * radius * 0.31).clamp(radius * 0.16, radius * 0.93);
        let x = cx + a.cos() * rad + 0.5;
        let y = cy + a.sin() * rad + 0.5;
        if i == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    if let Some(path) = pb.finish() {
        canvas.stroke_path(
            &path,
            stroke_w * 2.2,
            Rgba::with_alpha(tc.playing, 65),
            LineJoin::Round,
            LineCap::Round,
        );
        let core_rgb = lerp_rgb(tc.playing, tc.focus, (peak * 0.85).clamp(0.0, 1.0));
        canvas.stroke_path(
            &path,
            stroke_w,
            Rgba::with_alpha(core_rgb, 245),
            LineJoin::Round,
            LineCap::Round,
        );
    }
}

fn draw_phase_radar_px(
    canvas: &mut PixelCanvas,
    data: &DeckScopeData<'_>,
    tc: &crate::ui::palette::ThemeColors,
    active: bool,
    bal: f32,
    corr: f32,
) {
    let cx = (canvas.width as f32 - 1.0) * 0.5;
    let cy = (canvas.height as f32 - 1.0) * 0.5;
    let radius = (cx.min(cy) * 0.93).max(4.0);
    let stroke_w = (radius * 0.055).clamp(1.2, 2.6);

    // Compass bezel & L/M/R reference ticks.
    canvas.draw_arc_stroke(
        (cx, cy),
        radius * 0.94,
        0.0,
        TAU,
        stroke_w * 0.75,
        Rgba::with_alpha(tc.divider, 130),
    );
    for a in [-FRAC_PI_2 - PI * 0.35, -FRAC_PI_2, -FRAC_PI_2 + PI * 0.35] {
        let mut pb = PathBuilder::new();
        pb.move_to(cx + a.cos() * radius * 0.78 + 0.5, cy + a.sin() * radius * 0.78 + 0.5);
        pb.line_to(cx + a.cos() * radius * 0.94 + 0.5, cy + a.sin() * radius * 0.94 + 0.5);
        if let Some(path) = pb.finish() {
            canvas.stroke_path(
                &path,
                stroke_w * 0.75,
                Rgba::with_alpha(tc.divider, 180),
                LineJoin::Round,
                LineCap::Round,
            );
        }
    }

    // Bottom correlation arc (-1 left -> 0 bottom -> +1 right).
    let arc_r = radius * 0.80;
    let arc_start = FRAC_PI_2 + PI * 0.32;
    let arc_end = FRAC_PI_2 - PI * 0.32;
    canvas.draw_arc_stroke(
        (cx, cy),
        arc_r,
        arc_end,
        arc_start,
        stroke_w * 0.95,
        Rgba::with_alpha(tc.divider, 70),
    );
    let corr_col = if corr < -0.15 {
        tc.error
    } else if corr < 0.25 {
        tc.warning
    } else {
        tc.playing
    };
    let corr_a = FRAC_PI_2 - corr.clamp(-1.0, 1.0) * (PI * 0.32);
    let (ca0, ca1) = if corr_a < FRAC_PI_2 {
        (corr_a, FRAC_PI_2)
    } else {
        (FRAC_PI_2, corr_a)
    };
    if active {
        canvas.draw_arc_stroke(
            (cx, cy),
            arc_r,
            ca0,
            ca1,
            stroke_w * 1.1,
            Rgba::with_alpha(corr_col, 235),
        );
    }

    // Stereo balance vector + stereo-width fan.
    let rms = if active {
        data.levels
            .map_or(0.0, |lv| amp_to_norm((lv.rms[0] + lv.rms[1]) * 0.5))
    } else {
        0.0
    };
    let vec_a = -FRAC_PI_2 + bal.clamp(-1.0, 1.0) * (PI * 0.38);
    let vec_len = radius * (0.28 + rms * 0.58);
    let spread = ((1.0 - corr.clamp(-1.0, 1.0)) * 0.24).clamp(0.04, 0.44);

    if active && rms > 0.02 {
        let mut fan = PathBuilder::new();
        fan.move_to(cx + 0.5, cy + 0.5);
        for step in 0..=10 {
            let frac = step as f32 / 10.0;
            let a = (vec_a - spread) + frac * (spread * 2.0);
            fan.line_to(cx + a.cos() * vec_len + 0.5, cy + a.sin() * vec_len + 0.5);
        }
        fan.close();
        if let Some(path) = fan.finish() {
            canvas.fill_path(&path, Rgba::with_alpha(corr_col, 60));
        }
    }

    let tip_x = cx + vec_a.cos() * vec_len;
    let tip_y = cy + vec_a.sin() * vec_len;
    let mut needle = PathBuilder::new();
    needle.move_to(cx + 0.5, cy + 0.5);
    needle.line_to(tip_x + 0.5, tip_y + 0.5);
    if let Some(path) = needle.finish() {
        canvas.stroke_path(
            &path,
            stroke_w * 1.15,
            Rgba::with_alpha(tc.focus, if active { 245 } else { 110 }),
            LineJoin::Round,
            LineCap::Round,
        );
    }
    canvas.draw_disc_aa(cx, cy, (stroke_w * 1.1).max(1.8), Rgba::with_alpha(tc.focus, 235));
    if active {
        canvas.draw_disc_aa(
            tip_x,
            tip_y,
            (stroke_w * 0.95).max(1.6),
            Rgba::with_alpha(corr_col, 250),
        );
    }
}

fn draw_beat_ripples_px(
    canvas: &mut PixelCanvas,
    data: &DeckScopeData<'_>,
    tc: &crate::ui::palette::ThemeColors,
    active: bool,
    ripples: &[(f32, f32); 5],
) {
    let cx = (canvas.width as f32 - 1.0) * 0.5;
    let cy = (canvas.height as f32 - 1.0) * 0.5;
    let radius = (cx.min(cy) * 0.93).max(4.0);
    let stroke_w = (radius * 0.055).clamp(1.2, 2.6);
    let rms = if active {
        data.levels
            .map_or(0.0, |lv| amp_to_norm((lv.rms[0] + lv.rms[1]) * 0.5))
    } else {
        0.0
    };

    canvas.draw_arc_stroke(
        (cx, cy),
        radius * 0.94,
        0.0,
        TAU,
        stroke_w * 0.7,
        Rgba::with_alpha(tc.divider, 110),
    );

    if data.reduced_motion {
        for (i, frac) in [0.35_f32, 0.60, 0.84].into_iter().enumerate() {
            let alpha = if active {
                ((0.35 + rms * 0.55) * (1.0 - i as f32 * 0.22) * 230.0) as u8
            } else {
                55
            };
            canvas.draw_arc_stroke(
                (cx, cy),
                radius * frac,
                0.0,
                TAU,
                stroke_w,
                Rgba::with_alpha(tc.playing, alpha),
            );
        }
    } else {
        for &(r_frac, intensity) in ripples {
            if intensity <= 0.0 || r_frac <= 0.01 {
                continue;
            }
            let fade = (1.0 - r_frac).clamp(0.0, 1.0).powf(1.25) * intensity;
            let alpha = (fade * 245.0).round().clamp(0.0, 245.0) as u8;
            if alpha < 8 {
                continue;
            }
            let col = lerp_rgb(tc.playing, tc.focus, (1.0 - r_frac).clamp(0.0, 1.0));
            canvas.draw_arc_stroke(
                (cx, cy),
                radius * (0.08 + r_frac * 0.86),
                0.0,
                TAU,
                stroke_w * (1.25 - r_frac * 0.45),
                Rgba::with_alpha(col, alpha),
            );
        }
    }

    let core_r = radius * (0.12 + rms * 0.14);
    let core_col = lerp_rgb(tc.signal_low, tc.focus, 0.45 + rms * 0.55);
    canvas.draw_disc_aa(
        cx,
        cy,
        core_r.max(2.0),
        Rgba::with_alpha(core_col, if active { 235 } else { 90 }),
    );
}

fn draw_radar_sweep_px(
    canvas: &mut PixelCanvas,
    data: &DeckScopeData<'_>,
    tc: &crate::ui::palette::ThemeColors,
    active: bool,
    blips: &[[f32; RADAR_RINGS]; RADIAL_BARS],
) {
    let cx = (canvas.width as f32 - 1.0) * 0.5;
    let cy = (canvas.height as f32 - 1.0) * 0.5;
    let radius = (cx.min(cy) * 0.93).max(4.0);
    let stroke_w = (radius * 0.05).clamp(1.1, 2.4);

    // Outer bezel, range rings, and dim crosshair.
    canvas.draw_arc_stroke(
        (cx, cy),
        radius * 0.94,
        0.0,
        TAU,
        stroke_w * 0.8,
        Rgba::with_alpha(tc.divider, 145),
    );
    for frac in [0.42_f32, 0.68] {
        canvas.draw_arc_stroke(
            (cx, cy),
            radius * frac,
            0.0,
            TAU,
            (stroke_w * 0.45).max(0.8),
            Rgba::with_alpha(tc.divider, 60),
        );
    }

    // Trailing radar sweep wedge.
    let sweep_a = radar_sweep_angle(data);
    if active {
        for slice in 0..4 {
            let t0 = slice as f32 * 0.18;
            let t1 = (slice + 1) as f32 * 0.18;
            let a0 = sweep_a - t1;
            let a1 = sweep_a - t0;
            let alpha = (48_u8).saturating_sub((slice as u8) * 11);
            let mut wedge = PathBuilder::new();
            wedge.move_to(cx + 0.5, cy + 0.5);
            for step in 0..=4 {
                let a = a0 + (a1 - a0) * (step as f32 / 4.0);
                wedge.line_to(cx + a.cos() * radius * 0.92 + 0.5, cy + a.sin() * radius * 0.92 + 0.5);
            }
            wedge.close();
            if let Some(path) = wedge.finish() {
                canvas.fill_path(&path, Rgba::with_alpha(tc.playing, alpha));
            }
        }
    }

    // Blips stamped by the sweep.
    for (s, rings) in blips.iter().enumerate() {
        let a = (s as f32 / RADIAL_BARS as f32) * TAU;
        let cos_a = a.cos();
        let sin_a = a.sin();
        for (r_idx, &v) in rings.iter().enumerate() {
            if v <= 0.05 {
                continue;
            }
            let r = radius * (0.20 + (r_idx as f32 / RADAR_RINGS as f32) * 0.70);
            let col = if v > 0.75 {
                tc.warning
            } else {
                lerp_rgb(tc.signal_low, tc.playing, v)
            };
            let dot_r = (stroke_w * (0.55 + v * 0.65)).max(1.1);
            canvas.draw_disc_aa(
                cx + cos_a * r,
                cy + sin_a * r,
                dot_r,
                Rgba::with_alpha(col, (v * 245.0).clamp(25.0, 245.0) as u8),
            );
        }
    }

    // Crisp sweep beam.
    let mut beam = PathBuilder::new();
    beam.move_to(cx + 0.5, cy + 0.5);
    beam.line_to(
        cx + sweep_a.cos() * radius * 0.93 + 0.5,
        cy + sweep_a.sin() * radius * 0.93 + 0.5,
    );
    if let Some(path) = beam.finish() {
        canvas.stroke_path(
            &path,
            stroke_w * 0.95,
            Rgba::with_alpha(tc.focus, if active { 245 } else { 100 }),
            LineJoin::Round,
            LineCap::Round,
        );
    }
    canvas.draw_disc_aa(cx, cy, (stroke_w * 0.9).max(1.5), Rgba::with_alpha(tc.focus, 235));
}

fn draw_chroma_wheel_px(
    canvas: &mut PixelCanvas,
    chroma: &[f32; 12],
    tc: &crate::ui::palette::ThemeColors,
    active: bool,
) {
    let cx = (canvas.width as f32 - 1.0) * 0.5;
    let cy = (canvas.height as f32 - 1.0) * 0.5;
    let radius = (cx.min(cy) * 0.93).max(4.0);
    let r_inner = radius * 0.34;
    let r_span = radius * 0.59;
    let stroke_w = (radius * 0.055).clamp(1.2, 2.6);
    let step = TAU / 12.0;
    let gap = step * 0.12;

    let mut strongest = 0.0_f32;
    let mut strongest_slot = 0_usize;
    for (slot, &pc) in CIRCLE_OF_FIFTHS.iter().enumerate() {
        let energy = if active { chroma[pc].clamp(0.0, 1.0) } else { 0.0 };
        if energy > strongest {
            strongest = energy;
            strongest_slot = slot;
        }
        let a0 = -FRAC_PI_2 + slot as f32 * step - step * 0.5 + gap * 0.5;
        let a1 = a0 + step - gap;

        // Unlit base segment ring.
        canvas.draw_arc_stroke(
            (cx, cy),
            r_inner + r_span * 0.14,
            a0,
            a1,
            stroke_w * 0.75,
            Rgba::with_alpha(tc.divider, 70),
        );

        if energy > 0.06 {
            let r_outer = r_inner + (0.15 + energy * 0.85) * r_span;
            let mut wedge = PathBuilder::new();
            wedge.move_to(cx + a0.cos() * r_inner + 0.5, cy + a0.sin() * r_inner + 0.5);
            for k in 0..=4 {
                let a = a0 + (a1 - a0) * (k as f32 / 4.0);
                wedge.line_to(cx + a.cos() * r_outer + 0.5, cy + a.sin() * r_outer + 0.5);
            }
            for k in (0..=4).rev() {
                let a = a0 + (a1 - a0) * (k as f32 / 4.0);
                wedge.line_to(cx + a.cos() * r_inner + 0.5, cy + a.sin() * r_inner + 0.5);
            }
            wedge.close();
            if let Some(path) = wedge.finish() {
                let col = if energy > 0.82 {
                    tc.focus
                } else if energy > 0.55 {
                    tc.playing
                } else {
                    lerp_rgb(tc.signal_low, tc.playing, energy / 0.55)
                };
                canvas.fill_path(&path, Rgba::with_alpha(col, (110.0 + energy * 135.0) as u8));
            }
        }
    }

    // Center hub glowing toward the dominant pitch class.
    let hub_col = lerp_rgb(tc.divider, tc.focus, strongest);
    canvas.draw_arc_stroke(
        (cx, cy),
        r_inner * 0.82,
        0.0,
        TAU,
        stroke_w * 0.75,
        Rgba::with_alpha(hub_col, if active { 220 } else { 95 }),
    );
    if active && strongest > 0.20 {
        let a_dom = -FRAC_PI_2 + strongest_slot as f32 * step;
        canvas.draw_disc_aa(
            cx + a_dom.cos() * r_inner * 0.42,
            cy + a_dom.sin() * r_inner * 0.42,
            (stroke_w * 0.9).max(1.5),
            Rgba::with_alpha(tc.focus, 245),
        );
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
        DeckScopeMode::Vinyl => {
            for step in 0..48 {
                let a = (step as f32 / 48.0) * TAU;
                plot(
                    &mut ring_mask,
                    (cx + a.cos() * rx).round() as isize,
                    (cy + a.sin() * ry).round() as isize,
                );
            }
            let spin = if data.reduced_motion {
                0.35
            } else {
                (data.playback_secs as f32) * 3.49
            };
            for offset in [0.0_f32, PI] {
                let a = spin + offset;
                for k in 4..=8 {
                    let frac = k as f32 / 10.0;
                    plot(
                        &mut sig_mask,
                        (cx + a.cos() * rx * frac).round() as isize,
                        (cy + a.sin() * ry * frac).round() as isize,
                    );
                }
            }
            let progress = data
                .duration_secs
                .filter(|d| d.is_finite() && *d > 0.0)
                .map_or(0.35_f32, |d| (data.playback_secs / d).clamp(0.0, 1.0) as f32);
            let pivot_x = cx + rx * 0.80;
            let pivot_y = cy - ry * 0.76;
            let tip_r = 0.82 - progress * 0.44;
            let tip_a = 0.58 + progress * 0.28;
            let tip_x = cx + tip_a.cos() * rx * tip_r;
            let tip_y = cy + tip_a.sin() * ry * tip_r;
            for k in 0..=10 {
                let t = k as f32 / 10.0;
                plot(
                    &mut hot_mask,
                    (pivot_x + (tip_x - pivot_x) * t).round() as isize,
                    (pivot_y + (tip_y - pivot_y) * t).round() as isize,
                );
            }
            plot(&mut hot_mask, cx.round() as isize, cy.round() as isize);
        }
        DeckScopeMode::PolarWave => {
            for step in 0..48 {
                let a = (step as f32 / 48.0) * TAU;
                plot(
                    &mut ring_mask,
                    (cx + a.cos() * rx).round() as isize,
                    (cy + a.sin() * ry).round() as isize,
                );
            }
            if active && !data.samples.is_empty() {
                let pts = 48_usize;
                let n = data.samples.len();
                for i in 0..pts {
                    let [l, r] = data.samples[(i * n / pts).min(n - 1)];
                    let mono = ((l + r) * 0.5).clamp(-1.0, 1.0);
                    let a = -FRAC_PI_2 + (i as f32 / pts as f32) * TAU;
                    let frac = (0.62 + mono * 0.32).clamp(0.18, 0.96);
                    let px = (cx + a.cos() * rx * frac).round() as isize;
                    let py = (cy + a.sin() * ry * frac).round() as isize;
                    if mono.abs() > 0.65 {
                        plot(&mut hot_mask, px, py);
                    } else {
                        plot(&mut sig_mask, px, py);
                    }
                }
            }
        }
        DeckScopeMode::PhaseRadar => {
            for step in 0..48 {
                let a = (step as f32 / 48.0) * TAU;
                plot(
                    &mut ring_mask,
                    (cx + a.cos() * rx).round() as isize,
                    (cy + a.sin() * ry).round() as isize,
                );
            }
            let (bal, _corr) = if active && !data.samples.is_empty() {
                stereo_balance_and_phase(data.samples)
            } else {
                (0.0, 1.0)
            };
            let rms = if active {
                data.levels
                    .map_or(0.0, |lv| amp_to_norm((lv.rms[0] + lv.rms[1]) * 0.5))
            } else {
                0.0
            };
            let vec_a = -FRAC_PI_2 + bal * (PI * 0.38);
            let len = 0.28 + rms * 0.62;
            for k in 1..=9 {
                let frac = (k as f32 / 9.0) * len;
                let px = (cx + vec_a.cos() * rx * frac).round() as isize;
                let py = (cy + vec_a.sin() * ry * frac).round() as isize;
                if k == 9 {
                    plot(&mut hot_mask, px, py);
                } else {
                    plot(&mut sig_mask, px, py);
                }
            }
            plot(&mut hot_mask, cx.round() as isize, cy.round() as isize);
        }
        DeckScopeMode::BeatRipples => {
            for step in 0..48 {
                let a = (step as f32 / 48.0) * TAU;
                plot(
                    &mut ring_mask,
                    (cx + a.cos() * rx).round() as isize,
                    (cy + a.sin() * ry).round() as isize,
                );
            }
            let bpm = data.bpm.unwrap_or(120.0).clamp(40.0, 240.0);
            let phase = if data.reduced_motion {
                0.45
            } else {
                ((data.playback_secs * f64::from(bpm) / 60.0).fract()) as f32
            };
            if active {
                for offset in [0.0_f32, 0.5] {
                    let r_frac = 0.18 + ((phase + offset) % 1.0) * 0.74;
                    for step in 0..32 {
                        let a = (step as f32 / 32.0) * TAU;
                        plot(
                            &mut sig_mask,
                            (cx + a.cos() * rx * r_frac).round() as isize,
                            (cy + a.sin() * ry * r_frac).round() as isize,
                        );
                    }
                }
            }
            plot(&mut hot_mask, cx.round() as isize, cy.round() as isize);
        }
        DeckScopeMode::RadarSweep => {
            for step in 0..48 {
                let a = (step as f32 / 48.0) * TAU;
                plot(
                    &mut ring_mask,
                    (cx + a.cos() * rx).round() as isize,
                    (cy + a.sin() * ry).round() as isize,
                );
            }
            let sweep_a = radar_sweep_angle(data);
            for k in 1..=9 {
                let frac = k as f32 / 9.5;
                plot(
                    &mut hot_mask,
                    (cx + sweep_a.cos() * rx * frac).round() as isize,
                    (cy + sweep_a.sin() * ry * frac).round() as isize,
                );
            }
            if active {
                let mut ring_vals = [0.0_f32; RADAR_RINGS];
                sample_radar_rings(data.spectrum, &mut ring_vals);
                for (i, &v) in ring_vals.iter().enumerate() {
                    if v > 0.25 {
                        let a = sweep_a - (i as f32 + 1.0) * 0.28;
                        let frac = 0.22 + (i as f32 / RADAR_RINGS as f32) * 0.70;
                        plot(
                            &mut sig_mask,
                            (cx + a.cos() * rx * frac).round() as isize,
                            (cy + a.sin() * ry * frac).round() as isize,
                        );
                    }
                }
            }
        }
        DeckScopeMode::ChromaWheel => {
            let chroma = if active {
                crate::analysis::chroma::chroma_from_bands_db(data.spectrum, data.sample_rate)
            } else {
                [0.0; 12]
            };
            for (slot, &pc) in CIRCLE_OF_FIFTHS.iter().enumerate() {
                let a = -FRAC_PI_2 + (slot as f32 / 12.0) * TAU;
                let v = chroma[pc].clamp(0.0, 1.0);
                let steps = ((v * 7.0).round() as usize).max(1);
                for k in 0..steps {
                    let frac = 0.34 + (k as f32 / 7.0) * 0.62;
                    let px = (cx + a.cos() * rx * frac).round() as isize;
                    let py = (cy + a.sin() * ry * frac).round() as isize;
                    if v > 0.78 && k + 1 == steps {
                        plot(&mut hot_mask, px, py);
                    } else if active && v > 0.08 {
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
