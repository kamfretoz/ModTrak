use std::borrow::Cow;

use crate::ui::{
    palette::ThemeColors,
    pixel_canvas::{PixelCanvas, Rgba},
    player::SignalStatus,
};

use super::{
    VfdFrame, band_center_hz, format_hz_label, ghost_rgba,
    primitives::{DotMatrixRow, GlassRect, draw_text_4x5_centered, text_4x5_width},
    resample_band,
};

const PERSP_BANDS: usize = 16;
const PERSP_ROWS: usize = 12;

struct PerspectiveGeom {
    u: i32,
    marquee: DotMatrixRow,
    top_y: f32,
    bot_y: f32,
    top_x0: f32,
    top_w: f32,
    bot_x0: f32,
    bot_w: f32,
    left_x: i32,
    right_x: i32,
    side_w: i32,
    stack_y: i32,
    stack_step: i32,
    pip: i32,
    lbl_y: i32,
}

impl PerspectiveGeom {
    fn compute(g: GlassRect) -> Self {
        let u = g.ui_scale();
        let px = ((g.w as f32 * 0.036).round() as i32).max(14 * u);
        let py = ((g.h as f32 * 0.055).round() as i32).max(10 * u);
        let ix = g.x + px;
        let iy = g.y + py;
        let iw = (g.w - px * 2).max(140);
        let ih = (g.h - py * 2).max(70);

        // Top 4x5 dot-matrix marquee centered horizontally.
        let top_h = ((ih as f32) * 0.21).round() as i32;
        let step = (top_h / 6).clamp(3 * u, 9 * u);
        let dot = ((step as f32) * 0.72).round().max(2.0) as i32;
        let char_gap = (step as f32 * 1.15).round() as i32;
        let stride = 4 * step + char_gap;
        let max_marquee_w = ((iw as f32) * 0.78).round() as i32;
        let slots = ((max_marquee_w + char_gap) / stride.max(1)).clamp(8, 20) as usize;
        let marquee_w = slots as i32 * stride - char_gap;
        let marquee_h = 4 * step + dot;
        let marquee = DotMatrixRow {
            x: ix + (iw - marquee_w) / 2,
            y: iy + (top_h - marquee_h).max(0) / 2,
            slots,
            step,
            dot,
            char_gap,
        };

        // Side LED stacks (left & right wings) + central 3D perspective EQ trapezoid.
        let side_w = ((iw as f32) * 0.145).round() as i32;
        let side_gap = ((iw as f32) * 0.03).round() as i32;
        let left_x = ix;
        let right_x = ix + iw - side_w;

        let bot_w = ((iw - (side_w + side_gap) * 2) as f32).max(80.0);
        let top_w = bot_w * 0.68;
        let cx = ix as f32 + iw as f32 * 0.5;
        let bot_x0 = cx - bot_w * 0.5;
        let top_x0 = cx - top_w * 0.5;

        let top_y = (iy + top_h + 6 * u) as f32;
        let lbl_h = 8 * u;
        let bot_y = (iy + ih - lbl_h - 4 * u).max(top_y as i32 + 24) as f32;
        let lbl_y = bot_y.round() as i32 + 4 * u;

        let eq_h = (bot_y - top_y) as i32;
        let stack_h = ((eq_h as f32) * 0.76).round() as i32;
        let stack_y = top_y.round() as i32 + (eq_h - stack_h) / 2;
        let stack_step = (stack_h / 4).max(12 * u);
        let pip = (5 * u).max(4);

        Self {
            u,
            marquee,
            top_y,
            bot_y,
            top_x0,
            top_w,
            bot_x0,
            bot_w,
            left_x,
            right_x,
            side_w,
            stack_y,
            stack_step,
            pip,
            lbl_y,
        }
    }

    /// Maps normalized depth `v` (`0.0` = horizon/top, `1.0` = foreground/bottom) to Y with
    /// gentle perspective foreshortening so foreground rows are taller than distant rows.
    fn row_y(&self, v: f32) -> f32 {
        let curved = v.clamp(0.0, 1.0).powf(1.22);
        self.top_y + (self.bot_y - self.top_y) * curved
    }

