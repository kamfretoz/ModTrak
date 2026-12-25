use std::{collections::VecDeque, time::Instant};

use super::super::{ERROR, SURFACE, WARNING};
use super::{MUTED, PLAYING, SIGNAL_LOW, TEXT, cell, label};
use crate::{
    analysis::{amplitude_to_db as db, analyzer::Levels},
    app::LevelsMode,
};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
    symbols,
    widgets::{
        Gauge, Widget,
        canvas::{Canvas, Line},
    },
};

#[derive(Debug, Clone, Copy)]
pub(in crate::ui) struct LevelsSample {
    pub at: Instant,
    pub levels: Levels,
}

fn columns(value: f32, width: u16) -> u16 {
    (((db(value) + 80.0) / 80.0).clamp(0.0, 1.0) * f32::from(width)).round() as u16
}

pub(crate) fn render(buf: &mut Buffer, area: Rect, levels: Levels, ascii: bool) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    if area.height >= 18 && area.width >= 80 {
        vertical(buf, area, levels, ascii);
    } else if area.height >= 7 && area.width >= 40 {
        horizontal_wide(buf, area, levels, ascii);
    } else {
        compact(buf, area, levels, ascii);
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn render_with_history(
    buf: &mut Buffer,
    area: Rect,
    levels: Levels,
    history: &VecDeque<LevelsSample>,
    session_peak: [f32; 2],
    clip_count: [u64; 2],
    mode: LevelsMode,
    ascii: bool,
    safe_glyphs: bool,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    match mode {
        LevelsMode::Meters => render(buf, area, levels, ascii),
        LevelsMode::History => {
            if area.width < 40 || area.height < 10 {
                render(buf, area, levels, ascii);
            } else {
                render_history_panel(
                    buf,
                    area,
                    levels,
                    history,
                    session_peak,
                    clip_count,
                    ascii,
                    safe_glyphs,
                );
            }
        }
        LevelsMode::Combined => {
            if area.width >= 76 && area.height >= 14 {
                let meter_w = 8_u16;
                let left_meter = Rect {
                    x: area.x,
                    y: area.y,
                    width: meter_w,
                    height: area.height,
                };
                let right_meter = Rect {
                    x: area.right().saturating_sub(meter_w),
                    y: area.y,
                    width: meter_w,
                    height: area.height,
                };
                let center = Rect {
                    x: area.x + meter_w + 1,
                    y: area.y,
                    width: area.width.saturating_sub(meter_w * 2 + 2),
                    height: area.height,
                };
                draw_side_meter(buf, left_meter, levels, 0, ascii);
                draw_side_meter(buf, right_meter, levels, 1, ascii);
                render_history_panel(
                    buf,
                    center,
                    levels,
                    history,
                    session_peak,
                    clip_count,
                    ascii,
                    safe_glyphs,
                );
            } else {
                render(buf, area, levels, ascii);
            }
        }
    }
}

fn draw_side_meter(buf: &mut Buffer, area: Rect, levels: Levels, ch: usize, ascii: bool) {
    if area.width < 3 || area.height < 4 {
        return;
    }
    let ch_name = if ch == 0 { "L" } else { "R" };
    let clip = levels.clipping[ch];
    let top_y = 1_u16;
    let bot_y = area.height.saturating_sub(2);
    let span = bot_y.saturating_sub(top_y).max(1);
    let bar_x = area.width / 2 - 1;
    let bar_w = 3_u16.min(area.width);
    let peak_y =
        top_y + (((-db(levels.peak[ch])).clamp(0.0, 80.0) / 80.0) * f32::from(span)).round() as u16;
    let rms_y =
        top_y + (((-db(levels.rms[ch])).clamp(0.0, 80.0) / 80.0) * f32::from(span)).round() as u16;
    label(
        buf,
        area,
        bar_x + 1,
        0,
        ch_name,
        if clip { ERROR } else { TEXT },
        ascii,
    );
    for y in top_y..=bot_y {
        for dx in 0..bar_w {
            let (sym, color) = if levels.peak[ch] > 0.0 && y == peak_y {
                (
                    if ascii { "-" } else { "━" },
                    if clip { ERROR } else { WARNING },
                )
            } else if levels.rms[ch] > 0.0 && y >= rms_y {
                let db_at = -80.0 * (f32::from(y - top_y) / f32::from(span));
                let col = if db_at >= -6.0 {
                    WARNING
                } else if db_at >= -40.0 {
                    PLAYING
                } else {
                    SIGNAL_LOW
                };
                (if ascii { "#" } else { "█" }, col)
            } else {
                (if ascii { "." } else { "·" }, MUTED)
            };
            cell(buf, area, bar_x + dx, y, sym, color, ascii);
        }
    }
    let footer = format!("{:.0}", db(levels.rms[ch]).max(-80.0));
    label(buf, area, 0, area.height - 1, &footer, MUTED, ascii);
}

fn format_big_db(amp: f32) -> String {
    if amp <= 1e-4 {
        "-80.0".to_owned()
    } else {
        let v = db(amp).clamp(-80.0, 6.0);
        format!("{v:+.1}").replace('+', "")
    }
}

#[allow(clippy::too_many_arguments)]
fn render_history_panel(
    buf: &mut Buffer,
    area: Rect,
    levels: Levels,
    history: &VecDeque<LevelsSample>,
    session_peak: [f32; 2],
    clip_count: [u64; 2],
    ascii: bool,
    safe_glyphs: bool,
) {
    if area.width < 24 || area.height < 8 {
        return;
    }
    let show_big = !ascii && area.height >= 13 && area.width >= 44;
    let header_h = if show_big { 5_u16 } else { 1_u16 };
    let footer_h = 2_u16;
    let graph_y = area.y + header_h;
    let graph_h = area.height.saturating_sub(header_h + footer_h);
    if graph_h < 3 {
        return;
    }

    let fg_muted = if ascii { Color::Reset } else { MUTED };
    let fg_text = if ascii { Color::Reset } else { TEXT };
    let fg_play = if ascii { Color::Reset } else { PLAYING };
    let fg_err = if ascii { Color::Reset } else { ERROR };
    let up = if ascii { "^" } else { "↑" };
    let down = if ascii { "v" } else { "↓" };
    let dot = if ascii { " - " } else { " · " };

    if show_big && !ascii {
        let narrow = area.width < 68;
        let digit_w = if narrow { 3 } else { 5 };
        for ch in 0..2_usize {
            let txt = format_big_db(levels.rms[ch]);
            let dw = super::super::deck::big_digits_width(&txt, digit_w) as u16;
            let slot_w = area.width / 2;
            let slot_x = area.x + (ch as u16) * slot_w;
            let dx = slot_x + slot_w.saturating_sub(dw) / 2;
            let title = if ch == 0 {
                format!("LEFT {up} (dBFS)")
            } else {
                format!("RIGHT {down} (dBFS)")
            };
            let tx = slot_x + slot_w.saturating_sub(title.chars().count() as u16) / 2;
            buf.set_stringn(
                tx,
                area.y,
                &title,
                usize::from(slot_w),
                Style::default().fg(fg_muted),
            );
            let style = Style::default().fg(if levels.clipping[ch] { fg_err } else { fg_text });
            super::super::deck::draw_big_digits(buf, area, dx, area.y + 1, &txt, narrow, style);
            let sub = format!(
                "P{:.0}dBFS R{:.0}dBFS",
                db(levels.peak[ch]).max(-80.0),
                db(levels.rms[ch]).max(-80.0)
            );
            let sx = slot_x + slot_w.saturating_sub(sub.chars().count() as u16) / 2;
            buf.set_stringn(
                sx,
                area.y + 4,
                &sub,
                usize::from(slot_w),
                Style::default().fg(fg_muted),
            );
        }
    } else {
        let hdr = format!(
            "L P{:.0}dBFS R{:.0}dBFS   R P{:.0}dBFS R{:.0}dBFS",
            db(levels.peak[0]).max(-80.0),
            db(levels.rms[0]).max(-80.0),
            db(levels.peak[1]).max(-80.0),
            db(levels.rms[1]).max(-80.0),
        );
        buf.set_stringn(
            area.x,
            area.y,
            &hdr,
            usize::from(area.width),
            Style::default().fg(fg_text),
        );
    }

    let axis_w = 7_u16;
    let plot_rect = Rect {
        x: area.x + axis_w,
        y: graph_y,
        width: area.width.saturating_sub(axis_w),
        height: graph_h,
    };
    let mid_y = graph_y + graph_h / 2;
    buf.set_stringn(
        area.x,
        graph_y,
        "0 dBFS",
        usize::from(axis_w),
        Style::default().fg(fg_muted),
    );
    buf.set_stringn(
        area.x,
        mid_y,
        "-80",
        usize::from(axis_w),
        Style::default().fg(fg_muted),
    );
    buf.set_stringn(
        area.x,
        graph_y + graph_h - 1,
        "0 dBFS",
        usize::from(axis_w),
        Style::default().fg(fg_muted),
    );

    if plot_rect.width >= 2 {
        let cols = usize::from(plot_rect.width);
        let n = history.len();
        if !ascii {
            Canvas::default()
                .background_color(SURFACE)
                .x_bounds([0.0, cols as f64])
                .y_bounds([-1.0, 1.0])
                .marker(if safe_glyphs {
                    symbols::Marker::HalfBlock
                } else {
                    symbols::Marker::Braille
                })
                .paint(|ctx| {
                    ctx.draw(&Line {
                        x1: 0.0,
                        y1: 0.0,
                        x2: cols as f64,
                        y2: 0.0,
                        color: MUTED,
                    });
                    if n == 0 {
                        return;
                    }
                    let start = n.saturating_sub(cols);
                    let visible = n - start;
                    let x_off = cols.saturating_sub(visible);
                    for i in 0..visible {
                        let sample = &history[start + i];
                        let l_norm = ((db(sample.levels.rms[0]) + 80.0) / 80.0).clamp(0.0, 1.0);
                        let r_norm = ((db(sample.levels.rms[1]) + 80.0) / 80.0).clamp(0.0, 1.0);
                        let x = (x_off + i) as f64 + 0.5;
                        if l_norm > 0.01 {
                            ctx.draw(&Line {
                                x1: x,
                                y1: 0.02,
                                x2: x,
                                y2: f64::from(l_norm),
                                color: if sample.levels.clipping[0] {
                                    ERROR
                                } else {
                                    PLAYING
                                },
                            });
                        }
                        if r_norm > 0.01 {
                            ctx.draw(&Line {
                                x1: x,
                                y1: -0.02,
                                x2: x,
                                y2: -f64::from(r_norm),
                                color: if sample.levels.clipping[1] {
                                    ERROR
                                } else {
                                    SIGNAL_LOW
                                },
                            });
                        }
                    }
                })
                .render(plot_rect, buf);
        } else {
            for x in 0..plot_rect.width {
                if let Some(c) = buf.cell_mut((plot_rect.x + x, mid_y)) {
                    c.set_symbol("-").set_fg(Color::Reset);
                }
            }
            let start = n.saturating_sub(cols);
            let visible = n - start;
            let x_off = cols.saturating_sub(visible);
            let half_h = (graph_h / 2).max(1);
            for i in 0..visible {
                let sample = &history[start + i];
                let x = plot_rect.x + (x_off + i) as u16;
                let l_rows = (((db(sample.levels.rms[0]) + 80.0) / 80.0).clamp(0.0, 1.0)
                    * f32::from(half_h))
                .round() as u16;
                let r_rows = (((db(sample.levels.rms[1]) + 80.0) / 80.0).clamp(0.0, 1.0)
                    * f32::from(half_h))
                .round() as u16;
                for dy in 1..=l_rows {
                    let y = mid_y.saturating_sub(dy);
                    if y >= graph_y
                        && let Some(c) = buf.cell_mut((x, y))
                    {
                        c.set_symbol("#").set_fg(Color::Reset);
                    }
                }
                for dy in 1..=r_rows {
                    let y = mid_y.saturating_add(dy);
                    if y < graph_y + graph_h
                        && let Some(c) = buf.cell_mut((x, y))
                    {
                        c.set_symbol("+").set_fg(Color::Reset);
                    }
                }
            }
        }
    }

    let elapsed_secs = match (history.front(), history.back()) {
        (Some(first), Some(last)) => last.at.saturating_duration_since(first.at).as_secs_f32(),
        _ => 0.0,
    };
    let (mean_l, mean_r) = if history.is_empty() {
        (0.0_f32, 0.0_f32)
    } else {
        let mut sl = 0.0_f64;
        let mut sr = 0.0_f64;
        for s in history {
            sl += f64::from(s.levels.rms[0]);
            sr += f64::from(s.levels.rms[1]);
        }
        let inv = 1.0 / history.len() as f64;
        ((sl * inv) as f32, (sr * inv) as f32)
    };
    let summary_y = area.bottom().saturating_sub(2);
    let peak_legend = if ascii {
        "RMS fill  ^ peak"
    } else {
        "RMS fill  ━ peak"
    };
    let line1 = if history.is_empty() {
        "No level samples yet - play audio to record history".to_owned()
    } else {
        format!(
            "Last {:.1}s{dot}{} samples{dot}Peak L {:.1} / R {:.1} dBFS{dot}Clips L:{} R:{}",
            elapsed_secs,
            history.len(),
            db(session_peak[0]).max(-80.0),
            db(session_peak[1]).max(-80.0),
            clip_count[0],
            clip_count[1],
        )
    };
    buf.set_stringn(
        area.x,
        summary_y,
        &line1,
        usize::from(area.width),
        Style::default().fg(fg_muted),
    );
    let line2 = if history.is_empty() {
        format!("L {up} / R {down} shared -80..0 dBFS{dot}{peak_legend}")
    } else {
        format!(
            "Mean RMS L {:.1} / R {:.1} dBFS{dot}L {up} / R {down}{dot}{peak_legend}",
            db(mean_l).max(-80.0),
            db(mean_r).max(-80.0),
        )
    };
    buf.set_stringn(
        area.x,
        summary_y + 1,
        &line2,
        usize::from(area.width),
        Style::default().fg(if history.is_empty() {
            fg_muted
        } else {
            fg_play
        }),
    );
}

fn horizontal_wide(buf: &mut Buffer, area: Rect, levels: Levels, ascii: bool) {
    let double_bars = area.height >= 11;
    let show_legend = area.height >= 9;
    let bar_h: u16 = if double_bars { 2 } else { 1 };
    let block_h: u16 = 2 * bar_h + 4 + u16::from(show_legend);
    let top_y = area.height.saturating_sub(block_h) / 2;

    let side_pad: u16 = if area.width >= 60 { 2 } else { 1 };
    let bar_x = side_pad;
    let bar_w = area.width.saturating_sub(side_pad.saturating_mul(2));
    if bar_w < 16 {
        compact(buf, area, levels, ascii);
        return;
    }

    for channel in 0..2_usize {
        let ch_row = top_y + (channel as u16) * (bar_h + 2);
        let name = if channel == 0 { 'L' } else { 'R' };
        let clip = if levels.clipping[channel] {
            " CLIP"
        } else {
            ""
        };
        let header = format!(
            "{name}  P{:.0}dBFS  R{:.0}dBFS{clip}",
            db(levels.peak[channel]),
            db(levels.rms[channel]),
        );
        label(
            buf,
            area,
            bar_x,
            ch_row,
            &header,
            if levels.clipping[channel] {
                ERROR
            } else {
                TEXT
            },
            ascii,
        );

        let rms_cols = columns(levels.rms[channel], bar_w);
        let peak_col = (levels.peak[channel] > 0.0)
            .then(|| columns(levels.peak[channel], bar_w).saturating_sub(1));

        for r in 0..bar_h {
            let y = ch_row + 1 + r;
            for col in 0..bar_w {
                let is_peak = peak_col == Some(col);
                let (sym, color) = if is_peak {
                    (
                        if ascii { "|" } else { "┃" },
                        if levels.clipping[channel] {
                            ERROR
                        } else {
                            WARNING
                        },
                    )
                } else if levels.rms[channel] > 0.0 && col < rms_cols {
                    let db_at = -80.0 + ((f32::from(col) + 0.5) / f32::from(bar_w)) * 80.0;
                    let zone = if db_at >= -3.0 && levels.clipping[channel] {
                        ERROR
                    } else if db_at >= -6.0 {
                        WARNING
                    } else if db_at >= -40.0 {
                        PLAYING
                    } else {
                        SIGNAL_LOW
                    };
                    (if ascii { "#" } else { "█" }, zone)
                } else {
                    (if ascii { "." } else { "·" }, MUTED)
                };
                cell(buf, area, bar_x + col, y, sym, color, ascii);
            }
        }
    }

    let ruler_y = top_y + 2 * bar_h + 3;
    let right_tick = "0 dBFS";
    let right_w = right_tick.len() as u16;
    let right_x = bar_x + bar_w.saturating_sub(right_w);
    label(buf, area, bar_x, ruler_y, "-80", MUTED, ascii);
    let mut next_x = bar_x + 4;
    for (db_val, text) in [
        (-60.0_f32, "-60"),
        (-40.0, "-40"),
        (-20.0, "-20"),
        (-6.0, "-6"),
    ] {
        let ratio = (db_val + 80.0) / 80.0;
        let tw = text.len() as u16;
        let tx = bar_x + (ratio * f32::from(bar_w.saturating_sub(1))).round() as u16;
        let tx = tx.saturating_sub(tw / 2);
        if tx >= next_x && tx + tw < right_x {
            label(buf, area, tx, ruler_y, text, MUTED, ascii);
            next_x = tx + tw + 1;
        }
    }
    label(buf, area, right_x, ruler_y, right_tick, MUTED, ascii);

    if show_legend && ruler_y + 1 < area.height {
        let legend = if ascii {
            "RMS fill  | peak"
        } else {
            "RMS fill  ┃ peak"
        };
        let lx = bar_x + bar_w.saturating_sub(legend.chars().count() as u16) / 2;
        label(buf, area, lx, ruler_y + 1, legend, MUTED, ascii);
    }
}

fn compact(buf: &mut Buffer, area: Rect, levels: Levels, ascii: bool) {
    if area.height == 1 {
        let suffix = if levels.clipping.iter().any(|clip| *clip) {
            " CLIP"
        } else {
            "dBFS"
        };
        label(
            buf,
            area,
            0,
            0,
            &format!(
                "L{:.0} R{:.0}{suffix}",
                db(levels.peak[0]),
                db(levels.peak[1])
            ),
            if levels.clipping.iter().any(|clip| *clip) {
                ERROR
            } else {
                TEXT
            },
            ascii,
        );
        return;
    }
    let mut axis_start = 0;
    for channel in 0..2_u16 {
        let index = usize::from(channel);
        let name = if channel == 0 { 'L' } else { 'R' };
        let clip = if levels.clipping[index] { " CLIP" } else { "" };
        let text = format!(
            "{name} P{:.0} R{:.0}dBFS{clip}",
            db(levels.peak[index]),
            db(levels.rms[index])
        );
        label(
            buf,
            area,
            0,
            channel,
            &text,
            if levels.clipping[index] { ERROR } else { TEXT },
            ascii,
        );
        let start = u16::try_from(text.len() + 1).unwrap_or(area.width);
        if channel == 0 {
            axis_start = start;
        }
        let width = area.width.saturating_sub(start);
        if width > 0 {
            if ascii {
                let rms = columns(levels.rms[index], width);
                for x in 0..width {
                    cell(
                        buf,
                        area,
                        start + x,
                        channel,
                        if levels.rms[index] > 0.0 && x < rms {
                            "#"
                        } else {
                            "."
                        },
                        PLAYING,
                        ascii,
                    );
                }
            } else {
                Gauge::default()
                    .ratio(f64::from(
                        ((db(levels.rms[index]) + 80.0) / 80.0).clamp(0.0, 1.0),
                    ))
                    .label("")
                    .gauge_style(Style::default().fg(PLAYING))
                    .use_unicode(true)
                    .render(
                        Rect {
                            x: area.x + start,
                            y: area.y + channel,
                            width,
                            height: 1,
                        },
                        buf,
                    );
            }
            if levels.peak[index] > 0.0 {
                cell(
                    buf,
                    area,
                    start + columns(levels.peak[index], width).saturating_sub(1),
                    channel,
                    if ascii { "+" } else { "━" },
                    if levels.clipping[index] {
                        ERROR
                    } else {
                        WARNING
                    },
                    ascii,
                );
            }
        }
    }
    if area.height >= 4 && area.width.saturating_sub(axis_start) >= 14 {
        label(
            buf,
            area,
            axis_start,
            area.height - 1,
            "-80 dBFS",
            MUTED,
            ascii,
        );
        label(
            buf,
            area,
            area.width - 6,
            area.height - 1,
            "0 dBFS",
            MUTED,
            ascii,
        );
    }
}

fn vertical(buf: &mut Buffer, area: Rect, levels: Levels, ascii: bool) {
    let top = 3;
    let bottom = area.height - 4;
    let span = bottom - top;
    let meter_width = (area.width / 10).clamp(8, 16);
    for channel in 0..2_usize {
        let center = if channel == 0 {
            area.width / 4
        } else {
            area.width / 4 * 3
        };
        let start = center - meter_width / 2;
        let name = if channel == 0 { 'L' } else { 'R' };
        let clip = if levels.clipping[channel] {
            " CLIP"
        } else {
            ""
        };
        let title = format!(
            "{name}  P{:.0}dBFS  R{:.0}dBFS{clip}",
            db(levels.peak[channel]),
            db(levels.rms[channel])
        );
        label(
            buf,
            area,
            center.saturating_sub(13),
            0,
            &title,
            if levels.clipping[channel] {
                ERROR
            } else {
                TEXT
            },
            ascii,
        );
        let rms_y = top
            + (80.0 - (db(levels.rms[channel]) + 80.0).clamp(0.0, 80.0))
                .mul_add(f32::from(span) / 80.0, 0.0)
                .round() as u16;
        let peak_y = top
            + (80.0 - (db(levels.peak[channel]) + 80.0).clamp(0.0, 80.0))
                .mul_add(f32::from(span) / 80.0, 0.0)
                .round() as u16;
        for y in top..=bottom {
            for x in start..start + meter_width {
                let (symbol, color) = if levels.peak[channel] > 0.0 && y == peak_y {
                    (
                        if ascii { "^" } else { "━" },
                        if levels.clipping[channel] {
                            ERROR
                        } else {
                            WARNING
                        },
                    )
                } else if levels.rms[channel] > 0.0 && y >= rms_y {
                    (if ascii { "#" } else { "█" }, PLAYING)
                } else {
                    (if ascii { "." } else { "·" }, MUTED)
                };
                cell(buf, area, x, y, symbol, color, ascii);
            }
        }
        label(
            buf,
            area,
            center.saturating_sub(1),
            bottom + 1,
            if channel == 0 { "L" } else { "R" },
            TEXT,
            ascii,
        );
    }
    let axis = area.width / 2 - 3;
    for (level, text) in [
        (0_u16, "0 dBFS"),
        (10, "-10"),
        (20, "-20"),
        (40, "-40"),
        (60, "-60"),
        (80, "-80"),
    ] {
        let y = top + (u32::from(level) * u32::from(span) / 80) as u16;
        label(buf, area, axis, y, text, MUTED, ascii);
    }
    label(
        buf,
        area,
        axis.saturating_sub(4),
        area.height - 1,
        if ascii {
            "RMS fill  ^ peak"
        } else {
            "RMS fill  ━ peak"
        },
        MUTED,
        ascii,
    );
}
