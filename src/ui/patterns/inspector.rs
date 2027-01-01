use std::{
    cell::RefCell,
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
};

use modtrak_audio_core::assets::{Envelope, LoopMode, ModuleAssets, SampleAsset};
use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    widgets::Paragraph,
};

use crate::ui::{
    INFO, MUTED, PLAYING, TEXT, WARNING,
    chrome::ink_flag,
    clip_ellipsis,
    hit_map::TimelineHit,
    kitty::{GraphicPlacement, GraphicSlot, PixelTarget},
    palette::theme_colors,
    pixel_canvas::{PixelCanvas, Rgba},
    safe_text,
    timeline::{TimelineState, TrackerSubView},
};

const ACCENT: Color = PLAYING;

const PIANO_KEYS: [(u8, &str, bool); 12] = [
    (60, "Z:C4", false),
    (61, "S:C#", true),
    (62, "X:D4", false),
    (63, "D:D#", true),
    (64, "C:E4", false),
    (65, "V:F4", false),
    (66, "G:F#", true),
    (67, "B:G4", false),
    (68, "H:G#", true),
    (69, "N:A4", false),
    (70, "J:A#", true),
    (71, "M:B4", false),
];

#[allow(clippy::too_many_arguments)]
pub(in crate::ui) fn render_inspector(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut TimelineState,
    assets: Option<&ModuleAssets>,
    muted_instruments: &[bool],
    channel_telemetry: &[crate::audio::tracker::ChannelTelemetry],
    ascii: bool,
    gfx: Option<&mut PixelTarget<'_>>,
    hit: &mut TimelineHit,
) {
    if area.width < 12 || area.height < 4 {
        return;
    }
    let Some(assets) = assets else {
        let msg = "Asset inspector unavailable for this format";
        frame.render_widget(
            Paragraph::new(clip_ellipsis(msg, usize::from(area.width), ascii))
                .style(Style::default().fg(ink_flag(ascii, MUTED))),
            Rect { height: 1, ..area },
        );
        return;
    };

    match state.subview {
        TrackerSubView::Samples => {
            render_samples(
                frame,
                area,
                state,
                assets,
                muted_instruments,
                channel_telemetry,
                ascii,
                gfx,
                hit,
            );
        }
        TrackerSubView::Instruments => {
            render_instruments(frame, area, state, assets, muted_instruments, ascii, gfx);
        }
        TrackerSubView::Message => render_message(frame, area, state, assets, ascii),
        TrackerSubView::Pattern
        | TrackerSubView::Mixer
        | TrackerSubView::Channels
        | TrackerSubView::Pitch => {}
    }
}

