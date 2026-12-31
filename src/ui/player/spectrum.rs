use std::{
    cell::RefCell,
    collections::{VecDeque, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    time::Duration,
};

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    symbols,
    widgets::{Bar, BarChart, Widget},
};

use crate::analysis::analyzer::{BANDS, HISTORY_COLUMNS, RTA_BANDS, rta_center_hz};

use super::super::{
    halfblock::HalfBlockLutCanvas,
    kitty::{GraphicPlacement, PixelTarget},
    palette::{spectro_lut, spectro_lut_rgb, theme_colors},
    pixel_canvas::{PixelCanvas, Rgba},
    text::format_mmss,
};
use super::{MUTED, PLAYING, SIGNAL_LOW, TEXT, Transport, cell, intensity, warning};

#[path = "levels.rs"]
mod level_view;
pub(super) use level_view::{LevelsSample, render_with_history as levels_with_history};
#[path = "scope.rs"]
mod scope_view;
pub(super) use scope_view::stereo_metrics;

#[allow(clippy::too_many_arguments)]
pub(super) fn scope(
    buf: &mut Buffer,
    area: Rect,
    waveform: &[crate::analysis::analyzer::MinMax],
    rate: u32,
    ascii: bool,
    safe_glyphs: bool,
    scale: u8,
    gfx: Option<&mut PixelTarget<'_>>,
) {
    scope_view::render(buf, area, waveform, rate, ascii, safe_glyphs, scale, gfx);
}

/// Isolated channel trace rendered from the engine's own channel tap.
pub(super) fn scope_mono(
    buf: &mut Buffer,
    area: Rect,
    samples: &[f32],
    ascii: bool,
    safe_glyphs: bool,
    scale: u8,
) {
    scope_view::render_mono(buf, area, samples, ascii, safe_glyphs, scale);
}

/// Stereo Mid/Side goniometer with real phase correlation, pan balance, and L/R meters.
pub(super) fn goniometer(
    buf: &mut Buffer,
    area: Rect,
    samples: &[[f32; 2]],
    levels: crate::analysis::analyzer::Levels,
    ascii: bool,
    safe_glyphs: bool,
    gfx: Option<&mut PixelTarget<'_>>,
) {
    scope_view::render_goniometer(buf, area, samples, levels, ascii, safe_glyphs, gfx);
}

/// Real ISO 1/3-octave RTA bars with dotted dB gridlines and peak-hold caps.
#[allow(clippy::too_many_arguments)]
pub(super) fn rta(
    buf: &mut Buffer,
    area: Rect,
    bands_db: &[f32; RTA_BANDS],
    peaks_db: &[f32; RTA_BANDS],
    ascii: bool,
    safe_glyphs: bool,
) {
    if area.width < 12 || area.height < 4 {
        return;
    }
    let show_axis = area.width >= 48 && area.height >= 8;
    let show_labels = area.height >= 5;
    let gutter = if show_axis { 5_u16 } else { 0 };
    let label_h = if show_labels { 1_u16 } else { 0 };
    let plot_h = area.height.saturating_sub(label_h).max(1);
    let plot_w = area.width.saturating_sub(gutter).max(1);
    let plot_x = area.x + gutter;
    let fg_muted = if ascii { Color::Reset } else { MUTED };
    let fg_peak = if ascii {
        Color::Reset
    } else {
        super::super::ERROR
    };

    if show_axis {
        for db_val in [0_i32, -20, -40, -60, -80] {
            let norm = (db_val + 80) as f32 / 80.0;
            let row = ((1.0 - norm) * f32::from(plot_h.saturating_sub(1))).round() as u16;
            let y = area.y + row;
            if y < area.y + plot_h {
                buf.set_stringn(
                    area.x,
                    y,
                    format!("{db_val:>3} "),
                    usize::from(gutter),
                    Style::default().fg(fg_muted),
                );
                if db_val != 0 && db_val != -80 {
                    for x in (plot_x..plot_x + plot_w).step_by(3) {
                        if let Some(c) = buf.cell_mut((x, y)) {
                            c.set_symbol(if ascii { "." } else { "·" }).set_fg(fg_muted);
                        }
                    }
                }
            }
        }
    }

    let slot_w = usize::from(plot_w) / RTA_BANDS;
    if slot_w == 0 {
        // Too narrow for all 31 bars: draw the tightest fit without inventing data.
        let count = usize::from(plot_w).min(RTA_BANDS);
        for i in 0..count {
            let b0 = i * RTA_BANDS / count;
            let b1 = ((i + 1) * RTA_BANDS / count).max(b0 + 1);
            let val = bands_db[b0..b1].iter().copied().fold(-80.0_f32, f32::max);
            let h = (intensity(val).clamp(0.0, 1.0) * f32::from(plot_h)).round() as u16;
            let x = plot_x + i as u16;
            for r in 0..h {
                let y = area.y + plot_h - 1 - r;
                if let Some(c) = buf.cell_mut((x, y)) {
                    c.set_symbol(if ascii { "#" } else { "█" })
                        .set_fg(if ascii { Color::Reset } else { PLAYING });
                }
            }
        }
        return;
    }

    let bar_w = if slot_w >= 2 { slot_w - 1 } else { 1 };
    let used_w = slot_w * RTA_BANDS;
    let x_pad = plot_x + (usize::from(plot_w).saturating_sub(used_w) / 2) as u16;
    let fill_sym = if ascii {
        "#"
    } else if safe_glyphs {
        "█"
    } else {
        "⣿"
    };
    let peak_sym = if ascii { "=" } else { "⠒" };
    let mut last_label_end = 0_u16;

    for i in 0..RTA_BANDS {
        let bx = x_pad + (i * slot_w) as u16;
        let val = bands_db[i];
        let pk = peaks_db[i];
        let rows = (intensity(val).clamp(0.0, 1.0) * f32::from(plot_h)).round() as u16;
        let pk_row = (pk > -79.5).then(|| {
            (intensity(pk).clamp(0.0, 1.0) * f32::from(plot_h.saturating_sub(1))).round() as u16
        });

        for r in 0..rows {
            let y = area.y + plot_h - 1 - r;
            let ratio = f32::from(r + 1) / f32::from(plot_h.max(1));
            let color = if ascii {
                Color::Reset
            } else if ratio >= 0.45 {
                let t = ((ratio - 0.45) / 0.40).clamp(0.0, 1.0);
                crate::ui::fx::lerp_color(PLAYING, super::super::WARNING, t)
            } else {
                let t = (ratio / 0.45).clamp(0.0, 1.0);
                crate::ui::fx::lerp_color(SIGNAL_LOW, PLAYING, t)
            };
            for dx in 0..bar_w as u16 {
                if let Some(c) = buf.cell_mut((bx + dx, y)) {
                    c.set_symbol(fill_sym).set_fg(color);
                }
            }
        }
        if let Some(pr) = pk_row {
            let y = area.y + plot_h - 1 - pr;
            for dx in 0..bar_w as u16 {
                if let Some(c) = buf.cell_mut((bx + dx, y)) {
                    c.set_symbol(peak_sym).set_fg(fg_peak);
                }
            }
        }
        if show_labels {
            let hz = rta_center_hz(i);
            let txt = if hz >= 1000.0 {
                format!("{}k", (hz / 1000.0).round() as u32)
            } else {
                format!("{}", hz.round() as u32)
            };
            let w = txt.len() as u16;
            if bx >= last_label_end && bx + w <= area.right() {
                buf.set_stringn(
                    bx,
                    area.y + plot_h,
                    &txt,
                    usize::from(w),
                    Style::default().fg(fg_muted),
                );
                last_label_end = bx + w + 2;
            }
        }
    }
}

