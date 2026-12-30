use crate::ui::{
    palette::{ThemeColors, lerp_rgb},
    pixel_canvas::{LineCap, LineJoin, PathBuilder, PixelCanvas, Rgba},
};

#[derive(Clone, Copy)]
pub(super) struct GlassRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl GlassRect {
    pub fn from_dims(pw: u32, ph: u32) -> Self {
        let inset = 5i32;
        Self {
            x: inset,
            y: inset,
            w: (pw as i32 - inset * 2).max(16),
            h: (ph as i32 - inset * 2).max(16),
        }
    }

    /// Integer UI scale factor so 4x5 micro-caps and vector clamps stay crisp at 1080p/1440p/4K.
    pub fn ui_scale(self) -> i32 {
        (self.h / 480).clamp(1, 3)
    }
}

pub(super) fn glass_bg_rgb(tc: &ThemeColors) -> [u8; 3] {
    lerp_rgb([0, 0, 0], tc.surface, 0.72)
}

pub(super) fn build_static_faceplate(
    canvas: &mut PixelCanvas,
    pw: u32,
    ph: u32,
    g: GlassRect,
    tc: &ThemeColors,
    transparent_bg: bool,
    is_sixel: bool,
) {
    let outer_bg = if transparent_bg {
        Rgba::TRANSPARENT
    } else {
        Rgba::rgb(tc.surface)
    };
    canvas.resize_clear(pw, ph, outer_bg);

    let bezel_rgb = lerp_rgb([0, 0, 0], tc.raised, 0.85);
    let glass_rgb = glass_bg_rgb(tc);
    // Concentric corner radii: outer 8, inset 4 -> inner 4.
    canvas.fill_rounded_rect(1, 1, pw as i32 - 1, ph as i32 - 1, 7, Rgba::rgb(bezel_rgb));
    canvas.stroke_rounded_rect(
        0,
        0,
        pw as i32,
        ph as i32,
        8,
        Rgba::with_alpha(tc.divider, 180),
    );
    canvas.fill_rounded_rect(g.x, g.y, g.x + g.w, g.y + g.h, 4, Rgba::rgb(glass_rgb));
    canvas.stroke_rounded_rect(
        g.x,
        g.y,
        g.x + g.w,
        g.y + g.h,
        4,
        Rgba::with_alpha([255, 255, 255], 16),
    );

    // Subtle horizontal cathode filament grid.
    let grid_col = Rgba::with_alpha([255, 255, 255], 6);
    let mut y = g.y + 3;
    while y < g.y + g.h - 2 {
        canvas.draw_hline(g.x + 2, g.x + g.w - 3, y, grid_col);
        y += 4;
    }

    if !is_sixel {
        draw_glass_sheen(canvas, g);
    }
}

fn draw_glass_sheen(canvas: &mut PixelCanvas, g: GlassRect) {
    // Subtle diagonal glass highlight across upper-left triangle (~3% white).
    let max_sum = (g.w as f32 * 0.42) + (g.h as f32 * 0.80);
    if max_sum <= 1.0 {
        return;
    }
    let y_end = g.y + g.h - 2;
    let x_end = g.x + g.w - 2;
    for y in (g.y + 1)..y_end {
        let dy = (y - g.y) as f32;
        let max_dx = ((max_sum - dy * 1.45) / 0.85).floor() as i32;
        if max_dx <= 0 {
            continue;
        }
        let ex = (g.x + 1 + max_dx).min(x_end);
        let frac = 1.0 - (dy / (g.h as f32)).clamp(0.0, 1.0);
        let alpha = (frac * 9.0).round() as u8;
        if alpha > 0 && ex > g.x + 1 {
            canvas.draw_hline(g.x + 1, ex, y, Rgba::with_alpha([255, 255, 255], alpha));
        }
    }
}

pub(super) fn draw_reel(canvas: &mut PixelCanvas, cx: f32, cy: f32, r: f32, angle: f32, col: Rgba) {
    canvas.draw_circle_aa(cx, cy, r, col);
    canvas.draw_circle_aa(cx, cy, (r * 0.42).max(2.0), col);
    for k in 0..3 {
        let a = angle + (k as f32) * (std::f32::consts::TAU / 3.0);
        canvas.draw_line_aa(
            cx + a.cos() * r * 0.45,
            cy + a.sin() * r * 0.45,
            cx + a.cos() * r * 0.88,
            cy + a.sin() * r * 0.88,
            col,
        );
    }
}