#[allow(clippy::too_many_arguments)]
fn render_samples(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut TimelineState,
    assets: &ModuleAssets,
    muted_samples: &[bool],
    channel_telemetry: &[crate::audio::tracker::ChannelTelemetry],
    ascii: bool,
    gfx: Option<&mut PixelTarget<'_>>,
    hit: &mut TimelineHit,
) {
    if assets.samples.is_empty() {
        frame.render_widget(
            Paragraph::new("No samples in module")
                .style(Style::default().fg(ink_flag(ascii, MUTED))),
            Rect { height: 1, ..area },
        );
        return;
    }
    state.selected_sample = state.selected_sample.min(assets.samples.len() - 1);

    let (list_area, detail_area) = split_list_detail(area);
    render_sample_list(frame, list_area, state, assets, muted_samples, ascii, hit);

    if let Some(detail) = detail_area {
        let sample = &assets.samples[state.selected_sample];
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(2),
                Constraint::Min(3),
                Constraint::Length(1),
            ])
            .split(detail);
        let active_voice = channel_telemetry.iter().enumerate().find(|(_, t)| {
            t.active
                && (t.sample == Some((sample.index + 1) as u16)
                    || t.instrument == Some((sample.index + 1) as u16))
        });
        let total_nna: u32 = channel_telemetry.iter().map(|t| u32::from(t.nna_voices)).sum();
        render_sample_header(frame, rows[0], sample, ascii);
        render_sample_waveform(frame, rows[1], sample, ascii, gfx);
        // Overlay live playhead cursor & NNA voice indicator when this sample is currently active
        if let Some((ch_idx, tel)) = active_voice {
            if rows[1].width >= 4 && rows[1].height >= 1 {
                let phase_ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis());
                let frac = ((phase_ms % 600) as f32) / 600.0;
                let col = ((frac * (rows[1].width.saturating_sub(1)) as f32).round() as u16)
                    .min(rows[1].width.saturating_sub(1));
                let x = rows[1].x + col;
                let buf = frame.buffer_mut();
                let cursor_sym = if ascii { "|" } else { "┃" };
                for y in rows[1].y..rows[1].bottom() {
                    if let Some(cell) = buf.cell_mut((x, y)) {
                        cell.set_symbol(cursor_sym)
                            .set_fg(ink_flag(ascii, crate::ui::FOCUS));
                    }
                }
            }
            let badge = if total_nna > 0 {
                format!(" ▶ LIVE Ch {:02} (NNA +{total_nna}) ", ch_idx + 1)
            } else {
                format!(" ▶ LIVE Ch {:02} (Vol {}) ", ch_idx + 1, tel.volume)
            };
            let bw = (badge.chars().count() as u16).min(rows[0].width);
            if bw > 0 {
                let bx = rows[0].right().saturating_sub(bw);
                frame.buffer_mut().set_stringn(
                    bx,
                    rows[0].y,
                    &badge,
                    usize::from(bw),
                    Style::default()
                        .fg(ink_flag(ascii, PLAYING))
                        .add_modifier(Modifier::BOLD),
                );
            }
        }
        render_piano_footer(frame, rows[2], state.last_audition_note, ascii, Some(hit));
    }
}

fn render_sample_list(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TimelineState,
    assets: &ModuleAssets,
    muted_samples: &[bool],
    ascii: bool,
    hit: &mut TimelineHit,
) {
    let height = usize::from(area.height);
    if height == 0 || area.width == 0 {
        return;
    }
    let start = state.selected_sample.saturating_sub(height / 2);
    let end = (start + height).min(assets.samples.len());
    for (y, (idx, smp)) in (area.y..).zip(assets.samples[start..end].iter().enumerate()) {
        let abs_idx = start + idx;
        let selected = abs_idx == state.selected_sample;
        let muted = muted_samples.get(smp.index).copied().unwrap_or(false);
        let marker = if selected { ">" } else { " " };
        let mute_tag = if muted { "M" } else { " " };
        let name = safe_text(&smp.name);
        let display_name = if smp.pcm_mono.is_empty() && name.trim().is_empty() {
            "(empty)"
        } else {
            name.as_ref()
        };
        let label = format!("{marker}{mute_tag}{:02} {display_name}", smp.index + 1);
        let color = if selected {
            ACCENT
        } else if muted {
            WARNING
        } else if smp.pcm_mono.is_empty() {
            MUTED
        } else {
            TEXT
        };
        let mut style = Style::default().fg(ink_flag(ascii, color));
        if selected {
            style = style.add_modifier(Modifier::BOLD);
        }
        let row_rect = Rect::new(area.x, y, area.width, 1);
        frame.render_widget(
            Paragraph::new(clip_ellipsis(&label, usize::from(area.width), ascii)).style(style),
            row_rect,
        );
        hit.sample_rows.push((row_rect, abs_idx));
    }
}

fn render_sample_header(frame: &mut Frame<'_>, area: Rect, sample: &SampleAsset, ascii: bool) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let loop_tag = match sample.loop_mode {
        LoopMode::None => "NoLoop".to_owned(),
        LoopMode::Forward => format!("Fwd {}..{}", sample.loop_start, sample.loop_end),
        LoopMode::PingPong => format!("BiDi {}..{}", sample.loop_start, sample.loop_end),
    };
    let line1 = format!(
        "Smp {:02}: {}  |  {} len  {} Hz  {}-bit",
        sample.index + 1,
        safe_text(&sample.name),
        sample.pcm_mono.len(),
        sample.c5_speed,
        sample.orig_bits
    );
    frame.render_widget(
        Paragraph::new(clip_ellipsis(&line1, usize::from(area.width), ascii)).style(
            Style::default()
                .fg(ink_flag(ascii, INFO))
                .add_modifier(Modifier::BOLD),
        ),
        Rect::new(area.x, area.y, area.width, 1),
    );
    if area.height >= 2 {
        let pan = sample
            .default_pan
            .map_or_else(|| "-".to_owned(), |p| format!("{p}"));
        let line2 = format!(
            "Vol:{}  Pan:{pan}  Fine:{}  Rel:{}  |  {loop_tag}",
            sample.default_vol, sample.finetune, sample.relative_note
        );
        frame.render_widget(
            Paragraph::new(clip_ellipsis(&line2, usize::from(area.width), ascii))
                .style(Style::default().fg(ink_flag(ascii, MUTED))),
            Rect::new(area.x, area.y + 1, area.width, 1),
        );
    }
}

