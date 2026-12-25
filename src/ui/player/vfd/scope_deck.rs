use crate::ui::{
    palette::ThemeColors,
    pixel_canvas::{PixelCanvas, Rgba},
    player::SignalStatus,
};

use super::{
    VfdFrame, band_center_hz, format_hz_label, format_vfd_mmss, ghost_rgba,
    primitives::{
        GlassRect, Seg14Metrics, draw_seg7_str, draw_seg14_str, draw_text_4x5, draw_text_4x5_right,
    },
    resample_band,
};

const SPEC_BANDS: usize = 16;
const SPEC_ROWS: usize = 16;

struct ScopeDeckGeom {
    u: i32,
    ix: i32,
    iy: i32,
    iw: i32,
    clk_w: i32,
    clk_h: i32,
    s14: Seg14Metrics,
    body_y: i32,
    body_h: i32,
    right_x: i32,
    right_w: i32,
    gx: i32,
    gy: i32,
    sw: f32,
    sh: f32,
    dot_cols: usize,
    dot_rows: usize,
    step_x: f32,
    step_y: f32,
    dr: i32,
}

impl ScopeDeckGeom {
    fn compute(g: GlassRect) -> Self {
        let u = g.ui_scale();
        let px = ((g.w as f32 * 0.034).round() as i32).max(12 * u);
        let py = ((g.h as f32 * 0.055).round() as i32).max(10 * u);
        let ix = g.x + px;
        let iy = g.y + py;
        let iw = (g.w - px * 2).max(120);
        let ih = (g.h - py * 2).max(60);
        let top_h = ((ih as f32) * 0.20).round() as i32;
        let clk_h = (top_h - 4 * u).clamp(18 * u, 34 * u);
        let clk_w = ((clk_h as f32) * 0.54).round() as i32;
        let s14_h = ((clk_h as f32) * 0.76).round() as i32;
        let s14_w = ((s14_h as f32) * 0.52).round() as i32;
        let s14_gap = ((s14_w as f32) * 0.34).round().max(3.0 * u as f32) as i32;
        let s14 = Seg14Metrics {
            x: ix + (iw as f32 * 0.52).round() as i32,
            y: iy + (clk_h - s14_h) / 2,
            cw: s14_w,
            h: s14_h,
            gap: s14_gap,
        };
        let body_y = iy + top_h + 6 * u;
        let body_h = (ih - top_h - 6 * u).max(32);
        let col_gap = ((iw as f32 * 0.04).round() as i32).max(14 * u);
        let spec_w = (iw - col_gap) / 2;
        let right_x = ix + spec_w + col_gap;
        let right_w = iw - spec_w - col_gap;

        let gx = ((spec_w as f32 * 0.01).round() as i32).max(2 * u);
        let gy = ((body_h as f32 * 0.012).round() as i32).max(2 * u);
        let sw = ((spec_w - gx * (SPEC_BANDS as i32 - 1)) as f32 / SPEC_BANDS as f32).max(2.0);
        let sh =
            ((body_h - 14 * u - gy * (SPEC_ROWS as i32 - 1)) as f32 / SPEC_ROWS as f32).max(2.0);

        let wave_h = (body_h - 14 * u).max(18);
        let dot_cols = (right_w / (7 * u)).clamp(20, 44) as usize;
        let dot_rows = ((wave_h / (7 * u)).clamp(11, 21) | 1) as usize;
        let step_x = right_w as f32 / dot_cols as f32;
        let step_y = wave_h as f32 / dot_rows as f32;
        let dr = (step_x.min(step_y) * 0.28).round().max(1.0) as i32;

        Self {
            u,
            ix,
            iy,
            iw,
            clk_w,
            clk_h,
            s14,
            body_y,
            body_h,
            right_x,
            right_w,
            gx,
            gy,
            sw,
            sh,
            dot_cols,
            dot_rows,
            step_x,
            step_y,
            dr,
        }
    }
}

