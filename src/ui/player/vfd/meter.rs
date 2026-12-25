use crate::ui::{
    palette::ThemeColors,
    pixel_canvas::{LineCap, LineJoin, PathBuilder, PixelCanvas, Rgba},
    player::SignalStatus,
};

use super::{
    VfdFrame, format_vfd_mmss, ghost_rgba,
    primitives::{
        GlassRect, draw_seg7_str, draw_text_4x5, draw_text_4x5_centered, draw_text_4x5_right,
        text_4x5_width,
    },
    vu_db_to_norm,
};

// ============================================================================
// 3A. PEAK MONITOR (Default Meter slot: 40-seg L/R bars + gliding peak pips + Phase)
// ============================================================================

const PEAK_ANCHORS: [(f32, f32); 13] = [
    (-40.0, 0.0),
    (-30.0, 4.0),
    (-25.0, 8.0),
    (-20.0, 12.0),
    (-15.0, 16.0),
    (-12.0, 20.0),
    (-9.0, 23.0),
    (-6.0, 26.0),
    (-3.0, 28.5),
    (0.0, 31.0),
    (3.0, 34.5),
    (6.0, 37.5),
    (8.0, 39.5),
];

fn peak_db_to_idx(db: f32) -> f32 {
    if db <= -40.0 {
        return 0.0;
    }
    if db >= 8.0 {
        return 39.5;
    }
    for win in PEAK_ANCHORS.windows(2) {
        let (d0, p0) = win[0];
        let (d1, p1) = win[1];
        if db >= d0 && db <= d1 {
            return p0 + ((db - d0) / (d1 - d0)) * (p1 - p0);
        }
    }
    0.0
}

const PEAK_SEGMENTS: usize = 40;
const PEAK_WARN_IDX: i32 = 31;
const PEAK_ERR_IDX: i32 = 34;

fn peak_seg_color(idx: i32, tc: &ThemeColors) -> [u8; 3] {
    if idx >= PEAK_ERR_IDX {
        tc.error
    } else if idx >= PEAK_WARN_IDX {
        tc.warning
    } else {
        tc.playing
    }
}

struct PeakMonitorGeom {
    u: i32,
    ix: i32,
    iy: i32,
    iw: i32,
    clk_x: i32,
    clk_w: i32,
    clk_h: i32,
    hold_x: i32,
    clip_x: i32,
    bar_x: i32,
    bar_w: i32,
    seg_w: f32,
    gap: f32,
    pip_h: i32,
    bar_h: i32,
    l_pip_y: i32,
    l_bar_y: i32,
    scale_y: i32,
    scale_h: i32,
    r_pip_y: i32,
    r_bar_y: i32,
    foot_y: i32,
    corr_x: i32,
    corr_w: i32,
}

