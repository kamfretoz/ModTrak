use ratatui::{buffer::Buffer, layout::Rect, style::Color};

use crate::ui::palette::{FOCUS, INFO, PLAYING};

/// Retained `u8`-indexed half-block pixel canvas (`0` = empty, `1..=255` = LUT index)
/// avoiding per-frame allocations and `Option<Color>` padding.
#[derive(Default)]
pub(in crate::ui) struct HalfBlockLutCanvas {
    width: usize,
    pixel_height: usize,
    pixels: Vec<u8>,
}

impl HalfBlockLutCanvas {
    pub(in crate::ui) fn clear_resize(&mut self, width: u16, cell_rows: u16) {
        let w = usize::from(width);
        let ph = usize::from(cell_rows).saturating_mul(2);
        let needed = w.saturating_mul(ph);
        self.width = w;
        self.pixel_height = ph;
        if self.pixels.len() != needed {
            self.pixels.resize(needed, 0);
        }
        self.pixels.fill(0);
    }

    pub(in crate::ui) const fn pixel_height(&self) -> usize {
        self.pixel_height
    }

    #[inline]
    pub(in crate::ui) fn set_idx(&mut self, px: usize, py: usize, idx: u8) {
        if px < self.width && py < self.pixel_height {
            self.pixels[py * self.width + px] = idx;
        }
    }

    pub(in crate::ui) fn blit_lut(&self, buf: &mut Buffer, area: Rect, lut: &[Color; 256]) {
        let cols = self.width.min(usize::from(area.width));
        let rows = (self.pixel_height / 2).min(usize::from(area.height));
        for row in 0..rows {
            let y = area.y + row as u16;
            let top_row = (2 * row) * self.width;
            let bot_row = (2 * row + 1) * self.width;
            for col in 0..cols {
                let top = self.pixels[top_row + col];
                let bot = self.pixels[bot_row + col];
                if top == 0 && bot == 0 {
                    continue;
                }
                let Some(cell) = buf.cell_mut((area.x + col as u16, y)) else {
                    continue;
                };
                match (top, bot) {
                    (t, b) if t != 0 && t == b => {
                        cell.set_symbol("█").set_fg(lut[usize::from(t)]);
                    }
                    (t, b) if t != 0 && b != 0 => {
                        cell.set_symbol("▀")
                            .set_fg(lut[usize::from(t)])
                            .set_bg(lut[usize::from(b)]);
                    }
                    (t, 0) => {
                        cell.set_symbol("▀").set_fg(lut[usize::from(t)]);
                    }
                    (0, b) => {
                        cell.set_symbol("▄").set_fg(lut[usize::from(b)]);
                    }
                    _ => {}
                }
            }
        }
    }
}

/// Sub-cell pixel canvas packing two vertical pixels per terminal row (`▀`/`▄`/`█`).
#[derive(Default)]
pub(in crate::ui) struct HalfBlockCanvas {
    width: usize,
    pixel_height: usize,
    pixels: Vec<Option<Color>>,
}

impl HalfBlockCanvas {
    pub(in crate::ui) fn new(width: u16, cell_rows: u16) -> Self {
        let mut canvas = Self::default();
        canvas.clear_resize(width, cell_rows);
        canvas
    }

    pub(in crate::ui) fn clear_resize(&mut self, width: u16, cell_rows: u16) {
        let w = usize::from(width);
        let ph = usize::from(cell_rows).saturating_mul(2);
        let needed = w.saturating_mul(ph);
        self.width = w;
        self.pixel_height = ph;
        if self.pixels.len() != needed {
            self.pixels.resize(needed, None);
        }
        self.pixels.fill(None);
    }

    pub(in crate::ui) fn set(&mut self, px: usize, py: usize, color: Color) {
        if px < self.width && py < self.pixel_height {
            self.pixels[py * self.width + px] = Some(color);
        }
    }

    pub(in crate::ui) fn blit(&self, buf: &mut Buffer, area: Rect, ascii: bool) {
        let cols = self.width.min(usize::from(area.width));
        let rows = (self.pixel_height / 2).min(usize::from(area.height));
        for row in 0..rows {
            let y = area.y + row as u16;
            let top_row = (2 * row) * self.width;
            let bot_row = (2 * row + 1) * self.width;
            for col in 0..cols {
                let top = self.pixels[top_row + col];
                let bot = self.pixels[bot_row + col];
                if top.is_none() && bot.is_none() {
                    continue;
                }
                let Some(cell) = buf.cell_mut((area.x + col as u16, y)) else {
                    continue;
                };
                if ascii {
                    let sym = match (top, bot) {
                        (Some(_), Some(_)) => "#",
                        (Some(_), None) => "^",
                        (None, Some(_)) => "_",
                        (None, None) => unreachable!(),
                    };
                    cell.set_symbol(sym).set_fg(Color::Reset);
                } else {
                    match (top, bot) {
                        (Some(t), Some(b)) if t == b => {
                            cell.set_symbol("█").set_fg(t);
                        }
                        (Some(t), Some(b)) => {
                            cell.set_symbol("▀").set_fg(t).set_bg(b);
                        }
                        (Some(t), None) => {
                            cell.set_symbol("▀").set_fg(t);
                        }
                        (None, Some(b)) => {
                            cell.set_symbol("▄").set_fg(b);
                        }
                        (None, None) => unreachable!(),
                    }
                }
            }
        }
    }
}