pub(super) fn spectrum_trail(
    buf: &mut Buffer,
    area: Rect,
    previous: &[f32; BANDS],
    current: &[f32; BANDS],
    elapsed: Duration,
) {
    let height = area.height.saturating_sub(1).max(1);
    let gutter = if area.width >= 60 && area.height >= 8 {
        5
    } else {
        0
    };
    let width = usize::from(area.width.saturating_sub(gutter));
    let stride = width.div_ceil(BANDS).max(1);
    let count = (width / stride).min(BANDS);
    let fade = 1.0 - elapsed.as_secs_f32() / 0.150;
    let (Color::Rgb(r, g, b), Color::Rgb(sr, sg, sb)) = (SIGNAL_LOW, super::super::SURFACE) else {
        return;
    };
    let blend =
        |from: u8, to: u8| (f32::from(from) * fade + f32::from(to) * (1.0 - fade)).round() as u8;
    let color = Color::Rgb(blend(r, sr), blend(g, sg), blend(b, sb));
    for x in 0..count {
        let first = x * BANDS / count;
        let last = ((x + 1) * BANDS / count).max(first + 1);
        let old = previous[first..last]
            .iter()
            .copied()
            .fold(-80.0_f32, f32::max);
        let new = current[first..last]
            .iter()
            .copied()
            .fold(-80.0_f32, f32::max);
        let top = (intensity(old).clamp(0.0, 1.0) * f32::from(height)).round() as u16;
        let bottom = (intensity(new).clamp(0.0, 1.0) * f32::from(height)).round() as u16;
        for row in bottom..top {
            let y = area.y + height - row - 1;
            let cell_x = area.x + gutter + u16::try_from(x * stride).unwrap_or(0);
            if let Some(cell) = buf
                .cell_mut((cell_x, y))
                .filter(|cell| cell.symbol() == " ")
            {
                cell.set_symbol("░").set_fg(color);
            }
        }
    }
}

fn label(buf: &mut Buffer, area: Rect, x: u16, y: u16, text: &str, color: Color, ascii: bool) {
    for (offset, ch) in text.chars().enumerate() {
        let Ok(offset) = u16::try_from(offset) else {
            break;
        };
        let Some(x) = x.checked_add(offset) else {
            break;
        };
        if x >= area.width {
            break;
        }
        let mut symbol = [0; 4];
        cell(buf, area, x, y, ch.encode_utf8(&mut symbol), color, ascii);
    }
}

fn frequency(band: usize, rate: u32) -> f32 {
    let high = (rate as f32 / 2.0).clamp(20.0, 20_000.0);
    20.0 * (high / 20.0).powf(band as f32 / BANDS as f32)
}