impl PeakMonitorGeom {
    fn compute(g: GlassRect) -> Self {
        let u = g.ui_scale();
        let px = ((g.w as f32 * 0.036).round() as i32).max(14 * u);
        let py = ((g.h as f32 * 0.065).round() as i32).max(10 * u);
        let ix = g.x + px;
        let iy = g.y + py;
        let iw = (g.w - px * 2).max(120);
        let ih = (g.h - py * 2).max(60);
        let clk_x = ix + ((iw as f32) * 0.44).round() as i32;
        let lbl_l = text_4x5_width("L", 2 * u) + 12 * u;
        let lbl_r = text_4x5_width("DB", u) + 12 * u;
        let bar_x = ix + lbl_l;
        let bar_w = (iw - lbl_l - lbl_r).max(80);
        let gap = ((bar_w as f32 * 0.005).round()).max(2.0 * u as f32);
        let seg_w =
            ((bar_w as f32 - gap * (PEAK_SEGMENTS as f32 - 1.0)) / PEAK_SEGMENTS as f32).max(1.5);

        let top_h = 24 * u;
        let clk_h = (top_h - 4 * u).max(12);
        let clk_w = ((clk_h as f32) * 0.55).round() as i32;
        let hold_x = ix + iw - 22 * u;
        let clip_x = hold_x - 5 * u - text_4x5_width("FREEZE", u) - 8 * u;
        let footer_h = 22 * u;
        let meter_y = iy + top_h + 10 * u;
        let meter_h = (ih - top_h - footer_h - 14 * u).max(40);
        let scale_h = 24 * u;
        let pip_h = 4 * u;
        let pip_gap = 3 * u;
        let bar_h = ((meter_h - scale_h - (pip_h + pip_gap) * 2) / 2).max(12);
        let l_pip_y = meter_y;
        let l_bar_y = l_pip_y + pip_h + pip_gap;
        let scale_y = l_bar_y + bar_h;
        let r_pip_y = scale_y + scale_h;
        let r_bar_y = r_pip_y + pip_h + pip_gap;
        let foot_y = iy + ih - 8 * u;
        let corr_x = ix + text_4x5_width("PHASE", u) + 8 * u;
        let corr_w = ((iw as f32 * 0.28).round() as i32).clamp(80 * u, 180 * u);

        Self {
            u,
            ix,
            iy,
            iw,
            clk_x,
            clk_w,
            clk_h,
            hold_x,
            clip_x,
            bar_x,
            bar_w,
            seg_w,
            gap,
            pip_h,
            bar_h,
            l_pip_y,
            l_bar_y,
            scale_y,
            scale_h,
            r_pip_y,
            r_bar_y,
            foot_y,
            corr_x,
            corr_w,
        }
    }
}

pub(super) fn draw_peak_static(canvas: &mut PixelCanvas, g: GlassRect, tc: &ThemeColors) {
    let pg = PeakMonitorGeom::compute(g);
    let u = pg.u;
    draw_text_4x5(
        canvas,
        "PEAK PROGRAM LEVEL",
        pg.ix,
        pg.iy + 6 * u,
        Rgba::with_alpha(tc.playing, 230),
        u,
    );
    draw_seg7_str(
        canvas,
        "88:88",
        pg.clk_x,
        pg.iy,
        pg.clk_w,
        pg.clk_h,
        ghost_rgba(tc.playing, 24),
    );
    draw_text_4x5_right(
        canvas,
        "CLIP",
        pg.clip_x,
        pg.iy + 6 * u,
        ghost_rgba(tc.error, 34),
        u,
    );
    canvas.fill_rounded_rect(
        pg.hold_x,
        pg.iy + 4 * u,
        pg.ix + pg.iw,
        pg.iy + 13 * u,
        2 * u,
        ghost_rgba(tc.warning, 26),
    );

    for s in 0..PEAK_SEGMENTS as i32 {
        let sx = pg.bar_x + (s as f32 * (pg.seg_w + pg.gap)).round() as i32;
        let ex = sx + pg.seg_w.round() as i32;
        let col = peak_seg_color(s, tc);
        let p_gh = ghost_rgba(col, 20);
        let b_gh = ghost_rgba(col, 26);
        canvas.fill_rect(sx, pg.l_pip_y, ex, pg.l_pip_y + pg.pip_h, p_gh);
        canvas.fill_rounded_rect(sx, pg.l_bar_y, ex, pg.l_bar_y + pg.bar_h, u, b_gh);
        canvas.fill_rect(sx, pg.r_pip_y, ex, pg.r_pip_y + pg.pip_h, p_gh);
        canvas.fill_rounded_rect(sx, pg.r_bar_y, ex, pg.r_bar_y + pg.bar_h, u, b_gh);
        let cx = (sx + ex) / 2;
        canvas.draw_vline(
            cx,
            pg.scale_y + 2 * u,
            pg.scale_y + 4 * u,
            Rgba::with_alpha(tc.muted, 140),
        );
        canvas.draw_vline(
            cx,
            pg.scale_y + pg.scale_h - 5 * u,
            pg.scale_y + pg.scale_h - 3 * u,
            Rgba::with_alpha(tc.muted, 140),
        );
    }
    for (db_val, lbl) in [
        (-40.0, "-40"),
        (-30.0, "30"),
        (-25.0, "25"),
        (-20.0, "20"),
        (-15.0, "15"),
        (-12.0, "12"),
        (-9.0, "9"),
        (-6.0, "6"),
        (-3.0, "3"),
        (0.0, "0"),
        (3.0, "+3"),
        (6.0, "6"),
    ] {
        let idx = peak_db_to_idx(db_val);
        let cx = pg.bar_x + (idx * (pg.seg_w + pg.gap) + pg.seg_w * 0.5).round() as i32;
        let col = if db_val >= 3.0 {
            tc.error
        } else if db_val >= 0.0 {
            tc.warning
        } else {
            tc.text
        };
        draw_text_4x5_centered(
            canvas,
            lbl,
            cx,
            pg.scale_y + (pg.scale_h - 5 * u) / 2,
            Rgba::with_alpha(col, 225),
            u,
        );
    }
    draw_text_4x5(
        canvas,
        "DB",
        pg.bar_x + pg.bar_w + 6 * u,
        pg.scale_y + (pg.scale_h - 5 * u) / 2,
        Rgba::with_alpha(tc.text, 210),
        u,
    );

    canvas.draw_hline(
        pg.ix,
        pg.ix + pg.iw - 1,
        pg.foot_y - 10 * u,
        ghost_rgba(tc.divider, 50),
    );
    draw_text_4x5(
        canvas,
        "PHASE",
        pg.ix,
        pg.foot_y - 2 * u,
        Rgba::with_alpha(tc.muted, 210),
        u,
    );
    let steps = 17i32;
    let sw = ((pg.corr_w - (steps - 1) * 2 * u) as f32 / steps as f32).max(2.0);
    for i in 0..steps {
        let sx = pg.corr_x + (i as f32 * (sw + 2.0 * u as f32)).round() as i32;
        let ex = sx + sw.round() as i32;
        let col = if i < 7 { tc.error } else { tc.focus };
        let a = if i == 8 { 70 } else { 28 };
        canvas.fill_rect(
            sx,
            pg.foot_y - 3 * u,
            ex,
            pg.foot_y + 3 * u,
            ghost_rgba(col, a),
        );
    }
}

