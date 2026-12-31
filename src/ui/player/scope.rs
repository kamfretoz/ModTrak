use std::{
    cell::RefCell,
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
};

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    symbols,
    widgets::{
        Widget,
        canvas::{Canvas, Line},
    },
};

use crate::analysis::analyzer::MinMax;

use super::super::super::{
    SURFACE,
    kitty::{GraphicPlacement, PixelTarget},
    palette::theme_colors,
    pixel_canvas::{PixelCanvas, Rgba},
};
use super::{MUTED, PLAYING, TEXT, cell, label};

fn rising_edge_start(waveform: &[MinMax], width: usize) -> usize {
    if width == 0 || waveform.len() <= width.saturating_mul(2) {
        return 0;
    }
    let search_end = (waveform.len() / 2).min(waveform.len().saturating_sub(width));
    let mid = |p: &MinMax| 0.5 * (p.min[0] + p.max[0]);
    for i in 1..search_end {
        if mid(&waveform[i - 1]) <= 0.0 && mid(&waveform[i]) > 0.0 {
            return i - 1;
        }
    }
    0
}

/// `scale` is vertical gain: `1` shows the recorded amplitude, `4` zooms 4x.
#[allow(clippy::too_many_arguments)]
pub(crate) fn render(
    buf: &mut Buffer,
    area: Rect,
    waveform: &[MinMax],
    rate: u32,
    ascii: bool,
    safe_glyphs: bool,
    scale: u8,
    gfx: Option<&mut PixelTarget<'_>>,
) {
    let scale = f32::from(scale.max(1));
    if area.width < 3 || area.height < 2 || waveform.is_empty() {
        return;
    }
    let is_mono = waveform
        .iter()
        .any(|p| p.min[0].abs() > 1e-4 || p.max[0].abs() > 1e-4)
        && waveform
            .iter()
            .all(|p| (p.min[0] - p.min[1]).abs() < 1e-5 && (p.max[0] - p.max[1]).abs() < 1e-5);
    let channels: usize = if is_mono { 1 } else { 2 };
    let height = if is_mono {
        area.height
    } else {
        (area.height - u16::from(area.height >= 8)) / 2
    };
    if height == 0 {
        return;
    }
    let gutter = if area.width >= 60 { 5 } else { 2 };
    let width = usize::from(area.width - gutter);
    let view = &waveform[rising_edge_start(waveform, width)..];
    if !is_mono && area.height >= 8 {
        for x in 0..gutter {
            cell(
                buf,
                area,
                x,
                height,
                if ascii { "-" } else { "─" },
                MUTED,
                ascii,
            );
        }
    }
    let mut use_kitty = false;
    if !ascii
        && height > 1
        && let Some(target) = gfx
    {
        let plot_area = Rect {
            x: area.x + gutter,
            y: area.y,
            width: area.width - gutter,
            height: if is_mono {
                height
            } else {
                height * 2 + u16::from(area.height >= 8)
            },
        };
        use_kitty = render_kitty_stereo(
            plot_area,
            height,
            !is_mono && area.height >= 8,
            is_mono,
            view,
            target,
        );
    }
    if !use_kitty && !is_mono && area.height >= 8 {
        for x in gutter..area.width {
            cell(
                buf,
                area,
                x,
                height,
                if ascii { "-" } else { "─" },
                MUTED,
                ascii,
            );
        }
    }
    for channel in 0..channels {
        let top = if is_mono {
            0
        } else {
            u16::try_from(channel).unwrap_or(0) * (height + u16::from(area.height >= 8))
        };
        let ch_label = if is_mono {
            if height == 1 || gutter != 5 {
                "M"
            } else {
                "M +1"
            }
        } else if height == 1 {
            if channel == 0 { "L" } else { "R" }
        } else if gutter == 5 {
            if channel == 0 { "L +1" } else { "R +1" }
        } else if channel == 0 {
            "L"
        } else {
            "R"
        };
        label(buf, area, 0, top, ch_label, TEXT, ascii);
        if gutter == 5 && height > 2 {
            label(buf, area, 0, top + height / 2, "0", MUTED, ascii);
            label(buf, area, 0, top + height - 1, "-1", MUTED, ascii);
        }
        if channel == 0 && rate > 0 && area.width >= 32 && height >= 4 {
            let total_ms = (view.len() as f32 / waveform.len().max(1) as f32)
                * (crate::analysis::analyzer::WAVEFORM_FRAMES as f32 * 1000.0 / rate as f32);
            let div_ms = total_ms / 4.0;
            let time_lbl = format!("{div_ms:.1}ms/div ({total_ms:.0}ms)");
            let tw = u16::try_from(time_lbl.len()).unwrap_or(0);
            if tw + 2 <= area.width.saturating_sub(gutter) {
                label(buf, area, area.width - tw, top, &time_lbl, MUTED, ascii);
            }
        }
        if use_kitty {
            continue;
        }
        let plot = Rect {
            x: area.x + gutter,
            y: area.y + top,
            width: area.width - gutter,
            height,
        };
        if !ascii && !safe_glyphs && height > 1 {
            // Retained Braille bitmask grid (zero per-frame allocs).
            thread_local! {
                static SCOPE_BITS: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
            }
            const BITS: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
            let rows = usize::from(height);
            let px_h = rows * 4;
            let mid_py = (px_h.saturating_sub(1)) / 2;
            let limit = 1.0 / scale;
            let map_py = |v: f32| -> usize {
                let norm = (1.0 - (v / limit).clamp(-1.0, 1.0)) * 0.5;
                (norm * (px_h.saturating_sub(1)) as f32).round() as usize
            };
            SCOPE_BITS.with(|cell_buf| {
                let mut bits = cell_buf.borrow_mut();
                let len = width * rows;
                if bits.len() != len {
                    bits.resize(len, 0);
                }
                bits.fill(0);
                for x in 0..width {
                    let start = x * view.len() / width;
                    let end = ((x + 1) * view.len() / width).max(start + 1);
                    let low = view[start..end]
                        .iter()
                        .fold(1.0_f32, |v, p| v.min(p.min[channel]));
                    let high = view[start..end]
                        .iter()
                        .fold(-1.0_f32, |v, p| v.max(p.max[channel]));
                    let py0 = map_py(high).min(px_h - 1);
                    let py1 = map_py(low).min(px_h - 1);
                    for py in py0.min(py1)..=py0.max(py1) {
                        bits[(py / 4) * width + x] |= BITS[py % 4][0] | BITS[py % 4][1];
                    }
                }
                let mid_row = mid_py / 4;
                let mid_mask = BITS[mid_py % 4][0] | BITS[mid_py % 4][1];
                for r in 0..rows {
                    let y = plot.y + r as u16;
                    for x in 0..width {
                        let sig = bits[r * width + x];
                        let (mask, color) = if sig != 0 {
                            (sig, PLAYING)
                        } else if r == mid_row {
                            (mid_mask, MUTED)
                        } else {
                            continue;
                        };
                        if let Some(ch) = char::from_u32(0x2800 + u32::from(mask))
                            && let Some(c) = buf.cell_mut((plot.x + x as u16, y))
                        {
                            let mut tmp = [0u8; 4];
                            c.set_symbol(ch.encode_utf8(&mut tmp)).set_fg(color);
                        }
                    }
                }
            });
            continue;
        }
        if !ascii && height > 1 {
            Canvas::default()
                .background_color(SURFACE)
                .x_bounds([0.0, width as f64])
                .y_bounds([f64::from(-1.0 / scale), f64::from(1.0 / scale)])
                .marker(symbols::Marker::HalfBlock)
                .paint(|ctx| {
                    ctx.draw(&Line {
                        x1: 0.0,
                        y1: 0.0,
                        x2: width as f64,
                        y2: 0.0,
                        color: MUTED,
                    });
                    ctx.layer();
                    for x in 0..width {
                        let start = x * view.len() / width;
                        let end = ((x + 1) * view.len() / width).max(start + 1);
                        let low = view[start..end]
                            .iter()
                            .fold(1.0_f32, |v, p| v.min(p.min[channel]));
                        let high = view[start..end]
                            .iter()
                            .fold(-1.0_f32, |v, p| v.max(p.max[channel]));
                        ctx.draw(&Line {
                            x1: x as f64 + 0.5,
                            x2: x as f64 + 0.5,
                            y1: f64::from(low),
                            y2: f64::from(high),
                            color: PLAYING,
                        });
                    }
                })
                .render(plot, buf);
            continue;
        }
        let rows = usize::from(height);
        for x in 0..width {
            let start = x * view.len() / width;
            let end = ((x + 1) * view.len() / width).max(start + 1);
            let low = view[start..end]
                .iter()
                .fold(1.0_f32, |v, p| v.min(p.min[channel]));
            let high = view[start..end]
                .iter()
                .fold(-1.0_f32, |v, p| v.max(p.max[channel]));
            if height == 1 {
                let amplitude = low.abs().max(high.abs());
                let level = ((20.0 * amplitude.max(1e-4).log10() + 80.0) / 80.0 * 7.0)
                    .round()
                    .clamp(0.0, 7.0) as usize;
                let glyph = [".", ":", "-", "=", "+", "*", "#", "@"][level];
                cell(buf, area, x as u16 + gutter, top, glyph, PLAYING, ascii);
                continue;
            }
            let limit = 1.0 / scale;
            let row = |v: f32| -> usize {
                ((1.0 - (v / limit).clamp(-1.0, 1.0)) * 0.5 * (rows - 1) as f32).round() as usize
            };
            let first = row(high);
            let last = row(low);
            for r in first..=last {
                cell(
                    buf,
                    area,
                    x as u16 + gutter,
                    top + r as u16,
                    "*",
                    PLAYING,
                    ascii,
                );
            }
            let zero = row(0.0);
            if first > zero || last < zero {
                cell(
                    buf,
                    area,
                    x as u16 + gutter,
                    top + zero as u16,
                    "-",
                    MUTED,
                    ascii,
                );
            }
        }
    }
}

