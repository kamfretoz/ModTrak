use std::borrow::Cow;

use crate::ui::{
    palette::ThemeColors,
    pixel_canvas::{LineCap, LineJoin, PathBuilder, PixelCanvas, Rgba},
    player::SignalStatus,
};

use super::{
    VfdFrame, band_center_hz, format_hz_label, format_vfd_mmss, ghost_rgba,
    primitives::{
        GlassRect, draw_reel, draw_seg7_str, draw_text_4x5, draw_text_4x5_centered,
        draw_text_4x5_right, seg7_str_width, text_4x5_width,
    },
    resample_band,
};

const CONSOLE_MARKS: [(f32, &str); 13] = [
    (-40.0, "-∞"),
    (-20.0, "-20"),
    (-15.0, "-15"),
    (-10.0, "-10"),
    (-7.0, "-7"),
    (-5.0, "-5"),
    (-3.0, "-3"),
    (-1.0, "-1"),
    (0.0, "0"),
    (1.0, "+1"),
    (3.0, "+3"),
    (5.0, "+5"),
    (6.0, "+6"),
];

const EQ_BANDS: usize = 20;
const EQ_SLICES: usize = 16;

struct ConsoleGeom {
    u: i32,
    ix: i32,
    iy: i32,
    iw: i32,
    mid_y: i32,
    bot_y: i32,
    bot_h: i32,
    clk_w: i32,
    clk_h: i32,
    meter_x: i32,
    pills_x: i32,
    pills_w: i32,
    pill_w: f32,
    pill_gap: f32,
    pill_h: i32,
    l_row_y: i32,
    scale_y: i32,
    r_row_y: i32,
    zero_x: i32,
    eq_w: i32,
    eq_h: i32,
    dom_x: i32,
    dom_w: i32,
}

impl ConsoleGeom {
    fn compute(g: GlassRect, compact: bool) -> Self {
        let u = g.ui_scale();
        let px = ((g.w as f32 * 0.032).round() as i32).max(12 * u);
        let py = ((g.h as f32 * 0.042).round() as i32).max(8 * u);
        let ix = g.x + px;
        let iy = g.y + py;
        let iw = (g.w - px * 2).max(120);
        let ih = (g.h - py * 2).max(60);
        let top_h = (ih as f32 * if compact { 0.34 } else { 0.22 }).round() as i32;
        let mid_h = (ih as f32 * if compact { 0.62 } else { 0.41 }).round() as i32;
        let mid_y = iy + top_h + 4 * u;
        let bot_y = mid_y + mid_h + 5 * u;
        let bot_h = (iy + ih - bot_y).max(0);

        let clk_h = (top_h - 16 * u).clamp(16 * u, 30 * u);
        let clk_w = ((clk_h as f32) * 0.54).round() as i32;

        let meter_x =
            ix + ((iw as f32 * 0.19).round() as i32).max(seg7_str_width("88:88", clk_w) + 18 * u);
        let meter_w = (ix + iw - meter_x).max(80);
        let gutter = text_4x5_width("DB", u) + 12 * u;
        let pills_x = meter_x + gutter;
        let pills_w = (meter_w - gutter).max(52);
        let pill_count = CONSOLE_MARKS.len() as f32;
        let pill_gap = (pills_w as f32 * 0.006).max(2.0 * u as f32);
        let pill_w = ((pills_w as f32 - pill_gap * (pill_count - 1.0)) / pill_count).max(2.0);
        let pill_h = ((top_h as f32 * 0.14).round() as i32).clamp(5 * u, 9 * u);
        let l_row_y = iy + 15 * u;
        let scale_y = l_row_y + pill_h + 5 * u;
        let r_row_y = scale_y + 7 * u;
        let zero_idx = CONSOLE_MARKS
            .iter()
            .position(|&(db, _)| db >= 0.0)
            .unwrap_or(0) as f32;
        let zero_x = pills_x + (zero_idx * (pill_w + pill_gap)).round() as i32;

        let dom_w = ((iw as f32 * 0.17).round() as i32).max(108 * u);
        let eq_w = (iw - dom_w - 14 * u).max(60);
        let eq_h = (mid_h - 13 * u).max(24);
        let dom_x = ix + eq_w + 14 * u;

        Self {
            u,
            ix,
            iy,
            iw,
            mid_y,
            bot_y,
            bot_h,
            clk_w,
            clk_h,
            meter_x,
            pills_x,
            pills_w,
            pill_w,
            pill_gap,
            pill_h,
            l_row_y,
            scale_y,
            r_row_y,
            zero_x,
            eq_w,
            eq_h,
            dom_x,
            dom_w,
        }
    }

    fn eq_metrics(&self) -> (i32, f32, f32, f32) {
        let b_gap = ((self.eq_w as f32 * 0.008).round() as i32).max(2 * self.u);
        let b_w = ((self.eq_w - b_gap * (EQ_BANDS as i32 - 1)) as f32 / EQ_BANDS as f32).max(2.0);
        let s_gap = 1.5_f32 * self.u as f32;
        let s_h =
            ((self.eq_h as f32 - s_gap * (EQ_SLICES as f32 - 1.0)) / EQ_SLICES as f32).max(1.0);
        (b_gap, b_w, s_gap, s_h)
    }

    fn dom_digit_box(&self) -> (i32, i32, i32, i32) {
        let d_h = ((self.eq_h as f32 * 0.28).round() as i32).clamp(15 * self.u, 26 * self.u);
        let d_w = ((d_h as f32) * 0.52).round() as i32;
        let unit_w =
            3 * self.u + text_4x5_width("K", self.u) + 2 * self.u + text_4x5_width("HZ", self.u);
        let total_w = seg7_str_width("8888", d_w) + unit_w;
        let d_x = self.dom_x + ((self.dom_w - total_w).max(0)) / 2;
        let d_y = self.mid_y + (self.eq_h as f32 * 0.12).round() as i32;
        (d_x, d_w, d_h, d_y)
    }

    fn bottom_columns(&self) -> (i32, i32, i32, i32, i32) {
        let left_w = ((self.iw as f32) * 0.27).round() as i32;
        let center_w = ((self.iw as f32) * 0.41).round() as i32;
        let right_w = (self.iw - left_w - center_w - 16).max(60);
        let center_x = self.ix + left_w + 8;
        let right_x = center_x + center_w + 8;
        (left_w, center_x, center_w, right_x, right_w)
    }
}

struct SchematicGeom {
    u: i32,
    xf: f32,
    wf: f32,
    box_h: f32,
    skew: f32,
    row_gap: f32,
    row1_y: f32,
    row2_y: f32,
    eng_x: f32,
    eng_w: f32,
    eq_x: f32,
    eq_w: f32,
    fx_x: f32,
    fx_w: f32,
    vol_x: f32,
    vol_w: f32,
    norm_x: f32,
    norm_w: f32,
    bus_y: f32,
    spk_mid: f32,
    tri_h: f32,
    amp_l: f32,
    amp_r: f32,
    amp_lbl_x: f32,
    split_x: f32,
    y_knee_x: f32,
    top_sy: f32,
    bot_sy: f32,
    cone_l: f32,
    cone_mid: f32,
    cone_r: f32,
    cone_hh: f32,
    mag_hh: f32,
    out_lbl_x: f32,
}