pub(super) fn draw_peak_lit(
    emit: &mut PixelCanvas,
    g: GlassRect,
    tc: &ThemeColors,
    frame: &VfdFrame<'_>,
) {
    let pg = PeakMonitorGeom::compute(g);
    let u = pg.u;
    let playing = frame.tel.status == SignalStatus::Playing;
    let paused = frame.tel.status == SignalStatus::Paused;
    let active_out = playing && !frame.tel.muted;

    draw_seg7_str(
        emit,
        &format_vfd_mmss(frame.tel.playback_secs),
        pg.clk_x,
        pg.iy,
        pg.clk_w,
        pg.clk_h,
        if playing || paused {
            Rgba::rgb(if paused { tc.warning } else { tc.text })
        } else {
            Rgba::with_alpha(tc.muted, 110)
        },
    );
    let hold_active = playing && (frame.bal.peak_db[0] > -39.0 || frame.bal.peak_db[1] > -39.0);
    let badge = if frame.tel.frozen {
        Some("FREEZE")
    } else if paused {
        Some("PAUSE")
    } else if frame.tel.muted && playing {
        Some("MUTE")
    } else if hold_active {
        Some("HOLD")
    } else {
        None
    };
    if let Some(badge_txt) = badge {
        emit.fill_rounded_rect(
            pg.hold_x,
            pg.iy + 4 * u,
            pg.ix + pg.iw,
            pg.iy + 13 * u,
            2 * u,
            Rgba::rgb(tc.warning),
        );
        draw_text_4x5_right(
            emit,
            badge_txt,
            pg.hold_x - 5 * u,
            pg.iy + 6 * u,
            Rgba::rgb(tc.warning),
            u,
        );
    }
    if frame.bal.clip_hold_secs > 0.0 {
        draw_text_4x5_right(
            emit,
            "CLIP",
            pg.clip_x,
            pg.iy + 6 * u,
            Rgba::rgb(tc.error),
            u,
        );
    }

    for (ch, lbl, pip_y, bar_y) in [
        (0, "L", pg.l_pip_y, pg.l_bar_y),
        (1, "R", pg.r_pip_y, pg.r_bar_y),
    ] {
        let ch_col = if active_out && frame.levels.clipping[ch] {
            Rgba::rgb(tc.error)
        } else if active_out && frame.levels.rms[ch] > 0.012 {
            Rgba::rgb(tc.playing)
        } else if playing && frame.tel.muted {
            Rgba::with_alpha(tc.warning, 140)
        } else {
            Rgba::with_alpha(tc.playing, 90)
        };
        draw_text_4x5(
            emit,
            lbl,
            pg.ix + 2 * u,
            bar_y + (pg.bar_h - 10 * u) / 2,
            ch_col,
            2 * u,
        );
        let lit_n = peak_db_to_idx(frame.bal.vu_db[ch]).round() as i32;
        let pk_idx = (frame.bal.peak_db[ch] > -39.0).then(|| {
            (peak_db_to_idx(frame.bal.peak_db[ch]).round() as i32)
                .clamp(0, PEAK_SEGMENTS as i32 - 1)
        });
        for s in 0..PEAK_SEGMENTS as i32 {
            let sx = pg.bar_x + (s as f32 * (pg.seg_w + pg.gap)).round() as i32;
            let ex = sx + pg.seg_w.round() as i32;
            let col = peak_seg_color(s, tc);
            if s < lit_n {
                emit.fill_rounded_rect(sx, bar_y, ex, bar_y + pg.bar_h, u, Rgba::rgb(col));
            }
            if let Some(pi) = pk_idx
                && (s == pi || (s == pi - 1 && pi > lit_n + 1))
            {
                let pcol = if pi >= PEAK_ERR_IDX {
                    tc.error
                } else if pi >= PEAK_WARN_IDX {
                    tc.warning
                } else {
                    tc.text
                };
                let a = if s == pi { 255 } else { 115 };
                emit.fill_rect(sx, pip_y, ex, pip_y + pg.pip_h, Rgba::with_alpha(pcol, a));
            }
        }
    }

    let steps = 17i32;
    let sw = ((pg.corr_w - (steps - 1) * 2 * u) as f32 / steps as f32).max(2.0);
    let act = (((frame.bal.corr + 1.0) * 0.5) * (steps - 1) as f32)
        .round()
        .clamp(0.0, (steps - 1) as f32) as i32;
    let sx = pg.corr_x + (act as f32 * (sw + 2.0 * u as f32)).round() as i32;
    let ex = sx + sw.round() as i32;
    let ccol = if frame.bal.corr < -0.1 {
        tc.error
    } else {
        tc.focus
    };
    emit.fill_rect(
        sx,
        pg.foot_y - 4 * u,
        ex + 1,
        pg.foot_y + 4 * u,
        Rgba::rgb(ccol),
    );
    let ctxt = format!("{:+.2}", frame.bal.corr);
    draw_text_4x5(
        emit,
        &ctxt,
        pg.corr_x + pg.corr_w + 6 * u,
        pg.foot_y - 2 * u,
        Rgba::rgb(ccol),
        u,
    );

    let peak_txt = format!(
        "L {:+.1}  R {:+.1} DB",
        frame.bal.peak_db[0], frame.bal.peak_db[1]
    );
    draw_text_4x5_right(
        emit,
        &peak_txt,
        pg.ix + pg.iw,
        pg.foot_y - 2 * u,
        Rgba::with_alpha(tc.muted, 235),
        u,
    );
}

