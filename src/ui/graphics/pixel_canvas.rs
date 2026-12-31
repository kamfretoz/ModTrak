use std::sync::Arc;

pub use tiny_skia::{LineCap, LineJoin, PathBuilder};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const TRANSPARENT: Self = Self {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };

    pub const fn rgb(rgb: [u8; 3]) -> Self {
        Self {
            r: rgb[0],
            g: rgb[1],
            b: rgb[2],
            a: 255,
        }
    }

    pub const fn with_alpha(rgb: [u8; 3], a: u8) -> Self {
        Self {
            r: rgb[0],
            g: rgb[1],
            b: rgb[2],
            a,
        }
    }
}

fn fill_rgba_slice(dst: &mut [u8], color: Rgba) {
    let (pixels, _) = dst.as_chunks_mut::<4>();
    pixels.fill([color.r, color.g, color.b, color.a]);
}

fn blend_scalar_u32(dst_px: u32, color: Rgba) -> u32 {
    let mut dst = dst_px.to_le_bytes();
    let sa = u16::from(color.a);
    let da = u16::from(dst[3]);
    let inv_sa = 255 - sa;
    let out_a = sa + ((da * inv_sa + 127) / 255);
    if out_a == 0 {
        return dst_px;
    }
    let blend_ch = |src: u8, d: u8| -> u8 {
        let num =
            u32::from(src) * u32::from(sa) * 255 + u32::from(d) * u32::from(da) * u32::from(inv_sa);
        (num / (u32::from(out_a) * 255)).min(255) as u8
    };
    dst[0] = blend_ch(color.r, dst[0]);
    dst[1] = blend_ch(color.g, dst[1]);
    dst[2] = blend_ch(color.b, dst[2]);
    dst[3] = out_a.min(255) as u8;
    u32::from_le_bytes(dst)
}

fn blend_rgba_slice(dst: &mut [u8], color: Rgba) {
    if color.a == 0 {
        return;
    }
    if color.a == 255 {
        fill_rgba_slice(dst, color);
        return;
    }
    let sa = u32::from(color.a);
    let inv = 255 - sa;
    let sr_sa = u32::from(color.r) * sa + 128;
    let sg_sa = u32::from(color.g) * sa + 128;
    let sb_sa = u32::from(color.b) * sa + 128;
    let (pixels, _) = dst.as_chunks_mut::<4>();
    for px in pixels {
        if px[3] == 255 {
            let r = ((sr_sa + u32::from(px[0]) * inv) >> 8).min(255) as u8;
            let g = ((sg_sa + u32::from(px[1]) * inv) >> 8).min(255) as u8;
            let b = ((sb_sa + u32::from(px[2]) * inv) >> 8).min(255) as u8;
            *px = [r, g, b, 255];
        } else {
            let cur = u32::from_le_bytes(*px);
            *px = blend_scalar_u32(cur, color).to_le_bytes();
        }
    }
}

#[derive(Default, Clone)]
pub struct PixelCanvas {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
    shared: Arc<Vec<u8>>,
    spare: Arc<Vec<u8>>,
}

impl PixelCanvas {
    /// Returns a zero-copy handle to the last committed RGBA frame (for cache hits).
    pub fn share_unchanged(&self) -> Arc<Vec<u8>> {
        if self.shared.is_empty() && !self.data.is_empty() {
            Arc::new(self.data.clone())
        } else {
            Arc::clone(&self.shared)
        }
    }

    /// Rotates `self.data` into a triple-buffered `Arc<Vec<u8>>` without copying or
    /// reallocating once the presenter releases previous frames.
    pub fn commit_shared(&mut self) -> Arc<Vec<u8>> {
        std::mem::swap(&mut self.shared, &mut self.spare);
        if let Some(recycled) = Arc::get_mut(&mut self.shared) {
            std::mem::swap(&mut self.data, recycled);
        } else {
            self.shared = Arc::new(self.data.clone());
        }
        Arc::clone(&self.shared)
    }

