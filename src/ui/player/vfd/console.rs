use std::borrow::Cow;

use crate::ui::{
    palette::{ThemeColors, lerp_rgb},
    pixel_canvas::{LineCap, LineJoin, PathBuilder, PixelCanvas, Rgba},
    player::SignalStatus,
};

use super::{
    VfdFrame, band_center_hz, format_hz_label, format_vfd_mmss, ghost_rgba,
    primitives::{
        GlassRect, Seg14Metrics, draw_reel, draw_seg7_str, draw_seg14_str, draw_text_4x5,
        draw_text_4x5_centered, draw_text_4x5_right, glass_bg_rgb, seg7_str_width, seg14_str_width,
        text_4x5_width,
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
const EQ_SLICES: usize = 18;

fn short_engine_code(engine_label: Option<&str>, loaded: bool) -> &'static str {
    if !loaded {
        return "STANDBY";
    }
    let Some(lbl) = engine_label else {
        return "STANDBY";
    };
    match lbl {
        "OpenMPT" => "OPENMPT",
        "libxmp" => "LIBXMP",
        "ProTracker 2" => "PROTRK2",
        "FastTracker II" => "FASTTRK",
        "Scream Tracker 3" => "SCREAM3",
        "Impulse Tracker 2" => "IT2PLAY",
        "SoundFont" => "SNDFONT",
        "ymfmidi (OPL3)" => "OPL3 FM",
        "Hardware MIDI" => "HW MIDI",
        "SID (6581/8580)" => "SID6581",
        "YM2149 PSG" => "YM2149",
        "Atari ST SNDH" => "SNDH",
        "AdLib OPL2/OPL3" => "ADLIB",
        "HivelyTracker (AHX/HVL)" => "HIVELY",
        "VGM (Genesis/SMS)" => "VGM",
        "NES APU (NSF/NSFe)" => "NES APU",
        "SNES S-SMP/DSP (SPC)" => "SPC700",
        "Game Boy DMG (GBS)" => "GB DMG",
        _ => "MODTRAK",
    }
}

fn format_dom_seg14(dom_hz: u32) -> String {
    if dom_hz >= 10_000 {
        format!("{:>2}KHZ", (dom_hz + 500) / 1000)
    } else if dom_hz >= 1_000 {
        format!("{:.1}KHZ", dom_hz as f32 / 1000.0)
    } else {
        format!("{dom_hz:>3}HZ")
    }
}

/// Solid-filled VFD status tile with smoked-glass knocked-out text when active,
/// and a legible ghost outline + dimmed fill when inactive.
fn draw_knockout_badge(
    canvas: &mut PixelCanvas,
    rect: (i32, i32, i32, i32),
    label: &str,
    max_scale: i32,
    col: [u8; 3],
    glass_rgb: [u8; 3],
    on: bool,
) {
    let (x, y, w, h) = rect;
    if w < 10 || h < 7 {
        return;
    }
    let rad = (h / 5).clamp(1, 3);
    if on {
        canvas.fill_rounded_rect(x, y, x + w, y + h, rad, Rgba::rgb(col));
    } else {
        canvas.fill_rounded_rect(x, y, x + w, y + h, rad, ghost_rgba(col, 18));
        canvas.stroke_rounded_rect(x, y, x + w, y + h, rad, ghost_rgba(col, 62));
    }
    let text_col = if on {
        Rgba::rgb(glass_rgb)
    } else {
        ghost_rgba(col, 115)
    };
    let mut sc = max_scale.max(1);
    while sc > 1 && (text_4x5_width(label, sc) + 4 * sc > w || 5 * sc + 2 * sc > h) {
        sc -= 1;
    }
    let shown: Cow<'_, str> = if text_4x5_width(label, sc) + 2 <= w {
        Cow::Borrowed(label)
    } else {
        let max_chars = ((w - 2) / (5 * sc).max(1)).max(1) as usize;
        Cow::Owned(label.chars().take(max_chars).collect())
    };
    let ty = y + (h - 5 * sc) / 2;
    draw_text_4x5_centered(canvas, &shown, x + w / 2, ty, text_col, sc);
}

struct ConsoleGeom {
    u: i32,
    lbl: i32,
    ix: i32,
    iy: i32,
    iw: i32,
    // Vertical bands
    top_h: i32,
    mid_y: i32,
    mid_h: i32,
    bot_y: i32,
    bot_h: i32,
    // Unified 24% | 50% | 24% column spine
    col1_w: i32,
    col2_x: i32,
    col2_w: i32,
    col3_x: i32,
    col3_w: i32,
    col_gap: i32,
    // Top band: counter + peak meter
    cnt_y: i32,
    cnt_h: i32,
    cnt_w: i32,
    ord_h: i32,
    ord_w: i32,
    ord_x: i32,
    top_foot_y: i32,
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
    // Middle band: spectrum + right readout pocket
    eq_x: i32,
    eq_w: i32,
    eq_h: i32,
    dom_x: i32,
    dom_w: i32,
}

impl ConsoleGeom {
    fn compute(g: GlassRect, compact: bool) -> Self {
        let u = g.ui_scale();
        let lbl = (g.h / 260).min(g.w / 620).clamp(1, 3);
        let px = ((g.w as f32 * 0.024).round() as i32).max(12 * u);
        let py = ((g.h as f32 * 0.030).round() as i32).max(8 * u);
        let ix = g.x + px;
        let iy = g.y + py;
        let iw = (g.w - px * 2).max(120);
        let ih = (g.h - py * 2).max(60);

        let seam_top = 8 * u;
        let seam_bot = 9 * u;
        let top_h = (ih as f32 * if compact { 0.34 } else { 0.21 }).round() as i32;
        let mid_y = iy + top_h + seam_top;
        let mid_h = (ih as f32 * if compact { 0.61 } else { 0.43 }).round() as i32;
        let bot_y = mid_y + mid_h + seam_bot;
        let bot_h = (iy + ih - bot_y).max(0);

        // Shared 24% | 50% | 24% column spine aligned across all three bands.
        let col_gap = ((iw as f32 * 0.014).round() as i32).max(10 * u);
        let col1_w = ((iw as f32 * 0.23).round() as i32).max(110 * u);
        let col3_w = ((iw as f32 * 0.24).round() as i32).max(118 * u);
        let col2_x = ix + col1_w + col_gap;
        let col2_w = (iw - col1_w - col3_w - col_gap * 2).max(80);
        let col3_x = col2_x + col2_w + col_gap;

        // Band 1: Left Play Time + Order counter fitting cleanly inside col1_w.
        let foot_h = 5 * lbl;
        let top_foot_y = iy + top_h - foot_h - 2 * u;
        let cnt_avail_h = (top_foot_y - (iy + 4 * u) - 6 * u).max(14 * u);
        let mut cnt_h = cnt_avail_h.clamp(16 * u, 96 * u);
        let mut cnt_w = ((cnt_h as f32) * 0.54).round() as i32;
        let mut ord_h = ((cnt_h as f32) * 0.72).round() as i32;
        let mut ord_w = ((ord_h as f32) * 0.54).round() as i32;
        let ord_gap = (cnt_w / 2).max(8 * u);
        let total_cnt_w =
            seg7_str_width("88:88", cnt_w) + ord_gap + seg7_str_width("88", ord_w);
        if total_cnt_w > col1_w - 4 * u {
            let scale = ((col1_w - 4 * u).max(32) as f32) / total_cnt_w.max(1) as f32;
            cnt_h = ((cnt_h as f32 * scale).floor() as i32).max(12);
            cnt_w = ((cnt_h as f32) * 0.54).round().max(6.0) as i32;
            ord_h = ((cnt_h as f32) * 0.72).round().max(9.0) as i32;
            ord_w = ((ord_h as f32) * 0.54).round().max(5.0) as i32;
        }
        let cnt_y = iy + 4 * u + (cnt_avail_h - cnt_h).max(0) / 2;
        let ord_x = ix + seg7_str_width("88:88", cnt_w) + (cnt_w / 2).max(8 * u);

        // Band 1: Right Peak Level Meter aligned cleanly at col2_x to right edge.
        let meter_x = col2_x;
        let meter_w = (ix + iw - meter_x).max(80);
        let gutter = text_4x5_width("DB", lbl) + 8 * u;
        let pills_x = meter_x + gutter;
        let pills_w = (meter_w - gutter).max(52);
        let pill_count = CONSOLE_MARKS.len() as f32;
        let pill_gap = (pills_w as f32 * 0.006).max(2.0 * u as f32);
        let pill_w = ((pills_w as f32 - pill_gap * (pill_count - 1.0)) / pill_count).max(2.0);

        let hdr_bottom = iy + 5 * lbl + 8 * u;
        let meter_body_h = (top_foot_y - hdr_bottom - 6 * u).max(18 * u);
        let scale_h = 5 * lbl;
        let pill_h = ((meter_body_h - scale_h - 8 * u) / 2).clamp(5 * u, 18 * u);
        let body_total = pill_h * 2 + scale_h + 8 * u;
        let l_row_y = hdr_bottom + (meter_body_h - body_total).max(0) / 2;
        let scale_y = l_row_y + pill_h + 4 * u;
        let r_row_y = scale_y + scale_h + 4 * u;

        let zero_idx = CONSOLE_MARKS
            .iter()
            .position(|&(db, _)| db >= 0.0)
            .unwrap_or(0) as f32;
        let zero_x = pills_x + (zero_idx * (pill_w + pill_gap)).round() as i32;

        // Band 2: Spectrum occupies ix..col3_x - col_gap (with left dB scale); Right readout = col3.
        let db_scale_sc = (lbl - 1).max(1);
        let db_axis_w = text_4x5_width("-40", db_scale_sc) + 11 * u;
        let eq_x = ix + db_axis_w;
        let eq_w = (col3_x - col_gap - eq_x).max(60);
        let eq_h = (mid_h - 5 * lbl - 9 * u).max(24);
        let dom_x = col3_x;
        let dom_w = col3_w;

        Self {
            u,
            lbl,
            ix,
            iy,
            iw,
            top_h,
            mid_y,
            mid_h,
            bot_y,
            bot_h,
            col1_w,
            col2_x,
            col2_w,
            col3_x,
            col3_w,
            col_gap,
            cnt_y,
            cnt_h,
            cnt_w,
            ord_h,
            ord_w,
            ord_x,
            top_foot_y,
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
            eq_x,
            eq_w,
            eq_h,
            dom_x,
            dom_w,
        }
    }