pub(super) fn draw_static(
    canvas: &mut PixelCanvas,
    g: GlassRect,
    tc: &ThemeColors,
    sample_rate: u32,
) {
    let sg = ScopeDeckGeom::compute(g);
    draw_seg7_str(
        canvas,
        "88:88",
        sg.ix,
        sg.iy,
        sg.clk_w,
        sg.clk_h,
        ghost_rgba(tc.playing, 24),
    );
    draw_seg14_str(canvas, "000000", sg.s14, ghost_rgba(tc.focus, 20));
    draw_text_4x5_right(
        canvas,
        "CLIP",
        sg.ix + sg.iw,
        sg.iy + 2 * sg.u,
        ghost_rgba(tc.error, 34),
        sg.u,
    );
    draw_text_4x5_right(
        canvas,
        "PEAK HOLD",
        sg.ix + sg.iw,
        sg.iy + 12 * sg.u,
        ghost_rgba(tc.warning, 34),
        sg.u,
    );
    canvas.draw_hline(
        sg.ix,
        sg.ix + sg.iw - 1,
        sg.body_y - 3,
        ghost_rgba(tc.divider, 55),
    );

    for b in 0..SPEC_BANDS {
        let bx = sg.ix + (b as f32 * (sg.sw + sg.gx as f32)).round() as i32;
        let bex = bx + sg.sw.round() as i32;
        for r in 0..SPEC_ROWS {
            let ry =
                sg.body_y + ((SPEC_ROWS - 1 - r) as f32 * (sg.sh + sg.gy as f32)).round() as i32;
            let rey = ry + sg.sh.round() as i32;
            let col = if r >= SPEC_ROWS - 2 {
                tc.error
            } else if r >= SPEC_ROWS - 4 {
                tc.warning
            } else {
                tc.focus
            };
            canvas.fill_rounded_rect(bx, ry, bex, rey, 1, ghost_rgba(col, 24));
        }
    }
    for bi in [0usize, 4, 8, 12, 15] {
        let lbl = format_hz_label(band_center_hz(bi, SPEC_BANDS, sample_rate));
        let lx = sg.ix + (bi as f32 * (sg.sw + sg.gx as f32)).round() as i32;
        draw_text_4x5(
            canvas,
            &lbl,
            lx,
            sg.body_y + sg.body_h - 6 * sg.u,
            Rgba::with_alpha(tc.muted, 200),
            sg.u,
        );
    }

    let dot_ghost = ghost_rgba(tc.playing, 22);
    for cx in 0..sg.dot_cols {
        let px0 = sg.right_x + ((cx as f32 + 0.5) * sg.step_x).round() as i32;
        for cy in 0..sg.dot_rows {
            let py0 = sg.body_y + ((cy as f32 + 0.5) * sg.step_y).round() as i32;
            canvas.fill_rect(
                px0 - sg.dr,
                py0 - sg.dr,
                px0 + sg.dr + 1,
                py0 + sg.dr + 1,
                dot_ghost,
            );
        }
    }
    draw_text_4x5(
        canvas,
        "WAVEFORM ENVELOPE",
        sg.right_x,
        sg.body_y + sg.body_h - 6 * sg.u,
        ghost_rgba(tc.muted, 55),
        sg.u,
    );
}