impl SchematicGeom {
    fn compute(x: i32, y: i32, w: i32, h: i32, u: i32) -> Self {
        let xf = x as f32;
        let yf = y as f32;
        let wf = w as f32;
        let hf = h as f32;

        let box_h = (hf * 0.21).max(11.0);
        let skew = box_h * 0.36;
        let slant = skew / box_h.max(1.0);
        let row_gap = (hf * 0.09).max(5.0);
        let row1_y = yf + 1.0;
        let row2_y = row1_y + box_h + row_gap;

        // Align Row 1 and Row 2 along a shared italicized VFD grid.
        let row_shift = ((row2_y - row1_y) * slant).min(wf * 0.12);
        let right_margin = wf * 0.015;
        let usable_w = (wf - row_shift - skew - right_margin).max(wf * 0.55);

        // Row 1 (L -> R): ENGINE -> EQ -> FX
        let r1_x0 = xf + row_shift;
        let r1_gap = (usable_w * 0.048).max(7.0);
        let eng_w = usable_w * 0.42;
        let eq_w = usable_w * 0.23;
        let fx_w = (usable_w - eng_w - eq_w - r1_gap * 2.0).max(usable_w * 0.20);
        let eng_x = r1_x0;
        let eq_x = eng_x + eng_w + r1_gap;
        let fx_x = eq_x + eq_w + r1_gap;

        // Row 2 (R -> L): NORM -> VOL
        let r2_gap = (usable_w * 0.12).max(12.0);
        let vol_w = usable_w * 0.44;
        let norm_w = (usable_w - vol_w - r2_gap).max(usable_w * 0.32);
        let vol_x = xf;
        let norm_x = vol_x + vol_w + r2_gap;

        // Bottom OG VFD bus -> op-amp triangle -> twin L/R speaker cones.
        let bus_y = row2_y + box_h + (hf * 0.09).max(5.0);
        let spk_y = bus_y + (hf * 0.05).max(3.0);
        let spk_h = (yf + hf - spk_y).max(18.0);
        let spk_mid = spk_y + spk_h * 0.5;

        let tri_h = (spk_h * 0.84).min(wf * 0.16).max(14.0);
        let tri_w = tri_h * 1.18;
        let amp_cx = xf + wf * 0.53;
        let amp_l = amp_cx - tri_w * 0.5;
        let amp_r = amp_cx + tri_w * 0.5;
        let amp_lbl_x = amp_l + tri_w * 0.62;

        let cone_h = (tri_h * 0.44).max(7.0);
        let cone_hh = cone_h * 0.54;
        let mag_hh = cone_h * 0.26;
        let flare_w = cone_h * 0.55;
        let mag_w = cone_h * 0.30;
        let cone_l = xf + 2.0;
        let cone_mid = cone_l + flare_w;
        let cone_r = cone_mid + mag_w;

        let top_sy = spk_mid - tri_h * 0.34;
        let bot_sy = spk_mid + tri_h * 0.34;
        let split_x = (amp_l - tri_w * 0.42).max(cone_r + tri_h * 0.9);
        let y_knee_x = (split_x - (spk_mid - top_sy) * 0.72).max(cone_r + 8.0);
        let out_lbl_x = (cone_r + 10.0 * u as f32 + y_knee_x) * 0.5;

        Self {
            u,
            xf,
            wf,
            box_h,
            skew,
            row_gap,
            row1_y,
            row2_y,
            eng_x,
            eng_w,
            eq_x,
            eq_w,
            fx_x,
            fx_w,
            vol_x,
            vol_w,
            norm_x,
            norm_w,
            bus_y,
            spk_mid,
            tri_h,
            amp_l,
            amp_r,
            amp_lbl_x,
            split_x,
            y_knee_x,
            top_sy,
            bot_sy,
            cone_l,
            cone_mid,
            cone_r,
            cone_hh,
            mag_hh,
            out_lbl_x,
        }
    }

    fn slant(&self) -> f32 {
        self.skew / self.box_h.max(1.0)
    }

    fn draw_node(
        &self,
        canvas: &mut PixelCanvas,
        rect: (f32, f32, f32),
        label: &str,
        on: bool,
        col: [u8; 3],
    ) {
        let (nx, ny, nw) = rect;
        if on {
            draw_parallelogram(canvas, nx, ny, nw, self.box_h, self.skew, Rgba::rgb(col));
        }
        let text_col = if on {
            Rgba::rgb(col)
        } else {
            Rgba::with_alpha(col, 82)
        };
        let slant = self.slant();
        let cx = (nx + nw * 0.5 + self.skew * 0.5).round() as i32;
        for sc in (1..=self.u.max(1)).rev() {
            let avail = (nw - slant * (5.0 * sc as f32) - 4.0 * sc as f32).max(4.0);
            if text_4x5_width(label, sc) as f32 <= avail {
                let cy = (ny + (self.box_h - 5.0 * sc as f32) * 0.5).round() as i32;
                draw_text_4x5_centered(canvas, label, cx, cy, text_col, sc);
                return;
            }
        }
        // Narrow fallback at scale 1: prefer stripping parenthetical suffixes before truncating.
        let base = label.split(" (").next().unwrap_or(label).trim();
        let avail = (nw - slant * 5.0 - 4.0).max(4.0);
        let shown: Cow<'_, str> = if text_4x5_width(base, 1) as f32 <= avail {
            Cow::Borrowed(base)
        } else {
            let max_chars = ((avail + 1.0) / 5.0).floor().max(1.0) as usize;
            Cow::Owned(base.chars().take(max_chars).collect())
        };
        let cy = (ny + (self.box_h - 5.0) * 0.5).round() as i32;
        draw_text_4x5_centered(canvas, &shown, cx, cy, text_col, 1);
    }
}

pub(super) fn draw_static(
    canvas: &mut PixelCanvas,
    g: GlassRect,
    tc: &ThemeColors,
    sample_rate: u32,
    compact: bool,
) {
    let cg = ConsoleGeom::compute(g, compact);
    draw_top_static(canvas, &cg, tc);
    draw_eq_static(canvas, &cg, tc, sample_rate);
    if !compact && cg.bot_h >= 54 {
        draw_bottom_static(canvas, &cg, tc);
    }
}

pub(super) fn draw_lit(
    emit: &mut PixelCanvas,
    g: GlassRect,
    tc: &ThemeColors,
    frame: &VfdFrame<'_>,
    clock_hm: (u32, u32),
    compact: bool,
) {
    let cg = ConsoleGeom::compute(g, compact);
    draw_top_lit(emit, &cg, tc, frame, clock_hm);
    draw_eq_lit(emit, &cg, tc, frame);
    if !compact && cg.bot_h >= 54 {
        draw_bottom_lit(emit, &cg, tc, frame);
    }
}

fn draw_top_static(canvas: &mut PixelCanvas, cg: &ConsoleGeom, tc: &ThemeColors) {
    let u = cg.u;
    let text_ghost = ghost_rgba(tc.text, 22);
    let err_ghost = ghost_rgba(tc.error, 26);

    draw_seg7_str(
        canvas,
        "88:88",
        cg.ix,
        cg.iy + 7 * u,
        cg.clk_w,
        cg.clk_h,
        text_ghost,
    );
    draw_text_4x5(
        canvas,
        "PEAK LEVEL METER",
        cg.pills_x,
        cg.iy + u,
        Rgba::with_alpha(tc.text, 210),
        u,
    );
    draw_text_4x5_right(
        canvas,
        "0 VU",
        cg.zero_x - 4 * u,
        cg.iy + u,
        Rgba::with_alpha(tc.text, 210),
        u,
    );

    let red_span = (cg.pills_x + cg.pills_w - cg.zero_x).max(30 * u);
    let lmh_w = (red_span - 8 * u) / 3;
    for (i, lbl) in ["LOW", "MID", "HIGH"].iter().enumerate() {
        let lx = cg.zero_x + i as i32 * (lmh_w + 4 * u);
        draw_text_4x5_centered(canvas, lbl, lx + lmh_w / 2, cg.iy, err_ghost, u);
        canvas.fill_rect(lx, cg.iy + 7 * u, lx + lmh_w, cg.iy + 9 * u, err_ghost);
    }

    draw_text_4x5(
        canvas,
        "L",
        cg.meter_x + 4 * u,
        cg.l_row_y + (cg.pill_h - 5 * u) / 2,
        Rgba::with_alpha(tc.text, 220),
        u,
    );
    draw_text_4x5(
        canvas,
        "DB",
        cg.meter_x + u,
        cg.scale_y - 2 * u,
        Rgba::with_alpha(tc.muted, 200),
        u,
    );
    draw_text_4x5(
        canvas,
        "R",
        cg.meter_x + 4 * u,
        cg.r_row_y + (cg.pill_h - 5 * u) / 2,
        Rgba::with_alpha(tc.text, 220),
        u,
    );

    for (i, &(thresh, lbl)) in CONSOLE_MARKS.iter().enumerate() {
        let sx = cg.pills_x + (i as f32 * (cg.pill_w + cg.pill_gap)).round() as i32;
        let ex = sx + cg.pill_w.round() as i32;
        let col = if thresh >= 0.0 { tc.error } else { tc.text };
        let gh = ghost_rgba(col, 28);
        canvas.fill_rounded_rect(sx, cg.l_row_y, ex, cg.l_row_y + cg.pill_h, u, gh);
        canvas.fill_rounded_rect(sx, cg.r_row_y, ex, cg.r_row_y + cg.pill_h, u, gh);
        draw_text_4x5_centered(
            canvas,
            lbl,
            (sx + ex) / 2,
            cg.scale_y - 2 * u,
            Rgba::with_alpha(col, 200),
            u,
        );
    }
    let sm_y = cg.r_row_y + cg.pill_h + 5 * u;
    draw_text_4x5(
        canvas,
        "STEREO",
        cg.zero_x + 4 * u,
        sm_y,
        ghost_rgba(tc.text, 45),
        u,
    );
    draw_text_4x5_right(
        canvas,
        "MONO",
        cg.pills_x + cg.pills_w,
        sm_y,
        ghost_rgba(tc.muted, 50),
        u,
    );
}