    fn eq_metrics(&self) -> (i32, f32, f32, f32) {
        let b_gap = ((self.eq_w as f32 * 0.008).round() as i32).max(2 * self.u);
        let b_w = ((self.eq_w - b_gap * (EQ_BANDS as i32 - 1)) as f32 / EQ_BANDS as f32).max(2.0);
        let s_gap = (1.5_f32 * self.u as f32).max(1.5);
        let s_h =
            ((self.eq_h as f32 - s_gap * (EQ_SLICES as f32 - 1.0)) / EQ_SLICES as f32).max(1.0);
        (b_gap, b_w, s_gap, s_h)
    }

    /// Computes metrics for the large 5-slot 14-segment Dominant Frequency display in Band 2 right.
    fn dom_seg14(&self) -> (Seg14Metrics, i32, i32) {
        let cap_sc = if text_4x5_width("DOMINANT BAND", self.lbl) <= self.dom_w {
            self.lbl
        } else {
            (self.lbl - 1).max(1)
        };
        let cap_y = self.mid_y + 6 * self.u;
        let top_y = cap_y + 5 * cap_sc + 5 * self.u;
        let max_h = ((self.mid_h as f32 * 0.35).round() as i32).clamp(20 * self.u, 96 * self.u);
        let avail_w = (self.dom_w - 6 * self.u).max(40);
        let mut h = max_h;
        let mut cw = ((h as f32) * 0.58).round() as i32;
        let mut gap = ((cw as f32) * 0.30).round().max(4.0 * self.u as f32) as i32;
        let total_w = seg14_str_width(5, cw, gap);
        if total_w > avail_w {
            let s = avail_w as f32 / total_w.max(1) as f32;
            h = ((h as f32 * s).floor() as i32).max(14);
            cw = ((cw as f32 * s).floor() as i32).max(7);
            gap = ((gap as f32 * s).floor() as i32).max(3);
        }
        let w = seg14_str_width(5, cw, gap);
        // Right-aligned inside the pocket.
        let x = self.dom_x + self.dom_w - w - 2 * self.u;
        (Seg14Metrics { x, y: top_y, cw, h, gap }, cap_y, cap_sc)
    }
}

struct SchematicGeom {
    u: i32,
    lbl: i32,
    box_h: f32,
    skew: f32,
    row1_y: f32,
    row2_y: f32,
    // Row 1 (L -> R): SRC -> EQ -> FX -> NORM
    src_x: f32,
    src_w: f32,
    eq_x: f32,
    eq_w: f32,
    fx_x: f32,
    fx_w: f32,
    norm_x: f32,
    norm_w: f32,
    // Row 2: stepped VOLUME 0..10 bar on left + VOL slanted node on right
    vol_x: f32,
    vol_w: f32,
    vol_bar_x: i32,
    vol_bar_y: i32,
    vol_bar_w: i32,
    // Row 3: Tight speaker fork -> AMP -> OUT bus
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
    bus_right_x: f32,
}