fn render_sample_waveform(
    frame: &mut Frame<'_>,
    area: Rect,
    sample: &SampleAsset,
    ascii: bool,
    gfx: Option<&mut PixelTarget<'_>>,
) {
    if area.width < 4 || area.height < 2 {
        return;
    }
    if sample.pcm_mono.is_empty() {
        frame.render_widget(
            Paragraph::new("(empty sample)").style(Style::default().fg(ink_flag(ascii, MUTED))),
            Rect::new(area.x, area.y, area.width, 1),
        );
        return;
    }

    if let Some(target) = gfx
        && render_sample_waveform_kitty(area, sample, target)
    {
        return;
    }
    let w = usize::from(area.width);
    let h = usize::from(area.height);
    let mid_y = h / 2;
    let total = sample.pcm_mono.len();
    let has_loop = sample.loop_mode != LoopMode::None && sample.loop_end > sample.loop_start;
    let has_sustain =
        sample.sustain_mode != LoopMode::None && sample.sustain_end > sample.sustain_start;
    let buf = frame.buffer_mut();

    for col in 0..w {
        let s0 = col * total / w;
        let s1 = ((col + 1) * total / w).max(s0 + 1).min(total);
        let mut min_v = 0.0f32;
        let mut max_v = 0.0f32;
        for &v in &sample.pcm_mono[s0..s1] {
            min_v = min_v.min(v);
            max_v = max_v.max(v);
        }
        let in_loop = has_loop && s0 < sample.loop_end && s1 > sample.loop_start;
        let in_sustain = has_sustain && s0 < sample.sustain_end && s1 > sample.sustain_start;
        let is_loop_edge = has_loop
            && ((sample.loop_start >= s0 && sample.loop_start < s1)
                || (sample.loop_end >= s0 && sample.loop_end <= s1));

        let color = if is_loop_edge {
            WARNING
        } else if in_loop {
            PLAYING
        } else if in_sustain {
            INFO
        } else {
            TEXT
        };
        let fg = ink_flag(ascii, color);

        let top_row = (((1.0 - max_v.clamp(-1.0, 1.0)) * 0.5) * (h.saturating_sub(1) as f32))
            .round() as usize;
        let bot_row = (((1.0 - min_v.clamp(-1.0, 1.0)) * 0.5) * (h.saturating_sub(1) as f32))
            .round() as usize;
        let r0 = top_row.min(bot_row).min(h - 1);
        let r1 = top_row.max(bot_row).min(h - 1);

        for row in 0..h {
            let x = area.x + col as u16;
            let y = area.y + row as u16;
            if let Some(cell) = buf.cell_mut((x, y)) {
                if is_loop_edge {
                    cell.set_symbol(if ascii { "|" } else { "│" });
                    cell.set_fg(fg);
                } else if row >= r0 && row <= r1 {
                    let ch = if ascii {
                        if row == mid_y { "-" } else { "#" }
                    } else if row == r0 && r0 == r1 {
                        "─"
                    } else {
                        "█"
                    };
                    cell.set_symbol(ch);
                    cell.set_fg(fg);
                } else if row == mid_y {
                    cell.set_symbol(if ascii { "." } else { "·" });
                    cell.set_fg(ink_flag(ascii, MUTED));
                }
            }
        }
    }
}