fn hz_label(hz: f32) -> String {
    if hz >= 1000.0 {
        format!("{}k", (hz / 1000.0).round() as u32)
    } else {
        format!("{}", hz.round() as u32)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn spectrum(
    buf: &mut Buffer,
    area: Rect,
    bands: &[f32; BANDS],
    peaks: &[f32; BANDS],
    trail: Option<(&[f32; BANDS], Duration)>,
    rate: u32,
    ascii: bool,
    shown: usize,
    gfx: Option<&mut PixelTarget<'_>>,
) -> bool {
    if area.width == 0 || area.height == 0 {
        return false;
    }
    // Cropping the rendered bins keeps the analyzer's own FFT untouched.
    let shown = shown.clamp(1, BANDS);
    let chart_height = area.height.saturating_sub(1).max(1);
    let gutter = if area.width >= 60 && area.height >= 8 {
        5
    } else {
        0
    };
    let width = usize::from(area.width - gutter);
    let stride = width.div_ceil(shown).max(1);
    let count = (width / stride).min(shown);
    if count == 0 {
        return false;
    }
    let bands = &bands[..shown];
    let peaks = &peaks[..shown];
    let bar_width = u16::try_from(stride.saturating_sub(1).max(1)).unwrap_or(1);
    let gap = u16::from(stride > 1);
    if gutter > 0 {
        label(buf, area, 0, 0, "0dB", MUTED, ascii);
        label(buf, area, 0, chart_height / 2, "-40", MUTED, ascii);
        label(buf, area, 0, chart_height - 1, "-80", MUTED, ascii);
    }

    let mut rendered_kitty = false;
    if !ascii && let Some(target) = gfx {
        let plot_rect = Rect {
            x: area.x + gutter,
            y: area.y,
            width: area.width - gutter,
            height: chart_height,
        };
        rendered_kitty = spectrum_kitty(
            plot_rect,
            bands,
            peaks,
            trail.map(|(p, e)| (&p[..shown], e)),
            target,
        );
    }

    if !rendered_kitty {
        let bars: Vec<_> = (0..count)
            .map(|x| {
                let first = x * shown / count;
                let last = ((x + 1) * shown / count).max(first + 1);
                let value = bands[first..last].iter().copied().fold(-80.0_f32, f32::max);
                Bar::default()
                    .value((intensity(value).clamp(0.0, 1.0) * 80.0).round() as u64)
                    .text_value("")
                    .style(Style::default().fg(if ascii {
                        Color::Reset
                    } else if value < -40.0 {
                        SIGNAL_LOW
                    } else {
                        PLAYING
                    }))
            })
            .collect();
        let chart = BarChart::new(bars)
            .bar_width(bar_width)
            .bar_gap(gap)
            .max(80);
        let chart = if ascii {
            chart.bar_set(symbols::bar::Set {
                full: "#",
                empty: " ",
                seven_eighths: "#",
                three_quarters: "#",
                five_eighths: "#",
                half: "#",
                three_eighths: "#",
                one_quarter: "#",
                one_eighth: "#",
            })
        } else {
            chart
        };
        chart.render(
            Rect {
                x: area.x + gutter,
                width: area.width - gutter,
                height: chart_height,
                ..area
            },
            buf,
        );
        for x in 0..count {
            let first = x * shown / count;
            let last = ((x + 1) * shown / count).max(first + 1);
            let peak = peaks[first..last].iter().copied().fold(-80.0_f32, f32::max);
            if peak > -80.0 {
                let row = chart_height.saturating_sub(
                    1 + (intensity(peak).clamp(0.0, 1.0) * (chart_height - 1) as f32).round()
                        as u16,
                );
                for offset in 0..bar_width {
                    cell(
                        buf,
                        area,
                        gutter + u16::try_from(x * stride).unwrap_or(0) + offset,
                        row,
                        if ascii { "-" } else { "─" },
                        warning(),
                        ascii,
                    );
                }
            }
        }
    }

    if area.height > 1 {
        let mut label_end = 0;
        let label_span = if rendered_kitty {
            width
        } else {
            count * stride
        };
        let high = frequency(shown.saturating_sub(1), rate);
        let scale_info = (rate > 0 && width >= 44 && chart_height >= 4).then(|| {
            let bin_hz = rate as f32 / 2048.0;
            let sep = if ascii { "|" } else { "·" };
            format!("step {bin_hz:.0}Hz {sep} max {}", hz_label(high))
        });
        let info_w = scale_info
            .as_ref()
            .and_then(|s| u16::try_from(s.len()).ok())
            .filter(|&iw| iw + 12 <= area.width.saturating_sub(gutter))
            .unwrap_or(0);
        let tick_limit = if info_w > 0 {
            width.saturating_sub(usize::from(info_w) + 1)
        } else {
            width
        };
        for hz in [60.0_f32, 250.0, 1000.0, 4000.0, 8000.0, 16000.0] {
            if hz > high {
                continue;
            }
            let x = ((hz / 20.0).ln() / (high / 20.0).ln() * label_span as f32) as u16;
            let text = hz_label(hz);
            if x < label_end || usize::from(x.saturating_add(text.len() as u16)) > tick_limit {
                continue;
            }
            label(buf, area, gutter + x, area.height - 1, &text, MUTED, ascii);
            label_end = x + text.len() as u16 + 1;
        }
        if info_w > 0
            && let Some(info) = scale_info
        {
            label(
                buf,
                area,
                area.width - info_w,
                area.height - 1,
                &info,
                MUTED,
                ascii,
            );
        }
    }
    rendered_kitty
}

pub(super) fn spectrum_split(
    buf: &mut Buffer,
    area: Rect,
    bands_lr: &[[f32; BANDS]; 2],
    peaks_lr: &[[f32; BANDS]; 2],
    rate: u32,
    ascii: bool,
    shown: usize,
) {
    if area.width < 8 || area.height < 5 {
        let _ = spectrum(
            buf,
            area,
            &bands_lr[0],
            &peaks_lr[0],
            None,
            rate,
            ascii,
            shown,
            None,
        );
        return;
    }
    let body_h = area.height.saturating_sub(1);
    let lane_h = (body_h.saturating_sub(1)) / 2;
    if lane_h == 0 {
        return;
    }
    let gutter = if area.width >= 60 { 5 } else { 2 };
    let width = usize::from(area.width - gutter);
    let shown = shown.clamp(1, BANDS);
    let stride = width.div_ceil(shown).max(1);
    let count = (width / stride).min(shown);
    if count == 0 {
        return;
    }
    let bar_width = u16::try_from(stride.saturating_sub(1).max(1)).unwrap_or(1);
    let gap = u16::from(stride > 1);

    for ch in 0..2_usize {
        let top = (ch as u16) * (lane_h + 1);
        let ch_name = if ch == 0 { "L" } else { "R" };
        if gutter >= 5 {
            label(buf, area, 0, top, &format!("{ch_name} 0"), MUTED, ascii);
            if lane_h >= 3 {
                label(buf, area, 0, top + lane_h - 1, "-80", MUTED, ascii);
            }
        } else {
            label(buf, area, 0, top, ch_name, TEXT, ascii);
        }
        let b_slice = &bands_lr[ch][..shown];
        let p_slice = &peaks_lr[ch][..shown];
        let bars: Vec<_> = (0..count)
            .map(|x| {
                let first = x * shown / count;
                let last = ((x + 1) * shown / count).max(first + 1);
                let value = b_slice[first..last]
                    .iter()
                    .copied()
                    .fold(-80.0_f32, f32::max);
                Bar::default()
                    .value((intensity(value).clamp(0.0, 1.0) * 80.0).round() as u64)
                    .text_value("")
                    .style(Style::default().fg(if ascii {
                        Color::Reset
                    } else if value < -40.0 {
                        SIGNAL_LOW
                    } else {
                        PLAYING
                    }))
            })
            .collect();
        let chart = BarChart::new(bars)
            .bar_width(bar_width)
            .bar_gap(gap)
            .max(80);
        let chart = if ascii {
            chart.bar_set(symbols::bar::Set {
                full: "#",
                empty: " ",
                seven_eighths: "#",
                three_quarters: "#",
                five_eighths: "#",
                half: "#",
                three_eighths: "#",
                one_quarter: "#",
                one_eighth: "#",
            })
        } else {
            chart
        };
        chart.render(
            Rect {
                x: area.x + gutter,
                y: area.y + top,
                width: area.width - gutter,
                height: lane_h,
            },
            buf,
        );
        for x in 0..count {
            let first = x * shown / count;
            let last = ((x + 1) * shown / count).max(first + 1);
            let peak = p_slice[first..last]
                .iter()
                .copied()
                .fold(-80.0_f32, f32::max);
            if peak > -80.0 {
                let row = top
                    + lane_h.saturating_sub(
                        1 + (intensity(peak).clamp(0.0, 1.0) * (lane_h - 1) as f32).round() as u16,
                    );
                for offset in 0..bar_width {
                    cell(
                        buf,
                        area,
                        gutter + u16::try_from(x * stride).unwrap_or(0) + offset,
                        row,
                        if ascii { "-" } else { "─" },
                        warning(),
                        ascii,
                    );
                }
            }
        }
    }

    let div_y = lane_h;
    for x in 0..area.width {
        cell(
            buf,
            area,
            x,
            div_y,
            if ascii { "-" } else { "─" },
            MUTED,
            ascii,
        );
    }
    let mut label_end = 0;
    let label_span = count * stride;
    let high = frequency(shown.saturating_sub(1), rate);
    for hz in [60.0_f32, 250.0, 1000.0, 4000.0, 8000.0, 16000.0] {
        if hz > high {
            continue;
        }
        let x = ((hz / 20.0).ln() / (high / 20.0).ln() * label_span as f32) as u16;
        let text = hz_label(hz);
        if x < label_end || x.saturating_add(text.len() as u16) > width as u16 {
            continue;
        }
        label(buf, area, gutter + x, area.height - 1, &text, MUTED, ascii);
        label_end = x + text.len() as u16 + 1;
    }
    if rate > 0 && width >= 32 {
        let bin_hz = rate as f32 / 2048.0;
        let sep = if ascii { "|" } else { "·" };
        let info = format!("L/R {sep} step {bin_hz:.0}Hz {sep} max {}", hz_label(high));
        let iw = u16::try_from(info.len()).unwrap_or(0);
        if iw < area.width.saturating_sub(gutter) {
            label(buf, area, area.width - iw, 0, &info, MUTED, ascii);
        }
    }
}

fn spectrum_kitty(
    plot_rect: Rect,
    bands: &[f32],
    peaks: &[f32],
    trail: Option<(&[f32], Duration)>,
    target: &mut PixelTarget<'_>,
) -> bool {
    let Some((pw, ph)) = target.plot_pixel_dims(plot_rect) else {
        return false;
    };
    if pw < 32 || ph < 12 {
        return false;
    }

    let mut hasher = DefaultHasher::new();
    "spectrum".hash(&mut hasher);
    for b in bands {
        b.to_bits().hash(&mut hasher);
    }
    for p in peaks {
        p.to_bits().hash(&mut hasher);
    }
    if let Some((prev, elapsed)) = trail {
        (elapsed.as_millis() / 16).hash(&mut hasher);
        for p in prev.iter().step_by(4) {
            p.to_bits().hash(&mut hasher);
        }
    }
    (target.theme as u8).hash(&mut hasher);
    target.transparent_bg.hash(&mut hasher);
    (
        plot_rect.x,
        plot_rect.y,
        plot_rect.width,
        plot_rect.height,
        pw,
        ph,
    )
        .hash(&mut hasher);
    let content_hash = hasher.finish();

    thread_local! {
        static CACHE: RefCell<Vec<(crate::ui::GraphicSlot, u64, PixelCanvas)>> =
            const { RefCell::new(Vec::new()) };
    }

    let rgba = CACHE.with(|cell| {
        let mut caches = cell.borrow_mut();
        let idx = caches
            .iter()
            .position(|(slot, _, _)| *slot == target.slot)
            .unwrap_or_else(|| {
                caches.push((target.slot, 0, PixelCanvas::default()));
                caches.len() - 1
            });
        let cache = &mut caches[idx];
        if cache.1 != content_hash || cache.2.width != pw || cache.2.height != ph {
            let tc = theme_colors(target.theme);
            let bg = if target.transparent_bg {
                Rgba::TRANSPARENT
            } else {
                Rgba::rgb(tc.surface)
            };
            cache.2.resize_clear(pw, ph, bg);

            // Subtle -40dB horizontal reference line.
            let mid_y = (ph as i32) / 2;
            cache
                .2
                .draw_hline(0, pw as i32 - 1, mid_y, Rgba::with_alpha(tc.divider, 70));

            let lut = spectro_lut_rgb(target.theme);
            let bars_n = bands.len().max(1);
            let bar_step = pw as f32 / bars_n as f32;
            let gap_px = if bar_step >= 3.0 { 1 } else { 0 };
            let ph_f = ph as f32;

            for b in 0..bars_n {
                let x0 = (b as f32 * bar_step).round() as i32;
                let x1 = (((b + 1) as f32 * bar_step).round() as i32 - gap_px).max(x0 + 1);
                let norm = intensity(bands[b]).clamp(0.0, 1.0);
                let bar_h = (norm * ph_f).round() as i32;
                let top_y = (ph as i32 - bar_h).clamp(0, ph as i32);

                if let Some((prev, elapsed)) = trail {
                    let prev_norm = intensity(prev[b]).clamp(0.0, 1.0);
                    let prev_top =
                        (ph as i32 - (prev_norm * ph_f).round() as i32).clamp(0, ph as i32);
                    if prev_top < top_y {
                        let fade = (1.0 - elapsed.as_secs_f32() / 0.150).clamp(0.0, 1.0);
                        let alpha = (fade * 140.0).round() as u8;
                        cache.2.fill_rect(
                            x0,
                            prev_top,
                            x1,
                            top_y,
                            Rgba::with_alpha(tc.signal_low, alpha),
                        );
                    }
                }

                for y in top_y..(ph as i32) {
                    let frac_from_bottom = 1.0 - (y as f32 / ph_f);
                    let lut_idx = ((frac_from_bottom * 220.0).round() as usize + 35).min(255);
                    cache.2.draw_hline(x0, x1 - 1, y, Rgba::rgb(lut[lut_idx]));
                }

                let peak_db = peaks[b];
                if peak_db > -80.0 {
                    let peak_norm = intensity(peak_db).clamp(0.0, 1.0);
                    let py = (ph as i32 - (peak_norm * (ph_f - 2.0)).round() as i32 - 1)
                        .clamp(0, ph as i32 - 2);
                    cache
                        .2
                        .fill_rect(x0, py, x1, (py + 2).min(ph as i32), Rgba::rgb(tc.warning));
                }
            }
            cache.1 = content_hash;
            cache.2.commit_shared()
        } else {
            cache.2.share_unchanged()
        }
    });

    target.frame_gfx.push(GraphicPlacement {
        slot: target.slot,
        area: plot_rect,
        content_hash,
        width: pw,
        height: ph,
        opaque: !target.transparent_bg,
        rgba,
    });
    true
}

pub(super) fn spectrogram(
    buf: &mut Buffer,
    area: Rect,
    history: &VecDeque<Option<[f32; BANDS]>>,
    history_seq: u64,
    rate: u32,
    ascii: bool,
    gfx: Option<&mut PixelTarget<'_>>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let axis = if area.width >= 12 { 5 } else { 0 };
    let width = usize::from(area.width - axis);
    if width == 0 {
        return;
    }
    let rows = usize::from(if area.height >= 3 {
        area.height - 1
    } else {
        area.height
    });
    if axis > 0 {
        for row in 0..rows {
            if row == 0 || row == rows / 2 || row == rows - 1 {
                let first = (rows - row - 1) * BANDS / rows;
                let last = ((rows - row) * BANDS / rows).max(first + 1).min(BANDS);
                label(
                    buf,
                    area,
                    0,
                    row as u16,
                    &hz_label(frequency(if row == 0 { last } else { first }, rate)),
                    MUTED,
                    ascii,
                );
            }
        }
    }
    if area.height >= 3 {
        let legend_y = area.height - 1;
        label(buf, area, axis, legend_y, "-80dB", MUTED, ascii);
        let ramp_x = axis + 6;
        if ascii {
            label(buf, area, ramp_x, legend_y, ".:*#", MUTED, ascii);
            label(buf, area, ramp_x + 5, legend_y, "0dB", MUTED, ascii);
        } else {
            let lut = spectro_lut();
            for step in 0..8u16 {
                let idx = ((usize::from(step) + 1) * 255 / 8).min(255);
                let cx = ramp_x + step;
                if cx < area.width
                    && let Some(c) = buf.cell_mut((area.x + cx, area.y + legend_y))
                {
                    c.set_symbol("█").set_style(Style::default().fg(lut[idx]));
                }
            }
            label(buf, area, ramp_x + 9, legend_y, "0dB", MUTED, ascii);
        }
        if rate > 0 && area.width >= axis + 36 {
            let bin_hz = rate as f32 / 2048.0;
            let high = frequency(BANDS - 1, rate);
            let sep = if ascii { "|" } else { "·" };
            let info = format!("step {bin_hz:.0}Hz {sep} max {}", hz_label(high));
            let iw = u16::try_from(info.len()).unwrap_or(0);
            let min_right = ramp_x + if ascii { 10 } else { 14 };
            if area.width.saturating_sub(iw) >= min_right {
                label(buf, area, area.width - iw, legend_y, &info, MUTED, ascii);
            }
        }
    }
    let plot_rect = Rect {
        x: area.x + axis,
        y: area.y,
        width: width as u16,
        height: rows as u16,
    };
    if !ascii
        && let Some(target) = gfx
        && spectrogram_kitty(plot_rect, history, history_seq, rate, target)
    {
        return;
    }
    let offset = HISTORY_COLUMNS.saturating_sub(history.len());
    if ascii {
        for x in 0..width {
            let from = x * HISTORY_COLUMNS / width;
            let to = ((x + 1) * HISTORY_COLUMNS / width)
                .max(from + 1)
                .min(HISTORY_COLUMNS);
            let mut col_bands = [crate::analysis::FLOOR_DB; BANDS];
            let mut present = false;
            for index in from..to {
                if let Some(Some(bands)) =
                    index.checked_sub(offset).and_then(|idx| history.get(idx))
                {
                    crate::analysis::simd::max_bands_inplace(&mut col_bands, bands);
                    present = true;
                }
            }
            // A missing bucket stays empty even when its neighbors contain measured silence.
            if !present {
                continue;
            }
            for row in 0..rows {
                let first = (rows - row - 1) * BANDS / rows;
                let last = ((rows - row) * BANDS / rows).max(first + 1).min(BANDS);
                let value = col_bands[first..last]
                    .iter()
                    .copied()
                    .fold(crate::analysis::FLOOR_DB, f32::max);
                let index = (intensity(value).clamp(0.0, 1.0) * 4.0).round() as usize;
                let glyph = [".", ":", "*", "#", "#"][index];
                cell(
                    buf,
                    area,
                    axis + x as u16,
                    row as u16,
                    glyph,
                    if value < -40.0 {
                        SIGNAL_LOW
                    } else if value > -8.0 {
                        warning()
                    } else {
                        PLAYING
                    },
                    ascii,
                );
            }
        }
        return;
    }

    std::thread_local! {
        static SPECTRO_CANVAS: std::cell::RefCell<HalfBlockLutCanvas> =
            std::cell::RefCell::new(HalfBlockLutCanvas::default());
    }
    let lut = spectro_lut();
    SPECTRO_CANVAS.with(|cell| {
        let mut canvas = cell.borrow_mut();
        canvas.clear_resize(width as u16, rows as u16);
        let pixel_rows = canvas.pixel_height();
        for x in 0..width {
            let from = x * HISTORY_COLUMNS / width;
            let to = ((x + 1) * HISTORY_COLUMNS / width)
                .max(from + 1)
                .min(HISTORY_COLUMNS);
            let mut col_bands = [crate::analysis::FLOOR_DB; BANDS];
            let mut present = false;
            for index in from..to {
                if let Some(Some(bands)) =
                    index.checked_sub(offset).and_then(|idx| history.get(idx))
                {
                    crate::analysis::simd::max_bands_inplace(&mut col_bands, bands);
                    present = true;
                }
            }
            // A missing bucket stays empty even when its neighbors contain measured silence.
            if !present {
                continue;
            }
            for py in 0..pixel_rows {
                let first = (pixel_rows - py - 1) * BANDS / pixel_rows;
                let last = ((pixel_rows - py) * BANDS / pixel_rows)
                    .max(first + 1)
                    .min(BANDS);
                let value = col_bands[first..last]
                    .iter()
                    .copied()
                    .fold(crate::analysis::FLOOR_DB, f32::max);
                let norm = intensity(value).clamp(0.0, 1.0);
                if norm <= 0.04 {
                    continue;
                }
                let idx = ((norm * 254.0).round() as u8).saturating_add(1);
                canvas.set_idx(x, py, idx);
            }
        }
        canvas.blit_lut(
            buf,
            Rect {
                x: area.x + axis,
                y: area.y,
                width: width as u16,
                height: rows as u16,
            },
            lut,
        );
    });
}

fn normalize_bands_64(src: &[f32; BANDS], dst: &mut [f32; BANDS]) {
    for (&s, d) in src.iter().zip(dst.iter_mut()) {
        *d = ((s + 80.0) / 80.0).clamp(0.0, 1.0);
    }
}

fn spectrogram_kitty(
    plot_rect: Rect,
    history: &VecDeque<Option<[f32; BANDS]>>,
    history_seq: u64,
    rate: u32,
    target: &mut PixelTarget<'_>,
) -> bool {
    let Some((pw, ph)) = target.spectrogram_pixel_dims(plot_rect) else {
        return false;
    };
    if pw < 8 || ph < 8 {
        return false;
    }

    let mut hasher = DefaultHasher::new();
    "spectro".hash(&mut hasher);
    history_seq.hash(&mut hasher);
    history.len().hash(&mut hasher);
    rate.hash(&mut hasher);
    (target.theme as u8).hash(&mut hasher);
    target.transparent_bg.hash(&mut hasher);
    (
        plot_rect.x,
        plot_rect.y,
        plot_rect.width,
        plot_rect.height,
        pw,
        ph,
    )
        .hash(&mut hasher);
    let content_hash = hasher.finish();

    struct SpectroCache {
        hash: u64,
        canvas: PixelCanvas,
        row_lut: Vec<(usize, usize, f32)>,
        col_bytes: Vec<[u8; 4]>,
    }

    thread_local! {
        static CACHE: RefCell<SpectroCache> = RefCell::new(SpectroCache {
            hash: 0,
            canvas: PixelCanvas::default(),
            row_lut: Vec::new(),
            col_bytes: Vec::new(),
        });
    }

    let rgba = CACHE.with(|cell| {
        let mut cache = cell.borrow_mut();
        if cache.hash != content_hash || cache.canvas.width != pw || cache.canvas.height != ph {
            let tc = theme_colors(target.theme);
            let bg = if target.transparent_bg {
                Rgba::TRANSPARENT
            } else {
                Rgba::rgb(tc.surface)
            };
            cache.canvas.resize_clear(pw, ph, bg);

            let lut = spectro_lut_rgb(target.theme);
            let offset = HISTORY_COLUMNS.saturating_sub(history.len());
            let pw_usize = pw as usize;
            let ph_usize = ph as usize;

            if cache.row_lut.len() != ph_usize {
                let max_py = (ph_usize.saturating_sub(1)).max(1) as f32;
                cache.row_lut.clear();
                cache.row_lut.extend((0..ph_usize).map(|py| {
                    let band_f = (1.0 - (py as f32 / max_py)) * (BANDS - 1) as f32;
                    let b0 = (band_f.floor() as usize).min(BANDS - 1);
                    let b1 = (b0 + 1).min(BANDS - 1);
                    (b0, b1, band_f - b0 as f32)
                }));
                cache.col_bytes.resize(ph_usize, [0; 4]);
            }

            let grid_rows = [ph_usize / 4, ph_usize / 2, (ph_usize * 3) / 4];
            let grid_rgba = {
                let a = 70.0_f32 / 255.0;
                let inv = 1.0 - a;
                let r = (f32::from(tc.divider[0]) * a + f32::from(bg.r) * inv).round() as u8;
                let g = (f32::from(tc.divider[1]) * a + f32::from(bg.g) * inv).round() as u8;
                let b = (f32::from(tc.divider[2]) * a + f32::from(bg.b) * inv).round() as u8;
                let out_a = if target.transparent_bg { 70 } else { 255 };
                [r, g, b, out_a]
            };

            let mut norm_bands = [0.0_f32; BANDS];
            let mut last_range: Option<(usize, usize)> = None;
            let mut last_present = false;
            let row_stride = pw_usize * 4;
            let SpectroCache {
                canvas,
                row_lut,
                col_bytes,
                ..
            } = &mut *cache;
            let data = &mut canvas.data;

            for px in 0..pw_usize {
                let from = px * HISTORY_COLUMNS / pw_usize;
                let to = ((px + 1) * HISTORY_COLUMNS / pw_usize)
                    .max(from + 1)
                    .min(HISTORY_COLUMNS);
                if last_range != Some((from, to)) {
                    let mut col_bands = [crate::analysis::FLOOR_DB; BANDS];
                    let mut present = false;
                    for index in from..to {
                        if let Some(Some(bands)) =
                            index.checked_sub(offset).and_then(|idx| history.get(idx))
                        {
                            crate::analysis::simd::max_bands_inplace(&mut col_bands, bands);
                            present = true;
                        }
                    }
                    last_range = Some((from, to));
                    last_present = present;
                    if present {
                        normalize_bands_64(&col_bands, &mut norm_bands);
                        for (py, &(b0, b1, frac)) in row_lut.iter().enumerate() {
                            let norm = norm_bands[b0] * (1.0 - frac) + norm_bands[b1] * frac;
                            if norm <= 0.04 {
                                col_bytes[py] = [0; 4];
                            } else {
                                let idx =
                                    ((norm * 254.0).round() as usize).saturating_add(1).min(255);
                                let rgb = lut[idx];
                                col_bytes[py] = [rgb[0], rgb[1], rgb[2], 255];
                            }
                        }
                    }
                }
                if !last_present {
                    continue;
                }
                let x_off = px * 4;
                for (py, &rgba_px) in col_bytes.iter().enumerate().take(ph_usize) {
                    if rgba_px[3] != 0 {
                        let off = py * row_stride + x_off;
                        data[off..off + 4].copy_from_slice(&rgba_px);
                    }
                }
                if px % 4 == 0 {
                    for &gy in &grid_rows {
                        if gy < ph_usize && col_bytes[gy][3] == 0 {
                            let off = gy * row_stride + x_off;
                            data[off..off + 4].copy_from_slice(&grid_rgba);
                        }
                    }
                }
            }
            cache.hash = content_hash;
            cache.canvas.commit_shared()
        } else {
            cache.canvas.share_unchanged()
        }
    });

    target.frame_gfx.push(GraphicPlacement {
        slot: target.slot,
        area: plot_rect,
        content_hash,
        width: pw,
        height: ph,
        opaque: !target.transparent_bg,
        rgba,
    });
    true
}

const NOTE_DOTS_MIN_NOTE: u16 = 36; // C2
const NOTE_DOTS_MAX_NOTE: u16 = 96; // C7

fn note_dots_y(area: Rect, midi_note: u8) -> u16 {
    let clamped = u16::from(midi_note).clamp(NOTE_DOTS_MIN_NOTE, NOTE_DOTS_MAX_NOTE);
    let norm = f32::from(clamped - NOTE_DOTS_MIN_NOTE)
        / f32::from(NOTE_DOTS_MAX_NOTE - NOTE_DOTS_MIN_NOTE);
    let row = ((1.0 - norm) * f32::from(area.height.saturating_sub(1))).round() as u16;
    area.y + row.min(area.height.saturating_sub(1))
}

fn note_dots_glyph(level: u8, ascii: bool, safe_glyphs: bool) -> char {
    if ascii || safe_glyphs {
        if level >= 170 {
            '#'
        } else if level >= 85 {
            'o'
        } else {
            '.'
        }
    } else if level >= 170 {
        '●'
    } else if level >= 85 {
        '◉'
    } else {
        '•'
    }
}

fn draw_note_dots_grid(buf: &mut Buffer, area: Rect, ascii: bool, safe_glyphs: bool) -> (u16, u16) {
    use crate::ui::DIVIDER;
    use crate::ui::chrome::ink_flag;
    let label_w: u16 = if area.width >= 20 { 3 } else { 0 };
    let plot_x = area.x + label_w;
    let plot_w = area.width.saturating_sub(label_w);
    if plot_w == 0 {
        return (plot_x, 0);
    }
    if label_w > 0 {
        let octaves = [
            (36u16, "C2"),
            (48, "C3"),
            (60, "C4"),
            (72, "C5"),
            (84, "C6"),
            (96, "C7"),
        ];
        for (note, lbl) in octaves {
            let y = note_dots_y(area, note as u8);
            buf.set_stringn(
                area.x,
                y,
                lbl,
                2,
                Style::default().fg(ink_flag(ascii, MUTED)),
            );
            let guide = if ascii || safe_glyphs { '-' } else { '·' };
            for dx in 0..plot_w {
                if dx % 4 == 0
                    && let Some(cell) = buf.cell_mut((plot_x + dx, y))
                {
                    cell.set_char(guide).set_fg(ink_flag(ascii, DIVIDER));
                }
            }
        }
    }
    (plot_x, plot_w)
}

fn draw_note_dots_playhead(
    buf: &mut Buffer,
    area: Rect,
    now_x: u16,
    ascii: bool,
    safe_glyphs: bool,
) {
    use crate::ui::chrome::ink_flag;
    use crate::ui::{DIVIDER, FOCUS};
    if now_x < area.x || now_x >= area.right() {
        return;
    }
    let marker = if ascii || safe_glyphs { 'v' } else { '▼' };
    let line = if ascii || safe_glyphs { '|' } else { '│' };
    let marker_style = Style::default()
        .fg(ink_flag(ascii, FOCUS))
        .add_modifier(Modifier::BOLD);
    let line_style = Style::default().fg(ink_flag(ascii, DIVIDER));
    if let Some(cell) = buf.cell_mut((now_x, area.y)) {
        cell.set_char(marker).set_style(marker_style);
    }
    for y in area.y.saturating_add(1)..area.bottom() {
        if let Some(cell) = buf.cell_mut((now_x, y)) {
            cell.set_char(line).set_style(line_style);
        }
    }
}

fn draw_note_dots_waiting(buf: &mut Buffer, area: Rect, msg: &str, ascii: bool) {
    use crate::ui::chrome::ink_flag;
    let clipped = crate::ui::text::clip_ellipsis(msg, usize::from(area.width), ascii);
    let w = u16::try_from(crate::ui::display_width(&clipped)).unwrap_or(area.width);
    let x = area.x + area.width.saturating_sub(w) / 2;
    let y = area.y + area.height / 2;
    buf.set_stringn(
        x,
        y,
        &clipped,
        usize::from(area.width),
        Style::default().fg(ink_flag(ascii, MUTED)),
    );
}

pub(super) fn note_dots(
    buf: &mut Buffer,
    area: Rect,
    history: &std::collections::VecDeque<Vec<(u8, u8, u8)>>,
    reduced_motion: bool,
    ascii: bool,
    safe_glyphs: bool,
) {
    use crate::ui::chrome::ink_flag;
    use crate::ui::{ERROR, FOCUS, INFO, WARNING};
    if area.width < 8 || area.height < 3 {
        return;
    }
    if history.is_empty() {
        draw_note_dots_waiting(buf, area, "Waiting for note telemetry", ascii);
        return;
    }

    let (plot_x, plot_w) = draw_note_dots_grid(buf, area, ascii, safe_glyphs);
    if plot_w == 0 {
        return;
    }
    let now_x = plot_x + plot_w.saturating_sub(1);
    if !reduced_motion {
        draw_note_dots_playhead(buf, area, now_x, ascii, safe_glyphs);
    }

    let ch_colors = [FOCUS, PLAYING, INFO, WARNING, ERROR, TEXT];
    let frames: Vec<&Vec<(u8, u8, u8)>> = if reduced_motion {
        history.back().into_iter().collect()
    } else {
        let take = usize::from(plot_w);
        let skip = history.len().saturating_sub(take);
        history.iter().skip(skip).collect()
    };

    let start_col = if reduced_motion {
        0
    } else {
        usize::from(plot_w).saturating_sub(frames.len())
    };
    for (col_idx, frame_notes) in frames.iter().enumerate() {
        let x = plot_x + (start_col + col_idx) as u16;
        if x >= area.right() {
            continue;
        }
        let is_now = !reduced_motion && x == now_x;
        let mod_style = if is_now {
            Modifier::BOLD
        } else if !reduced_motion {
            Modifier::DIM
        } else {
            Modifier::empty()
        };
        for &(ch, midi_note, level) in *frame_notes {
            if midi_note == 0 {
                continue;
            }
            let y = note_dots_y(area, midi_note);
            let glyph = note_dots_glyph(level, ascii, safe_glyphs);
            let style = Style::default()
                .fg(ink_flag(
                    ascii,
                    ch_colors[usize::from(ch) % ch_colors.len()],
                ))
                .add_modifier(mod_style);
            if reduced_motion {
                for dx in 0..plot_w.min(4) {
                    if let Some(cell) = buf.cell_mut((x + dx, y)) {
                        cell.set_char(glyph).set_style(style);
                    }
                }
            } else if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_char(glyph).set_style(style);
            }
        }
    }
}

pub(super) fn note_dots_midi(
    buf: &mut Buffer,
    area: Rect,
    midi: &crate::audio::midi::score::midi::MidiTimeline,
    playback_secs: f64,
    muted_mask: u64,
    ascii: bool,
    safe_glyphs: bool,
) {
    use crate::ui::chrome::ink_flag;
    use crate::ui::{ERROR, FOCUS, INFO, WARNING};
    if area.width < 8 || area.height < 3 {
        return;
    }
    let (plot_x, plot_w) = draw_note_dots_grid(buf, area, ascii, safe_glyphs);
    if plot_w == 0 {
        return;
    }
    let now_x = plot_x + plot_w / 2;
    draw_note_dots_playhead(buf, area, now_x, ascii, safe_glyphs);

    const HALF_WINDOW_SECS: f64 = 4.0;
    let start_t = playback_secs - HALF_WINDOW_SECS;
    let end_t = playback_secs + HALF_WINDOW_SECS;
    let ch_colors = [FOCUS, PLAYING, INFO, WARNING, ERROR, TEXT];
    let left_cols = f64::from(now_x.saturating_sub(plot_x));
    let right_cols = f64::from(area.right().saturating_sub(now_x.saturating_add(1)));

    for note in midi.viewport(start_t, end_t) {
        if (muted_mask & (1_u64 << (note.channel & 0x0F))) != 0 {
            continue;
        }
        let y = note_dots_y(area, note.pitch);
        let glyph = note_dots_glyph(note.velocity.saturating_mul(2), ascii, safe_glyphs);
        let base_color = ink_flag(
            ascii,
            ch_colors[usize::from(note.channel) % ch_colors.len()],
        );

        let n_start = note.start_seconds.max(start_t);
        let n_end = note.end_seconds.max(note.start_seconds).min(end_t);
        let map_x = |t: f64| -> u16 {
            if t < playback_secs {
                let frac = ((t - start_t) / HALF_WINDOW_SECS).clamp(0.0, 1.0);
                plot_x + (frac * left_cols).floor() as u16
            } else {
                let frac = ((t - playback_secs) / HALF_WINDOW_SECS).clamp(0.0, 1.0);
                (now_x + (frac * right_cols).round() as u16).min(area.right().saturating_sub(1))
            }
        };
        let x0 = map_x(n_start).max(plot_x);
        let x1 = map_x(n_end).min(area.right().saturating_sub(1));
        for x in x0..=x1 {
            let style = if x == now_x {
                Style::default().fg(base_color).add_modifier(Modifier::BOLD)
            } else if x < now_x {
                Style::default().fg(base_color).add_modifier(Modifier::DIM)
            } else {
                Style::default().fg(base_color)
            };
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_char(glyph).set_style(style);
            }
        }
    }
}