impl SchematicGeom {
    fn compute(x: i32, y: i32, w: i32, h: i32, u: i32, lbl: i32) -> Self {
        let xf = x as f32;
        let yf = y as f32;
        let wf = w as f32;
        let hf = h as f32;

        let box_h = (hf * 0.22).clamp(16.0, 38.0);
        let skew = box_h * 0.32;
        let slant = skew / box_h.max(1.0);
        let row_gap = (hf * 0.08).max(7.0);
        let row1_y = yf + 2.0;
        let row2_y = row1_y + box_h + row_gap;

        // Shared italicized grid across Row 1 & Row 2.
        let row_shift = ((row2_y - row1_y) * slant).min(wf * 0.06);
        let usable_w = (wf - row_shift - skew - 4.0).max(wf * 0.65);

        // Row 1 (L -> R): SRC -> EQ -> FX -> NORM
        let r1_x0 = xf + row_shift;
        let r1_gap = (usable_w * 0.028).max(8.0);
        let src_w = usable_w * 0.20;
        let eq_w = usable_w * 0.22;
        let fx_w = usable_w * 0.26;
        let norm_w = (usable_w - src_w - eq_w - fx_w - r1_gap * 3.0).max(usable_w * 0.20);
        let src_x = r1_x0;
        let eq_x = src_x + src_w + r1_gap;
        let fx_x = eq_x + eq_w + r1_gap;
        let norm_x = fx_x + fx_w + r1_gap;

        // Row 2: stepped VOLUME 0..10 bar on left, VOL slanted block on right under NORM.
        let vol_w = (usable_w * 0.28).max(60.0);
        let vol_x = (xf + wf - 4.0 - vol_w - skew).max(xf + 40.0);
        let vol_bar_x = (xf + 4.0).round() as i32;
        let vol_bar_w = ((vol_x - 14.0).round() as i32 - vol_bar_x).max(40);
        let vol_bar_y = row2_y.round() as i32;

        // Row 3: Tight speaker pair -> AMP triangle -> right-side OUT bus (no dangling empty loop).
        let spk_y = row2_y + box_h + (hf * 0.07).max(6.0);
        let spk_h = (yf + hf - spk_y - 2.0).max(24.0);
        let spk_mid = spk_y + spk_h * 0.5;

        let tri_h = (spk_h * 0.86).min(wf * 0.14).max(16.0);
        let tri_w = tri_h * 1.15;

        let cone_h = (tri_h * 0.48).max(9.0);
        let cone_hh = cone_h * 0.54;
        let mag_hh = cone_h * 0.26;
        let flare_w = cone_h * 0.56;
        let mag_w = cone_h * 0.30;
        let cone_l = xf + 4.0;
        let cone_mid = cone_l + flare_w;
        let cone_r = cone_mid + mag_w;

        let top_sy = spk_mid - tri_h * 0.34;
        let bot_sy = spk_mid + tri_h * 0.34;

        // Place AMP tight to the speaker fork while leaving crisp clearance around `SPEAKERS`.
        let spk_lbl_w = text_4x5_width("SPEAKERS", (lbl - 1).max(1)) as f32;
        let fork_span = (tri_h * 0.88).max(spk_lbl_w + 22.0);
        let y_knee_x = cone_r + fork_span * 0.62;
        let split_x = cone_r + fork_span;
        let amp_l = split_x + (tri_w * 0.26).max(10.0);
        let amp_r = amp_l + tri_w;
        let amp_lbl_x = amp_l + tri_w * 0.62;
        let bus_right_x = vol_x + vol_w * 0.5;

        Self {
            u,
            lbl,
            box_h,
            skew,
            row1_y,
            row2_y,
            src_x,
            src_w,
            eq_x,
            eq_w,
            fx_x,
            fx_w,
            norm_x,
            norm_w,
            vol_x,
            vol_w,
            vol_bar_x,
            vol_bar_y,
            vol_bar_w,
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
            bus_right_x,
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
            Rgba::with_alpha(col, 130)
        };
        let slant = self.slant();
        let cx = (nx + nw * 0.5 + self.skew * 0.5).round() as i32;
        for sc in (1..=self.lbl.max(1)).rev() {
            let avail = (nw - slant * (5.0 * sc as f32) - 4.0 * sc as f32).max(4.0);
            if text_4x5_width(label, sc) as f32 <= avail && (5 * sc + 4) as f32 <= self.box_h {
                let cy = (ny + (self.box_h - 5.0 * sc as f32) * 0.5).round() as i32;
                draw_text_4x5_centered(canvas, label, cx, cy, text_col, sc);
                return;
            }
        }
        let avail = (nw - slant * 5.0 - 4.0).max(4.0);
        let max_chars = ((avail + 1.0) / 5.0).floor().max(1.0) as usize;
        let shown: String = label.chars().take(max_chars).collect();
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
    if !compact && cg.bot_h >= 62 {
        draw_bottom_static(canvas, &cg, tc);
    }
}

pub(super) fn draw_lit(
    emit: &mut PixelCanvas,
    g: GlassRect,
    tc: &ThemeColors,
    frame: &VfdFrame<'_>,
    compact: bool,
) {
    let cg = ConsoleGeom::compute(g, compact);
    draw_top_lit(emit, &cg, tc, frame);
    draw_eq_lit(emit, &cg, tc, frame);
    if !compact && cg.bot_h >= 62 {
        draw_bottom_lit(emit, &cg, tc, frame);
    }
}

fn draw_top_static(canvas: &mut PixelCanvas, cg: &ConsoleGeom, tc: &ThemeColors) {
    let u = cg.u;
    let lbl = cg.lbl;
    let text_ghost = ghost_rgba(tc.text, 24);
    let err_ghost = ghost_rgba(tc.error, 40);
    let glass = glass_bg_rgb(tc);

    // Top-left Play Time (`88:88`) + Order (`88`) ghost mask.
    draw_seg7_str(
        canvas,
        "88:88",
        cg.ix,
        cg.cnt_y,
        cg.cnt_w,
        cg.cnt_h,
        text_ghost,
    );
    let ord_cap_sc = (lbl - 1).max(1);
    let ord_top = cg.cnt_y + cg.cnt_h - cg.ord_h;
    if ord_top - cg.cnt_y >= 5 * ord_cap_sc + 4 * u {
        draw_text_4x5_centered(
            canvas,
            "ORD",
            cg.ord_x + seg7_str_width("88", cg.ord_w) / 2,
            cg.cnt_y + u,
            Rgba::with_alpha(tc.text, 145),
            ord_cap_sc,
        );
    }
    draw_seg7_str(
        canvas,
        "88",
        cg.ord_x,
        ord_top,
        cg.ord_w,
        cg.ord_h,
        text_ghost,
    );

    // Hairline vertical divider separating Counter Bay from Peak Level Meter Bay.
    let div_x = cg.col2_x - cg.col_gap / 2;
    canvas.draw_vline(div_x, cg.iy + 2 * u, cg.iy + cg.top_h - 2 * u, ghost_rgba(tc.divider, 45));

    // Peak Level Meter header.
    draw_text_4x5(
        canvas,
        "PEAK LEVEL METER",
        cg.pills_x,
        cg.iy + u,
        Rgba::with_alpha(tc.text, 225),
        lbl,
    );
    draw_text_4x5_right(
        canvas,
        "0 VU",
        cg.zero_x - 4 * u,
        cg.iy + u,
        Rgba::with_alpha(tc.text, 225),
        lbl,
    );
    // Crisp 0 VU indicator dot under the `0 VU` label.
    let vu_dot_x = cg.zero_x - 4 * u - text_4x5_width("0 VU", lbl) / 2;
    let vu_dot_y = cg.iy + 5 * lbl + 3 * u;
    canvas.fill_rect(
        vu_dot_x - u,
        vu_dot_y,
        vu_dot_x + u + 1,
        vu_dot_y + 2 * u,
        Rgba::with_alpha(tc.text, 210),
    );

    // Red LOW / MID / HIGH band strips over the 0..+6 dB zone.
    let red_span = (cg.pills_x + cg.pills_w - cg.zero_x).max(30 * u);
    let lmh_w = (red_span - 8 * u) / 3;
    let strip_y0 = cg.iy + 5 * lbl + 2 * u;
    let strip_y1 = strip_y0 + (3 * u).max(2);
    for (i, band_lbl) in ["LOW", "MID", "HIGH"].iter().enumerate() {
        let lx = cg.zero_x + i as i32 * (lmh_w + 4 * u);
        draw_text_4x5_centered(canvas, band_lbl, lx + lmh_w / 2, cg.iy + u, err_ghost, lbl);
        canvas.fill_rect(lx, strip_y0, lx + lmh_w, strip_y1, err_ghost);
    }

    // L / DB / R gutter labels.
    draw_text_4x5(
        canvas,
        "L",
        cg.meter_x + 3 * u,
        cg.l_row_y + (cg.pill_h - 5 * lbl) / 2,
        Rgba::with_alpha(tc.text, 230),
        lbl,
    );
    draw_text_4x5(
        canvas,
        "DB",
        cg.meter_x,
        cg.scale_y,
        Rgba::with_alpha(tc.text, 200),
        lbl,
    );
    draw_text_4x5(
        canvas,
        "R",
        cg.meter_x + 3 * u,
        cg.r_row_y + (cg.pill_h - 5 * lbl) / 2,
        Rgba::with_alpha(tc.text, 230),
        lbl,
    );

    // 13 L/R meter pills + full-scale dB numbers in between.
    let mut scale_sc = lbl;
    while scale_sc > 1 && text_4x5_width("-20", scale_sc) as f32 + 4.0 > cg.pill_w + cg.pill_gap {
        scale_sc -= 1;
    }
    let scale_draw_y = cg.scale_y + (5 * lbl - 5 * scale_sc) / 2;
    for (i, &(thresh, mark)) in CONSOLE_MARKS.iter().enumerate() {
        let sx = cg.pills_x + (i as f32 * (cg.pill_w + cg.pill_gap)).round() as i32;
        let ex = sx + cg.pill_w.round() as i32;
        let col = if thresh >= 0.0 { tc.error } else { tc.text };
        let gh = ghost_rgba(col, 30);
        canvas.fill_rounded_rect(sx, cg.l_row_y, ex, cg.l_row_y + cg.pill_h, u, gh);
        canvas.fill_rounded_rect(sx, cg.r_row_y, ex, cg.r_row_y + cg.pill_h, u, gh);
        draw_text_4x5_centered(
            canvas,
            mark,
            (sx + ex) / 2,
            scale_draw_y,
            Rgba::with_alpha(col, 225),
            scale_sc,
        );
    }

    // Bottom meter footer ghosts: STEREO / MONO + NORM knockout slot.
    draw_text_4x5(
        canvas,
        "STEREO",
        cg.pills_x,
        cg.top_foot_y,
        ghost_rgba(tc.text, 60),
        lbl,
    );
    draw_text_4x5(
        canvas,
        "MONO",
        cg.pills_x + text_4x5_width("STEREO", lbl) + 10 * u,
        cg.top_foot_y,
        ghost_rgba(tc.muted, 60),
        lbl,
    );
    let badge_w = text_4x5_width("LIM", lbl) + 8 * u;
    let badge_h = 5 * lbl + 4 * u;
    let badge_x = cg.pills_x + cg.pills_w - badge_w;
    let badge_y = cg.top_foot_y - 2 * u;
    draw_text_4x5_right(
        canvas,
        "LOUD NORM",
        badge_x - 6 * u,
        cg.top_foot_y,
        ghost_rgba(tc.text, 65),
        lbl,
    );
    draw_knockout_badge(
        canvas,
        (badge_x, badge_y, badge_w, badge_h),
        "ON",
        lbl,
        tc.text,
        glass,
        false,
    );

    // Subtle band divider below Band 1.
    canvas.draw_hline(
        cg.ix,
        cg.ix + cg.iw - 1,
        cg.iy + cg.top_h + 3 * u,
        ghost_rgba(tc.divider, 48),
    );
}

fn draw_eq_static(canvas: &mut PixelCanvas, cg: &ConsoleGeom, tc: &ThemeColors, sample_rate: u32) {
    let u = cg.u;
    let lbl = cg.lbl;
    let warn_ghost = ghost_rgba(tc.warning, 24);
    let err_ghost = ghost_rgba(tc.error, 42);
    let glass = glass_bg_rgb(tc);
    let (b_gap, b_w, s_gap, s_h) = cg.eq_metrics();

    // Left vertical dB axis ticks (`0`, `-20`, `-40`) beside the 20-band spectrum.
    let db_sc = (lbl - 1).max(1);
    for (label, frac) in [("0", 0.0_f32), ("-20", 0.5_f32), ("-40", 1.0_f32)] {
        let ty = cg.mid_y + (frac * (cg.eq_h - 5 * db_sc) as f32).round() as i32;
        draw_text_4x5_right(
            canvas,
            label,
            cg.eq_x - 8 * u,
            ty,
            Rgba::with_alpha(tc.warning, 165),
            db_sc,
        );
    }

    // Flanking red center-reference dots.
    let ref_y = cg.mid_y + cg.eq_h / 2;
    canvas.fill_rect(cg.eq_x - 4 * u, ref_y - u, cg.eq_x - 2 * u, ref_y + u + 1, err_ghost);
    canvas.fill_rect(
        cg.eq_x + cg.eq_w + 2 * u,
        ref_y - u,
        cg.eq_x + cg.eq_w + 4 * u,
        ref_y + u + 1,
        err_ghost,
    );

    // 20-band x 18-slice amber spectrum ghost grid.
    for b in 0..EQ_BANDS {
        let bx = cg.eq_x + (b as f32 * (b_w + b_gap as f32)).round() as i32;
        let bex = bx + b_w.round() as i32;
        for s in 0..EQ_SLICES {
            let sy = cg.mid_y + ((EQ_SLICES - 1 - s) as f32 * (s_h + s_gap)).round() as i32;
            let sey = (sy + s_h.round() as i32).max(sy + 1);
            canvas.fill_rect(bx, sy, bex, sey, warn_ghost);
        }
    }

    // Dot-separated frequency scale underneath spectrum.
    let hz_y = cg.mid_y + cg.eq_h + 4 * u;
    let hz_sc = lbl;
    let marked = [0usize, 3, 6, 9, 12, 15, 19];
    let mut prev_cx: Option<i32> = None;
    for &bi in &marked {
        let mark = format_hz_label(band_center_hz(bi, EQ_BANDS, sample_rate));
        let cx = cg.eq_x + (bi as f32 * (b_w + b_gap as f32) + b_w * 0.5).round() as i32;
        draw_text_4x5_centered(
            canvas,
            &mark,
            cx,
            hz_y,
            Rgba::with_alpha(tc.warning, 220),
            hz_sc,
        );
        if let Some(pcx) = prev_cx {
            let dot_x = (pcx + cx) / 2;
            let dot_y = hz_y + (5 * hz_sc) / 2;
            canvas.draw_disc_aa(
                dot_x as f32,
                dot_y as f32,
                (1.4 * u as f32).max(1.2),
                Rgba::with_alpha(tc.warning, 175),
            );
        }
        prev_cx = Some(cx);
    }

    // Vertical hairline separating Spectrum from Right Readout Pocket.
    let vdiv_x = cg.col3_x - cg.col_gap / 2;
    canvas.draw_vline(
        vdiv_x,
        cg.mid_y + 2 * u,
        cg.mid_y + cg.mid_h - 2 * u,
        ghost_rgba(tc.divider, 45),
    );

    // Band 2 Right Pocket: Large 14-segment Dominant Frequency ghost (`*****`).
    let (d14, cap_y, dom_cap_sc) = cg.dom_seg14();
    let cap_sc = (lbl - 1).max(1);
    draw_text_4x5_right(
        canvas,
        "DOMINANT BAND",
        cg.dom_x + cg.dom_w - 2 * u,
        cap_y,
        Rgba::with_alpha(tc.warning, 185),
        dom_cap_sc,
    );
    draw_seg14_str(canvas, "*****", d14, ghost_rgba(tc.warning, 24));

    // Compact Stereo Phase / Correlation meter in the middle of the pocket.
    let phase_div_y = d14.y + d14.h + 10 * u;
    if phase_div_y + 30 * u <= cg.mid_y + cg.mid_h {
        canvas.draw_hline(
            cg.dom_x,
            cg.dom_x + cg.dom_w - 1,
            phase_div_y,
            ghost_rgba(tc.divider, 40),
        );
        let phase_y = phase_div_y + 8 * u;
        draw_text_4x5(
            canvas,
            "PHASE",
            cg.dom_x,
            phase_y,
            ghost_rgba(tc.focus, 110),
            lbl,
        );
        let bar_y = phase_y + 5 * lbl + 6 * u;
        let bar_h = (5 * lbl).clamp(6, 12);
        let steps = 11i32;
        let step_gap = (2 * u).max(2);
        let sw = ((cg.dom_w - (steps - 1) * step_gap) as f32 / steps as f32).max(2.0);
        for i in 0..steps {
            let sx = cg.dom_x + (i as f32 * (sw + step_gap as f32)).round() as i32;
            let ex = sx + sw.round() as i32;
            let col = if i < 4 { tc.error } else { tc.focus };
            let a = if i == 5 { 90 } else { 32 };
            canvas.fill_rect(sx, bar_y, ex, bar_y + bar_h, ghost_rgba(col, a));
        }
        let tick_y = bar_y + bar_h + 5 * u;
        draw_text_4x5(canvas, "-1", cg.dom_x, tick_y, ghost_rgba(tc.muted, 160), cap_sc);
        draw_text_4x5_centered(
            canvas,
            "0",
            cg.dom_x + cg.dom_w / 2,
            tick_y,
            ghost_rgba(tc.muted, 160),
            cap_sc,
        );
        draw_text_4x5_right(
            canvas,
            "+1",
            cg.dom_x + cg.dom_w,
            tick_y,
            ghost_rgba(tc.muted, 160),
            cap_sc,
        );

        // Bottom of Band 2 Right Pocket: EQ / FX knockout pill slots.
        let pills_top = tick_y + 5 * cap_sc + 10 * u;
        let pills_avail = (cg.mid_y + cg.mid_h) - pills_top;
        if pills_avail >= 12 * u {
            let p_h = pills_avail.min(5 * lbl + 14 * u).max(11 * u);
            let p_y = pills_top + (pills_avail - p_h) / 2;
            let p_gap = 6 * u;
            let p_w = (cg.dom_w - p_gap) / 2;
            draw_knockout_badge(
                canvas,
                (cg.dom_x, p_y, p_w, p_h),
                "EQ OFF",
                lbl,
                tc.warning,
                glass,
                false,
            );
            draw_knockout_badge(
                canvas,
                (cg.dom_x + p_w + p_gap, p_y, p_w, p_h),
                "FX OFF",
                lbl,
                tc.focus,
                glass,
                false,
            );
        }
    }
}

fn draw_bottom_static(canvas: &mut PixelCanvas, cg: &ConsoleGeom, tc: &ThemeColors) {
    let u = cg.u;
    let lbl = cg.lbl;
    let focus_ghost = ghost_rgba(tc.focus, 46);
    let play_ghost = ghost_rgba(tc.playing, 28);
    let glass = glass_bg_rgb(tc);

    // Top horizontal seam separating Band 2 and Band 3.
    canvas.draw_hline(
        cg.ix,
        cg.ix + cg.iw - 1,
        cg.bot_y - 4 * u,
        ghost_rgba(tc.divider, 50),
    );
    // Crisp hairline vertical compartment dividers aligned with Band 1 & Band 2 spines.
    let v1 = cg.col2_x - cg.col_gap / 2;
    let v2 = cg.col3_x - cg.col_gap / 2;
    canvas.draw_vline(v1, cg.bot_y + 2 * u, cg.bot_y + cg.bot_h - 2 * u, ghost_rgba(tc.divider, 45));
    canvas.draw_vline(v2, cg.bot_y + 2 * u, cg.bot_y + cg.bot_h - 2 * u, ghost_rgba(tc.divider, 45));

    // === Bottom-Left (col1): BALANCE + `+10 / 0 / -10` BASS / TREBLE shelving curves ===
    let bal_lbl_col = ghost_rgba(tc.focus, 115);
    draw_text_4x5(canvas, "L", cg.ix, cg.bot_y + 2 * u, bal_lbl_col, lbl);
    draw_text_4x5_centered(
        canvas,
        "BALANCE",
        cg.ix + cg.col1_w / 2,
        cg.bot_y + 2 * u,
        bal_lbl_col,
        lbl,
    );
    draw_text_4x5_right(canvas, "R", cg.ix + cg.col1_w, cg.bot_y + 2 * u, bal_lbl_col, lbl);

    let bal_y = cg.bot_y + 5 * lbl + 11 * u;
    for i in 0..13 {
        let dx = cg.ix + 6 * u + (i * (cg.col1_w - 12 * u)) / 12;
        let alpha = if i == 6 { 110 } else { 52 };
        canvas.fill_rect(
            dx - u,
            bal_y - u,
            dx + u + 1,
            bal_y + u + 1,
            ghost_rgba(tc.focus, alpha),
        );
    }

    let scale_sc = (lbl - 1).max(1);
    let scale_w = text_4x5_width("+10", scale_sc) + 5 * u;
    let fan_lbl_y = bal_y + 12 * u;
    let fan_y = fan_lbl_y + 5 * lbl + 6 * u;
    let fan_h = (cg.bot_y + cg.bot_h - fan_y - 2 * u).max(24);
    let inner_x = cg.ix + scale_w;
    let inner_w = (cg.col1_w - scale_w * 2).max(28);
    let fan_w = (inner_w - 6 * u) / 2;

    // `+10 / 0 / -10` scale labels flanking both shelving fans.
    let scale_col = Rgba::with_alpha(tc.focus, 150);
    for (txt, frac) in [("+10", 0.0_f32), ("0", 0.5_f32), ("-10", 1.0_f32)] {
        let sy = fan_y + (frac * (fan_h - 5 * scale_sc) as f32).round() as i32;
        draw_text_4x5_right(canvas, txt, inner_x - 3 * u, sy, scale_col, scale_sc);
        draw_text_4x5(canvas, txt, inner_x + inner_w + 3 * u, sy, scale_col, scale_sc);
    }
    draw_shelf_fan_ghosts(canvas, (inner_x, fan_y, fan_w, fan_h), false, focus_ghost);
    draw_shelf_fan_ghosts(
        canvas,
        (inner_x + inner_w - fan_w, fan_y, fan_w, fan_h),
        true,
        focus_ghost,
    );

    // === Bottom-Center (col2): Signal-flow schematic + VOLUME 0..10 bar ===
    let sg = SchematicGeom::compute(cg.col2_x, cg.bot_y, cg.col2_w, cg.bot_h, u, lbl);
    draw_schematic_geometry(canvas, &sg, focus_ghost);
    draw_volume_scale_static(canvas, &sg, tc);

    // === Bottom-Right (col3): Twin Reels + Large 14-seg Source + BPM/ROW + Knockout Tiles ===
    let (reel_r, reel_y, r1x, r2x, src_m, src_cap_y, src_cap_sc) = bottom_right_header_geom(cg);
    draw_reel(canvas, r1x as f32, reel_y as f32, reel_r as f32, 0.0, play_ghost);
    draw_reel(canvas, r2x as f32, reel_y as f32, reel_r as f32, 0.0, play_ghost);
    canvas.draw_hline(r1x, r2x, reel_y + reel_r, play_ghost);

    draw_text_4x5_right(
        canvas,
        "SOURCE",
        cg.col3_x + cg.col3_w,
        src_cap_y,
        Rgba::with_alpha(tc.focus, 165),
        src_cap_sc,
    );
    draw_seg14_str(canvas, "*******", src_m, ghost_rgba(tc.focus, 22));

    let mid_line_y = (reel_y + reel_r).max(src_m.y + src_m.h) + 10 * u;
    let tiles_y = mid_line_y + 5 * lbl + 8 * u;
    let tiles_h = (cg.bot_y + cg.bot_h - tiles_y - 2 * u).max(0);
    draw_annunciator_bank(
        canvas,
        (cg.col3_x, tiles_y, cg.col3_w, tiles_h),
        u,
        lbl,
        tc,
        glass,
        None,
    );
}

fn bottom_right_header_geom(cg: &ConsoleGeom) -> (i32, i32, i32, i32, Seg14Metrics, i32, i32) {
    let u = cg.u;
    let cap_sc = (cg.lbl - 1).max(1);
    let src_cap_y = cg.bot_y + u;
    let src_y = src_cap_y + 5 * cap_sc + 5 * u;

    // Reels sit on the left (~26% of col3_w); 7-slot 14-seg Source sits on the right (~70%).
    let reel_r = ((cg.bot_h as f32 * 0.13).round() as i32)
        .min((cg.col3_w as f32 * 0.068).round() as i32)
        .clamp(6 * u, 22 * u);
    let r1x = cg.col3_x + reel_r + 2 * u;
    let r2x = r1x + (reel_r as f32 * 2.45).round() as i32;
    let reels_right = r2x + reel_r + 10 * u;

    let avail_w = (cg.col3_x + cg.col3_w - reels_right).max(48);
    let max_h = ((cg.bot_h as f32 * 0.30).round() as i32).clamp(16 * u, 56 * u);
    let mut h = max_h;
    let mut cw = ((h as f32) * 0.54).round() as i32;
    let mut gap = ((cw as f32) * 0.28).round().max(3.0 * u as f32) as i32;
    let total_w = seg14_str_width(7, cw, gap);
    if total_w > avail_w {
        let s = avail_w as f32 / total_w.max(1) as f32;
        h = ((h as f32 * s).floor() as i32).max(12);
        cw = ((cw as f32 * s).floor() as i32).max(5);
        gap = ((gap as f32 * s).floor() as i32).max(2);
    }
    let w = seg14_str_width(7, cw, gap);
    let sx = cg.col3_x + cg.col3_w - w;
    let reel_y = src_y + h / 2;
    (
        reel_r,
        reel_y,
        r1x,
        r2x,
        Seg14Metrics {
            x: sx,
            y: src_y,
            cw,
            h,
            gap,
        },
        src_cap_y,
        cap_sc,
    )
}

fn draw_top_lit(emit: &mut PixelCanvas, cg: &ConsoleGeom, tc: &ThemeColors, frame: &VfdFrame<'_>) {
    let u = cg.u;
    let lbl = cg.lbl;
    let tel = frame.tel;
    let playing = tel.status == SignalStatus::Playing;
    let paused = tel.status == SignalStatus::Paused;
    let loaded = playing || paused;
    let clipping = frame.bal.clip_hold_secs > 0.0;
    let glass = glass_bg_rgb(tc);

    // Top-left hero counter: PLAY TIME (`00:14`) + ORD (`02`).
    let time_col = if paused {
        Rgba::rgb(tc.warning)
    } else if loaded {
        Rgba::rgb(tc.text)
    } else {
        Rgba::with_alpha(tc.text, 95)
    };
    let time_str = if loaded {
        format_vfd_mmss(tel.playback_secs)
    } else {
        "00:00".to_owned()
    };
    draw_seg7_str(
        emit,
        &time_str,
        cg.ix,
        cg.cnt_y,
        cg.cnt_w,
        cg.cnt_h,
        time_col,
    );
    if let Some(ord) = tel.tracker_order.filter(|_| loaded) {
        let ord_str = format!("{:02}", ord % 100);
        draw_seg7_str(
            emit,
            &ord_str,
            cg.ord_x,
            cg.cnt_y + cg.cnt_h - cg.ord_h,
            cg.ord_w,
            cg.ord_h,
            time_col,
        );
    }

    // Bottom left status (`PLAY`/`HOLD`/`CLIP`/`PAUSE`/`STOP`) + sample rate (`48.0 KHZ`).
    let hold_active = playing && (frame.bal.peak_db[0] > -39.0 || frame.bal.peak_db[1] > -39.0);
    let (state_txt, state_rgba) = if tel.frozen {
        ("FREEZE", Rgba::rgb(tc.warning))
    } else if paused {
        ("PAUSE", Rgba::rgb(tc.warning))
    } else if clipping {
        ("CLIP", Rgba::rgb(tc.error))
    } else if tel.muted && playing {
        ("MUTE", Rgba::rgb(tc.warning))
    } else if hold_active {
        ("HOLD", Rgba::rgb(tc.text))
    } else if playing {
        ("PLAY", Rgba::rgb(tc.playing))
    } else {
        ("STOP", Rgba::with_alpha(tc.muted, 150))
    };
    draw_text_4x5(emit, state_txt, cg.ix, cg.top_foot_y, state_rgba, lbl);

    if tel.sample_rate > 0 {
        let sr = format!("{:.1} KHZ", tel.sample_rate as f32 / 1000.0);
        let right_edge = (cg.ord_x + seg7_str_width("88", cg.ord_w)).min(cg.ix + cg.col1_w);
        if text_4x5_width(state_txt, lbl) + text_4x5_width(&sr, lbl) + 6 * u <= right_edge - cg.ix
        {
            draw_text_4x5_right(
                emit,
                &sr,
                right_edge,
                cg.top_foot_y,
                Rgba::with_alpha(tc.text, if loaded { 215 } else { 110 }),
                lbl,
            );
        }
    }

    // LOW / MID / HIGH 3-band spectral energy strips over red 0..+6 zone.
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
    let strip_y0 = cg.iy + 5 * lbl + 2 * u;
    let strip_y1 = strip_y0 + (3 * u).max(2);
    for (i, band_lbl) in ["LOW", "MID", "HIGH"].iter().enumerate() {
        let e = if playing { energies[i] } else { 0.0 };
        let frac = ((e - 0.24) / 0.56).clamp(0.0, 1.0);
        if frac > 0.04 {
            let lx = cg.zero_x + i as i32 * (lmh_w + 4 * u);
            let lbl_alpha = if e > 0.54 {
                255
            } else {
                (90.0 + frac * 165.0).round() as u8
            };
            draw_text_4x5_centered(
                emit,
                band_lbl,
                lx + lmh_w / 2,
                cg.iy + u,
                Rgba::with_alpha(tc.error, lbl_alpha),
                lbl,
            );
            let fill_w = (lmh_w as f32 * frac).round().max(2.0) as i32;
            emit.fill_rect(lx, strip_y0, lx + fill_w, strip_y1, Rgba::rgb(tc.error));
        }
    }

    // 13-pill L & R Peak Level Meter.
    for (i, &(thresh, _)) in CONSOLE_MARKS.iter().enumerate() {
        let sx = cg.pills_x + (i as f32 * (cg.pill_w + cg.pill_gap)).round() as i32;
        let ex = sx + cg.pill_w.round() as i32;
        let col = if thresh >= 0.0 { tc.error } else { tc.text };
        let next_t = CONSOLE_MARKS.get(i + 1).map_or(f32::INFINITY, |m| m.0);
        for (ch, row_y) in [(0, cg.l_row_y), (1, cg.r_row_y)] {
            let on = frame.bal.vu_db[ch] >= thresh;
            let pk = frame.bal.peak_db[ch] >= thresh && frame.bal.peak_db[ch] < next_t;
            if on || pk {
                let a = if on { 255 } else { 195 };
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

    // STEREO / MONO + LOUD NORM knockout badge.
    if playing && frame.bal.corr >= 0.985 {
        draw_text_4x5(
            emit,
            "MONO",
            cg.pills_x + text_4x5_width("STEREO", lbl) + 10 * u,
            cg.top_foot_y,
            Rgba::rgb(tc.text),
            lbl,
        );
    } else if playing {
        draw_text_4x5(emit, "STEREO", cg.pills_x, cg.top_foot_y, Rgba::rgb(tc.text), lbl);
    }

    let norm_active = loaded && tel.master_dsp.loudness_norm;
    let lim_active = playing && clipping;
    if norm_active || lim_active {
        let badge_w = text_4x5_width("LIM", lbl) + 8 * u;
        let badge_h = 5 * lbl + 4 * u;
        let badge_x = cg.pills_x + cg.pills_w - badge_w;
        let badge_y = cg.top_foot_y - 2 * u;
        let (tag, col) = if lim_active {
            ("LIM", tc.error)
        } else {
            ("ON", tc.text)
        };
        draw_text_4x5_right(
            emit,
            "LOUD NORM",
            badge_x - 6 * u,
            cg.top_foot_y,
            Rgba::rgb(col),
            lbl,
        );
        draw_knockout_badge(
            emit,
            (badge_x, badge_y, badge_w, badge_h),
            tag,
            lbl,
            col,
            glass,
            true,
        );
    }
}

fn draw_eq_lit(emit: &mut PixelCanvas, cg: &ConsoleGeom, tc: &ThemeColors, frame: &VfdFrame<'_>) {
    let u = cg.u;
    let lbl = cg.lbl;
    let tel = frame.tel;
    let playing = tel.status == SignalStatus::Playing;
    let paused = tel.status == SignalStatus::Paused;
    let loaded = playing || paused;
    let glass = glass_bg_rgb(tc);
    let (b_gap, b_w, s_gap, s_h) = cg.eq_metrics();

    // Flanking red center pips light bright when playing.
    if playing {
        let ref_y = cg.mid_y + cg.eq_h / 2;
        emit.fill_rect(
            cg.eq_x - 4 * u,
            ref_y - u,
            cg.eq_x - 2 * u,
            ref_y + u + 1,
            Rgba::rgb(tc.error),
        );
        emit.fill_rect(
            cg.eq_x + cg.eq_w + 2 * u,
            ref_y - u,
            cg.eq_x + cg.eq_w + 4 * u,
            ref_y + u + 1,
            Rgba::rgb(tc.error),
        );
    }

    // 20-band x 18-slice amber spectrum bars with bright phosphor peak-hold caps.
    let peak_cap_rgb = lerp_rgb(tc.warning, tc.text, 0.35);
    for b in 0..EQ_BANDS {
        let bx = cg.eq_x + (b as f32 * (b_w + b_gap as f32)).round() as i32;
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
            let is_bar = s < lit_n;
            let is_peak = pk_idx == Some(s) && !is_bar;
            if is_bar || is_peak {
                let sy = cg.mid_y + ((EQ_SLICES - 1 - s) as f32 * (s_h + s_gap)).round() as i32;
                let sey = (sy + s_h.round() as i32).max(sy + 1);
                let col = if is_peak {
                    Rgba::rgb(peak_cap_rgb)
                } else {
                    Rgba::rgb(tc.warning)
                };
                emit.fill_rect(bx, sy, bex, sey, col);
            }
        }
    }

    // Large 14-segment Dominant Frequency readout.
    let (d14, _cap_y, _dom_cap_sc) = cg.dom_seg14();
    if playing {
        let dom_txt = format_dom_seg14(frame.bal.dom_hz);
        draw_seg14_str(emit, &dom_txt, d14, Rgba::rgb(tc.warning));
    }

    // Live Phase correlation meter + EQ/FX knockout pills.
    let phase_div_y = d14.y + d14.h + 10 * u;
    if phase_div_y + 30 * u <= cg.mid_y + cg.mid_h {
        let phase_y = phase_div_y + 8 * u;
        let bar_y = phase_y + 5 * lbl + 6 * u;
        let bar_h = (5 * lbl).clamp(6, 12);
        if playing {
            let steps = 11i32;
            let step_gap = (2 * u).max(2);
            let sw = ((cg.dom_w - (steps - 1) * step_gap) as f32 / steps as f32).max(2.0);
            let act = (((frame.bal.corr + 1.0) * 0.5) * (steps - 1) as f32)
                .round()
                .clamp(0.0, (steps - 1) as f32) as i32;
            let sx = cg.dom_x + (act as f32 * (sw + step_gap as f32)).round() as i32;
            let ex = sx + sw.round() as i32;
            let ccol = if frame.bal.corr < -0.1 {
                tc.error
            } else {
                tc.focus
            };
            draw_text_4x5(emit, "PHASE", cg.dom_x, phase_y, Rgba::rgb(ccol), lbl);
            draw_text_4x5_right(
                emit,
                &format!("{:+.2}", frame.bal.corr),
                cg.dom_x + cg.dom_w,
                phase_y,
                Rgba::rgb(ccol),
                lbl,
            );
            emit.fill_rect(sx, bar_y - u, ex + 1, bar_y + bar_h + u, Rgba::rgb(ccol));
        }

        let cap_sc = (lbl - 1).max(1);
        let tick_y = bar_y + bar_h + 5 * u;
        let pills_top = tick_y + 5 * cap_sc + 10 * u;
        let pills_avail = (cg.mid_y + cg.mid_h) - pills_top;
        if pills_avail >= 12 * u {
            let p_h = pills_avail.min(5 * lbl + 14 * u).max(11 * u);
            let p_y = pills_top + (pills_avail - p_h) / 2;
            let p_gap = 6 * u;
            let p_w = (cg.dom_w - p_gap) / 2;
            let dsp = tel.master_dsp;
            let eq_on = loaded && dsp.eq_enabled;
            let cho_pct = (dsp.chorus_mix.clamp(0.0, 1.0) * 100.0).round() as u32;
            let rev_pct = (dsp.reverb_mix.clamp(0.0, 1.0) * 100.0).round() as u32;
            let fx_on = loaded && (cho_pct > 0 || rev_pct > 0);
            if eq_on {
                draw_knockout_badge(
                    emit,
                    (cg.dom_x, p_y, p_w, p_h),
                    "EQ ON",
                    lbl,
                    tc.warning,
                    glass,
                    true,
                );
            }
            if fx_on {
                let fx_txt: Cow<'static, str> = match (cho_pct > 0, rev_pct > 0) {
                    (true, true) => Cow::Borrowed("CHO+REV"),
                    (false, true) => Cow::Owned(format!("REV {rev_pct}%")),
                    (true, false) => Cow::Owned(format!("CHO {cho_pct}%")),
                    (false, false) => Cow::Borrowed("FX OFF"),
                };
                draw_knockout_badge(
                    emit,
                    (cg.dom_x + p_w + p_gap, p_y, p_w, p_h),
                    &fx_txt,
                    lbl,
                    tc.focus,
                    glass,
                    true,
                );
            }
        }
    }
}

fn draw_bottom_lit(emit: &mut PixelCanvas, cg: &ConsoleGeom, tc: &ThemeColors, frame: &VfdFrame<'_>) {
    let u = cg.u;
    let lbl = cg.lbl;
    let tel = frame.tel;
    let playing = tel.status == SignalStatus::Playing;
    let paused = tel.status == SignalStatus::Paused;
    let loaded = playing || paused;
    let clipping = frame.bal.clip_hold_secs > 0.0;
    let glass = glass_bg_rgb(tc);

    // === Bottom-Left (col1): BALANCE + BASS/MID/TREB curves ===
    if loaded {
        let l_col = if playing && frame.bal.balance < -0.06 {
            Rgba::rgb(tc.playing)
        } else {
            Rgba::with_alpha(tc.focus, 225)
        };
        let r_col = if playing && frame.bal.balance > 0.06 {
            Rgba::rgb(tc.playing)
        } else {
            Rgba::with_alpha(tc.focus, 225)
        };
        draw_text_4x5(emit, "L", cg.ix, cg.bot_y + 2 * u, l_col, lbl);
        draw_text_4x5_centered(
            emit,
            "BALANCE",
            cg.ix + cg.col1_w / 2,
            cg.bot_y + 2 * u,
            Rgba::with_alpha(tc.focus, if playing { 235 } else { 170 }),
            lbl,
        );
        draw_text_4x5_right(emit, "R", cg.ix + cg.col1_w, cg.bot_y + 2 * u, r_col, lbl);
    }

    // Double-block balance indicator (`||`).
    let bal_y = cg.bot_y + 5 * lbl + 11 * u;
    let active_bal = (((frame.bal.balance + 1.0) * 0.5) * 12.0)
        .round()
        .clamp(0.0, 12.0) as i32;
    let bdx = cg.ix + 6 * u + (active_bal * (cg.col1_w - 12 * u)) / 12;
    let pip_col = if playing {
        Rgba::rgb(tc.playing)
    } else {
        Rgba::with_alpha(tc.focus, 150)
    };
    let pip_w = (2 * u).max(2);
    let pip_h = (3 * u).max(3);
    emit.fill_rect(bdx - pip_w - u, bal_y - pip_h, bdx - u, bal_y + pip_h + 1, pip_col);
    emit.fill_rect(bdx + u, bal_y - pip_h, bdx + pip_w + u, bal_y + pip_h + 1, pip_col);

    // BASS / MID / TREB curves wired to MasterDspConfig.
    let scale_sc = (lbl - 1).max(1);
    let scale_w = text_4x5_width("+10", scale_sc) + 5 * u;
    let fan_lbl_y = bal_y + 12 * u;
    let fan_y = fan_lbl_y + 5 * lbl + 6 * u;
    let fan_h = (cg.bot_y + cg.bot_h - fan_y - 2 * u).max(24);
    let inner_x = cg.ix + scale_w;
    let inner_w = (cg.col1_w - scale_w * 2).max(28);
    let fan_w = (inner_w - 6 * u) / 2;

    let eq_on = tel.master_dsp.eq_enabled;
    let bass_lbl: Cow<'static, str> = if eq_on {
        Cow::Owned(format!("BASS {:+.0}", tel.master_dsp.eq_low_db))
    } else {
        Cow::Borrowed("BASS")
    };
    let treb_lbl: Cow<'static, str> = if eq_on {
        Cow::Owned(format!("TREB {:+.0}", tel.master_dsp.eq_high_db))
    } else {
        Cow::Borrowed("TREB")
    };
    let eq_lbl_col = if eq_on {
        Rgba::rgb(tc.playing)
    } else {
        Rgba::with_alpha(tc.focus, 175)
    };
    let fan_col = if eq_on {
        Rgba::rgb(tc.playing)
    } else {
        Rgba::with_alpha(tc.focus, 165)
    };
    let mut tone_sc = lbl;
    while tone_sc > 1
        && text_4x5_width(&bass_lbl, tone_sc) + text_4x5_width(&treb_lbl, tone_sc) + 8 * u
            > cg.col1_w
    {
        tone_sc -= 1;
    }
    let mid_lbl: Cow<'static, str> = if eq_on {
        Cow::Owned(format!("MID {:+.0}", tel.master_dsp.eq_mid_db))
    } else {
        Cow::Borrowed("FLAT")
    };
    let show_mid = text_4x5_width(&bass_lbl, tone_sc)
        + text_4x5_width(&mid_lbl, tone_sc)
        + text_4x5_width(&treb_lbl, tone_sc)
        + 12 * u
        <= cg.col1_w;
    let lbl_draw_y = fan_lbl_y + (5 * lbl - 5 * tone_sc) / 2;
    if show_mid {
        draw_text_4x5(emit, &bass_lbl, cg.ix, lbl_draw_y, eq_lbl_col, tone_sc);
        draw_text_4x5_centered(
            emit,
            &mid_lbl,
            cg.ix + cg.col1_w / 2,
            lbl_draw_y,
            eq_lbl_col,
            tone_sc,
        );
        draw_text_4x5_right(emit, &treb_lbl, cg.ix + cg.col1_w, lbl_draw_y, eq_lbl_col, tone_sc);
    } else {
        draw_text_4x5_centered(
            emit,
            &bass_lbl,
            inner_x + fan_w / 2,
            lbl_draw_y,
            eq_lbl_col,
            tone_sc,
        );
        draw_text_4x5_centered(
            emit,
            &treb_lbl,
            inner_x + inner_w - fan_w / 2,
            lbl_draw_y,
            eq_lbl_col,
            tone_sc,
        );
    }
    draw_shelf_fan_active(
        emit,
        (inner_x, fan_y, fan_w, fan_h),
        false,
        tel.master_dsp.eq_low_db,
        eq_on,
        fan_col,
    );
    draw_shelf_fan_active(
        emit,
        (inner_x + inner_w - fan_w, fan_y, fan_w, fan_h),
        true,
        tel.master_dsp.eq_high_db,
        eq_on,
        fan_col,
    );

    // === Bottom-Center (col2): Signal-flow schematic + VOLUME 0..10 ===
    let sg = SchematicGeom::compute(cg.col2_x, cg.bot_y, cg.col2_w, cg.bot_h, u, lbl);
    draw_schematic_lit(emit, &sg, tc, frame, clipping);
    draw_volume_scale_lit(emit, &sg, tc, frame);

    // === Bottom-Right (col3): Reels + Large 14-seg Source + BPM/ROW + Knockout Tiles ===
    let (reel_r, reel_y, r1x, r2x, src_m, _src_cap_y, _src_cap_sc) = bottom_right_header_geom(cg);
    let angle = if tel.reduced_motion {
        0.0
    } else {
        (tel.playback_secs * 2.1) as f32
    };
    let reel_col = if paused {
        Rgba::with_alpha(tc.warning, 215)
    } else if playing {
        Rgba::rgb(tc.playing)
    } else {
        Rgba::with_alpha(tc.playing, 95)
    };
    draw_reel(emit, r1x as f32, reel_y as f32, reel_r as f32, angle, reel_col);
    draw_reel(
        emit,
        r2x as f32,
        reel_y as f32,
        reel_r as f32,
        angle * 1.12,
        reel_col,
    );
    emit.draw_hline(r1x, r2x, reel_y + reel_r, reel_col);

    // Large 14-segment active audio engine readout.
    let src_code = short_engine_code(tel.engine_label, loaded);
    let src_padded = format!("{src_code:>7}");
    let src_col = if paused {
        Rgba::rgb(tc.warning)
    } else if loaded {
        Rgba::rgb(tc.focus)
    } else {
        Rgba::with_alpha(tc.focus, 110)
    };
    draw_seg14_str(emit, &src_padded, src_m, src_col);

    // BPM / ROW tracker telemetry strip right above the annunciator tiles.
    let mid_line_y = (reel_y + reel_r).max(src_m.y + src_m.h) + 10 * u;
    if loaded {
        let col = Rgba::with_alpha(if paused { tc.warning } else { tc.playing }, 235);
        if let Some(bpm) = tel.tracker_bpm {
            draw_text_4x5(emit, &format!("BPM {bpm:03}"), cg.col3_x, mid_line_y, col, lbl);
        }
        if let Some(row) = tel.tracker_row {
            draw_text_4x5_right(
                emit,
                &format!("ROW {row:02}"),
                cg.col3_x + cg.col3_w,
                mid_line_y,
                col,
                lbl,
            );
        }
    }

    // 2x3 solid-fill knockout status tiles.
    let tiles_y = mid_line_y + 5 * lbl + 8 * u;
    let tiles_h = (cg.bot_y + cg.bot_h - tiles_y - 2 * u).max(0);
    draw_annunciator_bank(
        emit,
        (cg.col3_x, tiles_y, cg.col3_w, tiles_h),
        u,
        lbl,
        tc,
        glass,
        Some(frame),
    );
}