// ============================================================================
// 3B. ANALOG ARC VU (Optional Meter slot: dual curved needle dials + vertical Phase)
// ============================================================================

const ARC_START_ANG: f32 = std::f32::consts::PI * 1.18;
const ARC_END_ANG: f32 = std::f32::consts::PI * 1.82;
const ARC_TICKS: usize = 36;
const ARC_RED_FRAC: f32 = 0.78;
const PHASE_SEGS: i32 = 13;
const PHASE_GAP: i32 = 3;

struct ArcVuGeom {
    u: i32,
    iy: i32,
    ih: i32,
    left_cx: f32,
    right_cx: f32,
    cy: f32,
    inner_r: f32,
    tick_in: f32,
    tick_out: f32,
    mid_x: i32,
    p_top: i32,
    p_h: i32,
    p_sh: f32,
}

impl ArcVuGeom {
    fn compute(g: GlassRect) -> Self {
        let u = g.ui_scale();
        let px = ((g.w as f32 * 0.035).round() as i32).max(14 * u);
        let py = ((g.h as f32 * 0.07).round() as i32).max(10 * u);
        let ix = g.x + px;
        let iy = g.y + py;
        let iw = (g.w - px * 2).max(120);
        let ih = (g.h - py * 2).max(60);
        let center_w = if iw >= 480 {
            74.0 * u as f32
        } else {
            48.0 * u as f32
        };
        let half_w = (iw as f32 - center_w) * 0.5;
        let cy = iy as f32 + ih as f32 * 0.80;
        let cos_max = ARC_START_ANG.cos().abs().max(ARC_END_ANG.cos().abs());
        let lbl_off = 12.0 * u as f32;
        let lbl_pad_x = lbl_off + text_4x5_width("-40", u) as f32 * 0.5 + 4.0 * u as f32;
        let lbl_pad_y = lbl_off + 7.0 * u as f32;
        let max_r_x = ((half_w * 0.5 - lbl_pad_x) / (0.96 * cos_max)).max(20.0);
        let max_r_y = ((cy - iy as f32 - lbl_pad_y) / 0.96).max(20.0);
        let radius = max_r_x.min(max_r_y).max(20.0);
        let left_cx = ix as f32 + half_w * 0.5;
        let right_cx = ix as f32 + iw as f32 - half_w * 0.5;
        let mid_x = ix + iw / 2;
        let p_top = iy + 30 * u;
        let p_h = (ih - 68 * u).max(40);
        let p_sh = ((p_h - PHASE_GAP * u * (PHASE_SEGS - 1)) as f32 / PHASE_SEGS as f32).max(2.0);
        Self {
            u,
            iy,
            ih,
            left_cx,
            right_cx,
            cy,
            inner_r: radius * 0.34,
            tick_in: radius * 0.80,
            tick_out: radius * 0.96,
            mid_x,
            p_top,
            p_h,
            p_sh,
        }
    }
}