fn draw_eq_static(canvas: &mut PixelCanvas, cg: &ConsoleGeom, tc: &ThemeColors, sample_rate: u32) {
    let u = cg.u;
    let warn_ghost = ghost_rgba(tc.warning, 22);
    let err_ghost = ghost_rgba(tc.error, 34);
    let (b_gap, b_w, s_gap, s_h) = cg.eq_metrics();
    canvas.fill_rect(
        cg.ix - 4 * u,
        cg.mid_y + cg.eq_h / 2 - u,
        cg.ix - 2 * u,
        cg.mid_y + cg.eq_h / 2 + u,
        err_ghost,
    );
    canvas.fill_rect(
        cg.ix + cg.eq_w + 2 * u,
        cg.mid_y + cg.eq_h / 2 - u,
        cg.ix + cg.eq_w + 4 * u,
        cg.mid_y + cg.eq_h / 2 + u,
        err_ghost,
    );
    for b in 0..EQ_BANDS {
        let bx = cg.ix + (b as f32 * (b_w + b_gap as f32)).round() as i32;
        let bex = bx + b_w.round() as i32;
        for s in 0..EQ_SLICES {
            let sy = cg.mid_y + ((EQ_SLICES - 1 - s) as f32 * (s_h + s_gap)).round() as i32;
            let sey = (sy + s_h.round() as i32).max(sy + 1);
            canvas.fill_rect(bx, sy, bex, sey, warn_ghost);
        }
    }
    for bi in [0usize, 3, 6, 9, 12, 15, 19] {
        let lbl = format_hz_label(band_center_hz(bi, EQ_BANDS, sample_rate));
        let cx = cg.ix + (bi as f32 * (b_w + b_gap as f32) + b_w * 0.5).round() as i32;
        draw_text_4x5_centered(
            canvas,
            &lbl,
            cx,
            cg.mid_y + cg.eq_h + 3 * u,
            Rgba::with_alpha(tc.warning, 195),
            u,
        );
    }

    let (d_x, d_w, d_h, d_y) = cg.dom_digit_box();
    let dom_cx = cg.dom_x + cg.dom_w / 2;
    draw_seg7_str(canvas, "8888", d_x, d_y, d_w, d_h, warn_ghost);
    let unit_x = d_x + seg7_str_width("8888", d_w) + 3 * u;
    draw_text_4x5(canvas, "K", unit_x, d_y + d_h - 6 * u, warn_ghost, u);
    draw_text_4x5(
        canvas,
        "HZ",
        unit_x + text_4x5_width("K", u) + 2 * u,
        d_y + d_h - 6 * u,
        ghost_rgba(tc.warning, 50),
        u,
    );
    draw_text_4x5_centered(
        canvas,
        "DOMINANT BAND",
        dom_cx,
        d_y + d_h + 7 * u,
        ghost_rgba(tc.warning, 50),
        u,
    );

    // Compact Stereo Phase / Correlation meter under Dominant Band
    let phase_y = d_y + d_h + 22 * u;
    if phase_y + 18 * u <= cg.mid_y + cg.eq_h {
        let bar_w = (cg.dom_w - 8 * u).max(44 * u);
        let bar_x = dom_cx - bar_w / 2;
        draw_text_4x5_centered(
            canvas,
            "PHASE",
            dom_cx,
            phase_y,
            ghost_rgba(tc.focus, 58),
            u,
        );
        let steps = 11i32;
        let sw = ((bar_w - (steps - 1) * 2 * u) as f32 / steps as f32).max(2.0);
        let py0 = phase_y + 8 * u;
        for i in 0..steps {
            let sx = bar_x + (i as f32 * (sw + 2.0 * u as f32)).round() as i32;
            let ex = sx + sw.round() as i32;
            let col = if i < 4 { tc.error } else { tc.focus };
            let a = if i == 5 { 70 } else { 26 };
            canvas.fill_rect(sx, py0, ex, py0 + 5 * u, ghost_rgba(col, a));
        }
        draw_text_4x5(
            canvas,
            "-1",
            bar_x,
            py0 + 7 * u,
            ghost_rgba(tc.muted, 130),
            u,
        );
        draw_text_4x5_right(
            canvas,
            "+1",
            bar_x + bar_w,
            py0 + 7 * u,
            ghost_rgba(tc.muted, 130),
            u,
        );
    }
}

fn draw_bottom_static(canvas: &mut PixelCanvas, cg: &ConsoleGeom, tc: &ThemeColors) {
    let u = cg.u;
    let focus_ghost = ghost_rgba(tc.focus, 36);
    let play_ghost = ghost_rgba(tc.playing, 26);

    canvas.draw_hline(
        cg.ix,
        cg.ix + cg.iw - 1,
        cg.bot_y - 3 * u,
        ghost_rgba(tc.divider, 45),
    );
    let (left_w, center_x, center_w, right_x, right_w) = cg.bottom_columns();

    let bal_lbl_ghost = ghost_rgba(tc.focus, 52);
    draw_text_4x5(canvas, "L", cg.ix, cg.bot_y + u, bal_lbl_ghost, u);
    draw_text_4x5_centered(
        canvas,
        "BALANCE",
        cg.ix + left_w / 2,
        cg.bot_y + u,
        bal_lbl_ghost,
        u,
    );
    draw_text_4x5_right(canvas, "R", cg.ix + left_w, cg.bot_y + u, bal_lbl_ghost, u);
    let bal_y = cg.bot_y + 12 * u;
    for i in 0..13 {
        let dx = cg.ix + 6 * u + (i * (left_w - 12 * u)) / 12;
        let alpha = if i == 6 { 85 } else { 42 };
        canvas.fill_rect(
            dx - u,
            bal_y - u,
            dx + 2 * u,
            bal_y + 2 * u,
            ghost_rgba(tc.focus, alpha),
        );
    }

    let fan_y = cg.bot_y + 27 * u;
    let fan_h = (cg.bot_h - 30 * u).max(20);
    let fan_w = (left_w - 10 * u) / 2;
    draw_shelf_fan_ghosts(canvas, (cg.ix, fan_y, fan_w, fan_h), false, focus_ghost);
    draw_shelf_fan_ghosts(
        canvas,
        (cg.ix + left_w - fan_w, fan_y, fan_w, fan_h),
        true,
        focus_ghost,
    );

    let sg = SchematicGeom::compute(center_x + 2, cg.bot_y + 1, center_w - 4, cg.bot_h - 2, u);
    draw_schematic_geometry(canvas, &sg, focus_ghost);

    // Right: cassette ghosts + order 88 + PLAY TIME 88:88
    let reel_r = ((cg.bot_h as f32 * 0.16).round() as i32).clamp(7 * u, 13 * u);
    let reel_y = cg.bot_y + reel_r + 4 * u;
    let r1x = right_x + reel_r + 2 * u;
    let r2x = r1x + (reel_r as f32 * 2.55).round() as i32;
    draw_reel(
        canvas,
        r1x as f32,
        reel_y as f32,
        reel_r as f32,
        0.0,
        play_ghost,
    );
    draw_reel(
        canvas,
        r2x as f32,
        reel_y as f32,
        reel_r as f32,
        0.0,
        play_ghost,
    );
    canvas.draw_hline(r1x, r2x, reel_y + reel_r, play_ghost);

    let ord_h = (reel_r * 2).clamp(14 * u, 22 * u);
    let ord_w = ((ord_h as f32) * 0.52).round() as i32;
    let ord_x = right_x + right_w - seg7_str_width("88", ord_w);
    draw_seg7_str(
        canvas,
        "88",
        ord_x,
        reel_y - ord_h / 2,
        ord_w,
        ord_h,
        play_ghost,
    );
    draw_text_4x5_right(
        canvas,
        "ORD",
        ord_x - 4 * u,
        reel_y - 2 * u,
        ghost_rgba(tc.muted, 48),
        u,
    );

    let pt_h = ((cg.bot_h as f32 * 0.32).round() as i32).clamp(15 * u, 24 * u);
    let pt_w = ((pt_h as f32) * 0.52).round() as i32;
    let pt_total = seg7_str_width("88:88", pt_w);
    let pt_x = right_x + right_w - pt_total;
    let pt_y = cg.bot_y + cg.bot_h - pt_h - 2 * u;

    // Classic VFD annunciator bank ghosts in the middle of the bottom-right deck
    draw_annunciator_bank(
        canvas,
        (
            right_x,
            reel_y + reel_r + 6 * u,
            right_w,
            pt_y - (reel_y + reel_r + 8 * u),
        ),
        u,
        tc,
        None,
    );

    draw_text_4x5_right(
        canvas,
        "PLAY TIME",
        pt_x - 5 * u,
        pt_y + (pt_h - 5 * u) / 2,
        ghost_rgba(tc.playing, 48),
        u,
    );
    draw_seg7_str(canvas, "88:88", pt_x, pt_y, pt_w, pt_h, play_ghost);
}