/// Renders the 2x3 status tile bank (static ghosts when `frame.is_none()`, solid knockout tiles
/// when active) filling the lower half of the bottom-right deck bay.
fn draw_annunciator_bank(
    canvas: &mut PixelCanvas,
    rect: (i32, i32, i32, i32),
    u: i32,
    lbl: i32,
    tc: &ThemeColors,
    glass: [u8; 3],
    frame: Option<&VfdFrame<'_>>,
) {
    let (rx, ry, rw, rh) = rect;
    if rw < 56 * u || rh < 16 * u {
        return;
    }
    let cols = 3i32;
    let gap_x = (5 * u).max(4);
    let gap_y = (6 * u).max(5);
    let cell_w = (rw - gap_x * (cols - 1)) / cols;
    let pill_h = ((rh - gap_y) / 2).clamp(9 * u, 5 * lbl + 18 * u);
    let total_h = pill_h * 2 + gap_y;
    let start_y = ry + (rh - total_h).max(0) / 2;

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
        if frame.is_some_and(|f| f.tel.recording) {
            ("REC", true, tc.error)
        } else {
            ("OVR", frame.is_some_and(|f| f.tel.track_override), tc.focus)
        },
    ];

    for (i, &(text, on, col)) in badges.iter().enumerate() {
        let c = (i as i32) % cols;
        let r = (i as i32) / cols;
        let bx = rx + c * (cell_w + gap_x);
        let by = start_y + r * (pill_h + gap_y);
        if by + pill_h > ry + rh + 2 {
            break;
        }
        if frame.is_none() {
            if i != 0 {
                draw_knockout_badge(canvas, (bx, by, cell_w, pill_h), text, lbl, col, glass, false);
            } else {
                // Draw static frame only for slot 0 so live text ("REPEAT" / "REP 1" / "REP ALL")
                // never double-draws over itself.
                let rad = (pill_h / 5).clamp(1, 3);
                canvas.fill_rounded_rect(bx, by, bx + cell_w, by + pill_h, rad, ghost_rgba(col, 18));
                canvas.stroke_rounded_rect(
                    bx,
                    by,
                    bx + cell_w,
                    by + pill_h,
                    rad,
                    ghost_rgba(col, 62),
                );
            }
        } else if on {
            draw_knockout_badge(canvas, (bx, by, cell_w, pill_h), text, lbl, col, glass, true);
        } else if i == 0 {
            let mut sc = lbl;
            while sc > 1 && (text_4x5_width(text, sc) + 4 * sc > cell_w || 5 * sc + 2 * sc > pill_h)
            {
                sc -= 1;
            }
            draw_text_4x5_centered(
                canvas,
                text,
                bx + cell_w / 2,
                by + (pill_h - 5 * sc) / 2,
                ghost_rgba(col, 115),
                sc,
            );
        }
    }
}