pub(in crate::ui) struct TrackerNoteDots<'a> {
    pub cur_row: usize,
    pub row_frac: f32,
    pub prev_orders: Vec<&'a [crate::audio::tracker::OrderRow]>,
    pub cur_rows: &'a [crate::audio::tracker::OrderRow],
    pub next_orders: Vec<&'a [crate::audio::tracker::OrderRow]>,
    pub muted_mask: u64,
}

pub(super) fn note_dots_tracker(
    buf: &mut Buffer,
    area: Rect,
    data: &TrackerNoteDots<'_>,
    ascii: bool,
    safe_glyphs: bool,
) {
    use crate::ui::chrome::ink_flag;
    use crate::ui::{ERROR, FOCUS, INFO, WARNING};
    if area.width < 8 || area.height < 3 {
        return;
    }
    let (plot_x, plot_w) = draw_note_dots_grid(buf, area, ascii, safe_glyphs);
    if plot_w == 0 {
        return;
    }
    let now_x = plot_x + plot_w / 2;
    draw_note_dots_playhead(buf, area, now_x, ascii, safe_glyphs);

    const COLS_PER_ROW: i32 = 2;
    let frac_cols = (data.row_frac.clamp(0.0, 0.99) * COLS_PER_ROW as f32).round() as i32;
    let max_left_rows = (i32::from(now_x.saturating_sub(plot_x)) + COLS_PER_ROW) / COLS_PER_ROW + 1;
    let max_right_rows =
        (i32::from(area.right().saturating_sub(now_x)) + COLS_PER_ROW) / COLS_PER_ROW + 1;

    let mut held: Vec<Option<u8>> = Vec::new();
    let ch_colors = [FOCUS, PLAYING, INFO, WARNING, ERROR, TEXT];
    let total_prev_rows: usize = data.prev_orders.iter().map(|rows| rows.len()).sum();

    let start_offset: i32 = -(total_prev_rows as i32) - data.cur_row as i32;
    let all_rows = data
        .prev_orders
        .iter()
        .flat_map(|rows| rows.iter())
        .chain(data.cur_rows.iter())
        .chain(data.next_orders.iter().flat_map(|rows| rows.iter()));

    let onset_glyph = if ascii {
        'O'
    } else if safe_glyphs {
        '█'
    } else {
        '●'
    };
    let sustain_glyph = if ascii {
        '-'
    } else if safe_glyphs {
        '▪'
    } else {
        '─'
    };

    for (row_offset, row) in (start_offset..).zip(all_rows) {
        if held.len() < row.cells.len() {
            held.resize(row.cells.len(), None);
        }
        let x0 = i32::from(now_x) + row_offset * COLS_PER_ROW - frac_cols;
        let visible = row_offset >= -max_left_rows && row_offset <= max_right_rows;
        for (ch, cell_text) in row.cells.iter().enumerate() {
            let note_field = cell_text.split_whitespace().next().unwrap_or("");
            let triggered_pitch = crate::ui::text::parse_tracker_note(note_field);
            if note_field.starts_with("==")
                || note_field.starts_with("^^")
                || note_field.starts_with("--")
            {
                held[ch] = None;
            } else if let Some(pitch) = triggered_pitch {
                held[ch] = Some(pitch);
            }
            if !visible || (data.muted_mask & (1_u64 << ch.min(63))) != 0 {
                continue;
            }
            let Some(pitch) = held[ch] else {
                continue;
            };
            let y = note_dots_y(area, pitch);
            let is_trigger = triggered_pitch.is_some();
            let base_color = ink_flag(ascii, ch_colors[ch % ch_colors.len()]);
            for dx in 0..COLS_PER_ROW {
                let px = x0 + dx;
                if px < i32::from(plot_x) || px >= i32::from(area.right()) {
                    continue;
                }
                let ux = px as u16;
                let glyph = if is_trigger && dx == 0 {
                    onset_glyph
                } else {
                    sustain_glyph
                };
                let style = if ux == now_x {
                    Style::default().fg(base_color).add_modifier(Modifier::BOLD)
                } else if ux < now_x {
                    Style::default().fg(base_color).add_modifier(Modifier::DIM)
                } else {
                    Style::default().fg(base_color)
                };
                if let Some(cell) = buf.cell_mut((ux, y)) {
                    cell.set_char(glyph).set_style(style);
                }
            }
        }
    }
}