    /// Computes `(y0, y1, top_x0, top_x1, bot_x0, bot_x1)` for band `b` (`0..PERSP_BANDS`)
    /// and level row `r` (`0` = bottom foreground, `PERSP_ROWS - 1` = top horizon).
    fn cell_quad(&self, b: usize, r: usize) -> (i32, i32, f32, f32, f32, f32) {
        let v_top = (PERSP_ROWS - 1 - r) as f32 / PERSP_ROWS as f32;
        let v_bot = (PERSP_ROWS - r) as f32 / PERSP_ROWS as f32;
        let pad_v = 0.012_f32;
        let y0 = self.row_y(v_top + pad_v).round() as i32;
        let y1 = self.row_y(v_bot - pad_v).round().max(y0 as f32 + 1.0) as i32;

        let t0 = ((y0 as f32 - self.top_y) / (self.bot_y - self.top_y).max(1.0)).clamp(0.0, 1.0);
        let t1 = ((y1 as f32 - self.top_y) / (self.bot_y - self.top_y).max(1.0)).clamp(0.0, 1.0);

        let w0 = self.top_w + (self.bot_w - self.top_w) * t0;
        let x0 = self.top_x0 + (self.bot_x0 - self.top_x0) * t0;
        let w1 = self.top_w + (self.bot_w - self.top_w) * t1;
        let x1 = self.top_x0 + (self.bot_x0 - self.top_x0) * t1;

        let u0 = b as f32 / PERSP_BANDS as f32;
        let u1 = (b + 1) as f32 / PERSP_BANDS as f32;
        let pad_u = 0.0055_f32;
        let tx0 = x0 + (u0 + pad_u) * w0;
        let tx1 = x0 + (u1 - pad_u) * w0;
        let bx0 = x1 + (u0 + pad_u) * w1;
        let bx1 = x1 + (u1 - pad_u) * w1;
        (y0, y1, tx0, tx1, bx0, bx1)
    }
}

fn band_color(row: usize, tc: &ThemeColors) -> [u8; 3] {
    if row >= PERSP_ROWS - 1 {
        tc.error
    } else if row >= PERSP_ROWS - 3 {
        tc.warning
    } else {
        tc.focus
    }
}

fn marquee_window(raw: &str, slots: usize, secs: f64, animate: bool) -> String {
    let clean: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, ' ' | '-' | '+' | '.' | ':' | '/' | '%') {
                c.to_ascii_uppercase()
            } else {
                ' '
            }
        })
        .collect();
    let text = if clean.trim().is_empty() {
        "MODTRAK VFD".to_owned()
    } else {
        clean
    };
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= slots {
        let pad = (slots - chars.len()) / 2;
        let mut out = String::with_capacity(slots);
        for _ in 0..pad {
            out.push(' ');
        }
        out.extend(chars);
        return out;
    }
    let spacer = [' ', ' ', ' ', ' '];
    let total = chars.len() + spacer.len();
    let offset = if animate {
        ((secs * 2.5).floor() as usize) % total
    } else {
        0
    };
    (0..slots)
        .map(|i| {
            let idx = (offset + i) % total;
            if idx < chars.len() {
                chars[idx]
            } else {
                spacer[idx - chars.len()]
            }
        })
        .collect()
}

pub(super) fn draw_static(
    canvas: &mut PixelCanvas,
    g: GlassRect,
    tc: &ThemeColors,
    sample_rate: u32,
) {
    let pg = PerspectiveGeom::compute(g);
    let u = pg.u;

    pg.marquee.draw_ghosts(canvas, ghost_rgba(tc.focus, 20));

    // Slanted 3D perspective ghost grid
    for b in 0..PERSP_BANDS {
        for r in 0..PERSP_ROWS {
            let (y0, y1, tx0, tx1, bx0, bx1) = pg.cell_quad(b, r);
            let col = band_color(r, tc);
            canvas.fill_trapezoid(y0, y1, tx0, tx1, bx0, bx1, ghost_rgba(col, 24));
        }
    }

    // Bottom frequency scale labels computed from actual analyzer band centers
    for bi in [0usize, 2, 4, 6, 8, 10, 12, 14, 15] {
        let lbl = format_hz_label(band_center_hz(bi, PERSP_BANDS, sample_rate));
        let cx = pg.bot_x0 + ((bi as f32 + 0.5) / PERSP_BANDS as f32) * pg.bot_w;
        draw_text_4x5_centered(
            canvas,
            &lbl,
            cx.round() as i32,
            pg.lbl_y,
            Rgba::with_alpha(tc.focus, 200),
            u,
        );
    }

    // Left & right side status stacks (dim unlit ghosts; labels & LEDs illuminate live in draw_lit)
    let line_ghost = ghost_rgba(tc.focus, 45);
    let pip_ghost = ghost_rgba(tc.muted, 42);
    for i in 0..4 {
        let ry = pg.stack_y + i * pg.stack_step;
        let l_x0 = pg.left_x + pg.pip + 5 * u;
        let l_x1 = pg.left_x + pg.side_w;
        canvas.fill_rounded_rect(pg.left_x, ry, pg.left_x + pg.pip, ry + pg.pip, u, pip_ghost);
        canvas.draw_hline(l_x0, l_x1, ry + 5 * u + 3 * u, line_ghost);

        let r_x0 = pg.right_x;
        let r_x1 = pg.right_x + pg.side_w - pg.pip - 5 * u;
        let pip_x = pg.right_x + pg.side_w - pg.pip;
        canvas.fill_rounded_rect(pip_x, ry, pip_x + pg.pip, ry + pg.pip, u, pip_ghost);
        canvas.draw_hline(r_x0, r_x1, ry + 5 * u + 3 * u, line_ghost);
    }
}