/// Stepped double-line `VOLUME 0..10` bar beside the schematic `VOL` block.
fn draw_volume_scale_static(canvas: &mut PixelCanvas, sg: &SchematicGeom, tc: &ThemeColors) {
    let sc = (sg.lbl - 1).max(1);
    let steps = 11i32;
    let gap = (4 * sg.u).max(3);
    let seg_w = ((sg.vol_bar_w - gap * (steps - 1)) as f32 / steps as f32).max(2.0);
    let hdr_y = sg.vol_bar_y - 2 * sg.u;
    let num_y = hdr_y + 5 * sc + 7 * sg.u;
    let bar_y = num_y + 5 * sc + 5 * sg.u;
    let line_h = (2 * sg.u).max(1);

    draw_text_4x5_centered(
        canvas,
        "VOLUME",
        sg.vol_bar_x + sg.vol_bar_w / 2,
        hdr_y,
        Rgba::with_alpha(tc.focus, 155),
        sc,
    );
    let ghost_bar = ghost_rgba(tc.focus, 34);
    for i in 0..steps {
        let sx = sg.vol_bar_x + (i as f32 * (seg_w + gap as f32)).round() as i32;
        let ex = sx + seg_w.round() as i32;
        let num = i.to_string();
        if text_4x5_width(&num, sc) as f32 <= seg_w + gap as f32 - 2.0 || i % 2 == 0 {
            draw_text_4x5_centered(
                canvas,
                &num,
                (sx + ex) / 2,
                num_y,
                Rgba::with_alpha(tc.focus, 150),
                sc,
            );
        }
        // Double parallel phosphor bars.
        canvas.fill_rect(sx, bar_y, ex, bar_y + line_h, ghost_bar);
        canvas.fill_rect(
            sx,
            bar_y + line_h + sg.u + 1,
            ex,
            bar_y + line_h * 2 + sg.u + 1,
            ghost_bar,
        );
    }
}