fn seg7_mask(b: u8) -> u8 {
    match b {
        b'0' => 0b111_1110,
        b'1' => 0b011_0000,
        b'2' => 0b110_1101,
        b'3' => 0b111_1001,
        b'4' => 0b011_0011,
        b'5' => 0b101_1011,
        b'6' => 0b101_1111,
        b'7' => 0b111_0000,
        b'8' => 0b111_1111,
        b'9' => 0b111_1011,
        b'-' => 0b000_0001,
        _ => 0,
    }
}

pub(super) fn seg7_str_width(s: &str, dw: i32) -> i32 {
    let gap = ((dw as f32) * 0.28).round().max(2.0) as i32;
    let mut w = 0i32;
    for (i, b) in s.bytes().enumerate() {
        if i > 0 {
            w += gap;
        }
        w += if matches!(b, b':' | b'.') {
            ((dw as f32) * 0.32).round().max(3.0) as i32
        } else {
            dw
        };
    }
    w
}

pub(super) fn draw_seg7_str(
    canvas: &mut PixelCanvas,
    s: &str,
    x: i32,
    y: i32,
    dw: i32,
    h: i32,
    col: Rgba,
) {
    let gap = ((dw as f32) * 0.28).round().max(2.0) as i32;
    let t = ((h as f32) * 0.11).round().max(2.0) as i32;
    let pad = (t / 2).max(1);
    let mid_y = y + h / 2;
    let mut cx = x;
    for b in s.bytes() {
        if b == b':' {
            let cw = ((dw as f32) * 0.32).round().max(3.0) as i32;
            let r = (t as f32 * 0.55).max(1.2);
            canvas.draw_disc_aa(
                cx as f32 + cw as f32 * 0.5,
                y as f32 + h as f32 * 0.32,
                r,
                col,
            );
            canvas.draw_disc_aa(
                cx as f32 + cw as f32 * 0.5,
                y as f32 + h as f32 * 0.68,
                r,
                col,
            );
            cx += cw + gap;
            continue;
        }
        if b == b'.' {
            let cw = ((dw as f32) * 0.32).round().max(3.0) as i32;
            let r = (t as f32 * 0.55).max(1.2);
            canvas.draw_disc_aa(cx as f32 + cw as f32 * 0.5, (y + h) as f32 - r, r, col);
            cx += cw + gap;
            continue;
        }
        let mask = seg7_mask(b);
        let rects = [
            (cx + pad, y, cx + dw - pad, y + t),
            (cx + dw - t, y + pad, cx + dw, mid_y - pad / 2),
            (cx + dw - t, mid_y + pad / 2, cx + dw, y + h - pad),
            (cx + pad, y + h - t, cx + dw - pad, y + h),
            (cx, mid_y + pad / 2, cx + t, y + h - pad),
            (cx, y + pad, cx + t, mid_y - pad / 2),
            (cx + pad, mid_y - t / 2, cx + dw - pad, mid_y + (t + 1) / 2),
        ];
        for (i, &(x0, y0, x1, y1)) in rects.iter().enumerate() {
            if (mask >> (6 - i)) & 1 == 1 {
                canvas.fill_rounded_rect(x0, y0, x1, y1, 1, col);
            }
        }
        cx += dw + gap;
    }
}

#[derive(Clone, Copy)]
pub(super) struct Seg14Metrics {
    pub x: i32,
    pub y: i32,
    pub cw: i32,
    pub h: i32,
    pub gap: i32,
}