pub(super) fn transport(buf: &mut Buffer, area: Rect, transport: Transport, ascii: bool) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let total = transport.total.filter(|total| !total.is_zero());
    let volume = (transport.volume.clamp(0.0, 1.0) * 100.0).round() as u32;
    let prefix = format!(
        "{} / {} ",
        format_mmss(transport.elapsed),
        total.map_or_else(|| "--:--".to_owned(), format_mmss)
    );
    let volume_width = if area.width >= 60 {
        8
    } else if area.width >= 35 {
        3
    } else {
        0
    };
    let volume_bar = if volume_width == 0 {
        String::new()
    } else {
        format!(
            " [{}]",
            (0..volume_width)
                .map(
                    |i| if (i + 1) * 100 <= usize::try_from(volume).unwrap_or(0) * volume_width {
                        '#'
                    } else {
                        '-'
                    }
                )
                .collect::<String>()
        )
    };
    let suffix = format!(
        " Vol{volume_bar} {:3}%{}",
        volume,
        if transport.muted { " MUTE" } else { "" }
    );
    let reserved = prefix.len() + suffix.len();
    if usize::from(area.width) <= reserved + 2 {
        let compact = format!(
            "{}/{} {}{}%",
            format_mmss(transport.elapsed),
            total.map_or_else(|| "--:--".to_owned(), format_mmss),
            if transport.muted { "M" } else { "V" },
            volume
        );
        label(buf, area, 0, 0, &compact, TEXT, ascii);
        return;
    }
    if total.is_none() {
        label(buf, area, 0, 0, &format!("{prefix}{suffix}"), TEXT, ascii);
        return;
    }
    label(buf, area, 0, 0, &prefix, TEXT, ascii);
    let width = usize::from(area.width) - reserved - 2;
    let ratio =
        total.map(|total| (transport.elapsed.as_secs_f64() / total.as_secs_f64()).clamp(0.0, 1.0));
    let bar = format!(
        "[{}]",
        (0..width)
            .map(
                |i| if ratio.is_some_and(|r| (i + 1) as f64 / width as f64 <= r) {
                    '='
                } else {
                    '-'
                }
            )
            .collect::<String>()
    );
    label(buf, area, prefix.len() as u16, 0, &bar, PLAYING, ascii);
    label(
        buf,
        area,
        (prefix.len() + bar.len()) as u16,
        0,
        &suffix,
        TEXT,
        ascii,
    );
}