fn draw_volume_scale_lit(
    emit: &mut PixelCanvas,
    sg: &SchematicGeom,
    tc: &ThemeColors,
    frame: &VfdFrame<'_>,
) {
    let tel = frame.tel;
    let loaded = matches!(tel.status, SignalStatus::Playing | SignalStatus::Paused);
    if !loaded {
        return;
    }
    let sc = (sg.lbl - 1).max(1);
    let steps = 11i32;
    let gap = (4 * sg.u).max(3);
    let seg_w = ((sg.vol_bar_w - gap * (steps - 1)) as f32 / steps as f32).max(2.0);
    let hdr_y = sg.vol_bar_y - 2 * sg.u;
    let num_y = hdr_y + 5 * sc + 7 * sg.u;
    let bar_y = num_y + 5 * sc + 5 * sg.u;
    let line_h = (2 * sg.u).max(1);

    let lit_count = if tel.muted {
        0
    } else {
        ((tel.gain.clamp(0.0, 1.5) * 10.0).round() as i32).clamp(0, 10) + 1
    };
    let bar_col = if tel.muted {
        Rgba::rgb(tc.warning)
    } else {
        Rgba::rgb(tc.focus)
    };
    for i in 0..lit_count.min(steps) {
        let sx = sg.vol_bar_x + (i as f32 * (seg_w + gap as f32)).round() as i32;
        let ex = sx + seg_w.round() as i32;
        let col = if i >= 10 && tel.gain > 1.05 {
            Rgba::rgb(tc.warning)
        } else {
            bar_col
        };
        emit.fill_rect(sx, bar_y, ex, bar_y + line_h, col);
        emit.fill_rect(
            sx,
            bar_y + line_h + sg.u + 1,
            ex,
            bar_y + line_h * 2 + sg.u + 1,
            col,
        );
    }
}