pub(super) fn draw_arc_static(canvas: &mut PixelCanvas, g: GlassRect, tc: &ThemeColors) {
    let ag = ArcVuGeom::compute(g);

    for cx in [ag.left_cx, ag.right_cx] {
        for i in 0..=ARC_TICKS {
            let frac = i as f32 / ARC_TICKS as f32;
            let a = ARC_START_ANG + frac * (ARC_END_ANG - ARC_START_ANG);
            let col = if frac >= ARC_RED_FRAC {
                tc.error
            } else {
                tc.focus
            };
            let (ca, sa) = (a.cos(), a.sin());
            canvas.draw_line_aa(
                cx + ca * (ag.inner_r + 4.0),
                ag.cy + sa * (ag.inner_r + 4.0),
                cx + ca * (ag.tick_in - 3.0),
                ag.cy + sa * (ag.tick_in - 3.0),
                ghost_rgba(col, 16),
            );
            canvas.draw_line_aa(
                cx + ca * ag.tick_in,
                ag.cy + sa * ag.tick_in,
                cx + ca * ag.tick_out,
                ag.cy + sa * ag.tick_out,
                ghost_rgba(col, 62),
            );
        }
        for (f, lbl) in [
            (0.0_f32, "-40"),
            (0.22, "-20"),
            (0.40, "-10"),
            (0.55, "-6"),
            (0.68, "-3"),
            (0.82, "0"),
            (0.98, "+3"),
        ] {
            let a = ARC_START_ANG + f * (ARC_END_ANG - ARC_START_ANG);
            let lr = ag.tick_out + 12.0 * ag.u as f32;
            let col = if f >= ARC_RED_FRAC {
                tc.error
            } else {
                tc.muted
            };
            draw_text_4x5_centered(
                canvas,
                lbl,
                (cx + a.cos() * lr).round() as i32,
                (ag.cy + a.sin() * lr - 2.0 * ag.u as f32).round() as i32,
                Rgba::with_alpha(col, 225),
                ag.u,
            );
        }
        draw_text_4x5_centered(
            canvas,
            "POWER LEVEL",
            cx.round() as i32,
            ag.iy + ag.ih - 6 * ag.u,
            Rgba::with_alpha(tc.muted, 190),
            ag.u,
        );
    }

    for i in 0..PHASE_SEGS {
        let py0 = ag.p_top + (i as f32 * (ag.p_sh + (PHASE_GAP * ag.u) as f32)).round() as i32;
        let col = if i > 8 { tc.error } else { tc.focus };
        let a = if i == 6 { 68 } else { 26 };
        canvas.fill_rounded_rect(
            ag.mid_x - 6 * ag.u,
            py0,
            ag.mid_x + 7 * ag.u,
            py0 + ag.p_sh.round() as i32,
            ag.u,
            ghost_rgba(col, a),
        );
    }
    draw_text_4x5_centered(
        canvas,
        "+1",
        ag.mid_x,
        ag.p_top - 9 * ag.u,
        Rgba::with_alpha(tc.muted, 195),
        ag.u,
    );
    draw_text_4x5_centered(
        canvas,
        "-1",
        ag.mid_x,
        ag.p_top + ag.p_h + 4 * ag.u,
        Rgba::with_alpha(tc.muted, 195),
        ag.u,
    );
}