fn render_sample_waveform_kitty(
    area: Rect,
    sample: &SampleAsset,
    target: &mut PixelTarget<'_>,
) -> bool {
    let Some((pw, ph)) = target.cell_px.pixel_dims(area) else {
        return false;
    };
    if pw < 8 || ph < 8 {
        return false;
    }

    let mut hasher = DefaultHasher::new();
    "sample".hash(&mut hasher);
    sample.index.hash(&mut hasher);
    sample.pcm_mono.len().hash(&mut hasher);
    (sample.loop_mode as u8).hash(&mut hasher);
    sample.loop_start.hash(&mut hasher);
    sample.loop_end.hash(&mut hasher);
    (sample.sustain_mode as u8).hash(&mut hasher);
    sample.sustain_start.hash(&mut hasher);
    sample.sustain_end.hash(&mut hasher);
    for s in sample
        .pcm_mono
        .iter()
        .step_by((sample.pcm_mono.len() / 64).max(1))
    {
        s.to_bits().hash(&mut hasher);
    }
    (target.theme as u8).hash(&mut hasher);
    target.transparent_bg.hash(&mut hasher);
    (area.x, area.y, area.width, area.height, pw, ph).hash(&mut hasher);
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

            let total = sample.pcm_mono.len();
            let has_loop =
                sample.loop_mode != LoopMode::None && sample.loop_end > sample.loop_start;
            let has_sustain =
                sample.sustain_mode != LoopMode::None && sample.sustain_end > sample.sustain_start;
            let sample_to_px = |idx: usize| -> i32 {
                ((idx.min(total) as f64 / total.max(1) as f64) * f64::from(pw.saturating_sub(1)))
                    .round() as i32
            };

            if has_loop {
                let lx0 = sample_to_px(sample.loop_start);
                let lx1 = sample_to_px(sample.loop_end).max(lx0 + 1);
                cache
                    .1
                    .fill_rect(lx0, 0, lx1, ph as i32, Rgba::with_alpha(tc.playing, 28));
            }
            if has_sustain {
                let sx0 = sample_to_px(sample.sustain_start);
                let sx1 = sample_to_px(sample.sustain_end).max(sx0 + 1);
                cache
                    .1
                    .fill_rect(sx0, 0, sx1, ph as i32, Rgba::with_alpha(tc.info, 28));
            }

            let mid_y = (ph as i32 - 1) / 2;
            cache
                .1
                .draw_hline(0, pw as i32 - 1, mid_y, Rgba::with_alpha(tc.divider, 120));

            let h_span = (ph.saturating_sub(2)) as f32;
            let val_to_y = |v: f32| -> f32 {
                let clamped = if v.is_finite() {
                    v.clamp(-1.0, 1.0)
                } else {
                    0.0
                };
                1.0 + (1.0 - clamped) * 0.5 * h_span
            };

            let mut prev_center_y: Option<f32> = None;
            for px in 0..pw as usize {
                let s0 = px * total / pw as usize;
                let s1 = ((px + 1) * total / pw as usize).max(s0 + 1).min(total);
                let mut min_v = 1.0_f32;
                let mut max_v = -1.0_f32;
                for &v in &sample.pcm_mono[s0..s1] {
                    if v.is_finite() {
                        min_v = min_v.min(v);
                        max_v = max_v.max(v);
                    }
                }
                if min_v > max_v {
                    min_v = 0.0;
                    max_v = 0.0;
                }
                let in_loop = has_loop && s0 < sample.loop_end && s1 > sample.loop_start;
                let in_sustain =
                    has_sustain && s0 < sample.sustain_end && s1 > sample.sustain_start;
                let col = if in_loop {
                    tc.playing
                } else if in_sustain {
                    tc.info
                } else {
                    tc.text
                };

                let y_top = val_to_y(max_v);
                let y_bot = val_to_y(min_v);
                cache.1.draw_vline(
                    px as i32,
                    y_top.round() as i32,
                    y_bot.round() as i32,
                    Rgba::rgb(col),
                );
                let center_y = 0.5 * (y_top + y_bot);
                if let Some(py) = prev_center_y {
                    cache
                        .1
                        .draw_line_aa(px as f32 - 1.0, py, px as f32, center_y, Rgba::rgb(col));
                }
                prev_center_y = Some(center_y);
            }

            if has_loop {
                let lx0 = sample_to_px(sample.loop_start);
                let lx1 = sample_to_px(sample.loop_end).min(pw as i32 - 1);
                cache
                    .1
                    .draw_vline(lx0, 0, ph as i32 - 1, Rgba::rgb(tc.warning));
                cache
                    .1
                    .draw_vline(lx1, 0, ph as i32 - 1, Rgba::rgb(tc.warning));
            }
            cache.0 = content_hash;
            cache.1.commit_shared()
        } else {
            cache.1.share_unchanged()
        }
    });

    target.frame_gfx.push(GraphicPlacement {
        slot: GraphicSlot::Inspector,
        area,
        content_hash,
        width: pw,
        height: ph,
        opaque: !target.transparent_bg,
        rgba,
    });
    true
}