fn shelf_curve_points(rect: (i32, i32, i32, i32), mirror: bool, step: i32) -> [(f32, f32); 4] {
    let (x, y, w, h) = rect;
    let mid = y as f32 + h as f32 * 0.5;
    let frac = (step as f32 / 6.0) * 2.0 - 1.0;
    let oy = mid + frac * (h as f32 * 0.46);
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
    canvas.draw_bezier_stroke(p0, p1, p2, p3, 1.8, col);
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
        canvas.stroke_path(&path, 1.4, col, LineJoin::Miter, LineCap::Butt);
    }
}

fn draw_schematic_geometry(canvas: &mut PixelCanvas, sg: &SchematicGeom, col: Rgba) {
    for (x, y, w) in [
        (sg.src_x, sg.row1_y, sg.src_w),
        (sg.eq_x, sg.row1_y, sg.eq_w),
        (sg.fx_x, sg.row1_y, sg.fx_w),
        (sg.norm_x, sg.row1_y, sg.norm_w),
        (sg.vol_x, sg.row2_y, sg.vol_w),
    ] {
        draw_parallelogram(canvas, x, y, w, sg.box_h, sg.skew, col);
    }
    draw_upper_traces(canvas, sg, col);
    draw_output_bus_and_amp(canvas, sg, col);
    draw_speaker_branch(canvas, sg, false, col);
    draw_speaker_branch(canvas, sg, true, col);
}

fn draw_upper_traces(canvas: &mut PixelCanvas, sg: &SchematicGeom, col: Rgba) {
    let r1_mid = sg.row1_y + sg.box_h * 0.5;
    let r2_mid = sg.row2_y + sg.box_h * 0.5;
    let mut pb = PathBuilder::new();

    // Row 1 L -> R: SRC -> EQ -> FX -> NORM
    pb.move_to(sg.src_x + sg.src_w + sg.skew * 0.5 + 0.5, r1_mid + 0.5);
    pb.line_to(sg.eq_x + sg.skew * 0.5 + 0.5, r1_mid + 0.5);
    pb.move_to(sg.eq_x + sg.eq_w + sg.skew * 0.5 + 0.5, r1_mid + 0.5);
    pb.line_to(sg.fx_x + sg.skew * 0.5 + 0.5, r1_mid + 0.5);
    pb.move_to(sg.fx_x + sg.fx_w + sg.skew * 0.5 + 0.5, r1_mid + 0.5);
    pb.line_to(sg.norm_x + sg.skew * 0.5 + 0.5, r1_mid + 0.5);

    // Clean vertical link from NORM (Row 1 right) straight down into VOL (Row 2 right).
    let norm_cx = sg.norm_x + sg.norm_w * 0.5;
    pb.move_to(norm_cx + 0.5, sg.row1_y + sg.box_h + 0.5);
    pb.line_to(norm_cx + 0.5, sg.row2_y + 0.5);

    // Short horizontal link from stepped VOLUME scale right edge into VOL left edge.
    pb.move_to((sg.vol_bar_x + sg.vol_bar_w) as f32 + 3.5, r2_mid + 0.5);
    pb.line_to(sg.vol_x + sg.skew * 0.5 + 0.5, r2_mid + 0.5);

    if let Some(path) = pb.finish() {
        canvas.stroke_path(&path, 1.35, col, LineJoin::Miter, LineCap::Butt);
    }
}