fn draw_top_lit(
    emit: &mut PixelCanvas,
    cg: &ConsoleGeom,
    tc: &ThemeColors,
    frame: &VfdFrame<'_>,
    clock_hm: (u32, u32),
) {
    let u = cg.u;
    let playing = frame.tel.status == SignalStatus::Playing;
    let paused = frame.tel.status == SignalStatus::Paused;
    let clipping = frame.bal.clip_hold_secs > 0.0;

    let clk_str = format!("{:02}:{:02}", clock_hm.0, clock_hm.1);
    draw_seg7_str(
        emit,
        &clk_str,
        cg.ix,
        cg.iy + 7 * u,
        cg.clk_w,
        cg.clk_h,
        Rgba::rgb(tc.text),
    );
    draw_text_4x5(
        emit,
        "CLOCK",
        cg.ix + u,
        cg.iy + 10 * u + cg.clk_h,
        Rgba::with_alpha(tc.text, 220),
        u,
    );
    let hold_active = playing && (frame.bal.peak_db[0] > -39.0 || frame.bal.peak_db[1] > -39.0);
    let (state_txt, state_rgba) = if frame.tel.frozen {
        ("FREEZE", Rgba::rgb(tc.warning))
    } else if paused {
        ("PAUSE", Rgba::rgb(tc.warning))
    } else if clipping {
        ("CLIP", Rgba::rgb(tc.error))
    } else if frame.tel.muted && playing {
        ("MUTE", Rgba::rgb(tc.warning))
    } else if hold_active {
        ("HOLD", Rgba::rgb(tc.text))
    } else {
        ("STOP", Rgba::with_alpha(tc.muted, 130))
    };
    draw_text_4x5_right(
        emit,
        state_txt,
        cg.ix + seg7_str_width("88:88", cg.clk_w),
        cg.iy + 10 * u + cg.clk_h,
        state_rgba,
        u,
    );

    // LOW/MID/HIGH live 3-band spectral energy strips (proportional fill + dynamic peak glow)
    let mut low_sum = 0.0_f32;
    let mut mid_sum = 0.0_f32;
    let mut high_sum = 0.0_f32;
    for i in 0..EQ_BANDS {
        let norm = ((resample_band(frame.bands, i, EQ_BANDS) + 70.0) / 70.0).clamp(0.0, 1.0);
        if i < 6 {
            low_sum += norm;
        } else if i < 14 {
            mid_sum += norm;
        } else {
            high_sum += norm;
        }
    }
    let energies = [low_sum / 6.0, mid_sum / 8.0, high_sum / 6.0];
    let red_span = (cg.pills_x + cg.pills_w - cg.zero_x).max(30 * u);
    let lmh_w = (red_span - 8 * u) / 3;
    for (i, lbl) in ["LOW", "MID", "HIGH"].iter().enumerate() {
        let e = if playing { energies[i] } else { 0.0 };
        let frac = ((e - 0.28) / 0.54).clamp(0.0, 1.0);
        if frac > 0.04 {
            let lx = cg.zero_x + i as i32 * (lmh_w + 4 * u);
            let lbl_alpha = if e > 0.56 {
                255
            } else {
                (70.0 + frac * 165.0).round() as u8
            };
            draw_text_4x5_centered(
                emit,
                lbl,
                lx + lmh_w / 2,
                cg.iy,
                Rgba::with_alpha(tc.error, lbl_alpha),
                u,
            );
            let fill_w = (lmh_w as f32 * frac).round().max(2.0) as i32;
            emit.fill_rect(
                lx,
                cg.iy + 7 * u,
                lx + fill_w,
                cg.iy + 9 * u,
                Rgba::rgb(tc.error),
            );
        }
    }

    // 13-pill L & R Peak Level Meter
    for (i, &(thresh, _)) in CONSOLE_MARKS.iter().enumerate() {
        let sx = cg.pills_x + (i as f32 * (cg.pill_w + cg.pill_gap)).round() as i32;
        let ex = sx + cg.pill_w.round() as i32;
        let col = if thresh >= 0.0 { tc.error } else { tc.text };
        let next_t = CONSOLE_MARKS.get(i + 1).map_or(f32::INFINITY, |m| m.0);
        for (ch, row_y) in [(0, cg.l_row_y), (1, cg.r_row_y)] {
            let on = frame.bal.vu_db[ch] >= thresh;
            let pk = frame.bal.peak_db[ch] >= thresh && frame.bal.peak_db[ch] < next_t;
            if on || pk {
                let a = if on { 255 } else { 185 };
                emit.fill_rounded_rect(
                    sx,
                    row_y,
                    ex,
                    row_y + cg.pill_h,
                    u,
                    Rgba::with_alpha(col, a),
                );
            }
        }
    }

    let sm_y = cg.r_row_y + cg.pill_h + 5 * u;
    if playing && frame.bal.corr >= 0.985 {
        draw_text_4x5_right(
            emit,
            "MONO",
            cg.pills_x + cg.pills_w,
            sm_y,
            Rgba::rgb(tc.text),
            u,
        );
    } else if playing {
        draw_text_4x5(
            emit,
            "STEREO",
            cg.zero_x + 4 * u,
            sm_y,
            Rgba::rgb(tc.text),
            u,
        );
    }
}