fn render_instruments(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut TimelineState,
    assets: &ModuleAssets,
    muted_instruments: &[bool],
    ascii: bool,
    gfx: Option<&mut PixelTarget<'_>>,
) {
    if assets.instruments.is_empty() {
        frame.render_widget(
            Paragraph::new("No instruments in module (sample-based format)")
                .style(Style::default().fg(ink_flag(ascii, MUTED))),
            Rect { height: 1, ..area },
        );
        return;
    }
    state.selected_instrument = state.selected_instrument.min(assets.instruments.len() - 1);

    let (list_area, detail_area) = split_list_detail(area);
    let height = usize::from(list_area.height);
    let start = state.selected_instrument.saturating_sub(height / 2);
    let end = (start + height).min(assets.instruments.len());
    for (idx, inst) in assets.instruments[start..end].iter().enumerate() {
        let abs_idx = start + idx;
        let selected = abs_idx == state.selected_instrument;
        let muted = muted_instruments.get(inst.index).copied().unwrap_or(false);
        let marker = if selected { ">" } else { " " };
        let mute_tag = if muted { "M" } else { " " };
        let label = format!(
            "{marker}{mute_tag}{:02} {}",
            inst.index + 1,
            safe_text(&inst.name)
        );
        let color = if selected {
            ACCENT
        } else if muted {
            WARNING
        } else {
            TEXT
        };
        let mut style = Style::default().fg(ink_flag(ascii, color));
        if selected {
            style = style.add_modifier(Modifier::BOLD);
        }
        frame.render_widget(
            Paragraph::new(clip_ellipsis(&label, usize::from(list_area.width), ascii)).style(style),
            Rect::new(list_area.x, list_area.y + idx as u16, list_area.width, 1),
        );
    }

    if let Some(detail) = detail_area {
        let inst = &assets.instruments[state.selected_instrument];
        let rows = Layout::default()
            .direction(Direction::Vertical)
            .constraints([
                Constraint::Length(2),
                Constraint::Min(3),
                Constraint::Length(1),
            ])
            .split(detail);
        let env_tabs = match state.env_tab % 3 {
            0 => "[Vol] | Pan | Pitch",
            1 => "Vol | [Pan] | Pitch",
            _ => "Vol | Pan | [Pitch]",
        };
        let line1 = format!(
            "Inst {:02}: {}  |  Fade:{}  Env: {env_tabs}",
            inst.index + 1,
            safe_text(&inst.name),
            inst.fadeout
        );
        frame.render_widget(
            Paragraph::new(clip_ellipsis(&line1, usize::from(rows[0].width), ascii)).style(
                Style::default()
                    .fg(ink_flag(ascii, INFO))
                    .add_modifier(Modifier::BOLD),
            ),
            Rect::new(rows[0].x, rows[0].y, rows[0].width, 1),
        );
        if rows[0].height >= 2 {
            let c4_smp = inst
                .keymap
                .get(60)
                .filter(|(s, _)| *s > 0)
                .map_or_else(|| "-".to_owned(), |(s, t)| format!("Smp {s:02} ({t:+})"));
            let cut = inst
                .filter_cutoff
                .map_or_else(|| "-".to_owned(), |c| format!("{c}"));
            let res = inst
                .filter_q
                .map_or_else(|| "-".to_owned(), |q| format!("{q}"));
            let line2 = format!("C4->{c4_smp}  Cutoff:{cut}  Res:{res}");
            frame.render_widget(
                Paragraph::new(clip_ellipsis(&line2, usize::from(rows[0].width), ascii))
                    .style(Style::default().fg(ink_flag(ascii, MUTED))),
                Rect::new(rows[0].x, rows[0].y + 1, rows[0].width, 1),
            );
        }

        let env = match state.env_tab % 3 {
            0 => inst.vol_env.as_ref(),
            1 => inst.pan_env.as_ref(),
            _ => inst.pitch_env.as_ref(),
        };
        render_envelope_graph(frame, rows[1], env, state.env_tab % 3, ascii, gfx);
        render_piano_footer(frame, rows[2], state.last_audition_note, ascii, None);
    }
}