    pub fn resize_clear(&mut self, width: u32, height: u32, bg: Rgba) {
        self.width = width;
        self.height = height;
        let len = (width as usize)
            .saturating_mul(height as usize)
            .saturating_mul(4);
        if self.data.len() != len {
            self.data.resize(len, 0);
        }
        if bg == Rgba::TRANSPARENT {
            self.data.fill(0);
            return;
        }
        fill_rgba_slice(&mut self.data, bg);
    }

    pub fn set_pixel(&mut self, x: i32, y: i32, color: Rgba) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        self.data[idx] = color.r;
        self.data[idx + 1] = color.g;
        self.data[idx + 2] = color.b;
        self.data[idx + 3] = color.a;
    }

    pub fn blend_pixel(&mut self, x: i32, y: i32, color: Rgba) {
        if color.a == 0 || x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        if color.a == 255 {
            self.set_pixel(x, y, color);
            return;
        }
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        let sa = u16::from(color.a);
        let da = u16::from(self.data[idx + 3]);
        let inv_sa = 255 - sa;
        let out_a = sa + ((da * inv_sa + 127) / 255);
        if out_a == 0 {
            return;
        }
        let blend_ch = |src: u8, dst: u8| -> u8 {
            let num = u32::from(src) * u32::from(sa) * 255
                + u32::from(dst) * u32::from(da) * u32::from(inv_sa);
            (num / (u32::from(out_a) * 255)).min(255) as u8
        };
        self.data[idx] = blend_ch(color.r, self.data[idx]);
        self.data[idx + 1] = blend_ch(color.g, self.data[idx + 1]);
        self.data[idx + 2] = blend_ch(color.b, self.data[idx + 2]);
        self.data[idx + 3] = out_a.min(255) as u8;
    }

    pub fn fill_rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: Rgba) {
        if color.a == 0 {
            return;
        }
        let sx = x0.max(0);
        let sy = y0.max(0);
        let ex = x1.min(self.width as i32);
        let ey = y1.min(self.height as i32);
        if sx >= ex || sy >= ey {
            return;
        }
        let w = self.width as usize;
        for y in sy..ey {
            let row_start = ((y as usize) * w + (sx as usize)) * 4;
            let row_end = ((y as usize) * w + (ex as usize)) * 4;
            blend_rgba_slice(&mut self.data[row_start..row_end], color);
        }
    }

    pub fn draw_hline(&mut self, x0: i32, x1: i32, y: i32, color: Rgba) {
        if color.a == 0 || y < 0 || y >= self.height as i32 {
            return;
        }
        let sx = x0.min(x1).max(0);
        let ex = x0.max(x1).min(self.width as i32 - 1);
        if sx > ex {
            return;
        }
        let row_start = ((y as usize) * (self.width as usize) + (sx as usize)) * 4;
        let row_end = ((y as usize) * (self.width as usize) + (ex as usize) + 1) * 4;
        blend_rgba_slice(&mut self.data[row_start..row_end], color);
    }

    pub fn draw_vline(&mut self, x: i32, y0: i32, y1: i32, color: Rgba) {
        if color.a == 0 || x < 0 || x >= self.width as i32 {
            return;
        }
        let sy = y0.min(y1).max(0);
        let ey = y0.max(y1).min(self.height as i32 - 1);
        if sy > ey {
            return;
        }
        if color.a == 255 {
            let stride = self.width as usize * 4;
            let mut idx = (sy as usize) * stride + (x as usize) * 4;
            let px = [color.r, color.g, color.b, 255];
            for _ in sy..=ey {
                self.data[idx..idx + 4].copy_from_slice(&px);
                idx += stride;
            }
            return;
        }
        for y in sy..=ey {
            self.blend_pixel(x, y, color);
        }
    }

    fn skia_paint(color: Rgba) -> tiny_skia::Paint<'static> {
        let mut paint = tiny_skia::Paint {
            anti_alias: true,
            ..tiny_skia::Paint::default()
        };
        paint.set_color_rgba8(color.r, color.g, color.b, color.a);
        paint
    }

    pub fn stroke_path(
        &mut self,
        path: &tiny_skia::Path,
        width: f32,
        color: Rgba,
        line_join: LineJoin,
        line_cap: LineCap,
    ) {
        if color.a == 0 || width <= 0.0 || self.width == 0 || self.height == 0 {
            return;
        }
        let Some(mut pixmap) =
            tiny_skia::PixmapMut::from_bytes(&mut self.data, self.width, self.height)
        else {
            return;
        };
        let stroke = tiny_skia::Stroke {
            width,
            line_cap,
            line_join,
            ..tiny_skia::Stroke::default()
        };
        pixmap.stroke_path(
            path,
            &Self::skia_paint(color),
            &stroke,
            tiny_skia::Transform::identity(),
            None,
        );
    }

    pub fn fill_path(&mut self, path: &tiny_skia::Path, color: Rgba) {
        if color.a == 0 || self.width == 0 || self.height == 0 {
            return;
        }
        let Some(mut pixmap) =
            tiny_skia::PixmapMut::from_bytes(&mut self.data, self.width, self.height)
        else {
            return;
        };
        pixmap.fill_path(
            path,
            &Self::skia_paint(color),
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::identity(),
            None,
        );
    }

    /// Anti-aliased line segment rendered by `tiny-skia`.
    pub fn draw_line_aa(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: Rgba) {
        if color.a == 0 || !x0.is_finite() || !y0.is_finite() || !x1.is_finite() || !y1.is_finite()
        {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(x0 + 0.5, y0 + 0.5);
        pb.line_to(x1 + 0.5, y1 + 0.5);
        if let Some(path) = pb.finish() {
            self.stroke_path(&path, 1.0, color, LineJoin::Round, LineCap::Round);
        }
    }

    pub fn draw_circle_aa(&mut self, cx: f32, cy: f32, r: f32, color: Rgba) {
        if color.a == 0 || r <= 0.5 || !cx.is_finite() || !cy.is_finite() || !r.is_finite() {
            return;
        }
        if let Some(path) = PathBuilder::from_circle(cx + 0.5, cy + 0.5, r) {
            self.stroke_path(&path, 1.0, color, LineJoin::Round, LineCap::Round);
        }
    }

    pub fn draw_disc_aa(&mut self, cx: f32, cy: f32, r: f32, color: Rgba) {
        if color.a == 0 || r <= 0.0 || !cx.is_finite() || !cy.is_finite() || !r.is_finite() {
            return;
        }
        if let Some(path) = PathBuilder::from_circle(cx + 0.5, cy + 0.5, r) {
            self.fill_path(&path, color);
        }
    }

    fn rounded_rect_path(x0: f32, y0: f32, x1: f32, y1: f32, r: f32) -> Option<tiny_skia::Path> {
        const KAPPA: f32 = 0.552_284_8;
        let w = x1 - x0;
        let h = y1 - y0;
        if w <= 0.0 || h <= 0.0 {
            return None;
        }
        let rad = r.max(0.0).min(w * 0.5).min(h * 0.5);
        let k = rad * KAPPA;
        let mut pb = PathBuilder::new();
        pb.move_to(x0 + rad, y0);
        pb.line_to(x1 - rad, y0);
        pb.cubic_to(x1 - rad + k, y0, x1, y0 + rad - k, x1, y0 + rad);
        pb.line_to(x1, y1 - rad);
        pb.cubic_to(x1, y1 - rad + k, x1 - rad + k, y1, x1 - rad, y1);
        pb.line_to(x0 + rad, y1);
        pb.cubic_to(x0 + rad - k, y1, x0, y1 - rad + k, x0, y1 - rad);
        pb.line_to(x0, y0 + rad);
        pb.cubic_to(x0, y0 + rad - k, x0 + rad - k, y0, x0 + rad, y0);
        pb.close();
        pb.finish()
    }

    pub fn fill_rounded_rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, r: i32, color: Rgba) {
        if color.a == 0 || x0 >= x1 || y0 >= y1 {
            return;
        }
        let w = x1 - x0;
        let h = y1 - y0;
        let rad = r.max(0).min(w / 2).min(h / 2);
        if rad <= 1 {
            self.fill_rect(x0, y0, x1, y1, color);
            return;
        }
        if let Some(path) =
            Self::rounded_rect_path(x0 as f32, y0 as f32, x1 as f32, y1 as f32, rad as f32)
        {
            self.fill_path(&path, color);
        }
    }

    pub fn stroke_rounded_rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, r: i32, color: Rgba) {
        if color.a == 0 || x0 + 1 >= x1 || y0 + 1 >= y1 {
            return;
        }
        let rad = r.max(0).min((x1 - x0) / 2).min((y1 - y0) / 2);
        if rad <= 1 {
            self.draw_hline(x0, x1 - 1, y0, color);
            self.draw_hline(x0, x1 - 1, y1 - 1, color);
            self.draw_vline(x0, y0 + 1, y1 - 2, color);
            self.draw_vline(x1 - 1, y0 + 1, y1 - 2, color);
            return;
        }
        if let Some(path) = Self::rounded_rect_path(
            x0 as f32 + 0.5,
            y0 as f32 + 0.5,
            x1 as f32 - 0.5,
            y1 as f32 - 0.5,
            rad as f32,
        ) {
            self.stroke_path(&path, 1.0, color, LineJoin::Round, LineCap::Round);
        }
    }

    pub fn draw_arc_stroke(
        &mut self,
        center: (f32, f32),
        r: f32,
        a0: f32,
        a1: f32,
        width: f32,
        color: Rgba,
    ) {
        let (cx, cy) = center;
        if color.a == 0 || r <= 0.5 || !cx.is_finite() || !cy.is_finite() || !r.is_finite() {
            return;
        }
        let span = (a1 - a0).abs();
        let steps = ((r * span).ceil() as usize).clamp(8, 256);
        let mut pb = PathBuilder::new();
        for i in 0..=steps {
            let a = a0 + (a1 - a0) * (i as f32 / steps as f32);
            let x = cx + a.cos() * r + 0.5;
            let y = cy + a.sin() * r + 0.5;
            if i == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        if let Some(path) = pb.finish() {
            self.stroke_path(&path, width, color, LineJoin::Round, LineCap::Round);
        }
    }

    pub fn draw_bezier_aa(
        &mut self,
        p0: (f32, f32),
        p1: (f32, f32),
        p2: (f32, f32),
        p3: (f32, f32),
        color: Rgba,
    ) {
        self.draw_bezier_stroke(p0, p1, p2, p3, 1.0, color);
    }

    pub fn draw_bezier_stroke(
        &mut self,
        p0: (f32, f32),
        p1: (f32, f32),
        p2: (f32, f32),
        p3: (f32, f32),
        width: f32,
        color: Rgba,
    ) {
        if color.a == 0 {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(p0.0 + 0.5, p0.1 + 0.5);
        pb.cubic_to(
            p1.0 + 0.5,
            p1.1 + 0.5,
            p2.0 + 0.5,
            p2.1 + 0.5,
            p3.0 + 0.5,
            p3.1 + 0.5,
        );
        if let Some(path) = pb.finish() {
            self.stroke_path(&path, width, color, LineJoin::Round, LineCap::Round);
        }
    }

    /// Fills a horizontal-edge trapezoid (`y0..y1`) with anti-aliased slanted edges via `tiny-skia`.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_trapezoid(
        &mut self,
        y0: i32,
        y1: i32,
        top_x0: f32,
        top_x1: f32,
        bot_x0: f32,
        bot_x1: f32,
        color: Rgba,
    ) {
        if color.a == 0 || y0 >= y1 {
            return;
        }
        let mut pb = PathBuilder::new();
        pb.move_to(top_x0, y0 as f32);
        pb.line_to(top_x1, y0 as f32);
        pb.line_to(bot_x1, y1 as f32);
        pb.line_to(bot_x0, y1 as f32);
        pb.close();
        if let Some(path) = pb.finish() {
            self.fill_path(&path, color);
        }
    }
}

