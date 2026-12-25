fn center_and_peak(samples: &[f32; 256], centered: &mut [f32; 256]) -> f32 {
    let mean = samples.iter().copied().sum::<f32>() / 256.0;
    let mut peak = 0.0_f32;
    for (dst, &src) in centered.iter_mut().zip(samples.iter()) {
        let v = src - mean;
        *dst = v;
        peak = peak.max(v.abs());
    }
    peak
}

/// Trailing 256 samples of an engine channel tap: what the scope renderers expect.
pub fn scope_window(tap: &[f32]) -> [f32; 256] {
    let mut window = [0.0_f32; 256];
    let start = tap.len().saturating_sub(256);
    let tail = &tap[start..];
    window[256 - tail.len()..].copy_from_slice(tail);
    window
}

/// Zero-allocation correlation + rising zero-crossing trigger stabilizer writing
/// into `out[..target_len]` and returning `target_len`.
pub fn stabilize_scope_window_into(
    samples: &[f32; 256],
    window_len: usize,
    out: &mut [f32; 224],
) -> usize {
    let target_len = window_len.clamp(8, 224);
    let search_end = 256usize.saturating_sub(target_len);

    let mut centered = [0.0_f32; 256];
    let peak = center_and_peak(samples, &mut centered);

    if peak < 1e-4 {
        out[..target_len].fill(0.0);
        return target_len;
    }
    if search_end == 0 {
        out[..target_len].copy_from_slice(&centered[..target_len]);
        return target_len;
    }

    let threshold = peak * 0.05;
    let mut best_start = 0usize;
    let mut best_slope = f32::NEG_INFINITY;

    for i in 1..search_end {
        let prev = centered[i - 1];
        let curr = centered[i];
        if prev <= threshold && curr > threshold {
            let slope = curr - prev;
            if slope > best_slope {
                best_slope = slope;
                best_start = i;
            }
        }
    }

    out[..target_len].copy_from_slice(&centered[best_start..best_start + target_len]);
    target_len
}

/// Correlation + rising zero-crossing trigger stabilizer for per-channel oscilloscopes.
///
/// Given a 256-sample mono window (oldest -> newest), removes DC offset and selects a
/// phase-aligned sub-window of length `window_len` (`<= 224`) so periodic waveforms lock steadily.
pub fn stabilize_scope_window(samples: &[f32; 256], window_len: usize) -> Vec<f32> {
    let mut out = [0.0_f32; 224];
    let len = stabilize_scope_window_into(samples, window_len, &mut out);
    out[..len].to_vec()
}

/// Render a mono waveform slice into a compact Braille or ASCII row (`width` columns x `height` rows).
pub fn render_mini_scope(
    frame: &mut ratatui::Frame<'_>,
    area: ratatui::layout::Rect,
    samples: &[f32],
    color: ratatui::style::Color,
    ascii: bool,
) {
    if area.width == 0 || area.height == 0 || samples.is_empty() {
        return;
    }
    let w = usize::from(area.width);
    let h = usize::from(area.height);
    let buf = frame.buffer_mut();
    let style = ratatui::style::Style::default().fg(color);
    let peak = samples
        .iter()
        .fold(0.0_f32, |m, &s| m.max(s.abs()))
        .max(0.25);

    if ascii || h == 1 {
        let glyphs = if ascii {
            ['_', '.', '-', '~', '^']
        } else {
            ['▁', '▂', '▃', '▄', '▅']
        };
        for col in 0..w {
            let idx = (col * samples.len()) / w;
            let val = (samples[idx] / peak).clamp(-1.0, 1.0);
            let norm = (val * 0.5 + 0.5).clamp(0.0, 1.0);
            let g_idx = ((norm * (glyphs.len() - 1) as f32).round() as usize).min(glyphs.len() - 1);
            let y = if h == 1 {
                area.y
            } else {
                area.y + ((1.0 - norm) * (h - 1) as f32).round() as u16
            };
            let mut ch_buf = [0u8; 4];
            let s = glyphs[g_idx].encode_utf8(&mut ch_buf);
            buf.set_stringn(area.x + col as u16, y, s, 1, style);
        }
        return;
    }

    // Subtle center zero-reference line behind the Braille waveform.
    if h >= 3 {
        let mid_row = area.y + (h as u16) / 2;
        let zero_style =
            ratatui::style::Style::default().fg(ratatui::style::Color::Rgb(60, 70, 74));
        for col in 0..w {
            buf.set_stringn(area.x + col as u16, mid_row, "┄", 1, zero_style);
        }
    }

    // 2x4 Braille dot matrix across `w` columns x `h` rows.
    let sub_w = w * 2;
    let sub_h = h * 4;
    std::thread_local! {
        static MINI_SCOPE_GRID: std::cell::RefCell<Vec<u8>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }
    MINI_SCOPE_GRID.with(|cell| {
        let mut grid = cell.borrow_mut();
        grid.resize(w * h, 0);
        grid.fill(0);
        let mut prev_y: Option<usize> = None;
        for sx in 0..sub_w {
            let idx = (sx * samples.len()) / sub_w;
            let val = (samples[idx] / peak).clamp(-1.0, 1.0);
            let sy = ((0.5 - val * 0.48) * (sub_h - 1) as f32)
                .round()
                .clamp(0.0, (sub_h - 1) as f32) as usize;
            let y_from = prev_y.unwrap_or(sy).min(sy);
            let y_to = prev_y.unwrap_or(sy).max(sy);
            prev_y = Some(sy);

            let col = sx / 2;
            let right = (sx & 1) == 1;
            for py in y_from..=y_to {
                let row = py / 4;
                let dy = py % 4;
                let bit = match (right, dy) {
                    (false, 0) => 0x01,
                    (false, 1) => 0x02,
                    (false, 2) => 0x04,
                    (false, 3) => 0x40,
                    (true, 0) => 0x08,
                    (true, 1) => 0x10,
                    (true, 2) => 0x20,
                    (true, 3) => 0x80,
                    _ => 0,
                };
                if let Some(cell) = grid.get_mut(row * w + col) {
                    *cell |= bit;
                }
            }
        }
        for row in 0..h {
            for col in 0..w {
                let bits = grid[row * w + col];
                if bits != 0
                    && let Some(ch) = char::from_u32(0x2800 + u32::from(bits))
                {
                    let mut ch_buf = [0u8; 4];
                    let s = ch.encode_utf8(&mut ch_buf);
                    buf.set_stringn(area.x + col as u16, area.y + row as u16, s, 1, style);
                }
            }
        }
    });
}