fn render_envelope_graph(
    frame: &mut Frame<'_>,
    area: Rect,
    env: Option<&Envelope>,
    kind: usize,
    ascii: bool,
    gfx: Option<&mut PixelTarget<'_>>,
) {
    if area.width < 6 || area.height < 3 {
        return;
    }
    let Some(env) = env.filter(|e| !e.points.is_empty()) else {
        frame.render_widget(
            Paragraph::new("(no envelope points)")
                .style(Style::default().fg(ink_flag(ascii, MUTED))),
            Rect::new(area.x, area.y, area.width, 1),
        );
        return;
    };

    if let Some(target) = gfx
        && render_envelope_graph_kitty(area, env, kind, target)
    {
        return;
    }
    let max_tick = env.points.iter().map(|p| p.tick).max().unwrap_or(1).max(1) as f32;
    let (min_val, max_val) = if kind == 0 {
        (0.0f32, 64.0f32)
    } else {
        (-32.0f32, 32.0f32)
    };
    let w = usize::from(area.width);
    let h = usize::from(area.height);
    let buf = frame.buffer_mut();

    let pt_to_xy = |tick: u16, val: i16| -> (usize, usize) {
        let nx = (tick as f32 / max_tick).clamp(0.0, 1.0);
        let ny = ((val as f32 - min_val) / (max_val - min_val).max(1.0)).clamp(0.0, 1.0);
        let x = (nx * (w.saturating_sub(1) as f32)).round() as usize;
        let y = ((1.0 - ny) * (h.saturating_sub(1) as f32)).round() as usize;
        (x.min(w - 1), y.min(h - 1))
    };

    let color = if env.enabled { PLAYING } else { MUTED };
    let fg = ink_flag(ascii, color);

    for pair in env.points.windows(2) {
        let (x0, y0) = pt_to_xy(pair[0].tick, pair[0].value);
        let (x1, y1) = pt_to_xy(pair[1].tick, pair[1].value);
        let steps = x0.abs_diff(x1).max(y0.abs_diff(y1)).max(1);
        for step in 0..=steps {
            let x = (x0 as isize + ((x1 as isize - x0 as isize) * step as isize) / steps as isize)
                as usize;
            let y = (y0 as isize + ((y1 as isize - y0 as isize) * step as isize) / steps as isize)
                as usize;
            if let Some(cell) = buf.cell_mut((area.x + x as u16, area.y + y as u16)) {
                cell.set_symbol(if ascii { "*" } else { "·" });
                cell.set_fg(fg);
            }
        }
    }
    for (idx, pt) in env.points.iter().enumerate() {
        let (x, y) = pt_to_xy(pt.tick, pt.value);
        let is_sus = env.sustain.is_some_and(|(s, e)| idx == s || idx == e);
        let is_loop = env.loop_range.is_some_and(|(s, e)| idx == s || idx == e);
        if let Some(cell) = buf.cell_mut((area.x + x as u16, area.y + y as u16)) {
            let sym = if is_sus {
                "S"
            } else if is_loop {
                "L"
            } else if ascii {
                "o"
            } else {
                "●"
            };
            let pt_col = if is_sus {
                WARNING
            } else if is_loop {
                INFO
            } else {
                ACCENT
            };
            cell.set_symbol(sym);
            cell.set_fg(ink_flag(ascii, pt_col));
        }
    }
}