/// Draws a stabilized mono channel oscilloscope into a sub-rectangle `(x0, y0, w, h)` of `canvas`.
#[allow(clippy::too_many_arguments)]
pub fn draw_channel_scope_into(
    canvas: &mut PixelCanvas,
    x0: u32,
    y0: u32,
    w: u32,
    h: u32,
    samples: &[f32],
    color: Rgba,
    zero_color: Rgba,
) {
    if w < 4 || h < 4 || samples.is_empty() {
        return;
    }
    let mid_y = y0 as i32 + (h as i32) / 2;
    canvas.draw_hline(x0 as i32, (x0 + w) as i32 - 1, mid_y, zero_color);
    let peak = samples
        .iter()
        .fold(
            0.0_f32,
            |m, &s| if s.is_finite() { m.max(s.abs()) } else { m },
        )
        .max(0.25);
    let half_h = (h as f32 - 2.0).max(1.0) * 0.48;
    let cy = y0 as f32 + (h as f32 - 1.0) * 0.5;
    let max_px = w as usize;
    let mut pb = PathBuilder::new();
    for px in 0..max_px {
        let idx = (px * samples.len()) / max_px;
        let raw = samples[idx];
        let val = if raw.is_finite() {
            (raw / peak).clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let x = x0 as f32 + px as f32 + 0.5;
        let y = cy - val * half_h + 0.5;
        if px == 0 {
            pb.move_to(x, y);
        } else {
            pb.line_to(x, y);
        }
    }
    if let Some(path) = pb.finish() {
        canvas.stroke_path(&path, 1.0, color, LineJoin::Round, LineCap::Round);
    }
}

impl PixelCanvas {
    /// Encodes the RGBA pixel buffer as a standard 8-bit RGBA PNG using `flate2` + `crc32fast`.
    pub fn encode_png(&self) -> std::io::Result<Vec<u8>> {
        use flate2::{Compression, write::ZlibEncoder};
        use std::io::Write as _;

        if self.width == 0 || self.height == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "cannot encode empty PixelCanvas to PNG",
            ));
        }
        let expected = (self.width as usize)
            .saturating_mul(self.height as usize)
            .saturating_mul(4);
        if self.data.len() < expected {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "PixelCanvas buffer shorter than width * height * 4",
            ));
        }

        let write_chunk = |out: &mut Vec<u8>, chunk_type: &[u8; 4], payload: &[u8]| {
            out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
            let crc_start = out.len();
            out.extend_from_slice(chunk_type);
            out.extend_from_slice(payload);
            let crc = crc32fast::hash(&out[crc_start..]);
            out.extend_from_slice(&crc.to_be_bytes());
        };

        let mut png = Vec::with_capacity(expected / 2 + 64);
        png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);

        let mut ihdr = [0u8; 13];
        ihdr[0..4].copy_from_slice(&self.width.to_be_bytes());
        ihdr[4..8].copy_from_slice(&self.height.to_be_bytes());
        ihdr[8] = 8; // 8-bit depth
        ihdr[9] = 6; // RGBA color type
        write_chunk(&mut png, b"IHDR", &ihdr);

        let row_bytes = (self.width as usize) * 4;
        let mut zlib = ZlibEncoder::new(Vec::new(), Compression::fast());
        for y in 0..(self.height as usize) {
            zlib.write_all(&[0u8])?; // Filter type 0 (None)
            let start = y * row_bytes;
            zlib.write_all(&self.data[start..start + row_bytes])?;
        }
        let compressed = zlib.finish()?;
        write_chunk(&mut png, b"IDAT", &compressed);
        write_chunk(&mut png, b"IEND", &[]);
        Ok(png)
    }

    pub fn write_png_file(&self, path: &std::path::Path) -> std::io::Result<()> {
        let png = self.encode_png()?;
        std::fs::write(path, png)
    }
}

#[cfg(test)]
mod png_tests {
    use super::*;

    #[test]
    fn encode_png_emits_valid_signature_and_chunks() {
        let mut canvas = PixelCanvas::default();
        canvas.resize_clear(4, 3, Rgba::rgb([0x12, 0x34, 0x56]));
        let bytes = canvas.encode_png().unwrap_or_default();
        assert_eq!(&bytes[0..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        assert_eq!(&bytes[12..16], b"IHDR");
        assert!(bytes.windows(4).any(|w| w == b"IDAT"));
        assert!(bytes.windows(4).any(|w| w == b"IEND"));
    }
}