fn draw_eq_lit(emit: &mut PixelCanvas, cg: &ConsoleGeom, tc: &ThemeColors, frame: &VfdFrame<'_>) {
    let u = cg.u;
    let playing = frame.tel.status == SignalStatus::Playing;
    let (b_gap, b_w, s_gap, s_h) = cg.eq_metrics();

    if playing {
        emit.fill_rect(
            cg.ix - 4 * u,
            cg.mid_y + cg.eq_h / 2 - u,
            cg.ix - 2 * u,
            cg.mid_y + cg.eq_h / 2 + u,
            Rgba::rgb(tc.error),
        );
        emit.fill_rect(
            cg.ix + cg.eq_w + 2 * u,
            cg.mid_y + cg.eq_h / 2 - u,
            cg.ix + cg.eq_w + 4 * u,
            cg.mid_y + cg.eq_h / 2 + u,
            Rgba::rgb(tc.error),
        );
    }

    for b in 0..EQ_BANDS {
        let bx = cg.ix + (b as f32 * (b_w + b_gap as f32)).round() as i32;
        let bex = bx + b_w.round() as i32;
        let db = if playing {
            resample_band(frame.bands, b, EQ_BANDS)
        } else {
            -80.0
        };
        let pk = if playing {
            resample_band(frame.peaks, b, EQ_BANDS)
        } else {
            -80.0
        };
        let lit_n = (((db + 70.0) / 70.0).clamp(0.0, 1.0) * EQ_SLICES as f32).round() as usize;
        let pk_idx = (pk > -68.0).then(|| {
            ((((pk + 70.0) / 70.0).clamp(0.0, 1.0) * EQ_SLICES as f32).floor() as usize)
                .min(EQ_SLICES - 1)
        });
        for s in 0..EQ_SLICES {
            if s < lit_n || pk_idx == Some(s) {
                let sy = cg.mid_y + ((EQ_SLICES - 1 - s) as f32 * (s_h + s_gap)).round() as i32;
                let sey = (sy + s_h.round() as i32).max(sy + 1);
                emit.fill_rect(bx, sy, bex, sey, Rgba::rgb(tc.warning));
            }
        }
    }

    let (d_x, d_w, d_h, d_y) = cg.dom_digit_box();
    let dom_cx = cg.dom_x + cg.dom_w / 2;
    if playing {
        let is_k = frame.bal.dom_hz >= 1_000;
        let dom_str = if is_k {
            format!("{:>4.1}", frame.bal.dom_hz as f32 / 1000.0)
        } else {
            format!("{:>4}", frame.bal.dom_hz)
        };
        draw_seg7_str(emit, &dom_str, d_x, d_y, d_w, d_h, Rgba::rgb(tc.warning));
        let unit_x = d_x + seg7_str_width("8888", d_w) + 3 * u;
        if is_k {
            draw_text_4x5(
                emit,
                "K",
                unit_x,
                d_y + d_h - 6 * u,
                Rgba::rgb(tc.warning),
                u,
            );
        }
        draw_text_4x5(
            emit,
            "HZ",
            unit_x + text_4x5_width("K", u) + 2 * u,
            d_y + d_h - 6 * u,
            Rgba::with_alpha(tc.warning, 225),
            u,
        );
        draw_text_4x5_centered(
            emit,
            "DOMINANT BAND",
            dom_cx,
            d_y + d_h + 7 * u,
            Rgba::with_alpha(tc.warning, 210),
            u,
        );
    }

    // Live Stereo Phase / Correlation pip + sample rate under Dominant Band
    let phase_y = d_y + d_h + 22 * u;
    if phase_y + 18 * u <= cg.mid_y + cg.eq_h {
        let bar_w = (cg.dom_w - 8 * u).max(44 * u);
        let bar_x = dom_cx - bar_w / 2;
        let py0 = phase_y + 8 * u;
        if playing {
            let steps = 11i32;
            let sw = ((bar_w - (steps - 1) * 2 * u) as f32 / steps as f32).max(2.0);
            let act = (((frame.bal.corr + 1.0) * 0.5) * (steps - 1) as f32)
                .round()
                .clamp(0.0, (steps - 1) as f32) as i32;
            let sx = bar_x + (act as f32 * (sw + 2.0 * u as f32)).round() as i32;
            let ex = sx + sw.round() as i32;
            let ccol = if frame.bal.corr < -0.1 {
                tc.error
            } else {
                tc.focus
            };
            draw_text_4x5_centered(
                emit,
                "PHASE",
                dom_cx,
                phase_y,
                Rgba::with_alpha(ccol, 215),
                u,
            );
            emit.fill_rect(sx, py0 - u, ex + 1, py0 + 6 * u, Rgba::rgb(ccol));
            draw_text_4x5_centered(
                emit,
                &format!("{:+.2}", frame.bal.corr),
                dom_cx,
                py0 + 7 * u,
                Rgba::with_alpha(ccol, 220),
                u,
            );
        }
        let sr_y = py0 + 16 * u;
        if frame.tel.sample_rate > 0 && sr_y + 5 * u <= cg.mid_y + cg.eq_h {
            let sr = format!("{:.1} KHZ", frame.tel.sample_rate as f32 / 1000.0);
            draw_text_4x5_centered(
                emit,
                &sr,
                dom_cx,
                sr_y,
                Rgba::with_alpha(tc.muted, if playing { 205 } else { 90 }),
                u,
            );
        }
    }
}