fn render_envelope_graph_kitty(
    area: Rect,
    env: &Envelope,
    kind: usize,
    target: &mut PixelTarget<'_>,
) -> bool {
    let Some((pw, ph)) = target.cell_px.pixel_dims(area) else {
        return false;
    };
    if pw < 12 || ph < 12 {
        return false;
    }

    let mut hasher = DefaultHasher::new();
    "env".hash(&mut hasher);
    kind.hash(&mut hasher);
    env.enabled.hash(&mut hasher);
    env.sustain.hash(&mut hasher);
    env.loop_range.hash(&mut hasher);
    for pt in &env.points {
        (pt.tick, pt.value).hash(&mut hasher);
    }
    (target.theme as u8).hash(&mut hasher);
    target.transparent_bg.hash(&mut hasher);
    (area.x, area.y, area.width, area.height, pw, ph).hash(&mut hasher);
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

            let max_tick = env.points.iter().map(|p| p.tick).max().unwrap_or(1).max(1) as f32;
            let (min_val, max_val) = if kind == 0 {
                (0.0_f32, 64.0_f32)
            } else {
                (-32.0_f32, 32.0_f32)
            };
            let pad_x = 6.0_f32;
            let pad_y = 6.0_f32;
            let usable_w = (pw as f32 - pad_x * 2.0).max(1.0);
            let usable_h = (ph as f32 - pad_y * 2.0).max(1.0);

            let pt_to_px = |tick: u16, val: i16| -> (f32, f32) {
                let nx = (tick as f32 / max_tick).clamp(0.0, 1.0);
                let ny = ((val as f32 - min_val) / (max_val - min_val).max(1.0)).clamp(0.0, 1.0);
                (pad_x + nx * usable_w, pad_y + (1.0 - ny) * usable_h)
            };

            let base_y = if kind == 0 {
                (pad_y + usable_h).round() as i32
            } else {
                (pad_y + usable_h * 0.5).round() as i32
            };
            cache.1.draw_hline(
                pad_x as i32,
                (pad_x + usable_w) as i32,
                base_y,
                Rgba::with_alpha(tc.divider, 110),
            );

            let draw_dashed_v = |canvas: &mut PixelCanvas, x: i32, color: Rgba| {
                let mut y = pad_y as i32;
                let end_y = (pad_y + usable_h) as i32;
                while y <= end_y {
                    canvas.draw_vline(x, y, (y + 3).min(end_y), color);
                    y += 7;
                }
            };
            if let Some((s, e)) = env.sustain {
                for idx in [s, e] {
                    if let Some(pt) = env.points.get(idx) {
                        let (px, _) = pt_to_px(pt.tick, pt.value);
                        draw_dashed_v(
                            &mut cache.1,
                            px.round() as i32,
                            Rgba::with_alpha(tc.warning, 160),
                        );
                    }
                }
            }
            if let Some((s, e)) = env.loop_range {
                for idx in [s, e] {
                    if let Some(pt) = env.points.get(idx) {
                        let (px, _) = pt_to_px(pt.tick, pt.value);
                        draw_dashed_v(
                            &mut cache.1,
                            px.round() as i32,
                            Rgba::with_alpha(tc.info, 160),
                        );
                    }
                }
            }

            let line_col = if env.enabled { tc.playing } else { tc.muted };
            let fill_col = Rgba::with_alpha(line_col, 34);
            if env.points.len() >= 2 {
                let base_yf = base_y as f32 + 0.5;
                let mut stroke_pb = crate::ui::pixel_canvas::PathBuilder::new();
                let mut fill_pb = crate::ui::pixel_canvas::PathBuilder::new();
                let mut last_x = 0.0_f32;
                for (i, pt) in env.points.iter().enumerate() {
                    let (px, py) = pt_to_px(pt.tick, pt.value);
                    let fx = px + 0.5;
                    let fy = py + 0.5;
                    if i == 0 {
                        stroke_pb.move_to(fx, fy);
                        fill_pb.move_to(fx, base_yf);
                        fill_pb.line_to(fx, fy);
                    } else {
                        stroke_pb.line_to(fx, fy);
                        fill_pb.line_to(fx, fy);
                    }
                    last_x = fx;
                }
                fill_pb.line_to(last_x, base_yf);
                fill_pb.close();
                if let Some(path) = fill_pb.finish() {
                    cache.1.fill_path(&path, fill_col);
                }
                if let Some(path) = stroke_pb.finish() {
                    cache.1.stroke_path(
                        &path,
                        1.5,
                        Rgba::rgb(line_col),
                        crate::ui::pixel_canvas::LineJoin::Round,
                        crate::ui::pixel_canvas::LineCap::Round,
                    );
                }
            }

            for (idx, pt) in env.points.iter().enumerate() {
                let (px, py) = pt_to_px(pt.tick, pt.value);
                let is_sus = env.sustain.is_some_and(|(s, e)| idx == s || idx == e);
                let is_loop = env.loop_range.is_some_and(|(s, e)| idx == s || idx == e);
                let pt_col = if is_sus {
                    tc.warning
                } else if is_loop {
                    tc.info
                } else {
                    tc.focus
                };
                cache.1.draw_disc_aa(px, py, 3.0, Rgba::rgb(pt_col));
            }
            cache.0 = content_hash;
            cache.1.commit_shared()
        } else {
            cache.1.share_unchanged()
        }
    });

    target.frame_gfx.push(GraphicPlacement {
        slot: GraphicSlot::Inspector,
        area,
        content_hash,
        width: pw,
        height: ph,
        opaque: !target.transparent_bg,
        rgba,
    });
    true
}