pub(super) fn draw_arc_lit(
    emit: &mut PixelCanvas,
    g: GlassRect,
    tc: &ThemeColors,
    frame: &VfdFrame<'_>,
) {
    let ag = ArcVuGeom::compute(g);

    for (ch, cx, lbl) in [(0, ag.left_cx, "L"), (1, ag.right_cx, "R")] {
        let needle_val = frame.bal.arc_needle[ch].clamp(0.0, 1.0);
        let mut ticks_pb = PathBuilder::new();
        let mut red_ticks_pb = PathBuilder::new();
        for i in 0..=ARC_TICKS {
            let frac = i as f32 / ARC_TICKS as f32;
            if frac > needle_val + 0.01 {
                break;
            }
            let a = ARC_START_ANG + frac * (ARC_END_ANG - ARC_START_ANG);
            let (ca, sa) = (a.cos(), a.sin());
            let pb = if frac < ARC_RED_FRAC {
                &mut ticks_pb
            } else {
                &mut red_ticks_pb
            };
            pb.move_to(cx + ca * ag.tick_in + 0.5, ag.cy + sa * ag.tick_in + 0.5);
            pb.line_to(cx + ca * ag.tick_out + 0.5, ag.cy + sa * ag.tick_out + 0.5);
        }
        if let Some(path) = ticks_pb.finish() {
            emit.stroke_path(
                &path,
                1.6,
                Rgba::rgb(tc.focus),
                LineJoin::Round,
                LineCap::Round,
            );
        }
        if let Some(path) = red_ticks_pb.finish() {
            emit.stroke_path(
                &path,
                1.6,
                Rgba::rgb(tc.error),
                LineJoin::Round,
                LineCap::Round,
            );
        }

        let ni0 = (needle_val * ARC_TICKS as f32).round() as isize;
        for d in [-1isize, 0] {
            if d < 0 && frame.tel.reduced_motion {
                continue;
            }
            let ni = (ni0 + d).clamp(0, ARC_TICKS as isize) as usize;
            let frac = ni as f32 / ARC_TICKS as f32;
            let a = ARC_START_ANG + frac * (ARC_END_ANG - ARC_START_ANG);
            let col = if frac >= ARC_RED_FRAC {
                tc.error
            } else {
                tc.focus
            };
            let alpha = if d == 0 { 255 } else { 70 };
            let (ca, sa) = (a.cos(), a.sin());
            let mut np = PathBuilder::new();
            np.move_to(
                cx + ca * (ag.inner_r + 4.0) + 0.5,
                ag.cy + sa * (ag.inner_r + 4.0) + 0.5,
            );
            np.line_to(
                cx + ca * (ag.tick_in - 2.0) + 0.5,
                ag.cy + sa * (ag.tick_in - 2.0) + 0.5,
            );
            if let Some(path) = np.finish() {
                emit.stroke_path(
                    &path,
                    if d == 0 { 1.8 } else { 1.0 },
                    Rgba::with_alpha(col, alpha),
                    LineJoin::Round,
                    LineCap::Round,
                );
            }
        }

        if frame.bal.peak_db[ch] > -38.0 {
            let pf = vu_db_to_norm(frame.bal.peak_db[ch]);
            let pa = ARC_START_ANG + pf * (ARC_END_ANG - ARC_START_ANG);
            let pcol = if pf >= ARC_RED_FRAC {
                tc.error
            } else {
                tc.warning
            };
            emit.draw_line_aa(
                cx + pa.cos() * (ag.tick_out + 2.0),
                ag.cy + pa.sin() * (ag.tick_out + 2.0),
                cx + pa.cos() * (ag.tick_out + 7.0),
                ag.cy + pa.sin() * (ag.tick_out + 7.0),
                Rgba::rgb(pcol),
            );
        }

        emit.draw_arc_stroke(
            (cx, ag.cy),
            ag.inner_r,
            ARC_START_ANG,
            ARC_END_ANG,
            1.8,
            Rgba::rgb(tc.warning),
        );
        let ch_playing = frame.tel.status == SignalStatus::Playing && !frame.tel.muted;
        let hub_col = if ch_playing && frame.levels.clipping[ch] {
            Rgba::rgb(tc.error)
        } else if ch_playing && frame.levels.rms[ch] > 0.012 {
            Rgba::rgb(tc.focus)
        } else if frame.tel.muted {
            Rgba::with_alpha(tc.warning, 140)
        } else {
            Rgba::with_alpha(tc.focus, 90)
        };
        draw_text_4x5_centered(
            emit,
            lbl,
            cx.round() as i32,
            (ag.cy - ag.inner_r * 0.45).round() as i32,
            hub_col,
            2 * ag.u,
        );
    }

    let playing = frame.tel.status == SignalStatus::Playing;
    let paused = frame.tel.status == SignalStatus::Paused;
    let (hdr_txt, hdr_col) = if frame.tel.frozen {
        ("FROZEN", Rgba::rgb(tc.warning))
    } else if paused {
        ("PAUSED", Rgba::rgb(tc.warning))
    } else if frame.tel.muted && playing {
        ("MUTED", Rgba::rgb(tc.warning))
    } else if !playing {
        ("STOP", Rgba::with_alpha(tc.muted, 140))
    } else if frame.bal.corr >= 0.985 {
        ("MONO", Rgba::rgb(tc.focus))
    } else {
        ("STEREO", Rgba::rgb(tc.playing))
    };
    draw_text_4x5_centered(emit, hdr_txt, ag.mid_x, ag.iy + 6 * ag.u, hdr_col, ag.u);
    let act = (((1.0 - frame.bal.corr) * 0.5) * (PHASE_SEGS - 1) as f32)
        .round()
        .clamp(0.0, (PHASE_SEGS - 1) as f32) as i32;
    let py0 = ag.p_top + (act as f32 * (ag.p_sh + (PHASE_GAP * ag.u) as f32)).round() as i32;
    let col = if act > 8 { tc.error } else { tc.focus };
    emit.fill_rounded_rect(
        ag.mid_x - 7 * ag.u,
        py0,
        ag.mid_x + 8 * ag.u,
        py0 + ag.p_sh.round() as i32,
        ag.u,
        Rgba::rgb(col),
    );
    draw_text_4x5_centered(
        emit,
        &format_vfd_mmss(frame.tel.playback_secs),
        ag.mid_x,
        ag.iy + ag.ih - 6 * ag.u,
        Rgba::rgb(tc.text),
        ag.u,
    );
}