const GLYPH_W: usize = 5;
const GLYPH_H: usize = 7;

fn glyph_5x7(ch: char) -> [u8; GLYPH_H] {
    match ch.to_ascii_uppercase() {
        'A' => [
            0b01110, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'B' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10001, 0b10001, 0b11110,
        ],
        'C' => [
            0b01111, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b01111,
        ],
        'D' => [
            0b11110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b11110,
        ],
        'E' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b11111,
        ],
        'F' => [
            0b11111, 0b10000, 0b10000, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'G' => [
            0b01111, 0b10000, 0b10000, 0b10111, 0b10001, 0b10001, 0b01110,
        ],
        'H' => [
            0b10001, 0b10001, 0b10001, 0b11111, 0b10001, 0b10001, 0b10001,
        ],
        'I' => [
            0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        'J' => [
            0b00111, 0b00010, 0b00010, 0b00010, 0b10010, 0b10010, 0b01100,
        ],
        'K' => [
            0b10001, 0b10010, 0b10100, 0b11000, 0b10100, 0b10010, 0b10001,
        ],
        'L' => [
            0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
        ],
        'M' => [
            0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
        ],
        'N' => [
            0b10001, 0b11001, 0b10101, 0b10011, 0b10001, 0b10001, 0b10001,
        ],
        'O' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'P' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10000, 0b10000, 0b10000,
        ],
        'Q' => [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10101, 0b10010, 0b01101,
        ],
        'R' => [
            0b11110, 0b10001, 0b10001, 0b11110, 0b10100, 0b10010, 0b10001,
        ],
        'S' => [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        'T' => [
            0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'U' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        'V' => [
            0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01010, 0b00100,
        ],
        'W' => [
            0b10001, 0b10001, 0b10001, 0b10101, 0b10101, 0b11011, 0b10001,
        ],
        'X' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001,
        ],
        'Y' => [
            0b10001, 0b10001, 0b01010, 0b00100, 0b00100, 0b00100, 0b00100,
        ],
        'Z' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b10000, 0b11111,
        ],
        '0' => [
            0b01110, 0b10011, 0b10101, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ],
        '3' => [
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        '6' => [
            0b01110, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110,
        ],
        '-' => [
            0b00000, 0b00000, 0b00000, 0b11111, 0b00000, 0b00000, 0b00000,
        ],
        '.' => [
            0b00000, 0b00000, 0b00000, 0b00000, 0b00000, 0b01100, 0b01100,
        ],
        _ => [0; GLYPH_H],
    }
}

/// Renders a centered 5x7 half-block wordmark (`4` cell rows tall).
/// Returns `false` if `area` is too small to fit the wordmark cleanly.
pub(in crate::ui) fn draw_wordmark(buf: &mut Buffer, area: Rect, text: &str, ascii: bool) -> bool {
    let chars: Vec<char> = text.chars().collect();
    if chars.is_empty() || area.height < 4 {
        return false;
    }
    let req_w = chars.len() * GLYPH_W + chars.len().saturating_sub(1);
    if req_w > usize::from(area.width) {
        return false;
    }
    let Ok(w_u16) = u16::try_from(req_w) else {
        return false;
    };
    let mut canvas = HalfBlockCanvas::new(w_u16, 4);
    for (idx, &ch) in chars.iter().enumerate() {
        let glyph = glyph_5x7(ch);
        let x0 = idx * (GLYPH_W + 1);
        for (py, &bits) in glyph.iter().enumerate() {
            let color = match py {
                0..=2 => FOCUS,
                3..=4 => INFO,
                _ => PLAYING,
            };
            for col in 0..GLYPH_W {
                if (bits >> (GLYPH_W - 1 - col)) & 1 == 1 {
                    canvas.set(x0 + col, py, color);
                }
            }
        }
    }
    let x = area.x + (area.width - w_u16) / 2;
    canvas.blit(buf, Rect::new(x, area.y, w_u16, 4), ascii);
    true
}