fn draw_output_bus_and_amp(canvas: &mut PixelCanvas, sg: &SchematicGeom, col: Rgba) {
    let mut pb = PathBuilder::new();

    // Right-side signal bus from right edge of VOLUME bar down into the AMP triangle input.
    let tap_x = sg.bus_right_x;
    let tap_y = sg.row2_y + sg.box_h + 1.0;
    pb.move_to(tap_x + 0.5, tap_y + 0.5);
    pb.line_to(tap_x + 0.5, sg.spk_mid + 0.5);
    pb.line_to(sg.amp_r + 0.5, sg.spk_mid + 0.5);

    // Left-pointing op-amp triangle (`AMP` / `CLIP`).
    pb.move_to(sg.amp_r + 0.5, sg.spk_mid - sg.tri_h * 0.5 + 0.5);
    pb.line_to(sg.amp_r + 0.5, sg.spk_mid + sg.tri_h * 0.5 + 0.5);
    pb.line_to(sg.amp_l + 0.5, sg.spk_mid + 0.5);
    pb.close();

    // Output stem from AMP apex into speaker Y-split.
    pb.move_to(sg.amp_l + 0.5, sg.spk_mid + 0.5);
    pb.line_to(sg.split_x + 0.5, sg.spk_mid + 0.5);

    if let Some(path) = pb.finish() {
        canvas.stroke_path(&path, 1.4, col, LineJoin::Miter, LineCap::Butt);
    }
}

fn draw_speaker_branch(canvas: &mut PixelCanvas, sg: &SchematicGeom, is_right: bool, col: Rgba) {
    let sy = if is_right { sg.bot_sy } else { sg.top_sy };
    let mut pb = PathBuilder::new();
    pb.move_to(sg.split_x + 0.5, sg.spk_mid + 0.5);
    pb.line_to(sg.y_knee_x + 0.5, sy + 0.5);
    pb.line_to(sg.cone_r + 0.5, sy + 0.5);

    // Speaker magnet box + flared trapezoidal cone (single clean closed outline).
    pb.move_to(sg.cone_r + 0.5, sy - sg.mag_hh + 0.5);
    pb.line_to(sg.cone_r + 0.5, sy + sg.mag_hh + 0.5);
    pb.line_to(sg.cone_mid + 0.5, sy + sg.mag_hh + 0.5);
    pb.line_to(sg.cone_l + 0.5, sy + sg.cone_hh + 0.5);
    pb.line_to(sg.cone_l + 0.5, sy - sg.cone_hh + 0.5);
    pb.line_to(sg.cone_mid + 0.5, sy - sg.mag_hh + 0.5);
    pb.close();

    if let Some(path) = pb.finish() {
        canvas.stroke_path(&path, 1.4, col, LineJoin::Miter, LineCap::Butt);
    }
}

fn draw_schematic_lit(
    emit: &mut PixelCanvas,
    sg: &SchematicGeom,
    tc: &ThemeColors,
    frame: &VfdFrame<'_>,
    clipping: bool,
) {
    let tel = frame.tel;
    let playing = tel.status == SignalStatus::Playing;
    let paused = tel.status == SignalStatus::Paused;
    let loaded = playing || paused;
    let active_out = playing && !tel.muted;
    let dsp = tel.master_dsp;

    // 1. SRC
    let src_lbl = if loaded { "DECODE" } else { "IDLE" };
    let src_col = if paused { tc.warning } else { tc.focus };
    sg.draw_node(emit, (sg.src_x, sg.row1_y, sg.src_w), src_lbl, loaded, src_col);

    // 2. EQ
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

    // 3. FX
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

    // 4. NORM / LIMIT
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
        (sg.norm_x, sg.row1_y, sg.norm_w),
        &norm_lbl,
        norm_on,
        norm_col,
    );

    // 5. VOL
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
    sg.draw_node(emit, (sg.vol_x, sg.row2_y, sg.vol_w), &vol_lbl, loaded, vol_col);

    if playing {
        draw_upper_traces(emit, sg, Rgba::with_alpha(tc.focus, 230));
    }

    if active_out {
        let bus_col = if clipping {
            Rgba::rgb(tc.error)
        } else {
            Rgba::with_alpha(tc.focus, 230)
        };
        draw_output_bus_and_amp(emit, sg, bus_col);
    }

    // Live L (top) and R (bottom) speaker cones & branches.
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

    // `SPEAKERS` tucked cleanly inside the wider left half of the fork.
    let spk_mid = sg.spk_mid.round() as i32;
    let spk_sc = (sg.lbl - 1).max(1);
    let spk_lbl_col = if l_clip || r_clip {
        Rgba::rgb(tc.error)
    } else if l_hot || r_hot {
        Rgba::rgb(tc.playing)
    } else {
        Rgba::with_alpha(tc.focus, 125)
    };
    let spk_cx = (sg.cone_r + (sg.y_knee_x - sg.cone_r) * 0.56).round() as i32;
    if text_4x5_width("SPEAKERS", spk_sc) as f32 <= sg.y_knee_x - sg.cone_r + 6.0 {
        draw_text_4x5_centered(
            emit,
            "SPEAKERS",
            spk_cx,
            spk_mid - (5 * spk_sc) / 2,
            spk_lbl_col,
            spk_sc,
        );
    }

    // `AMP` / `CLIP` / `MUTE` inside the op-amp triangle.
    let amp_sc = (sg.lbl - 1).max(1);
    let (amp_txt, amp_col) = if active_out && clipping {
        ("CLIP", Rgba::rgb(tc.error))
    } else if playing && tel.muted {
        ("MUTE", Rgba::rgb(tc.warning))
    } else if active_out {
        ("AMP", Rgba::rgb(tc.playing))
    } else {
        ("AMP", Rgba::with_alpha(tc.focus, 115))
    };
    draw_text_4x5_centered(
        emit,
        amp_txt,
        sg.amp_lbl_x.round() as i32,
        spk_mid - (5 * amp_sc) / 2,
        amp_col,
        amp_sc,
    );

    // Output telemetry along the right-side bus (filling the space cleanly to the right of AMP).
    let bus_left = sg.amp_r + 10.0;
    let bus_w = sg.bus_right_x - bus_left - 8.0;
    if bus_w >= 48.0 {
        let bus_cx = ((bus_left + sg.bus_right_x - 6.0) * 0.5).round() as i32;
        let out_sc = sg.lbl;
        let bus_clip = active_out && (clipping || l_clip || r_clip);
        let status_txt = if loaded && tel.muted {
            "OUTPUT MUTED"
        } else if bus_clip {
            "OVERLOAD CLIP"
        } else if active_out {
            "STEREO OUTPUT"
        } else if paused {
            "OUTPUT PAUSED"
        } else {
            "OUTPUT STANDBY"
        };
        let status_col = if loaded && tel.muted {
            Rgba::rgb(tc.warning)
        } else if bus_clip {
            Rgba::rgb(tc.error)
        } else if active_out {
            Rgba::rgb(tc.focus)
        } else {
            Rgba::with_alpha(tc.focus, 120)
        };
        let mut s_sc = out_sc;
        while s_sc > 1 && text_4x5_width(status_txt, s_sc) as f32 > bus_w {
            s_sc -= 1;
        }
        draw_text_4x5_centered(
            emit,
            status_txt,
            bus_cx,
            spk_mid - 5 * s_sc - 5 * sg.u,
            status_col,
            s_sc,
        );

        let lr_txt = if active_out {
            format!(
                "L {:+.0} DB   R {:+.0} DB",
                frame.bal.vu_db[0].clamp(-40.0, 6.0),
                frame.bal.vu_db[1].clamp(-40.0, 6.0)
            )
        } else {
            "L -- DB   R -- DB".to_owned()
        };
        let mut db_sc = out_sc;
        while db_sc > 1 && text_4x5_width(&lr_txt, db_sc) as f32 > bus_w {
            db_sc -= 1;
        }
        let db_col = if bus_clip {
            Rgba::rgb(tc.error)
        } else if active_out {
            Rgba::rgb(tc.playing)
        } else {
            Rgba::with_alpha(tc.focus, 100)
        };
        draw_text_4x5_centered(emit, &lr_txt, bus_cx, spk_mid + 7 * sg.u, db_col, db_sc);
    }

    // `L` and `R` centered ON (inside) the flared speaker cones.
    let fork_h = sg.bot_sy - sg.top_sy;
    if fork_h >= 12.0 {
        let ch_sc = if sg.cone_hh >= 6.0 * sg.lbl as f32 {
            sg.lbl
        } else {
            1
        };
        let ch_cx = ((sg.cone_l + sg.cone_mid) * 0.5).round() as i32;
        let l_lbl_col = if l_clip {
            Rgba::rgb(tc.error)
        } else if l_hot {
            Rgba::rgb(tc.playing)
        } else {
            Rgba::with_alpha(tc.focus, 120)
        };
        let r_lbl_col = if r_clip {
            Rgba::rgb(tc.error)
        } else if r_hot {
            Rgba::rgb(tc.playing)
        } else {
            Rgba::with_alpha(tc.focus, 120)
        };
        draw_text_4x5_centered(
            emit,
            "L",
            ch_cx,
            sg.top_sy.round() as i32 - (5 * ch_sc) / 2,
            l_lbl_col,
            ch_sc,
        );
        draw_text_4x5_centered(
            emit,
            "R",
            ch_cx,
            sg.bot_sy.round() as i32 - (5 * ch_sc) / 2,
            r_lbl_col,
            ch_sc,
        );
    }
}