fn draw_bottom_lit(
    emit: &mut PixelCanvas,
    cg: &ConsoleGeom,
    tc: &ThemeColors,
    frame: &VfdFrame<'_>,
) {
    let u = cg.u;
    let tel = frame.tel;
    let playing = tel.status == SignalStatus::Playing;
    let paused = tel.status == SignalStatus::Paused;
    let clipping = frame.bal.clip_hold_secs > 0.0;
    let (left_w, center_x, center_w, right_x, right_w) = cg.bottom_columns();

    // BALANCE live header + active position dot
    if playing || paused {
        let l_col = if playing && frame.bal.balance < -0.06 {
            Rgba::rgb(tc.playing)
        } else {
            Rgba::with_alpha(tc.focus, 200)
        };
        let r_col = if playing && frame.bal.balance > 0.06 {
            Rgba::rgb(tc.playing)
        } else {
            Rgba::with_alpha(tc.focus, 200)
        };
        draw_text_4x5(emit, "L", cg.ix, cg.bot_y + u, l_col, u);
        draw_text_4x5_centered(
            emit,
            "BALANCE",
            cg.ix + left_w / 2,
            cg.bot_y + u,
            Rgba::with_alpha(tc.focus, if playing { 225 } else { 150 }),
            u,
        );
        draw_text_4x5_right(emit, "R", cg.ix + left_w, cg.bot_y + u, r_col, u);
    }
    let bal_y = cg.bot_y + 12 * u;
    let active_bal = (((frame.bal.balance + 1.0) * 0.5) * 12.0)
        .round()
        .clamp(0.0, 12.0) as i32;
    let bdx = cg.ix + 6 * u + (active_bal * (left_w - 12 * u)) / 12;
    emit.fill_rect(
        bdx - 2 * u,
        bal_y - 2 * u,
        bdx + 3 * u,
        bal_y + 3 * u,
        if playing {
            Rgba::rgb(tc.playing)
        } else {
            Rgba::with_alpha(tc.focus, 120)
        },
    );

    // BASS / MID / TREB shelving curves wired strictly to real MasterDspConfig
    let fan_y = cg.bot_y + 27 * u;
    let fan_h = (cg.bot_h - 30 * u).max(20);
    let fan_w = (left_w - 10 * u) / 2;
    let eq_on = tel.master_dsp.eq_enabled;
    let bass_lbl: Cow<'static, str> = if eq_on {
        Cow::Owned(format!("BASS {:+.0}", tel.master_dsp.eq_low_db))
    } else {
        Cow::Borrowed("BASS OFF")
    };
    let treb_lbl: Cow<'static, str> = if eq_on {
        Cow::Owned(format!("TREB {:+.0}", tel.master_dsp.eq_high_db))
    } else {
        Cow::Borrowed("TREB OFF")
    };
    let eq_lbl_col = if eq_on {
        Rgba::rgb(tc.playing)
    } else {
        Rgba::with_alpha(tc.focus, 110)
    };
    let fan_col = if eq_on {
        Rgba::rgb(tc.playing)
    } else {
        Rgba::with_alpha(tc.focus, 120)
    };
    let show_mid = left_w >= text_4x5_width("BASS +12  MID +12  TREB +12", u);
    if show_mid {
        let mid_lbl: Cow<'static, str> = if eq_on {
            Cow::Owned(format!("MID {:+.0}", tel.master_dsp.eq_mid_db))
        } else {
            Cow::Borrowed("MID OFF")
        };
        draw_text_4x5(emit, &bass_lbl, cg.ix, fan_y - 7 * u, eq_lbl_col, u);
        draw_text_4x5_centered(
            emit,
            &mid_lbl,
            cg.ix + left_w / 2,
            fan_y - 7 * u,
            eq_lbl_col,
            u,
        );
        draw_text_4x5_right(
            emit,
            &treb_lbl,
            cg.ix + left_w,
            fan_y - 7 * u,
            eq_lbl_col,
            u,
        );
    } else {
        draw_text_4x5_centered(
            emit,
            &bass_lbl,
            cg.ix + fan_w / 2,
            fan_y - 7 * u,
            eq_lbl_col,
            u,
        );
        draw_text_4x5_centered(
            emit,
            &treb_lbl,
            cg.ix + left_w - fan_w / 2,
            fan_y - 7 * u,
            eq_lbl_col,
            u,
        );
    }
    draw_shelf_fan_active(
        emit,
        (cg.ix, fan_y, fan_w, fan_h),
        false,
        tel.master_dsp.eq_low_db,
        eq_on,
        fan_col,
    );
    draw_shelf_fan_active(
        emit,
        (cg.ix + left_w - fan_w, fan_y, fan_w, fan_h),
        true,
        tel.master_dsp.eq_high_db,
        eq_on,
        fan_col,
    );

    // Live ModTrak signal-flow schematic
    let sg = SchematicGeom::compute(center_x + 2, cg.bot_y + 1, center_w - 4, cg.bot_h - 2, u);
    draw_schematic_lit(emit, &sg, tc, frame, clipping);

    // Cassette reels locked to real playback_secs + Order + PLAY TIME
    let reel_r = ((cg.bot_h as f32 * 0.16).round() as i32).clamp(7 * u, 13 * u);
    let reel_y = cg.bot_y + reel_r + 4 * u;
    let r1x = right_x + reel_r + 2 * u;
    let r2x = r1x + (reel_r as f32 * 2.55).round() as i32;
    let angle = if tel.reduced_motion {
        0.0
    } else {
        (tel.playback_secs * 2.1) as f32
    };
    let reel_col = if paused {
        Rgba::with_alpha(tc.warning, 190)
    } else if playing {
        Rgba::rgb(tc.playing)
    } else {
        Rgba::with_alpha(tc.playing, 70)
    };
    draw_reel(
        emit,
        r1x as f32,
        reel_y as f32,
        reel_r as f32,
        angle,
        reel_col,
    );
    draw_reel(
        emit,
        r2x as f32,
        reel_y as f32,
        reel_r as f32,
        angle * 1.12,
        reel_col,
    );
    emit.draw_hline(r1x, r2x, reel_y + reel_r, reel_col);

    if let Some(ord) = tel.tracker_order {
        let ord_h = (reel_r * 2).clamp(14 * u, 22 * u);
        let ord_w = ((ord_h as f32) * 0.52).round() as i32;
        let ord_x = right_x + right_w - seg7_str_width("88", ord_w);
        let ord_col = if paused { tc.warning } else { tc.playing };
        draw_text_4x5_right(
            emit,
            "ORD",
            ord_x - 4 * u,
            reel_y - 2 * u,
            Rgba::with_alpha(ord_col, 200),
            u,
        );
        let ord_str = format!("{:02}", ord % 100);
        draw_seg7_str(
            emit,
            &ord_str,
            ord_x,
            reel_y - ord_h / 2,
            ord_w,
            ord_h,
            Rgba::rgb(ord_col),
        );
    }

    let pt_h = ((cg.bot_h as f32 * 0.32).round() as i32).clamp(15 * u, 24 * u);
    let pt_w = ((pt_h as f32) * 0.52).round() as i32;
    let pt_total = seg7_str_width("88:88", pt_w);
    let pt_x = right_x + right_w - pt_total;
    let pt_y = cg.bot_y + cg.bot_h - pt_h - 2 * u;

    draw_annunciator_bank(
        emit,
        (
            right_x,
            reel_y + reel_r + 6 * u,
            right_w,
            pt_y - (reel_y + reel_r + 8 * u),
        ),
        u,
        tc,
        Some(frame),
    );

    if playing || paused {
        let pt_col = if paused { tc.warning } else { tc.playing };
        draw_text_4x5_right(
            emit,
            "PLAY TIME",
            pt_x - 5 * u,
            pt_y + (pt_h - 5 * u) / 2,
            Rgba::with_alpha(pt_col, 210),
            u,
        );
        draw_seg7_str(
            emit,
            &format_vfd_mmss(tel.playback_secs),
            pt_x,
            pt_y,
            pt_w,
            pt_h,
            Rgba::rgb(pt_col),
        );
    }
}

/// Renders either the static dim ghost bank (`frame == None`) or the live lit badges + tracker
/// `BPM`/`ROW` telemetry (`frame == Some(...)`) inside the bottom-right deck pocket.
fn draw_annunciator_bank(
    canvas: &mut PixelCanvas,
    rect: (i32, i32, i32, i32),
    u: i32,
    tc: &ThemeColors,
    frame: Option<&VfdFrame<'_>>,
) {
    let (rx, ry, rw, rh) = rect;
    if rw < 56 * u || rh < 14 * u {
        return;
    }
    let cols = 3i32;
    let gap_x = 4 * u;
    let cell_w = (rw - gap_x * (cols - 1)) / cols;
    let pill_h = (9 * u).min((rh - 4 * u) / 2).max(7 * u);
    let row_gap = 3 * u;

    let repeat_lbl = match frame.map(|f| f.tel.repeat) {
        Some(crate::queue::Repeat::One) => "REP 1",
        Some(crate::queue::Repeat::All) => "REP ALL",
        _ => "REPEAT",
    };
    let badges: [(&str, bool, [u8; 3]); 6] = [
        (
            repeat_lbl,
            frame.is_some_and(|f| f.tel.repeat != crate::queue::Repeat::Off),
            tc.playing,
        ),
        ("SHUF", frame.is_some_and(|f| f.tel.shuffle), tc.focus),
        ("A-B", frame.is_some_and(|f| f.tel.ab_loop), tc.warning),
        ("PAT", frame.is_some_and(|f| f.tel.order_loop), tc.warning),
        (
            "SLEEP",
            frame.is_some_and(|f| f.tel.sleep_active),
            tc.warning,
        ),
        ("OVR", frame.is_some_and(|f| f.tel.track_override), tc.focus),
    ];

    for (i, &(lbl, on, col)) in badges.iter().enumerate() {
        let c = (i as i32) % cols;
        let r = (i as i32) / cols;
        let bx = rx + c * (cell_w + gap_x);
        let by = ry + r * (pill_h + row_gap);
        if by + pill_h > ry + rh {
            break;
        }
        if frame.is_none() {
            canvas.stroke_rounded_rect(
                bx,
                by,
                bx + cell_w,
                by + pill_h,
                2 * u,
                ghost_rgba(col, 32),
            );
            if i != 0 {
                draw_text_4x5_centered(
                    canvas,
                    lbl,
                    bx + cell_w / 2,
                    by + (pill_h - 5 * u) / 2,
                    ghost_rgba(col, 42),
                    u,
                );
            }
        } else if on {
            canvas.stroke_rounded_rect(bx, by, bx + cell_w, by + pill_h, 2 * u, Rgba::rgb(col));
            draw_text_4x5_centered(
                canvas,
                lbl,
                bx + cell_w / 2,
                by + (pill_h - 5 * u) / 2,
                Rgba::rgb(col),
                u,
            );
        } else if i == 0 {
            draw_text_4x5_centered(
                canvas,
                lbl,
                bx + cell_w / 2,
                by + (pill_h - 5 * u) / 2,
                ghost_rgba(col, 42),
                u,
            );
        }
    }

    // Live BPM / ROW strip directly below the 2x3 annunciator grid when height permits.
    let info_y = ry + 2 * (pill_h + row_gap) + 2 * u;
    if let Some(f) = frame
        && info_y + 5 * u <= ry + rh
    {
        let playing = f.tel.status == SignalStatus::Playing;
        let paused = f.tel.status == SignalStatus::Paused;
        if playing || paused {
            let col = Rgba::with_alpha(if paused { tc.warning } else { tc.focus }, 210);
            if let Some(bpm) = f.tel.tracker_bpm {
                draw_text_4x5(canvas, &format!("BPM {bpm:03}"), rx, info_y, col, u);
            }
            if let Some(row) = f.tel.tracker_row {
                draw_text_4x5_right(canvas, &format!("ROW {row:02}"), rx + rw, info_y, col, u);
            }
        }
    }
}