fn seg14_mask(b: u8) -> u16 {
    match b.to_ascii_uppercase() {
        b'A' => (1 << 0) | (1 << 1) | (1 << 2) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7),
        b'B' => (1 << 0) | (1 << 1) | (1 << 2) | (1 << 3) | (1 << 7) | (1 << 9) | (1 << 12),
        b'C' => (1 << 0) | (1 << 3) | (1 << 4) | (1 << 5),
        b'D' => (1 << 0) | (1 << 1) | (1 << 2) | (1 << 3) | (1 << 9) | (1 << 12),
        b'E' => (1 << 0) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7),
        b'F' => (1 << 0) | (1 << 4) | (1 << 5) | (1 << 6),
        b'G' => (1 << 0) | (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 7),
        b'H' => (1 << 1) | (1 << 2) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7),
        b'I' => (1 << 0) | (1 << 3) | (1 << 9) | (1 << 12),
        b'J' => (1 << 1) | (1 << 2) | (1 << 3) | (1 << 4),
        b'K' => (1 << 4) | (1 << 5) | (1 << 6) | (1 << 10) | (1 << 13),
        b'L' => (1 << 3) | (1 << 4) | (1 << 5),
        b'M' => (1 << 1) | (1 << 2) | (1 << 4) | (1 << 5) | (1 << 8) | (1 << 10),
        b'N' => (1 << 1) | (1 << 2) | (1 << 4) | (1 << 5) | (1 << 8) | (1 << 13),
        b'O' => (1 << 0) | (1 << 1) | (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5),
        b'P' => (1 << 0) | (1 << 1) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7),
        b'Q' => (1 << 0) | (1 << 1) | (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 13),
        b'R' => (1 << 0) | (1 << 1) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7) | (1 << 13),
        b'S' => (1 << 0) | (1 << 2) | (1 << 3) | (1 << 5) | (1 << 6) | (1 << 7),
        b'T' => (1 << 0) | (1 << 9) | (1 << 12),
        b'U' => (1 << 1) | (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5),
        b'V' => (1 << 4) | (1 << 5) | (1 << 10) | (1 << 11),
        b'W' => (1 << 1) | (1 << 2) | (1 << 4) | (1 << 5) | (1 << 11) | (1 << 13),
        b'X' => (1 << 8) | (1 << 10) | (1 << 11) | (1 << 13),
        b'Y' => (1 << 8) | (1 << 10) | (1 << 12),
        b'Z' => (1 << 0) | (1 << 3) | (1 << 10) | (1 << 11),
        b'0' => {
            (1 << 0) | (1 << 1) | (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 10) | (1 << 11)
        }
        b'1' => (1 << 1) | (1 << 2),
        b'2' => (1 << 0) | (1 << 1) | (1 << 3) | (1 << 4) | (1 << 6) | (1 << 7),
        b'3' => (1 << 0) | (1 << 1) | (1 << 2) | (1 << 3) | (1 << 6) | (1 << 7),
        b'4' => (1 << 1) | (1 << 2) | (1 << 5) | (1 << 6) | (1 << 7),
        b'5' => (1 << 0) | (1 << 2) | (1 << 3) | (1 << 5) | (1 << 6) | (1 << 7),
        b'6' => (1 << 0) | (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7),
        b'7' => (1 << 0) | (1 << 1) | (1 << 2),
        b'8' => (1 << 0) | (1 << 1) | (1 << 2) | (1 << 3) | (1 << 4) | (1 << 5) | (1 << 6) | (1 << 7),
        b'9' => (1 << 0) | (1 << 1) | (1 << 2) | (1 << 3) | (1 << 5) | (1 << 6) | (1 << 7),
        b'-' => (1 << 6) | (1 << 7),
        b'+' => (1 << 6) | (1 << 7) | (1 << 9) | (1 << 12),
        b'/' => (1 << 10) | (1 << 11),
        b'*' => 0x3FFF,
        _ => 0,
    }
}

pub(super) fn seg14_str_width(slots: usize, cw: i32, gap: i32) -> i32 {
    if slots == 0 {
        0
    } else {
        slots as i32 * cw + (slots as i32 - 1) * gap
    }
}