fn render_message(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut TimelineState,
    assets: &ModuleAssets,
    ascii: bool,
) {
    let mut lines: Vec<(String, Color)> = Vec::new();
    if !assets.song_message.trim().is_empty() {
        lines.push(("=== Song Message ===".to_owned(), INFO));
        for l in assets.song_message.lines() {
            lines.push((safe_text(l).into_owned(), TEXT));
        }
    }
    if !assets.sample_name_message.trim().is_empty() {
        if !lines.is_empty() {
            lines.push((String::new(), MUTED));
        }
        lines.push(("=== Sample/Instrument Text ===".to_owned(), INFO));
        for l in assets.sample_name_message.lines() {
            lines.push((safe_text(l).into_owned(), TEXT));
        }
    }
    if lines.is_empty() {
        state.message_scroll = 0;
        crate::ui::chrome::render_centered_message(
            frame,
            area,
            "No song message",
            ascii,
            Style::default().fg(ink_flag(ascii, MUTED)),
        );
        return;
    }

    let h = usize::from(area.height);
    let max_scroll = lines.len().saturating_sub(h);
    state.message_scroll = state.message_scroll.min(max_scroll);
    let end = (state.message_scroll + h).min(lines.len());
    for (row, (text, color)) in lines[state.message_scroll..end].iter().enumerate() {
        frame.render_widget(
            Paragraph::new(clip_ellipsis(text, usize::from(area.width), ascii))
                .style(Style::default().fg(ink_flag(ascii, *color))),
            Rect::new(area.x, area.y + row as u16, area.width, 1),
        );
    }
}

fn render_piano_footer(
    frame: &mut Frame<'_>,
    area: Rect,
    last_note: Option<u8>,
    ascii: bool,
    mut hit: Option<&mut TimelineHit>,
) {
    if area.height == 0 || area.width == 0 {
        return;
    }
    let mut x = area.x;
    let limit = area.right();
    for (note, label, sharp) in PIANO_KEYS {
        let w = label.len() as u16 + 1;
        if x + w > limit {
            break;
        }
        let active = last_note == Some(note);
        let color = if active {
            PLAYING
        } else if sharp {
            MUTED
        } else {
            TEXT
        };
        let mut style = Style::default().fg(ink_flag(ascii, color));
        if active {
            style = style.add_modifier(Modifier::BOLD | Modifier::REVERSED);
        }
        let key_rect = Rect::new(x, area.y, w - 1, 1);
        frame.render_widget(Paragraph::new(label).style(style), key_rect);
        if let Some(h) = hit.as_deref_mut() {
            h.piano_keys.push((key_rect, note));
        }
        x += w;
    }
}

fn split_list_detail(area: Rect) -> (Rect, Option<Rect>) {
    if area.width < 46 {
        return (area, None);
    }
    let list_w = (area.width / 3).clamp(22, 34);
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(list_w), Constraint::Min(10)])
        .split(area);
    (cols[0], Some(cols[1]))
}