pub(super) fn draw_lit(
    canvas: &mut PixelCanvas,
    g: GlassRect,
    tc: &ThemeColors,
    frame: &VfdFrame<'_>,
) {
    let pg = PerspectiveGeom::compute(g);
    let u = pg.u;
    let playing = frame.tel.status == SignalStatus::Playing;
    let paused = frame.tel.status == SignalStatus::Paused;
    let active_out = playing && !frame.tel.muted;

    // Top dot-matrix live marquee
    let headline = if frame.tel.frozen {
        "FROZEN"
    } else if paused {
        "PAUSED"
    } else if frame.tel.track_title.is_empty() {
        "MODTRAK VFD"
    } else {
        frame.tel.track_title
    };
    let shown = marquee_window(
        headline,
        pg.marquee.slots,
        frame.tel.playback_secs,
        playing && !frame.tel.reduced_motion && !frame.tel.frozen,
    );
    pg.marquee.draw_text(
        canvas,
        &shown,
        Rgba::rgb(if paused || frame.tel.frozen {
            tc.warning
        } else {
            tc.focus
        }),
    );

    // 16-band slanted 3D perspective EQ + peak caps
    let mut low_sum = 0.0_f32;
    let mut mid_sum = 0.0_f32;
    let mut high_sum = 0.0_f32;
    for b in 0..PERSP_BANDS {
        let db = if playing {
            resample_band(frame.bands, b, PERSP_BANDS)
        } else {
            -80.0
        };
        let pk = if playing {
            resample_band(frame.peaks, b, PERSP_BANDS)
        } else {
            -80.0
        };
        let norm = ((db + 70.0) / 70.0).clamp(0.0, 1.0);
        if b < 5 {
            low_sum += norm;
        } else if b < 11 {
            mid_sum += norm;
        } else {
            high_sum += norm;
        }

        let lit_rows = (norm * PERSP_ROWS as f32).round() as usize;
        let pk_row = (pk > -68.0).then(|| {
            ((((pk + 70.0) / 70.0).clamp(0.0, 1.0) * PERSP_ROWS as f32).floor() as usize)
                .min(PERSP_ROWS - 1)
        });
        for r in 0..PERSP_ROWS {
            if r < lit_rows {
                let (y0, y1, tx0, tx1, bx0, bx1) = pg.cell_quad(b, r);
                canvas.fill_trapezoid(y0, y1, tx0, tx1, bx0, bx1, Rgba::rgb(band_color(r, tc)));
            } else if pk_row == Some(r) {
                let (y0, y1, tx0, tx1, bx0, bx1) = pg.cell_quad(b, r);
                canvas.fill_trapezoid(y0, y1, tx0, tx1, bx0, bx1, Rgba::rgb(tc.text));
            }
        }
    }

    let dsp = frame.tel.master_dsp;
    let side_span = (pg.side_w - pg.pip - 5 * u).max(16);
    let band_lbl = |name: &'static str, db: f32| -> Cow<'static, str> {
        if dsp.eq_enabled && db.abs() >= 0.5 {
            let full = format!("{name} {db:+.0}");
            if text_4x5_width(&full, u) <= side_span {
                return Cow::Owned(full);
            }
        }
        Cow::Borrowed(name)
    };

    // Left real telemetry stack: EQ + live BASS / MID / HIGH energy & gain
    let left_rows: [(Cow<'static, str>, bool, [u8; 3]); 4] = [
        (
            Cow::Borrowed(if dsp.eq_enabled { "EQ ON" } else { "EQ OFF" }),
            dsp.eq_enabled,
            tc.playing,
        ),
        (
            band_lbl("BASS", dsp.eq_low_db),
            playing && (low_sum / 5.0) > 0.56,
            tc.warning,
        ),
        (
            band_lbl("MID", dsp.eq_mid_db),
            playing && (mid_sum / 6.0) > 0.56,
            tc.warning,
        ),
        (
            band_lbl("HIGH", dsp.eq_high_db),
            playing && (high_sum / 5.0) > 0.54,
            tc.warning,
        ),
    ];
    for (i, (lbl, on, col)) in left_rows.iter().enumerate() {
        let ry = pg.stack_y + i as i32 * pg.stack_step;
        let line_x0 = pg.left_x + pg.pip + 5 * u;
        let line_x1 = pg.left_x + pg.side_w;
        if *on {
            canvas.fill_rounded_rect(
                pg.left_x,
                ry,
                pg.left_x + pg.pip,
                ry + pg.pip,
                u,
                Rgba::rgb(*col),
            );
            canvas.draw_hline(line_x0, line_x1, ry + 5 * u + 3 * u, Rgba::rgb(*col));
        }
        let txt_col = if *on {
            Rgba::rgb(*col)
        } else {
            Rgba::with_alpha(tc.text, 80)
        };
        draw_text_4x5_centered(canvas, lbl, (line_x0 + line_x1) / 2, ry, txt_col, u);
    }

    // Right real telemetry stack: active DSP stage, live L/R output, and PEAK/CLIP
    let fx_on = dsp.reverb_mix > 0.01 || dsp.chorus_mix > 0.01;
    let dsp_active = dsp.eq_enabled || fx_on || dsp.loudness_norm;
    let dsp_lbl = match (fx_on, dsp.loudness_norm, dsp.eq_enabled) {
        (true, _, true) => "EQ+FX",
        (true, _, false) => "FX ON",
        (false, true, _) => "NORM",
        (false, false, true) => "DSP EQ",
        (false, false, false) => "DSP",
    };
    let clipping = frame.bal.clip_hold_secs > 0.0;
    let peak_hot = playing && (frame.bal.peak_db[0] >= 0.0 || frame.bal.peak_db[1] >= 0.0);
    let l_clip = active_out && frame.levels.clipping[0];
    let r_clip = active_out && frame.levels.clipping[1];
    let l_on = active_out && frame.levels.rms[0] > 0.012;
    let r_on = active_out && frame.levels.rms[1] > 0.012;
    let right_rows: [(&str, bool, [u8; 3]); 4] = [
        (dsp_lbl, dsp_active, tc.playing),
        (
            if frame.tel.muted { "MUTE" } else { "LEFT" },
            l_on || l_clip,
            if l_clip { tc.error } else { tc.focus },
        ),
        (
            if frame.tel.muted { "MUTE" } else { "RIGHT" },
            r_on || r_clip,
            if r_clip { tc.error } else { tc.focus },
        ),
        (
            if clipping { "CLIP" } else { "PEAK" },
            clipping || peak_hot,
            if clipping { tc.error } else { tc.warning },
        ),
    ];
    for (i, &(lbl, on, col)) in right_rows.iter().enumerate() {
        let ry = pg.stack_y + i as i32 * pg.stack_step;
        let line_x0 = pg.right_x;
        let line_x1 = pg.right_x + pg.side_w - pg.pip - 5 * u;
        let pip_x = pg.right_x + pg.side_w - pg.pip;
        if on {
            canvas.fill_rounded_rect(pip_x, ry, pip_x + pg.pip, ry + pg.pip, u, Rgba::rgb(col));
            canvas.draw_hline(line_x0, line_x1, ry + 5 * u + 3 * u, Rgba::rgb(col));
        }
        let txt_col = if on {
            Rgba::rgb(col)
        } else if frame.tel.muted && (i == 1 || i == 2) {
            Rgba::with_alpha(tc.warning, 165)
        } else {
            Rgba::with_alpha(tc.text, 80)
        };
        draw_text_4x5_centered(canvas, lbl, (line_x0 + line_x1) / 2, ry, txt_col, u);
    }
}