pub(super) fn draw_seg14_str(canvas: &mut PixelCanvas, s: &str, m: Seg14Metrics, col: Rgba) {
    let wf = m.cw as f32;
    let hf = m.h as f32;
    let stroke = (hf * 0.085).clamp(1.6, 3.6);
    let p = (stroke * 0.85).max(1.5);
    let mut slot = 0i32;
    for b in s.bytes() {
        if b == b'.' {
            let dot_x = if slot > 0 {
                (m.x + (slot - 1) * (m.cw + m.gap) + m.cw) as f32 + m.gap as f32 * 0.45
            } else {
                m.x as f32
            };
            let dot_y = m.y as f32 + hf - stroke * 0.45;
            canvas.draw_disc_aa(dot_x + 0.5, dot_y + 0.5, (stroke * 0.65).max(1.2), col);
            continue;
        }
        let mask = seg14_mask(b);
        let ox = (m.x + slot * (m.cw + m.gap)) as f32;
        let oy = m.y as f32;
        let cx = ox + wf * 0.5;
        let cy = oy + hf * 0.5;
        let lines = [
            (ox + p, oy, ox + wf - p, oy),
            (ox + wf, oy + p, ox + wf, cy - p),
            (ox + wf, cy + p, ox + wf, oy + hf - p),
            (ox + p, oy + hf, ox + wf - p, oy + hf),
            (ox, cy + p, ox, oy + hf - p),
            (ox, oy + p, ox, cy - p),
            (ox + p, cy, cx - p * 0.6, cy),
            (cx + p * 0.6, cy, ox + wf - p, cy),
            (ox + p * 1.2, oy + p * 1.2, cx - p, cy - p),
            (cx, oy + p, cx, cy - p),
            (ox + wf - p * 1.2, oy + p * 1.2, cx + p, cy - p),
            (ox + p * 1.2, oy + hf - p * 1.2, cx - p, cy + p),
            (cx, cy + p, cx, oy + hf - p),
            (ox + wf - p * 1.2, oy + hf - p * 1.2, cx + p, cy + p),
        ];
        let mut pb = PathBuilder::new();
        for (i, &(x0, y0, x1, y1)) in lines.iter().enumerate() {
            if (mask >> i) & 1 == 1 {
                pb.move_to(x0 + 0.5, y0 + 0.5);
                pb.line_to(x1 + 0.5, y1 + 0.5);
            }
        }
        if let Some(path) = pb.finish() {
            canvas.stroke_path(&path, stroke, col, LineJoin::Round, LineCap::Round);
        }
        slot += 1;
    }
}

/// Crisp 4x5 uppercase/numeric bitmap glyph (4 bits wide, 5 rows).
fn glyph_4x5(ch: char) -> [u8; 5] {
    match ch.to_ascii_uppercase() {
        'A' => [0b0110, 0b1001, 0b1111, 0b1001, 0b1001],
        'B' => [0b1110, 0b1001, 0b1110, 0b1001, 0b1110],
        'C' => [0b0111, 0b1000, 0b1000, 0b1000, 0b0111],
        'D' => [0b1110, 0b1001, 0b1001, 0b1001, 0b1110],
        'E' => [0b1111, 0b1000, 0b1110, 0b1000, 0b1111],
        'F' => [0b1111, 0b1000, 0b1110, 0b1000, 0b1000],
        'G' => [0b0111, 0b1000, 0b1011, 0b1001, 0b0110],
        'H' => [0b1001, 0b1001, 0b1111, 0b1001, 0b1001],
        'I' => [0b1110, 0b0100, 0b0100, 0b0100, 0b1110],
        'J' => [0b0011, 0b0001, 0b0001, 0b1001, 0b0110],
        'K' => [0b1001, 0b1010, 0b1100, 0b1010, 0b1001],
        'L' => [0b1000, 0b1000, 0b1000, 0b1000, 0b1111],
        'M' => [0b1001, 0b1111, 0b1111, 0b1001, 0b1001],
        'N' => [0b1001, 0b1101, 0b1011, 0b1001, 0b1001],
        'O' => [0b0110, 0b1001, 0b1001, 0b1001, 0b0110],
        'P' => [0b1110, 0b1001, 0b1110, 0b1000, 0b1000],
        'Q' => [0b0110, 0b1001, 0b1001, 0b1011, 0b0111],
        'R' => [0b1110, 0b1001, 0b1110, 0b1010, 0b1001],
        'S' => [0b0111, 0b1000, 0b0110, 0b0001, 0b1110],
        'T' => [0b1110, 0b0100, 0b0100, 0b0100, 0b0100],
        'U' => [0b1001, 0b1001, 0b1001, 0b1001, 0b0110],
        'V' => [0b1001, 0b1001, 0b1001, 0b0110, 0b0110],
        'W' => [0b1001, 0b1001, 0b1111, 0b1111, 0b1001],
        'X' => [0b1001, 0b0110, 0b0110, 0b0110, 0b1001],
        'Y' => [0b1001, 0b1001, 0b0110, 0b0100, 0b0100],
        'Z' => [0b1111, 0b0010, 0b0100, 0b1000, 0b1111],
        '0' => [0b0110, 0b1001, 0b1001, 0b1001, 0b0110],
        '1' => [0b0100, 0b1100, 0b0100, 0b0100, 0b1110],
        '2' => [0b1110, 0b0001, 0b0110, 0b1000, 0b1111],
        '3' => [0b1110, 0b0001, 0b0110, 0b0001, 0b1110],
        '4' => [0b1001, 0b1001, 0b1111, 0b0001, 0b0001],
        '5' => [0b1111, 0b1000, 0b1110, 0b0001, 0b1110],
        '6' => [0b0111, 0b1000, 0b1110, 0b1001, 0b0110],
        '7' => [0b1111, 0b0001, 0b0010, 0b0100, 0b0100],
        '8' => [0b0110, 0b1001, 0b0110, 0b1001, 0b0110],
        '9' => [0b0110, 0b1001, 0b0111, 0b0001, 0b1110],
        '+' => [0b0000, 0b0100, 0b1110, 0b0100, 0b0000],
        '-' => [0b0000, 0b0000, 0b1110, 0b0000, 0b0000],
        '.' => [0b0000, 0b0000, 0b0000, 0b0000, 0b0100],
        ':' => [0b0000, 0b0100, 0b0000, 0b0100, 0b0000],
        '%' => [0b1001, 0b0010, 0b0100, 0b1000, 0b1001],
        '/' => [0b0001, 0b0010, 0b0100, 0b1000, 0b0000],
        '∞' => [0b0000, 0b0101, 0b1010, 0b0101, 0b0000],
        _ => [0; 5],
    }
}