/// One isolated channel trace. Uses the engine's real channel tap window, never the mix.
pub(crate) fn render_mono(
    buf: &mut Buffer,
    area: Rect,
    samples: &[f32],
    ascii: bool,
    safe_glyphs: bool,
    scale: u8,
) {
    let scale = f32::from(scale.max(1));
    if area.width < 3 || area.height < 2 || samples.is_empty() {
        return;
    }
    let height = area.height;
    let gutter = if area.width >= 60 { 4 } else { 2 };
    let width = usize::from(area.width.saturating_sub(gutter));
    if width == 0 {
        return;
    }
    let view = samples;
    if view.is_empty() {
        return;
    }
    if !ascii && !safe_glyphs && height > 1 {
        // Retained Braille bitmask grid (zero per-frame allocs).
        thread_local! {
            static MONO_SCOPE_BITS: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
        }
        const BITS: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
        let plot_x = area.x + gutter;
        let rows = usize::from(height);
        let px_h = rows * 4;
        let mid_py = (px_h.saturating_sub(1)) / 2;
        let limit = 1.0 / scale;
        let map_py = |v: f32| -> usize {
            let norm = (1.0 - (v / limit).clamp(-1.0, 1.0)) * 0.5;
            (norm * (px_h.saturating_sub(1)) as f32).round() as usize
        };
        MONO_SCOPE_BITS.with(|cell_buf| {
            let mut bits = cell_buf.borrow_mut();
            let len = width * rows;
            if bits.len() != len {
                bits.resize(len, 0);
            }
            bits.fill(0);
            for x in 0..width {
                let from = x * view.len() / width;
                let to = ((x + 1) * view.len() / width).max(from + 1).min(view.len());
                let column = &view[from..to];
                let low = column
                    .iter()
                    .copied()
                    .fold(1.0_f32, f32::min)
                    .clamp(-1.0, 1.0);
                let high = column
                    .iter()
                    .copied()
                    .fold(-1.0_f32, f32::max)
                    .clamp(-1.0, 1.0);
                let py0 = map_py(high).min(px_h - 1);
                let py1 = map_py(low).min(px_h - 1);
                for py in py0.min(py1)..=py0.max(py1) {
                    bits[(py / 4) * width + x] |= BITS[py % 4][0] | BITS[py % 4][1];
                }
            }
            let mid_row = mid_py / 4;
            let mid_mask = BITS[mid_py % 4][0] | BITS[mid_py % 4][1];
            for r in 0..rows {
                let y = area.y + r as u16;
                for x in 0..width {
                    let sig = bits[r * width + x];
                    let (mask, color) = if sig != 0 {
                        (sig, PLAYING)
                    } else if r == mid_row {
                        (mid_mask, MUTED)
                    } else {
                        continue;
                    };
                    if let Some(ch) = char::from_u32(0x2800 + u32::from(mask))
                        && let Some(c) = buf.cell_mut((plot_x + x as u16, y))
                    {
                        let mut tmp = [0u8; 4];
                        c.set_symbol(ch.encode_utf8(&mut tmp)).set_fg(color);
                    }
                }
            }
        });
        return;
    }
    if !ascii && height > 1 {
        let plot = Rect {
            x: area.x + gutter,
            y: area.y,
            width: area.width - gutter,
            height,
        };
        Canvas::default()
            .background_color(SURFACE)
            .x_bounds([0.0, width as f64])
            .y_bounds([f64::from(-1.0 / scale), f64::from(1.0 / scale)])
            .marker(symbols::Marker::HalfBlock)
            .paint(|ctx| {
                ctx.draw(&Line {
                    x1: 0.0,
                    y1: 0.0,
                    x2: width as f64,
                    y2: 0.0,
                    color: MUTED,
                });
                for x in 0..width {
                    let from = x * view.len() / width;
                    let to = ((x + 1) * view.len() / width).max(from + 1).min(view.len());
                    let column = &view[from..to];
                    let low = column
                        .iter()
                        .copied()
                        .fold(1.0_f32, f32::min)
                        .clamp(-1.0, 1.0);
                    let high = column
                        .iter()
                        .copied()
                        .fold(-1.0_f32, f32::max)
                        .clamp(-1.0, 1.0);
                    ctx.draw(&Line {
                        x1: x as f64 + 0.5,
                        x2: x as f64 + 0.5,
                        y1: f64::from(low),
                        y2: f64::from(high),
                        color: PLAYING,
                    });
                }
            })
            .render(plot, buf);
        return;
    }
    let rows = usize::from(height);
    for x in 0..width {
        let from = x * view.len() / width;
        let to = ((x + 1) * view.len() / width).max(from + 1).min(view.len());
        let column = &view[from..to];
        let low = column
            .iter()
            .copied()
            .fold(1.0_f32, f32::min)
            .clamp(-1.0, 1.0);
        let high = column
            .iter()
            .copied()
            .fold(-1.0_f32, f32::max)
            .clamp(-1.0, 1.0);
        let limit = 1.0 / scale;
        let row = |v: f32| -> u16 {
            (((1.0 - (v / limit).clamp(-1.0, 1.0)) * 0.5 * (rows - 1) as f32).round() as usize)
                .min(rows - 1) as u16
        };
        let (first, last) = (row(high), row(low));
        for r in first..=last {
            cell(buf, area, x as u16 + gutter, r, "*", PLAYING, ascii);
        }
    }
}