pub(super) fn midi_histogram_bins(
    notes: &crate::audio::midi::score::midi::MidiTimeline,
    now_secs: f64,
) -> ([f32; 9], usize) {
    let mut bins = [0.0_f32; 9];
    let mut active = 0usize;
    for note in notes.viewport((now_secs - 0.05).max(0.0), now_secs + 0.05) {
        if note.start_seconds <= now_secs && now_secs < note.end_seconds {
            active += 1;
            let bucket = if note.channel == 9 {
                8
            } else {
                usize::from(note.pitch / 12).saturating_sub(2).min(7)
            };
            let vel = (f32::from(note.velocity) / 127.0).clamp(0.0, 1.0);
            bins[bucket] = bins[bucket].max(vel);
        }
    }
    (bins, active)
}

pub(super) fn midi_histogram(
    buf: &mut Buffer,
    area: Rect,
    notes: &crate::audio::midi::score::midi::MidiTimeline,
    now_secs: f64,
    playing: bool,
    ascii: bool,
) {
    if area.width < 18 || area.height < 3 {
        return;
    }
    if !playing {
        let hdr = "MIDI VELOCITY HISTOGRAM [EXT PORT · IDLE]  [!] Panic";
        let hdr = crate::ui::text::clip_ellipsis(hdr, usize::from(area.width), ascii);
        label(buf, area, 0, 0, &hdr, MUTED, ascii);
        let msg = crate::ui::text::clip_ellipsis(
            "Playback paused or stopped — Space to resume",
            usize::from(area.width),
            ascii,
        );
        label(buf, area, 0, 1, &msg, MUTED, ascii);
        return;
    }
    let (bins, active) = midi_histogram_bins(notes, now_secs);
    let hdr = format!("MIDI VELOCITY HISTOGRAM [EXT PORT · NO PCM]  POLY {active:02}  [!] Panic");
    let hdr = crate::ui::text::clip_ellipsis(&hdr, usize::from(area.width), ascii);
    label(buf, area, 0, 0, &hdr, TEXT, ascii);
    let labels = ["C1", "C2", "C3", "C4", "C5", "C6", "C7", "C8", "DRM"];
    let label_y = area.height - 1;
    let body_h = area.height.saturating_sub(2);
    if body_h == 0 {
        return;
    }
    let col_w = (area.width / 9).max(2);
    let bar_w = col_w.saturating_sub(1).clamp(1, 3);
    for (idx, lbl) in labels.iter().enumerate() {
        let x = u16::try_from(idx).unwrap_or(0) * col_w;
        if x + u16::try_from(lbl.len()).unwrap_or(0) > area.width {
            break;
        }
        label(buf, area, x, label_y, lbl, MUTED, ascii);
        let filled = (bins[idx] * f32::from(body_h)).round() as u16;
        for r in 0..body_h {
            let y = 1 + body_h - 1 - r;
            let sym = if r < filled {
                if ascii { "#" } else { "█" }
            } else if r == 0 {
                if ascii { "." } else { "·" }
            } else {
                continue;
            };
            let color = if r < filled {
                if idx == 8 { warning() } else { PLAYING }
            } else {
                MUTED
            };
            for dx in 0..bar_w {
                cell(buf, area, x + dx, y, sym, color, ascii);
            }
        }
    }
}