pub(super) fn text_4x5_width(s: &str, scale: i32) -> i32 {
    let n = s.chars().count() as i32;
    if n == 0 {
        0
    } else {
        (n * 5 - 1) * scale.max(1)
    }
}

pub(super) fn draw_text_4x5(
    canvas: &mut PixelCanvas,
    s: &str,
    x: i32,
    y: i32,
    col: Rgba,
    scale: i32,
) {
    let sc = scale.max(1);
    let mut cx = x;
    for ch in s.chars() {
        let rows = glyph_4x5(ch);
        for (ry, &bits) in rows.iter().enumerate() {
            for rx in 0..4 {
                if (bits >> (3 - rx)) & 1 == 1 {
                    let px = cx + rx * sc;
                    let py = y + ry as i32 * sc;
                    if sc == 1 {
                        canvas.blend_pixel(px, py, col);
                    } else {
                        canvas.fill_rect(px, py, px + sc, py + sc, col);
                    }
                }
            }
        }
        cx += 5 * sc;
    }
}

pub(super) fn draw_text_4x5_centered(
    canvas: &mut PixelCanvas,
    s: &str,
    cx: i32,
    y: i32,
    col: Rgba,
    scale: i32,
) {
    let w = text_4x5_width(s, scale);
    draw_text_4x5(canvas, s, cx - w / 2, y, col, scale);
}

pub(super) fn draw_text_4x5_right(
    canvas: &mut PixelCanvas,
    s: &str,
    right_x: i32,
    y: i32,
    col: Rgba,
    scale: i32,
) {
    let w = text_4x5_width(s, scale);
    draw_text_4x5(canvas, s, right_x - w, y, col, scale);
}

/// Metrics for a row of 4x5 dot-matrix VFD characters (discrete phosphor dots with gaps).
#[derive(Clone, Copy)]
pub(super) struct DotMatrixRow {
    pub x: i32,
    pub y: i32,
    pub slots: usize,
    pub step: i32,
    pub dot: i32,
    pub char_gap: i32,
}

impl DotMatrixRow {
    pub fn cell_stride(self) -> i32 {
        4 * self.step + self.char_gap
    }

    pub fn draw_ghosts(self, canvas: &mut PixelCanvas, col: Rgba) {
        let stride = self.cell_stride();
        for slot in 0..self.slots {
            let cx = self.x + slot as i32 * stride;
            for ry in 0..5 {
                let py = self.y + ry * self.step;
                for rx in 0..4 {
                    let px = cx + rx * self.step;
                    canvas.fill_rect(px, py, px + self.dot, py + self.dot, col);
                }
            }
        }
    }

    pub fn draw_text(self, canvas: &mut PixelCanvas, text: &str, col: Rgba) {
        let stride = self.cell_stride();
        for (slot, ch) in text.chars().take(self.slots).enumerate() {
            let rows = glyph_4x5(ch);
            let cx = self.x + slot as i32 * stride;
            for (ry, &bits) in rows.iter().enumerate() {
                let py = self.y + ry as i32 * self.step;
                for rx in 0..4 {
                    if (bits >> (3 - rx)) & 1 == 1 {
                        let px = cx + rx * self.step;
                        canvas.fill_rect(px, py, px + self.dot, py + self.dot, col);
                    }
                }
            }
        }
    }
}