/// Computes real phase correlation (`-1..+1`) and pan balance (`-1..+1`, L to R)
/// from stereo PCM samples. Returns `None` on silence instead of inventing values.
pub(crate) fn stereo_metrics(samples: &[[f32; 2]]) -> (Option<f32>, Option<f32>) {
    let mut sum_ll = 0.0_f64;
    let mut sum_rr = 0.0_f64;
    let mut sum_lr = 0.0_f64;
    for &[l, r] in samples {
        if !l.is_finite() || !r.is_finite() {
            continue;
        }
        let ld = f64::from(l);
        let rd = f64::from(r);
        sum_ll += ld * ld;
        sum_rr += rd * rd;
        sum_lr += ld * rd;
    }
    let eps = 1e-10_f64;
    let corr = if sum_ll > eps && sum_rr > eps {
        Some((sum_lr / (sum_ll * sum_rr).sqrt()).clamp(-1.0, 1.0) as f32)
    } else {
        None
    };
    let n = samples.len().max(1) as f64;
    let rms_l = (sum_ll / n).sqrt();
    let rms_r = (sum_rr / n).sqrt();
    let balance = if rms_l + rms_r > 1e-5 {
        Some(((rms_r - rms_l) / (rms_r + rms_l)).clamp(-1.0, 1.0) as f32)
    } else {
        None
    };
    (corr, balance)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_goniometer(
    buf: &mut Buffer,
    area: Rect,
    samples: &[[f32; 2]],
    levels: crate::analysis::analyzer::Levels,
    ascii: bool,
    safe_glyphs: bool,
    gfx: Option<&mut PixelTarget<'_>>,
) {
    if area.width < 8 || area.height < 4 {
        return;
    }
    let show_bars = area.height >= 9 && area.width >= 36;
    let show_lr = area.width >= 44 && area.height >= 7;
    let bottom_h = if show_bars {
        if area.height >= 10 { 3_u16 } else { 2_u16 }
    } else {
        0
    };
    let left_w = if show_lr { 5_u16 } else { 0 };

    let plot = Rect {
        x: area.x.saturating_add(left_w),
        y: area.y,
        width: area.width.saturating_sub(left_w),
        height: area.height.saturating_sub(bottom_h),
    };
    if plot.width < 4 || plot.height < 3 {
        return;
    }

    let rendered_gfx = if !ascii && let Some(target) = gfx {
        render_kitty_goniometer(plot, samples, target)
    } else {
        false
    };

    if !rendered_gfx {
        render_braille_goniometer(buf, plot, samples, ascii, safe_glyphs);
    }

    if show_lr {
        let lr_area = Rect {
            x: area.x,
            y: area.y,
            width: left_w.saturating_sub(1),
            height: plot.height,
        };
        let label_y = lr_area.bottom().saturating_sub(1);
        let meter_h = lr_area.height.saturating_sub(1);
        for ch in 0..2_usize {
            let x = lr_area.x + ch as u16 * 2;
            let rms_db = crate::analysis::amplitude_to_db(levels.rms[ch]);
            let peak_db = crate::analysis::amplitude_to_db(levels.peak[ch]);
            let rms_rows =
                (((rms_db + 80.0) / 80.0).clamp(0.0, 1.0) * f32::from(meter_h)).round() as u16;
            let peak_row = (levels.peak[ch] > 0.0).then(|| {
                (((peak_db + 80.0) / 80.0).clamp(0.0, 1.0) * f32::from(meter_h))
                    .round()
                    .clamp(1.0, f32::from(meter_h)) as u16
            });
            for r in 0..meter_h {
                let y = lr_area.y + meter_h - 1 - r;
                let (sym, color) = if peak_row == Some(r + 1) {
                    (
                        if ascii { "-" } else { "━" },
                        if levels.clipping[ch] {
                            super::super::ERROR
                        } else {
                            super::super::WARNING
                        },
                    )
                } else if r < rms_rows {
                    let db_at = -80.0 + ((f32::from(r) + 0.5) / f32::from(meter_h.max(1))) * 80.0;
                    let col = if db_at >= -6.0 {
                        super::super::WARNING
                    } else if db_at >= -40.0 {
                        PLAYING
                    } else {
                        super::super::SIGNAL_LOW
                    };
                    (if ascii { "#" } else { "█" }, col)
                } else {
                    (if ascii { "." } else { "·" }, MUTED)
                };
                if let Some(c) = buf.cell_mut((x, y)) {
                    c.set_symbol(sym).set_fg(if ascii {
                        ratatui::style::Color::Reset
                    } else {
                        col_or(color)
                    });
                }
            }
            if let Some(c) = buf.cell_mut((x, label_y)) {
                c.set_symbol(if ch == 0 { "L" } else { "R" })
                    .set_fg(if ascii {
                        ratatui::style::Color::Reset
                    } else {
                        MUTED
                    });
            }
        }
    }

    if show_bars {
        let (corr, balance) = stereo_metrics(samples);
        let y0 = area.bottom().saturating_sub(2);
        let y1 = area.bottom().saturating_sub(1);
        let label_w = 13_u16;
        let readout_w = 9_u16;
        let bar_w = area.width.saturating_sub(label_w + readout_w + 2).max(6);
        let bar_x = area.x + label_w;
        let mid = bar_x + bar_w / 2;
        let fg_muted = if ascii {
            ratatui::style::Color::Reset
        } else {
            MUTED
        };
        let fg_ok = if ascii {
            ratatui::style::Color::Reset
        } else {
            PLAYING
        };
        let fg_warn = if ascii {
            ratatui::style::Color::Reset
        } else {
            super::super::ERROR
        };

        buf.set_stringn(
            area.x,
            y0,
            "Phase Corr: ",
            usize::from(label_w),
            ratatui::style::Style::default().fg(fg_muted),
        );
        for x in bar_x..bar_x + bar_w {
            if let Some(c) = buf.cell_mut((x, y0)) {
                c.set_symbol(if x == mid {
                    if ascii { "|" } else { "┼" }
                } else if ascii {
                    "-"
                } else {
                    "─"
                })
                .set_fg(fg_muted);
            }
        }
        let corr_text = match corr {
            Some(v) => {
                let pos = (bar_x as f32 + (v + 1.0) * 0.5 * (bar_w.saturating_sub(1)) as f32)
                    .round() as u16;
                let color = if v < -0.2 { fg_warn } else { fg_ok };
                if let Some(c) = buf.cell_mut((pos.clamp(bar_x, bar_x + bar_w - 1), y0)) {
                    c.set_symbol(if ascii { "O" } else { "●" }).set_fg(color);
                }
                format!(" ({v:+.2})")
            }
            None => " (  —  )".to_owned(),
        };
        buf.set_stringn(
            bar_x + bar_w,
            y0,
            &corr_text,
            usize::from(readout_w + 2),
            ratatui::style::Style::default().fg(match corr {
                Some(v) if v < -0.2 => fg_warn,
                Some(_) => fg_ok,
                None => fg_muted,
            }),
        );

        buf.set_stringn(
            area.x,
            y1,
            "Pan Balance:",
            usize::from(label_w),
            ratatui::style::Style::default().fg(fg_muted),
        );
        for x in bar_x..bar_x + bar_w {
            if let Some(c) = buf.cell_mut((x, y1)) {
                c.set_symbol(if x == mid {
                    if ascii { "|" } else { "┼" }
                } else if ascii {
                    "-"
                } else {
                    "─"
                })
                .set_fg(fg_muted);
            }
        }
        let bal_text = match balance {
            Some(v) => {
                let pos = (bar_x as f32 + (v + 1.0) * 0.5 * (bar_w.saturating_sub(1)) as f32)
                    .round() as u16;
                if let Some(c) = buf.cell_mut((pos.clamp(bar_x, bar_x + bar_w - 1), y1)) {
                    c.set_symbol(if ascii { "O" } else { "●" }).set_fg(fg_ok);
                }
                let pct = (v * 100.0).round() as i32;
                format!(" ({pct:+3}%)")
            }
            None => " (  —  )".to_owned(),
        };
        buf.set_stringn(
            bar_x + bar_w,
            y1,
            &bal_text,
            usize::from(readout_w + 2),
            ratatui::style::Style::default().fg(if balance.is_some() { fg_ok } else { fg_muted }),
        );
    }
}

#[inline]
const fn col_or(c: ratatui::style::Color) -> ratatui::style::Color {
    c
}

fn render_braille_goniometer(
    buf: &mut Buffer,
    area: Rect,
    samples: &[[f32; 2]],
    ascii: bool,
    safe_glyphs: bool,
) {
    let cx = f64::from(area.width) * 0.5;
    let cy = f64::from(area.height) * 0.5;
    let rx = (cx - 1.0).max(1.0);
    let ry = (cy - 1.0).max(1.0);
    let r = rx.min(ry * 2.0);
    let y_scale = 0.5;
    let inv_sqrt2 = std::f64::consts::FRAC_1_SQRT_2;

    if !ascii && !safe_glyphs {
        // Retained Braille bitmask grid with cached circle graticule (zero per-frame allocs).
        #[derive(Default)]
        struct GonioScratch {
            size: (usize, usize),
            grat: Vec<u8>,
            sig: Vec<u8>,
        }
        thread_local! {
            static SCRATCH: RefCell<GonioScratch> = RefCell::new(GonioScratch::default());
        }
        let w = usize::from(area.width);
        let h = usize::from(area.height);
        let len = w * h;
        let px_w = w * 2;
        let px_h = h * 4;
        let pcx = (px_w as f64 - 1.0) * 0.5;
        let pcy = (px_h as f64 - 1.0) * 0.5;
        let pr = ((px_w as f64 - 2.0).min(px_h as f64 - 2.0) * 0.5).max(2.0);
        let set_dot = |grid: &mut [u8], px: isize, py: isize| {
            if px < 0 || py < 0 || px >= px_w as isize || py >= px_h as isize {
                return;
            }
            const BITS: [[u8; 2]; 4] = [[0x01, 0x08], [0x02, 0x10], [0x04, 0x20], [0x40, 0x80]];
            let cx = (px as usize) / 2;
            let cy = (py as usize) / 4;
            grid[cy * w + cx] |= BITS[(py as usize) % 4][(px as usize) % 2];
        };
        SCRATCH.with(|cell| {
            let mut st = cell.borrow_mut();
            if st.size != (w, h) {
                st.size = (w, h);
                st.grat.resize(len, 0);
                st.grat.fill(0);
                let steps = ((std::f64::consts::TAU * pr).ceil() as usize).clamp(48, 256);
                for i in 0..steps {
                    let a = std::f64::consts::TAU * i as f64 / steps as f64;
                    set_dot(
                        &mut st.grat,
                        (pcx + pr * a.cos()).round() as isize,
                        (pcy + pr * a.sin()).round() as isize,
                    );
                }
                let cyi = pcy.round() as isize;
                for px in ((pcx - pr).round() as isize..=(pcx + pr).round() as isize).step_by(2) {
                    set_dot(&mut st.grat, px, cyi);
                }
                let cxi = pcx.round() as isize;
                for py in ((pcy - pr).round() as isize..=(pcy + pr).round() as isize).step_by(2) {
                    set_dot(&mut st.grat, cxi, py);
                }
            }
            st.sig.resize(len, 0);
            st.sig.fill(0);
            for &[l, rt] in samples {
                if !l.is_finite() || !rt.is_finite() {
                    continue;
                }
                let x = ((f64::from(l) - f64::from(rt)) * inv_sqrt2).clamp(-1.0, 1.0);
                let y = ((f64::from(l) + f64::from(rt)) * inv_sqrt2).clamp(-1.0, 1.0);
                let px = (pcx + x * pr).round() as isize;
                let py = (pcy - y * pr).round() as isize;
                set_dot(&mut st.sig, px, py);
            }
            for row in 0..h {
                for col in 0..w {
                    let idx = row * w + col;
                    let s_bits = st.sig[idx];
                    let g_bits = st.grat[idx];
                    if s_bits == 0 && g_bits == 0 {
                        continue;
                    }
                    let bits = if s_bits != 0 { s_bits } else { g_bits };
                    let color = if s_bits != 0 { PLAYING } else { MUTED };
                    if let Some(ch) = char::from_u32(0x2800 + u32::from(bits))
                        && let Some(c) = buf.cell_mut((area.x + col as u16, area.y + row as u16))
                    {
                        let mut tmp = [0u8; 4];
                        c.set_symbol(ch.encode_utf8(&mut tmp)).set_fg(color);
                    }
                }
            }
        });
        return;
    }
    if !ascii {
        Canvas::default()
            .background_color(SURFACE)
            .x_bounds([0.0, f64::from(area.width)])
            .y_bounds([0.0, f64::from(area.height)])
            .marker(symbols::Marker::HalfBlock)
            .paint(|ctx| {
                let segs = 48usize;
                for i in 0..segs {
                    let a0 = std::f64::consts::TAU * i as f64 / segs as f64;
                    let a1 = std::f64::consts::TAU * (i + 1) as f64 / segs as f64;
                    ctx.draw(&Line {
                        x1: cx + r * a0.cos(),
                        y1: cy + r * a0.sin() * y_scale,
                        x2: cx + r * a1.cos(),
                        y2: cy + r * a1.sin() * y_scale,
                        color: MUTED,
                    });
                }
                ctx.draw(&Line {
                    x1: cx - r,
                    y1: cy,
                    x2: cx + r,
                    y2: cy,
                    color: MUTED,
                });
                ctx.draw(&Line {
                    x1: cx,
                    y1: cy - r * y_scale,
                    x2: cx,
                    y2: cy + r * y_scale,
                    color: MUTED,
                });
                let pts: Vec<(f64, f64)> = samples
                    .iter()
                    .filter(|&&[l, rt]| l.is_finite() && rt.is_finite())
                    .map(|&[l, rt]| {
                        let x = ((f64::from(l) - f64::from(rt)) * inv_sqrt2).clamp(-1.0, 1.0);
                        let y = ((f64::from(l) + f64::from(rt)) * inv_sqrt2).clamp(-1.0, 1.0);
                        (cx + x * r, cy + y * r * y_scale)
                    })
                    .collect();
                ctx.draw(&ratatui::widgets::canvas::Points {
                    coords: &pts,
                    color: PLAYING,
                });
            })
            .render(area, buf);
        return;
    }

    for &[l, rt] in samples {
        if !l.is_finite() || !rt.is_finite() {
            continue;
        }
        let x = ((f64::from(l) - f64::from(rt)) * inv_sqrt2).clamp(-1.0, 1.0);
        let y = ((f64::from(l) + f64::from(rt)) * inv_sqrt2).clamp(-1.0, 1.0);
        let col = (cx + x * r).round();
        let row = (cy - y * r * y_scale).round();
        if col >= 0.0 && row >= 0.0 {
            cell(buf, area, col as u16, row as u16, "*", PLAYING, ascii);
        }
    }
}

fn render_kitty_goniometer(
    plot_area: Rect,
    samples: &[[f32; 2]],
    target: &mut PixelTarget<'_>,
) -> bool {
    let Some((pw, ph)) = target.plot_pixel_dims(plot_area) else {
        return false;
    };
    if pw < 16 || ph < 16 {
        return false;
    }
    let mut hasher = DefaultHasher::new();
    "goniometer".hash(&mut hasher);
    samples.len().hash(&mut hasher);
    for s in samples.iter().step_by((samples.len() / 64).max(1)) {
        (s[0].to_bits(), s[1].to_bits()).hash(&mut hasher);
    }
    (target.theme as u8).hash(&mut hasher);
    target.transparent_bg.hash(&mut hasher);
    (
        plot_area.x,
        plot_area.y,
        plot_area.width,
        plot_area.height,
        pw,
        ph,
    )
        .hash(&mut hasher);
    let content_hash = hasher.finish();

    thread_local! {
        static CACHE: RefCell<(u64, PixelCanvas)> = RefCell::new((0, PixelCanvas::default()));
    }
    let rgba = CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.0 != content_hash || cache.1.width != pw || cache.1.height != ph {
            let tc = theme_colors(target.theme);
            let bg = if target.transparent_bg {
                Rgba::TRANSPARENT
            } else {
                Rgba::rgb(tc.surface)
            };
            cache.1.resize_clear(pw, ph, bg);
            let cx = (pw as f32 - 1.0) * 0.5;
            let cy = (ph as f32 - 1.0) * 0.5;
            let radius = (cx.min(cy) * 0.90).max(2.0);
            let grat = Rgba::with_alpha(tc.divider, 120);
            let cross = Rgba::with_alpha(tc.muted, 80);
            cache.1.draw_circle_aa(cx, cy, radius, grat);
            cache.1.draw_hline(
                (cx - radius).round() as i32,
                (cx + radius).round() as i32,
                cy.round() as i32,
                cross,
            );
            cache.1.draw_vline(
                cx.round() as i32,
                (cy - radius).round() as i32,
                (cy + radius).round() as i32,
                cross,
            );
            let diag = radius * std::f32::consts::FRAC_1_SQRT_2;
            let mut diag_pb = crate::ui::pixel_canvas::PathBuilder::new();
            diag_pb.move_to(cx - diag + 0.5, cy - diag + 0.5);
            diag_pb.line_to(cx + diag + 0.5, cy + diag + 0.5);
            diag_pb.move_to(cx - diag + 0.5, cy + diag + 0.5);
            diag_pb.line_to(cx + diag + 0.5, cy - diag + 0.5);
            if let Some(path) = diag_pb.finish() {
                cache.1.stroke_path(
                    &path,
                    1.0,
                    cross,
                    crate::ui::pixel_canvas::LineJoin::Round,
                    crate::ui::pixel_canvas::LineCap::Round,
                );
            }

            let inv_sqrt2 = std::f32::consts::FRAC_1_SQRT_2;
            let trace_col = Rgba::with_alpha(tc.playing, 210);
            let mut trace_pb = crate::ui::pixel_canvas::PathBuilder::new();
            let mut in_run = false;
            for &[l, r] in samples {
                if !l.is_finite() || !r.is_finite() {
                    in_run = false;
                    continue;
                }
                let x = ((l - r) * inv_sqrt2).clamp(-1.0, 1.0);
                let y = ((l + r) * inv_sqrt2).clamp(-1.0, 1.0);
                let fx = cx + x * radius + 0.5;
                let fy = cy - y * radius + 0.5;
                if in_run {
                    trace_pb.line_to(fx, fy);
                } else {
                    trace_pb.move_to(fx, fy);
                    in_run = true;
                }
            }
            if let Some(path) = trace_pb.finish() {
                cache.1.stroke_path(
                    &path,
                    if ph >= 360 { 1.4 } else { 1.0 },
                    trace_col,
                    crate::ui::pixel_canvas::LineJoin::Bevel,
                    crate::ui::pixel_canvas::LineCap::Butt,
                );
            }
            cache.0 = content_hash;
            cache.1.commit_shared()
        } else {
            cache.1.share_unchanged()
        }
    });
    target.frame_gfx.push(GraphicPlacement {
        slot: target.slot,
        area: plot_area,
        content_hash,
        width: pw,
        height: ph,
        opaque: !target.transparent_bg,
        rgba,
    });
    true
}