fn shelf_curve_points(rect: (i32, i32, i32, i32), mirror: bool, step: i32) -> [(f32, f32); 4] {
    let (x, y, w, h) = rect;
    let mid = y as f32 + h as f32 * 0.5;
    let frac = (step as f32 / 6.0) * 2.0 - 1.0;
    let oy = mid + frac * (h as f32 * 0.48);
    let iy = mid + frac * (h as f32 * 0.08);
    let (xs, xe, c1, c2) = if mirror {
        (
            x as f32 + w as f32,
            x as f32,
            x as f32 + w as f32 * 0.45,
            x as f32 + w as f32 * 0.30,
        )
    } else {
        (
            x as f32,
            x as f32 + w as f32,
            x as f32 + w as f32 * 0.55,
            x as f32 + w as f32 * 0.70,
        )
    };
    [(xs, oy), (c1, oy), (c2, iy), (xe, iy)]
}

fn draw_shelf_fan_ghosts(
    canvas: &mut PixelCanvas,
    rect: (i32, i32, i32, i32),
    mirror: bool,
    col: Rgba,
) {
    for k in 0..7 {
        let [p0, p1, p2, p3] = shelf_curve_points(rect, mirror, k);
        canvas.draw_bezier_aa(p0, p1, p2, p3, col);
    }
}

fn draw_shelf_fan_active(
    canvas: &mut PixelCanvas,
    rect: (i32, i32, i32, i32),
    mirror: bool,
    db_val: f32,
    enabled: bool,
    col: Rgba,
) {
    let target = if enabled {
        (((12.0 - db_val.clamp(-12.0, 12.0)) / 24.0) * 6.0).round() as i32
    } else {
        3
    };
    let [p0, p1, p2, p3] = shelf_curve_points(rect, mirror, target);
    canvas.draw_bezier_stroke(p0, p1, p2, p3, 1.6, col);
}

fn draw_parallelogram(
    canvas: &mut PixelCanvas,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    skew: f32,
    col: Rgba,
) {
    let mut pb = PathBuilder::new();
    pb.move_to(x + skew + 0.5, y + 0.5);
    pb.line_to(x + w + skew + 0.5, y + 0.5);
    pb.line_to(x + w + 0.5, y + h + 0.5);
    pb.line_to(x + 0.5, y + h + 0.5);
    pb.close();
    if let Some(path) = pb.finish() {
        canvas.stroke_path(&path, 1.25, col, LineJoin::Miter, LineCap::Butt);
    }
}

fn draw_schematic_geometry(canvas: &mut PixelCanvas, sg: &SchematicGeom, col: Rgba) {
    for (x, y, w) in [
        (sg.eng_x, sg.row1_y, sg.eng_w),
        (sg.eq_x, sg.row1_y, sg.eq_w),
        (sg.fx_x, sg.row1_y, sg.fx_w),
        (sg.vol_x, sg.row2_y, sg.vol_w),
        (sg.norm_x, sg.row2_y, sg.norm_w),
    ] {
        draw_parallelogram(canvas, x, y, w, sg.box_h, sg.skew, col);
    }
    draw_upper_traces(canvas, sg, col);
    draw_output_bus_and_amp(canvas, sg, col);
    draw_speaker_branch(canvas, sg, false, col);
    draw_speaker_branch(canvas, sg, true, col);
}

fn draw_upper_traces(canvas: &mut PixelCanvas, sg: &SchematicGeom, col: Rgba) {
    let slant = sg.slant();
    let r1_mid = sg.row1_y + sg.box_h * 0.5 + 0.5;
    let r2_mid = sg.row2_y + sg.box_h * 0.5 + 0.5;

    let mut pb = PathBuilder::new();
    // Row 1 (L -> R): ENGINE -> EQ -> FX
    pb.move_to(sg.eng_x + sg.eng_w + sg.skew * 0.5 + 0.5, r1_mid);
    pb.line_to(sg.eq_x + sg.skew * 0.5 + 0.5, r1_mid);
    pb.move_to(sg.eq_x + sg.eq_w + sg.skew * 0.5 + 0.5, r1_mid);
    pb.line_to(sg.fx_x + sg.skew * 0.5 + 0.5, r1_mid);

    // Slanted drop parallel to the boxes: FX -> NORM
    let drop_x1 = (sg.fx_x + sg.fx_w * 0.55 - sg.row_gap * slant).clamp(
        sg.norm_x + sg.skew + 4.0,
        sg.norm_x + sg.norm_w + sg.skew - 4.0,
    );
    let drop_x0 = drop_x1 + sg.row_gap * slant;
    pb.move_to(drop_x0 + 0.5, sg.row1_y + sg.box_h + 0.5);
    pb.line_to(drop_x1 + 0.5, sg.row2_y + 0.5);

    // Row 2 (R -> L): NORM -> VOL
    pb.move_to(sg.norm_x + sg.skew * 0.5 + 0.5, r2_mid);
    pb.line_to(sg.vol_x + sg.vol_w + sg.skew * 0.5 + 0.5, r2_mid);

    if let Some(path) = pb.finish() {
        canvas.stroke_path(&path, 1.2, col, LineJoin::Miter, LineCap::Butt);
    }
}

fn draw_output_bus_and_amp(canvas: &mut PixelCanvas, sg: &SchematicGeom, col: Rgba) {
    let slant = sg.slant();
    let bus_drop = sg.bus_y - (sg.row2_y + sg.box_h);
    let vol_bot_x = sg.vol_x + sg.vol_w * 0.28;
    let bus_l = (vol_bot_x - bus_drop * slant).max(sg.xf + 2.0);
    let bus_r = sg.xf + sg.wf - sg.wf * 0.015;
    let amp_drop_x = bus_r - (sg.spk_mid - sg.bus_y) * slant;
    let half_tri = sg.tri_h * 0.5;

    let mut pb = PathBuilder::new();
    // VOL bottom drop -> OG VFD horizontal bus -> right-hand slanted drop into AMP
    pb.move_to(vol_bot_x + 0.5, sg.row2_y + sg.box_h + 0.5);
    pb.line_to(bus_l + 0.5, sg.bus_y + 0.5);
    pb.line_to(bus_r + 0.5, sg.bus_y + 0.5);
    pb.line_to(amp_drop_x + 0.5, sg.spk_mid + 0.5);
    pb.line_to(sg.amp_r + 0.5, sg.spk_mid + 0.5);

    // Classic right-to-left op-amp triangle (closed miter-joined path)
    pb.move_to(sg.amp_r + 0.5, sg.spk_mid - half_tri + 0.5);
    pb.line_to(sg.amp_r + 0.5, sg.spk_mid + half_tri + 0.5);
    pb.line_to(sg.amp_l + 0.5, sg.spk_mid + 0.5);
    pb.close();

    // Output stub to Y-fork apex
    pb.move_to(sg.amp_l + 0.5, sg.spk_mid + 0.5);
    pb.line_to(sg.split_x + 0.5, sg.spk_mid + 0.5);

    if let Some(path) = pb.finish() {
        canvas.stroke_path(&path, 1.25, col, LineJoin::Miter, LineCap::Butt);
    }
}

fn draw_speaker_branch(canvas: &mut PixelCanvas, sg: &SchematicGeom, is_right: bool, col: Rgba) {
    let sy = if is_right { sg.bot_sy } else { sg.top_sy };
    let mut pb = PathBuilder::new();
    pb.move_to(sg.split_x + 0.5, sg.spk_mid + 0.5);
    pb.line_to(sg.y_knee_x + 0.5, sy + 0.5);
    pb.line_to(sg.cone_r + 0.5, sy + 0.5);

    // Speaker magnet box + flared trapezoidal cone (single clean closed outline)
    pb.move_to(sg.cone_r + 0.5, sy - sg.mag_hh + 0.5);
    pb.line_to(sg.cone_r + 0.5, sy + sg.mag_hh + 0.5);
    pb.line_to(sg.cone_mid + 0.5, sy + sg.mag_hh + 0.5);
    pb.line_to(sg.cone_l + 0.5, sy + sg.cone_hh + 0.5);
    pb.line_to(sg.cone_l + 0.5, sy - sg.cone_hh + 0.5);
    pb.line_to(sg.cone_mid + 0.5, sy - sg.mag_hh + 0.5);
    pb.close();

    if let Some(path) = pb.finish() {
        canvas.stroke_path(&path, 1.25, col, LineJoin::Miter, LineCap::Butt);
    }
}