pub(super) fn draw_lit(
    emit: &mut PixelCanvas,
    g: GlassRect,
    tc: &ThemeColors,
    frame: &VfdFrame<'_>,
) {
    let sg = ScopeDeckGeom::compute(g);
    let playing = frame.tel.status == SignalStatus::Playing;
    let paused = frame.tel.status == SignalStatus::Paused;
    let stopped = frame.tel.status == SignalStatus::NoData;

    draw_seg7_str(
        emit,
        &format_vfd_mmss(frame.tel.playback_secs),
        sg.ix,
        sg.iy,
        sg.clk_w,
        sg.clk_h,
        if stopped {
            Rgba::with_alpha(tc.muted, 110)
        } else {
            Rgba::rgb(if paused { tc.warning } else { tc.playing })
        },
    );
    let (status_txt, status_col) = if stopped {
        ("STOP  ", Rgba::with_alpha(tc.muted, 140))
    } else if paused {
        ("PAUSED", Rgba::rgb(tc.warning))
    } else if frame.tel.muted {
        ("MUTED ", Rgba::rgb(tc.warning))
    } else if frame.bal.corr >= 0.985 {
        ("MONO  ", Rgba::rgb(tc.focus))
    } else {
        ("STEREO", Rgba::rgb(tc.focus))
    };
    draw_seg14_str(emit, status_txt, sg.s14, status_col);
    if frame.bal.clip_hold_secs > 0.0 {
        draw_text_4x5_right(
            emit,
            "CLIP",
            sg.ix + sg.iw,
            sg.iy + 2 * sg.u,
            Rgba::rgb(tc.error),
            sg.u,
        );
    }
    let peak_held = playing && frame.peaks.iter().any(|&p| p > -68.0);
    if frame.tel.frozen {
        draw_text_4x5_right(
            emit,
            "FROZEN",
            sg.ix + sg.iw,
            sg.iy + 12 * sg.u,
            Rgba::rgb(tc.warning),
            sg.u,
        );
    } else if peak_held {
        draw_text_4x5_right(
            emit,
            "PEAK HOLD",
            sg.ix + sg.iw,
            sg.iy + 12 * sg.u,
            Rgba::rgb(tc.warning),
            sg.u,
        );
    }

    // Left: 16-band spectrum
    for b in 0..SPEC_BANDS {
        let bx = sg.ix + (b as f32 * (sg.sw + sg.gx as f32)).round() as i32;
        let bex = bx + sg.sw.round() as i32;
        let db = if playing {
            resample_band(frame.bands, b, SPEC_BANDS)
        } else {
            -80.0
        };
        let pk = if playing {
            resample_band(frame.peaks, b, SPEC_BANDS)
        } else {
            -80.0
        };
        let lit_rows = (((db + 70.0) / 70.0).clamp(0.0, 1.0) * SPEC_ROWS as f32).round() as usize;
        let pk_row = (pk > -68.0).then(|| {
            ((((pk + 70.0) / 70.0).clamp(0.0, 1.0) * SPEC_ROWS as f32).floor() as usize)
                .min(SPEC_ROWS - 1)
        });
        for r in 0..SPEC_ROWS {
            let ry =
                sg.body_y + ((SPEC_ROWS - 1 - r) as f32 * (sg.sh + sg.gy as f32)).round() as i32;
            let rey = ry + sg.sh.round() as i32;
            if r < lit_rows {
                let col = if r >= SPEC_ROWS - 2 {
                    tc.error
                } else if r >= SPEC_ROWS - 4 {
                    tc.warning
                } else {
                    tc.focus
                };
                emit.fill_rounded_rect(bx, ry, bex, rey, 1, Rgba::rgb(col));
            } else if pk_row == Some(r) {
                let cap_h = ((sg.sh * 0.42).round() as i32).max(2);
                let cy0 = ry + ((sg.sh as i32 - cap_h) / 2).max(0);
                emit.fill_rect(bx, cy0, bex, cy0 + cap_h, Rgba::rgb(tc.text));
            }
        }
    }

    // Right: Full-height dot-matrix waveform envelope
    let mid_row = sg.dot_rows / 2;
    for cx in 0..sg.dot_cols {
        let amp = if playing && !frame.waveform.is_empty() {
            let start = (cx * frame.waveform.len()) / sg.dot_cols;
            let end = (((cx + 1) * frame.waveform.len()) / sg.dot_cols)
                .max(start + 1)
                .min(frame.waveform.len());
            frame.waveform[start..end].iter().fold(0.0_f32, |m, p| {
                let peak = p.min[0]
                    .abs()
                    .max(p.max[0].abs())
                    .max(p.min[1].abs())
                    .max(p.max[1].abs());
                if peak.is_finite() { m.max(peak) } else { m }
            })
        } else {
            0.0
        };
        let amp_rows = (amp.clamp(0.0, 1.0).powf(0.75) * mid_row as f32).round() as usize;
        let px0 = sg.right_x + ((cx as f32 + 0.5) * sg.step_x).round() as i32;
        for cy in 0..sg.dot_rows {
            let dist = cy.abs_diff(mid_row);
            if dist <= amp_rows && (playing || dist == 0) {
                let py0 = sg.body_y + ((cy as f32 + 0.5) * sg.step_y).round() as i32;
                let alpha = if !playing {
                    90
                } else if dist == 0 {
                    255
                } else {
                    (205.0 + 50.0 * (1.0 - dist as f32 / mid_row.max(1) as f32)).round() as u8
                };
                emit.fill_rect(
                    px0 - sg.dr,
                    py0 - sg.dr,
                    px0 + sg.dr + 1,
                    py0 + sg.dr + 1,
                    Rgba::with_alpha(tc.playing, alpha),
                );
            }
        }
    }

    if playing {
        draw_text_4x5(
            emit,
            "WAVEFORM ENVELOPE",
            sg.right_x,
            sg.body_y + sg.body_h - 6 * sg.u,
            Rgba::with_alpha(tc.muted, 200),
            sg.u,
        );
    }
    if frame.tel.sample_rate > 0 {
        let sr = format!("{:.1} KHZ", frame.tel.sample_rate as f32 / 1000.0);
        draw_text_4x5_right(
            emit,
            &sr,
            sg.right_x + sg.right_w,
            sg.body_y + sg.body_h - 6 * sg.u,
            Rgba::with_alpha(tc.muted, if playing { 215 } else { 110 }),
            sg.u,
        );
    }
}