fn render_kitty_stereo(
    plot_area: Rect,
    _ch_rows: u16,
    has_divider: bool,
    is_mono: bool,
    view: &[MinMax],
    target: &mut PixelTarget<'_>,
) -> bool {
    let Some((pw, ph)) = target.plot_pixel_dims(plot_area) else {
        return false;
    };
    if pw < 8 || ph < 8 || view.is_empty() {
        return false;
    }

    let total_rows = u32::from(plot_area.height).max(1);
    let div_px_h = if has_divider && !is_mono {
        (ph / total_rows).max(1)
    } else {
        0
    };
    let ch_px_h = if is_mono {
        ph
    } else {
        ph.saturating_sub(div_px_h) / 2
    };
    if ch_px_h == 0 {
        return false;
    }

    let mut hasher = DefaultHasher::new();
    "scope".hash(&mut hasher);
    is_mono.hash(&mut hasher);
    view.len().hash(&mut hasher);
    for p in view.iter().step_by((view.len() / 64).max(1)) {
        (
            p.min[0].to_bits(),
            p.max[0].to_bits(),
            p.min[1].to_bits(),
            p.max[1].to_bits(),
        )
            .hash(&mut hasher);
    }
    (target.theme as u8).hash(&mut hasher);
    target.transparent_bg.hash(&mut hasher);
    (
        plot_area.x,
        plot_area.y,
        plot_area.width,
        plot_area.height,
        pw,
        ph,
    )
        .hash(&mut hasher);
    let content_hash = hasher.finish();

    thread_local! {
        static CACHE: RefCell<(u64, PixelCanvas)> = RefCell::new((0, PixelCanvas::default()));
    }

    let rgba = CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.0 != content_hash || cache.1.width != pw || cache.1.height != ph {
            let tc = theme_colors(target.theme);
            let bg = if target.transparent_bg {
                Rgba::TRANSPARENT
            } else {
                Rgba::rgb(tc.surface)
            };
            cache.1.resize_clear(pw, ph, bg);

            if has_divider {
                let div_y = (ch_px_h + div_px_h / 2) as i32;
                cache
                    .1
                    .draw_hline(0, pw as i32 - 1, div_y, Rgba::with_alpha(tc.divider, 140));
            }

            let pw_usize = pw as usize;
            let zero_col = Rgba::with_alpha(tc.muted, 90);
            let wave_col = Rgba::rgb(tc.playing);
            let channels: usize = if is_mono { 1 } else { 2 };
            for channel in 0..channels {
                let top_y = (channel as u32) * (ch_px_h + div_px_h);
                let cy = top_y as f32 + (ch_px_h as f32 - 1.0) * 0.5;
                let half_h = (ch_px_h as f32 - 2.0).max(1.0) * 0.48;
                cache
                    .1
                    .draw_hline(0, pw as i32 - 1, cy.round() as i32, zero_col);

                if view.len() <= pw_usize && view.len() >= 2 {
                    // Single continuous tiny-skia polyline stroke: no per-segment seams or stair-stepping.
                    let x_scale = (pw as f32 - 1.0) / (view.len() - 1) as f32;
                    let stroke_w = if ph >= 480 { 1.75 } else { 1.15 };
                    let mut pb = crate::ui::pixel_canvas::PathBuilder::new();
                    for (idx, p) in view.iter().enumerate() {
                        let lo = if p.min[channel].is_finite() {
                            p.min[channel].clamp(-1.0, 1.0)
                        } else {
                            0.0
                        };
                        let hi = if p.max[channel].is_finite() {
                            p.max[channel].clamp(-1.0, 1.0)
                        } else {
                            0.0
                        };
                        let fx = idx as f32 * x_scale;
                        let y_top = cy - hi * half_h;
                        let y_bot = cy - lo * half_h;
                        let mid_y = 0.5 * (y_top + y_bot);
                        if (y_bot - y_top) > stroke_w {
                            cache.1.draw_vline(
                                fx.round() as i32,
                                y_top.round() as i32,
                                y_bot.round() as i32,
                                wave_col,
                            );
                        }
                        if idx == 0 {
                            pb.move_to(fx + 0.5, mid_y + 0.5);
                        } else {
                            pb.line_to(fx + 0.5, mid_y + 0.5);
                        }
                    }
                    if let Some(path) = pb.finish() {
                        cache.1.stroke_path(
                            &path,
                            stroke_w,
                            wave_col,
                            crate::ui::pixel_canvas::LineJoin::Bevel,
                            crate::ui::pixel_canvas::LineCap::Butt,
                        );
                    }
                } else {
                    let mut pb = crate::ui::pixel_canvas::PathBuilder::new();
                    for px in 0..pw_usize {
                        let start = px * view.len() / pw_usize;
                        let end = ((px + 1) * view.len() / pw_usize)
                            .max(start + 1)
                            .min(view.len());
                        let low = view[start..end]
                            .iter()
                            .fold(1.0_f32, |v, p| {
                                if p.min[channel].is_finite() {
                                    v.min(p.min[channel])
                                } else {
                                    v
                                }
                            })
                            .clamp(-1.0, 1.0);
                        let high = view[start..end]
                            .iter()
                            .fold(-1.0_f32, |v, p| {
                                if p.max[channel].is_finite() {
                                    v.max(p.max[channel])
                                } else {
                                    v
                                }
                            })
                            .clamp(-1.0, 1.0);
                        let y_top = cy - high * half_h;
                        let y_bot = cy - low * half_h;
                        cache.1.draw_vline(
                            px as i32,
                            y_top.round() as i32,
                            y_bot.round() as i32,
                            wave_col,
                        );
                        let mid_y = 0.5 * (y_top + y_bot);
                        if px == 0 {
                            pb.move_to(px as f32 + 0.5, mid_y + 0.5);
                        } else {
                            pb.line_to(px as f32 + 0.5, mid_y + 0.5);
                        }
                    }
                    if let Some(path) = pb.finish() {
                        cache.1.stroke_path(
                            &path,
                            1.0,
                            wave_col,
                            crate::ui::pixel_canvas::LineJoin::Bevel,
                            crate::ui::pixel_canvas::LineCap::Butt,
                        );
                    }
                }
            }
            cache.0 = content_hash;
            cache.1.commit_shared()
        } else {
            cache.1.share_unchanged()
        }
    });

    target.frame_gfx.push(GraphicPlacement {
        slot: target.slot,
        area: plot_area,
        content_hash,
        width: pw,
        height: ph,
        opaque: !target.transparent_bg,
        rgba,
    });
    true
}