fn draw_schematic_lit(
    emit: &mut PixelCanvas,
    sg: &SchematicGeom,
    tc: &ThemeColors,
    frame: &VfdFrame<'_>,
    clipping: bool,
) {
    let u = sg.u;
    let tel = frame.tel;
    let playing = tel.status == SignalStatus::Playing;
    let paused = tel.status == SignalStatus::Paused;
    let loaded = playing || paused;
    let active_out = playing && !tel.muted;
    let dsp = tel.master_dsp;

    // 1. ENGINE (real active backend label, or IDLE)
    let eng_lbl: Cow<'static, str> = if let Some(lbl) = tel.engine_label.filter(|_| loaded) {
        Cow::Owned(lbl.to_ascii_uppercase())
    } else {
        Cow::Borrowed("IDLE")
    };
    let eng_col = if paused { tc.warning } else { tc.focus };
    sg.draw_node(
        emit,
        (sg.eng_x, sg.row1_y, sg.eng_w),
        &eng_lbl,
        loaded,
        eng_col,
    );

    // 2. EQ (Master 3-band EQ stage)
    let eq_lbl = if dsp.eq_enabled { "EQ ON" } else { "EQ OFF" };
    let eq_col = if dsp.eq_enabled {
        if paused { tc.warning } else { tc.playing }
    } else {
        tc.focus
    };
    sg.draw_node(
        emit,
        (sg.eq_x, sg.row1_y, sg.eq_w),
        eq_lbl,
        loaded && dsp.eq_enabled,
        eq_col,
    );

    // 3. FX (Master Stereo Chorus / Reverb stage)
    let cho_pct = (dsp.chorus_mix.clamp(0.0, 1.0) * 100.0).round() as u32;
    let rev_pct = (dsp.reverb_mix.clamp(0.0, 1.0) * 100.0).round() as u32;
    let fx_active = cho_pct > 0 || rev_pct > 0;
    let fx_lbl: Cow<'static, str> = match (cho_pct > 0, rev_pct > 0) {
        (true, true) => Cow::Borrowed("CHO+REV"),
        (false, true) => Cow::Owned(format!("REV {rev_pct}%")),
        (true, false) => Cow::Owned(format!("CHO {cho_pct}%")),
        (false, false) => Cow::Borrowed("FX OFF"),
    };
    let fx_col = if fx_active {
        if paused { tc.warning } else { tc.playing }
    } else {
        tc.focus
    };
    sg.draw_node(
        emit,
        (sg.fx_x, sg.row1_y, sg.fx_w),
        &fx_lbl,
        loaded && fx_active,
        fx_col,
    );

    // 4. NORM (EBU R128 loudness normalization + soft limiter stage)
    let norm_on = loaded && (dsp.loudness_norm || (playing && clipping));
    let (norm_lbl, norm_col): (Cow<'static, str>, [u8; 3]) = if playing && clipping {
        (Cow::Borrowed("LIMIT"), tc.error)
    } else if dsp.loudness_norm {
        (
            Cow::Owned(format!("NORM {:.0}", dsp.target_lufs)),
            if paused { tc.warning } else { tc.playing },
        )
    } else {
        (Cow::Borrowed("NORM OFF"), tc.focus)
    };
    sg.draw_node(
        emit,
        (sg.norm_x, sg.row2_y, sg.norm_w),
        &norm_lbl,
        norm_on,
        norm_col,
    );

    // 5. VOL (Output callback smoothed gain / mute stage)
    let vol_lbl: Cow<'static, str> = if tel.muted {
        Cow::Borrowed("MUTE")
    } else {
        Cow::Owned(format!(
            "VOL {}%",
            (tel.gain.clamp(0.0, 1.5) * 100.0).round() as u32
        ))
    };
    let vol_col = if tel.muted || paused {
        tc.warning
    } else {
        tc.focus
    };
    sg.draw_node(
        emit,
        (sg.vol_x, sg.row2_y, sg.vol_w),
        &vol_lbl,
        loaded,
        vol_col,
    );

    // Upper DSP traces stay lit while engine is running (even when output is muted at VOL).
    if playing {
        draw_upper_traces(emit, sg, Rgba::with_alpha(tc.focus, 225));
    }

    // Bottom bus + AMP cut off cleanly when muted or paused/stopped.
    if active_out {
        let bus_col = if clipping {
            Rgba::rgb(tc.error)
        } else {
            Rgba::with_alpha(tc.focus, 225)
        };
        draw_output_bus_and_amp(emit, sg, bus_col);
    }

    // Independent L (top) and R (bottom) speaker branches & cones driven by live RMS/clipping.
    let l_clip = active_out && frame.levels.clipping[0];
    let r_clip = active_out && frame.levels.clipping[1];
    let l_hot = active_out && frame.levels.rms[0] > 0.012;
    let r_hot = active_out && frame.levels.rms[1] > 0.012;
    if l_clip || l_hot {
        let col = if l_clip {
            Rgba::rgb(tc.error)
        } else {
            Rgba::rgb(tc.playing)
        };
        draw_speaker_branch(emit, sg, false, col);
    }
    if r_clip || r_hot {
        let col = if r_clip {
            Rgba::rgb(tc.error)
        } else {
            Rgba::rgb(tc.playing)
        };
        draw_speaker_branch(emit, sg, true, col);
    }

    // Dynamic AMP / OUT / L / R labels inside the lower output stage.
    let spk_mid = sg.spk_mid.round() as i32;
    let (amp_txt, amp_col) = if active_out && clipping {
        ("CLIP", Rgba::rgb(tc.error))
    } else if playing && tel.muted {
        ("MUTE", Rgba::rgb(tc.warning))
    } else if active_out {
        ("AMP", Rgba::rgb(tc.playing))
    } else {
        ("AMP", Rgba::with_alpha(tc.focus, 75))
    };
    draw_text_4x5_centered(
        emit,
        amp_txt,
        sg.amp_lbl_x.round() as i32,
        spk_mid - (5 * u) / 2,
        amp_col,
        u,
    );

    let (out_txt, out_col) = if loaded && tel.muted {
        ("MUTE", Rgba::rgb(tc.warning))
    } else if l_clip || r_clip {
        ("CLIP", Rgba::rgb(tc.error))
    } else if active_out {
        ("OUT", Rgba::rgb(tc.focus))
    } else {
        ("OUT", Rgba::with_alpha(tc.focus, 75))
    };
    draw_text_4x5_centered(
        emit,
        out_txt,
        sg.out_lbl_x.round() as i32,
        spk_mid - (5 * u) / 2,
        out_col,
        u,
    );

    let fork_h = sg.bot_sy - sg.top_sy;
    if fork_h >= 12.0 {
        let ch_sc = if fork_h >= 26.0 * u as f32 { u } else { 1 };
        let ch_x = (sg.cone_r + 4.0 * ch_sc as f32).round() as i32;
        let l_lbl_col = if l_clip {
            Rgba::rgb(tc.error)
        } else if l_hot {
            Rgba::rgb(tc.playing)
        } else {
            Rgba::with_alpha(tc.focus, 70)
        };
        let r_lbl_col = if r_clip {
            Rgba::rgb(tc.error)
        } else if r_hot {
            Rgba::rgb(tc.playing)
        } else {
            Rgba::with_alpha(tc.focus, 70)
        };
        draw_text_4x5(
            emit,
            "L",
            ch_x,
            (sg.top_sy + 2.0 * ch_sc as f32).round() as i32,
            l_lbl_col,
            ch_sc,
        );
        draw_text_4x5(
            emit,
            "R",
            ch_x,
            (sg.bot_sy - 7.0 * ch_sc as f32).round() as i32,
            r_lbl_col,
            ch_sc,
        );
    }
}
