use std::time::Instant;

use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    widgets::{Block, Borders},
};

use modtrak_audio_core::chip::{
    ChipSystemTelemetry, ChipTelemetry, ChipVoiceVariant, FmVoiceDetail, MAX_CHIP_VOICES,
    VOICE_FLAG_FILTER, VOICE_FLAG_RING, VOICE_FLAG_SYNC,
};

use super::{TimelineState, TimelineStyle, TrackerExtras, ink, line};
use crate::audio::tracker::CHANNEL_SCOPE_SAMPLES;
use crate::ui::{
    palette::{DIVIDER, FOCUS, INFO, MUTED, PLAYING, PLAYING_ROW, SURFACE, TEXT, WARNING},
    safe_text,
};

const SPARK_CHARS: &[char] = &['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█'];
const ASCII_SPARK_CHARS: &[char] = &['_', '.', '-', '=', '+', '*', '#', '@'];

#[derive(Clone)]
pub(crate) struct ChipHistoryCell {
    pub midi_note: u8,
    pub freq_hz: f32,
    pub gate: bool,
    pub volume: u8,
    pub wave: [u8; 10],
    pub wave_len: u8,
    pub variant: ChipVoiceVariant,
}

impl Default for ChipHistoryCell {
    fn default() -> Self {
        Self {
            midi_note: 0,
            freq_hz: 0.0,
            gate: false,
            volume: 0,
            wave: [0; 10],
            wave_len: 0,
            variant: ChipVoiceVariant::Generic,
        }
    }
}

impl ChipHistoryCell {
    fn wave_str(&self) -> &str {
        let len = usize::from(self.wave_len).min(self.wave.len());
        std::str::from_utf8(&self.wave[..len]).unwrap_or("---")
    }

    const fn sid_params(&self) -> Option<(u16, u16, u8)> {
        match self.variant {
            ChipVoiceVariant::Sid {
                pulse_width,
                adsr,
                flags,
            } => Some((pulse_width, adsr, flags)),
            _ => None,
        }
    }

    const fn stereo_levels(&self) -> Option<(u8, u8)> {
        match self.variant {
            ChipVoiceVariant::Pcm { left, right } => Some((left, right)),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub(crate) struct ChipHistoryRow {
    pub tick: u64,
    pub cells: [ChipHistoryCell; MAX_CHIP_VOICES],
    pub system: ChipSystemTelemetry,
}

fn format_midi_note(midi: u8) -> String {
    if midi == 0 {
        "---".to_owned()
    } else {
        crate::ui::text::format_midi_note(midi)
    }
}

fn copy_wave(wf: &str) -> ([u8; 10], u8) {
    let clean = if wf.is_empty() { "---" } else { wf };
    let mut out = [0u8; 10];
    let mut len = 0usize;
    for b in clean.bytes() {
        if len >= out.len() {
            break;
        }
        out[len] = if b.is_ascii_graphic() { b } else { b'-' };
        len += 1;
    }
    (out, len as u8)
}

fn scope_sparkline(samples: &[f32], width: usize, ascii: bool) -> String {
    if width == 0 {
        return String::new();
    }
    let chars = if ascii {
        ASCII_SPARK_CHARS
    } else {
        SPARK_CHARS
    };
    let step = (samples.len() / width).max(1);
    (0..width)
        .map(|i| {
            let start = (i * samples.len()) / width;
            let end = (start + step).min(samples.len());
            let mut sum = 0.0f32;
            let mut count = 0usize;
            for &s in &samples[start..end] {
                sum += s;
                count += 1;
            }
            let avg = if count > 0 { sum / count as f32 } else { 0.0 };
            let norm = ((avg + 1.0) * 0.5).clamp(0.0, 1.0);
            let idx = ((norm * (chars.len() - 1) as f32).round() as usize).min(chars.len() - 1);
            chars[idx]
        })
        .collect()
}

fn push_chip_history(state: &mut TimelineState, tele: &ChipTelemetry) {
    if state.chip_history_chip != tele.chip_name {
        state.chip_history.clear();
        state.chip_history_tick = 0;
        state.chip_history_last = None;
        state.chip_history_chip = tele.chip_name.clone();
    }
    if !state.chip_tele_live && !state.chip_history.is_empty() {
        return;
    }
    let now = Instant::now();
    if let Some(last) = state.chip_history_last
        && now.duration_since(last).as_millis() < 65
    {
        return;
    }
    state.chip_history_last = Some(now);
    state.chip_history_tick = state.chip_history_tick.wrapping_add(1);

    let voice_count = tele.voice_count.min(tele.voices.len());
    state.total_channels_hint.set(voice_count);
    if voice_count > 0 && state.selected_channel >= voice_count {
        state.selected_channel = voice_count - 1;
    }
    if state.chip_tele_live
        && let Some(detail) = tele.fm_details.get(state.selected_channel)
    {
        let mut changed = [false; 4];
        if let Some((prev_ch, prev)) = state.prev_fm_detail
            && prev_ch == state.selected_channel
        {
            for (i, slot) in changed.iter_mut().enumerate() {
                *slot = prev.ops[i] != detail.ops[i];
            }
        }
        state.fm_op_changed = changed;
        state.prev_fm_detail = Some((state.selected_channel, *detail));
    } else if !state.chip_tele_live {
        // Freeze static change indicators while paused/stopped/frozen.
    } else {
        state.prev_fm_detail = None;
        state.fm_op_changed = [false; 4];
    }
    let mut cells: [ChipHistoryCell; MAX_CHIP_VOICES] =
        std::array::from_fn(|_| ChipHistoryCell::default());
    for (idx, v) in tele.voices.iter().take(voice_count).enumerate() {
        let (wave, wave_len) = copy_wave(v.waveform_str());
        cells[idx] = ChipHistoryCell {
            midi_note: v.midi_note,
            freq_hz: v.freq_hz,
            gate: v.gate,
            volume: v.volume,
            wave,
            wave_len,
            variant: v.variant,
        };
    }
    if state.chip_history.len() >= 128 {
        state.chip_history.pop_front();
    }
    state.chip_history.push_back(ChipHistoryRow {
        tick: state.chip_history_tick,
        cells,
        system: tele.system,
    });
}

fn draw_multirow_scope(
    frame: &mut Frame<'_>,
    inner: Rect,
    samples: &[f32; CHANNEL_SCOPE_SAMPLES],
    is_muted: bool,
    fg: ratatui::style::Color,
    flags: TimelineStyle,
) {
    if inner.width == 0 || inner.height == 0 {
        return;
    }
    let w = usize::from(inner.width);
    let h = usize::from(inner.height);
    let mid_y = h / 2;
    let buf = frame.buffer_mut();
    let zero_ch = if flags.ascii { "-" } else { "─" };
    let zero_style = Style::default().fg(ink(DIVIDER, flags.ascii));

    for x in 0..w {
        buf.set_stringn(
            inner.x + x as u16,
            inner.y + mid_y as u16,
            zero_ch,
            1,
            zero_style,
        );
    }
    if is_muted {
        return;
    }

    let wave_style = Style::default().fg(ink(fg, flags.ascii));
    let mut prev_y: Option<usize> = None;
    for x in 0..w {
        let start = (x * samples.len()) / w;
        let end = (((x + 1) * samples.len()) / w)
            .max(start + 1)
            .min(samples.len());
        let mut sum = 0.0f32;
        for &s in &samples[start..end] {
            sum += s;
        }
        let avg = sum / (end - start) as f32;
        let norm = ((1.0 - avg.clamp(-1.0, 1.0)) * 0.5).clamp(0.0, 1.0);
        let target_y = ((norm * (h - 1) as f32).round() as usize).min(h - 1);
        let from_y = prev_y.unwrap_or(target_y).min(target_y);
        let to_y = prev_y.unwrap_or(target_y).max(target_y);
        for row_y in from_y..=to_y {
            let sym = if row_y == target_y {
                if flags.ascii { "*" } else { "█" }
            } else if flags.ascii {
                "|"
            } else {
                "│"
            };
            buf.set_stringn(
                inner.x + x as u16,
                inner.y + row_y as u16,
                sym,
                1,
                wave_style,
            );
        }
        prev_y = Some(target_y);
    }
}

fn render_voice_scopes(
    frame: &mut Frame<'_>,
    area: Rect,
    tele: &ChipTelemetry,
    scopes: &[[f32; CHANNEL_SCOPE_SAMPLES]],
    muted_mask: u64,
    solo_mask: u64,
    flags: TimelineStyle,
) {
    let count = tele.voice_count.min(scopes.len()).min(8);
    if count == 0 || area.width < 16 || area.height < 4 {
        return;
    }
    let cols = count.min(4);
    let rows_needed = count.div_ceil(cols);
    let base_row_h = area.height / rows_needed as u16;
    let rem_row_h = area.height % rows_needed as u16;

    let mut voice_idx = 0usize;
    let mut cur_y = area.y;
    for r in 0..rows_needed {
        let row_h = base_row_h + u16::from((r as u16) < rem_row_h);
        let in_row = (count - voice_idx).min(cols);
        let base_col_w = area.width / in_row as u16;
        let rem_col_w = area.width % in_row as u16;
        let mut cur_x = area.x;

        for c in 0..in_row {
            let col_w = base_col_w + u16::from((c as u16) < rem_col_w);
            let cell_rect = Rect::new(cur_x, cur_y, col_w, row_h);
            cur_x = cur_x.saturating_add(col_w);
            let cell = &cell_rect;
            if voice_idx >= count {
                break;
            }
            let v = &tele.voices[voice_idx];
            let is_solo = voice_idx < 64 && (solo_mask & (1_u64 << voice_idx)) != 0;
            let is_muted = v.muted
                || (voice_idx < 64 && (muted_mask & (1_u64 << voice_idx)) != 0)
                || (solo_mask != 0 && !is_solo);

            let name = {
                let raw = v.name_str();
                if raw.is_empty() {
                    format!("Voice {}", voice_idx + 1)
                } else {
                    safe_text(raw).into_owned()
                }
            };
            let note = format_midi_note(v.midi_note);
            let wf = {
                let raw = v.waveform_str();
                if raw.is_empty() { "---" } else { raw }
            };
            let title = if cell.width >= 38 {
                let extra = if let Some((l, r)) = v.stereo_levels() {
                    format_pan_tag(l, r)
                } else if v.freq_hz > 10.0 && v.freq_hz.is_finite() {
                    format!("{:.1} Hz", v.freq_hz)
                } else {
                    "--- Hz".to_owned()
                };
                format!(" {name} · {note} · {extra} · {wf} ")
            } else {
                format!(" V{} · {note} · {wf} ", voice_idx + 1)
            };
            let border_color = if is_muted {
                MUTED
            } else if is_solo {
                FOCUS
            } else if v.gate {
                PLAYING
            } else if v.volume > 0 {
                WARNING
            } else {
                DIVIDER
            };
            let block = Block::default()
                .borders(Borders::ALL)
                .title(title)
                .border_style(Style::default().fg(ink(border_color, flags.ascii)));
            let inner = block.inner(*cell);
            frame.render_widget(block, *cell);

            let fg = if is_solo {
                FOCUS
            } else if v.gate {
                PLAYING
            } else if v.volume > 0 {
                WARNING
            } else {
                INFO
            };
            draw_multirow_scope(frame, inner, &scopes[voice_idx], is_muted, fg, flags);
            voice_idx += 1;
        }
        cur_y = cur_y.saturating_add(row_h);
    }
}

fn render_register_roll(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TimelineState,
    tele: &ChipTelemetry,
    flags: TimelineStyle,
) {
    if area.width < 20 || area.height < 3 {
        return;
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" LIVE REGISTER ROLL ")
        .border_style(Style::default().fg(ink(DIVIDER, flags.ascii)));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width < 12 || inner.height < 2 {
        return;
    }

    let inner_w = usize::from(inner.width);
    let voice_count = tele.voice_count.min(tele.voices.len()).max(1);
    let tick_w: usize = if inner_w >= 60 { 7 } else { 6 };
    let has_right_bus = matches!(
        tele.system,
        ChipSystemTelemetry::Sid { .. } | ChipSystemTelemetry::Snes { .. }
    );
    let filter_w = if has_right_bus && inner_w >= 90 {
        13
    } else {
        0
    };
    let avail = inner_w.saturating_sub(tick_w + filter_w);
    let min_col = 11usize;
    let visible_cols = (avail / min_col).min(voice_count).max(1);
    let col_w = avail / visible_cols;
    let pad_after = usize::from(col_w >= 14);
    let has_synth = tele
        .voices
        .iter()
        .take(visible_cols)
        .any(|v| v.sid_params().is_some());
    let sep = if flags.ascii { "|" } else { "│" };
    let tick_sep_x = inner.x + (tick_w - 1) as u16;
    let voice_colors = [PLAYING, INFO, FOCUS, WARNING];

    let put =
        |buf: &mut ratatui::buffer::Buffer, x: u16, y_abs: u16, s: &str, max_x: u16, st: Style| {
            if x < max_x {
                buf.set_stringn(x, y_abs, s, usize::from(max_x - x), st);
            }
        };

    let buf = frame.buffer_mut();
    let div_style = Style::default().fg(ink(DIVIDER, flags.ascii));
    let mut_style = Style::default().fg(ink(MUTED, flags.ascii));
    put(buf, inner.x, inner.y, "Tick", tick_sep_x, mut_style);
    put(buf, tick_sep_x, inner.y, sep, inner.right(), div_style);

    for ch in 0..visible_cols {
        let col_x = inner.x + (tick_w + ch * col_w) as u16;
        let col_right = (col_x + col_w as u16).min(inner.right());
        let sep_w = usize::from(ch > 0);
        if ch > 0 {
            put(buf, col_x, inner.y, sep, col_right, div_style);
        }
        let content_x = col_x + (sep_w + pad_after) as u16;
        let cell_w = col_w.saturating_sub(sep_w + pad_after + 1);
        let max_label_x = (content_x + cell_w as u16).min(col_right);
        let label_style = Style::default()
            .fg(ink(voice_colors[ch % voice_colors.len()], flags.ascii))
            .add_modifier(Modifier::BOLD);

        if cell_w >= 39 && has_synth {
            put(
                buf,
                content_x,
                inner.y,
                &format!("Channel {}", ch + 1),
                max_label_x,
                label_style,
            );
            put(
                buf,
                content_x + 13,
                inner.y,
                "Width",
                max_label_x,
                mut_style,
            );
            put(buf, content_x + 19, inner.y, "ADSR", max_label_x, mut_style);
            put(
                buf,
                content_x + 24,
                inner.y,
                "Flags",
                max_label_x,
                mut_style,
            );
            put(
                buf,
                content_x + 32,
                inner.y,
                "Level",
                max_label_x,
                mut_style,
            );
        } else if cell_w >= 36 && has_synth {
            put(
                buf,
                content_x,
                inner.y,
                &format!("Channel {}", ch + 1),
                max_label_x,
                label_style,
            );
            put(buf, content_x + 13, inner.y, "PW", max_label_x, mut_style);
            put(buf, content_x + 18, inner.y, "ADSR", max_label_x, mut_style);
            put(buf, content_x + 23, inner.y, "Mod", max_label_x, mut_style);
            put(
                buf,
                content_x + 29,
                inner.y,
                "Level",
                max_label_x,
                mut_style,
            );
        } else if cell_w >= 34 && has_synth {
            put(
                buf,
                content_x,
                inner.y,
                &format!("Ch{}", ch + 1),
                max_label_x,
                label_style,
            );
            put(buf, content_x + 10, inner.y, "PW", max_label_x, mut_style);
            put(buf, content_x + 15, inner.y, "ADSR", max_label_x, mut_style);
            put(buf, content_x + 20, inner.y, "Mod", max_label_x, mut_style);
            put(buf, content_x + 26, inner.y, "Lvl", max_label_x, mut_style);
        } else {
            let ch_label = if cell_w >= 14 {
                format!("Channel {}", ch + 1)
            } else {
                format!("Ch{:02}", ch + 1)
            };
            put(buf, content_x, inner.y, &ch_label, max_label_x, label_style);
        }
    }

    let filter_x = inner.x + (tick_w + visible_cols * col_w) as u16;
    if filter_w > 0 && filter_x < inner.right() {
        put(buf, filter_x, inner.y, sep, inner.right(), div_style);
        let right_title = match tele.system {
            ChipSystemTelemetry::Snes { .. } => "Echo/Bus",
            _ => "Filter",
        };
        put(
            buf,
            filter_x + 2,
            inner.y,
            right_title,
            inner.right(),
            mut_style,
        );
    }

    let body_rows = usize::from(inner.height.saturating_sub(1));
    let total = state.chip_history.len();
    let start = total.saturating_sub(body_rows);
    let pip_gate = if flags.ascii { "#" } else { "●" };
    let pip_idle = if flags.ascii { "." } else { "·" };
    let bar_fill = if flags.ascii { "#" } else { "█" };
    let bar_empty = if flags.ascii { "-" } else { "─" };

    for (row_offset, entry) in state.chip_history.iter().skip(start).enumerate() {
        let y = 1 + row_offset as u16;
        if y >= inner.height {
            break;
        }
        let y_abs = inner.y + y;
        let hist_idx = start + row_offset;
        let prev_entry = hist_idx
            .checked_sub(1)
            .and_then(|i| state.chip_history.get(i));
        let is_latest = hist_idx + 1 == total;

        let row_rect = Rect {
            x: inner.x,
            y: y_abs,
            width: inner.width,
            height: 1,
        };
        if is_latest {
            buf.set_style(
                row_rect,
                Style::default().bg(ink(
                    if flags.ascii { SURFACE } else { PLAYING_ROW },
                    flags.ascii,
                )),
            );
        } else if row_offset % 2 == 1 {
            buf.set_style(row_rect, Style::default().bg(ink(SURFACE, flags.ascii)));
        }

        let tick_str = format!("{:05}", entry.tick % 100_000);
        let tick_style = if is_latest {
            Style::default()
                .fg(ink(PLAYING, flags.ascii))
                .add_modifier(Modifier::BOLD)
        } else {
            mut_style
        };
        put(buf, inner.x, y_abs, &tick_str, tick_sep_x, tick_style);
        put(buf, tick_sep_x, y_abs, sep, inner.right(), div_style);

        for ch in 0..visible_cols {
            let col_x = inner.x + (tick_w + ch * col_w) as u16;
            let col_right = (col_x + col_w as u16).min(inner.right());
            let sep_w = usize::from(ch > 0);
            if ch > 0 {
                put(buf, col_x, y_abs, sep, col_right, div_style);
            }
            let content_x = col_x + (sep_w + pad_after) as u16;
            let cell_w = col_w.saturating_sub(sep_w + pad_after + 1);
            let max_x = (content_x + cell_w as u16).min(col_right);

            let c = &entry.cells[ch];
            let prev = prev_entry.map(|p| &p.cells[ch]);
            let note = format_midi_note(c.midi_note);
            let wf = c.wave_str();
            let wf_disp = if let Some((l, r)) = c.stereo_levels() {
                format!(
                    "{}{}",
                    wf.chars().take(3).collect::<String>(),
                    format_pan_tag(l, r)
                )
            } else {
                wf.to_owned()
            };
            let wf = wf_disp.as_str();
            let vcolor = voice_colors[ch % voice_colors.len()];

            let is_trigger = match prev {
                None => c.gate || c.midi_note > 0,
                Some(p) => {
                    (!p.gate && c.gate)
                        || (c.gate && c.midi_note != p.midi_note)
                        || (c.gate && c.wave != p.wave)
                }
            };
            let freq_changed = prev.is_some_and(|p| (p.freq_hz - c.freq_hz).abs() > 0.25);
            let pw_changed =
                prev.is_some_and(|p| p.sid_params().map(|x| x.0) != c.sid_params().map(|x| x.0));
            let adsr_changed =
                prev.is_some_and(|p| p.sid_params().map(|x| x.1) != c.sid_params().map(|x| x.1));

            let note_style = if c.midi_note == 0 {
                mut_style
            } else if is_trigger || is_latest {
                Style::default()
                    .fg(ink(vcolor, flags.ascii))
                    .add_modifier(Modifier::BOLD)
            } else {
                mut_style
            };
            let wf_style = if wf == "---" {
                mut_style
            } else if is_latest {
                Style::default().fg(ink(PLAYING, flags.ascii))
            } else if is_trigger {
                Style::default().fg(ink(TEXT, flags.ascii))
            } else {
                mut_style
            };
            let valid_freq = c.freq_hz > 10.0 && c.freq_hz.is_finite();
            let freq_style = if !valid_freq {
                mut_style
            } else if is_latest {
                Style::default().fg(ink(PLAYING, flags.ascii))
            } else if freq_changed && !is_trigger {
                Style::default().fg(ink(INFO, flags.ascii))
            } else if is_trigger {
                Style::default().fg(ink(TEXT, flags.ascii))
            } else {
                mut_style
            };
            let vol_style = if c.volume == 0 && !c.gate {
                mut_style
            } else if is_latest {
                Style::default()
                    .fg(ink(PLAYING, flags.ascii))
                    .add_modifier(Modifier::BOLD)
            } else if is_trigger {
                Style::default().fg(ink(TEXT, flags.ascii))
            } else {
                mut_style
            };
            let (pip, pip_style) = if c.gate {
                (pip_gate, Style::default().fg(ink(vcolor, flags.ascii)))
            } else if c.volume > 0 {
                ("+", Style::default().fg(ink(INFO, flags.ascii)))
            } else {
                (pip_idle, div_style)
            };
            let vol_hex = format!("{:02X}", c.volume);

            if cell_w >= 34
                && let Some((pw_raw, adsr_val, vflags)) = c.sid_params()
            {
                let full_wf = cell_w >= 36;
                let wf_col_w: u16 = if full_wf { 8 } else { 5 };
                let wf_text = if full_wf {
                    format!("{wf:<8}")
                } else {
                    match wf {
                        "Pulse" => "Pulse".to_owned(),
                        "Sawtooth" => "Saw  ".to_owned(),
                        "Triangle" => "Tri  ".to_owned(),
                        "Noise" => "Noise".to_owned(),
                        "---" => "---  ".to_owned(),
                        other => format!("{:<5}", other.chars().take(5).collect::<String>()),
                    }
                };
                let (pw_str, pw_style) = if wf == "Pulse" {
                    let pct = (u32::from(pw_raw) * 100 + 2047) / 4095;
                    let st = if pw_changed {
                        Style::default().fg(ink(INFO, flags.ascii))
                    } else if is_trigger || is_latest {
                        Style::default().fg(ink(TEXT, flags.ascii))
                    } else {
                        mut_style
                    };
                    (format!("{pct:3}%"), st)
                } else {
                    ("--- ".to_owned(), div_style)
                };
                let adsr_style = if adsr_changed {
                    Style::default().fg(ink(WARNING, flags.ascii))
                } else if is_trigger || is_latest {
                    Style::default().fg(ink(TEXT, flags.ascii))
                } else {
                    mut_style
                };
                let sync_on = (vflags & VOICE_FLAG_SYNC) != 0;
                let ring_on = (vflags & VOICE_FLAG_RING) != 0;
                let filt_on = (vflags & VOICE_FLAG_FILTER) != 0;
                let off_mark = if flags.ascii { "." } else { "·" };
                let sync_st = Style::default().fg(ink(FOCUS, flags.ascii));
                let filt_st = Style::default().fg(ink(INFO, flags.ascii));

                let pw_off = 4 + wf_col_w + 1;
                let adsr_off = pw_off + if cell_w >= 39 { 6 } else { 5 };
                let mod_off = adsr_off + 5;
                let pip_off = mod_off + if cell_w >= 39 { 6 } else { 4 };
                let bar_off = pip_off + 2;
                let bar_w = cell_w.saturating_sub(usize::from(bar_off) + 3).clamp(4, 12);
                let mut filled = ((usize::from(c.volume.min(15)) * bar_w) + 7) / 15;
                if c.volume > 0 && filled == 0 {
                    filled = 1;
                }
                let empty = bar_w.saturating_sub(filled);
                let bar_fg = if c.gate { vcolor } else { MUTED };

                let cx = content_x;
                put(buf, cx, y_abs, &note, max_x, note_style);
                put(buf, cx + 4, y_abs, &wf_text, max_x, wf_style);
                put(buf, cx + pw_off, y_abs, &pw_str, max_x, pw_style);
                put(
                    buf,
                    cx + adsr_off,
                    y_abs,
                    &format!("{adsr_val:04X}"),
                    max_x,
                    adsr_style,
                );
                put(
                    buf,
                    cx + mod_off,
                    y_abs,
                    if sync_on { "S" } else { off_mark },
                    max_x,
                    if sync_on { sync_st } else { div_style },
                );
                put(
                    buf,
                    cx + mod_off + 1,
                    y_abs,
                    if ring_on { "R" } else { off_mark },
                    max_x,
                    if ring_on { sync_st } else { div_style },
                );
                put(
                    buf,
                    cx + mod_off + 2,
                    y_abs,
                    if filt_on { "F" } else { off_mark },
                    max_x,
                    if filt_on { filt_st } else { div_style },
                );
                put(buf, cx + pip_off, y_abs, pip, max_x, pip_style);
                let bx = cx + bar_off;
                if filled > 0 {
                    put(
                        buf,
                        bx,
                        y_abs,
                        &bar_fill.repeat(filled),
                        max_x,
                        Style::default().fg(ink(bar_fg, flags.ascii)),
                    );
                }
                if empty > 0 {
                    put(
                        buf,
                        bx + filled as u16,
                        y_abs,
                        &bar_empty.repeat(empty),
                        max_x,
                        div_style,
                    );
                }
                put(
                    buf,
                    bx + bar_w as u16 + 1,
                    y_abs,
                    &vol_hex,
                    max_x,
                    vol_style,
                );
            } else if cell_w >= 34 {
                let freq = if valid_freq {
                    format!("{:6.1}Hz", c.freq_hz)
                } else {
                    "   ---  ".to_owned()
                };
                let bar_w = (cell_w - 30).clamp(4, 16);
                let mut filled = ((usize::from(c.volume.min(15)) * bar_w) + 7) / 15;
                if c.volume > 0 && filled == 0 {
                    filled = 1;
                }
                let empty = bar_w.saturating_sub(filled);
                let bar_fg = if c.gate { vcolor } else { MUTED };

                let mut cx = content_x;
                put(buf, cx, y_abs, &note, max_x, note_style);
                cx += 5;
                put(buf, cx, y_abs, &format!("{wf:<8}"), max_x, wf_style);
                cx += 10;
                put(buf, cx, y_abs, &freq, max_x, freq_style);
                cx += 10;
                put(buf, cx, y_abs, pip, max_x, pip_style);
                cx += 2;
                if filled > 0 {
                    put(
                        buf,
                        cx,
                        y_abs,
                        &bar_fill.repeat(filled),
                        max_x,
                        Style::default().fg(ink(bar_fg, flags.ascii)),
                    );
                }
                if empty > 0 {
                    put(
                        buf,
                        cx + filled as u16,
                        y_abs,
                        &bar_empty.repeat(empty),
                        max_x,
                        div_style,
                    );
                }
                cx += bar_w as u16 + 1;
                put(buf, cx, y_abs, &vol_hex, max_x, vol_style);
            } else if cell_w >= 26 {
                let freq = if valid_freq {
                    format!("{:6.1}Hz", c.freq_hz)
                } else {
                    "   ---  ".to_owned()
                };
                let mut cx = content_x;
                put(buf, cx, y_abs, &note, max_x, note_style);
                cx += 4;
                put(buf, cx, y_abs, &format!("{wf:<8}"), max_x, wf_style);
                cx += 9;
                put(buf, cx, y_abs, &freq, max_x, freq_style);
                cx += 9;
                put(buf, cx, y_abs, pip, max_x, pip_style);
                cx += 2;
                put(buf, cx, y_abs, &vol_hex, max_x, vol_style);
            } else if cell_w >= 17 {
                let mut cx = content_x;
                put(buf, cx, y_abs, &note, max_x, note_style);
                cx += 4;
                put(buf, cx, y_abs, &format!("{wf:<8}"), max_x, wf_style);
                cx += 9;
                put(buf, cx, y_abs, pip, max_x, pip_style);
                cx += 2;
                put(buf, cx, y_abs, &vol_hex, max_x, vol_style);
            } else {
                let short: String = wf.chars().take(3).collect();
                let mut cx = content_x;
                put(buf, cx, y_abs, &note, max_x, note_style);
                cx += 4;
                put(buf, cx, y_abs, &format!("{short:<3}"), max_x, wf_style);
                cx += 4;
                put(buf, cx, y_abs, pip, max_x, pip_style);
                cx += 1;
                put(buf, cx, y_abs, &vol_hex, max_x, vol_style);
            }
        }

        if filter_w > 0 && filter_x < inner.right() {
            put(buf, filter_x, y_abs, sep, inner.right(), div_style);
            match entry.system {
                ChipSystemTelemetry::Sid {
                    filter_cutoff: cutoff,
                    filter_resonance: res,
                    filter_mode_bits: mode_bits,
                } => {
                    let fmode = match mode_bits & 0x07 {
                        0x01 => "LP ",
                        0x02 => "BP ",
                        0x04 => "HP ",
                        0x03 => "L+B",
                        0x05 => "NTC",
                        _ => "---",
                    };
                    let filter_changed = prev_entry.is_some_and(|p| p.system != entry.system);
                    let f_style = if is_latest {
                        Style::default().fg(ink(PLAYING, flags.ascii))
                    } else if filter_changed {
                        Style::default().fg(ink(INFO, flags.ascii))
                    } else {
                        mut_style
                    };
                    let f_str = format!("{fmode} {cutoff:4} R{:X}", res & 0x0f);
                    put(buf, filter_x + 2, y_abs, &f_str, inner.right(), f_style);
                }
                ChipSystemTelemetry::Snes {
                    echo_enabled,
                    stereo_spread,
                    ..
                } => {
                    let f_style = if is_latest {
                        Style::default().fg(ink(PLAYING, flags.ascii))
                    } else {
                        mut_style
                    };
                    let echo_tag = if echo_enabled { "ECHO" } else { "DRY " };
                    let f_str = format!("{echo_tag} {stereo_spread:3}%");
                    put(buf, filter_x + 2, y_abs, &f_str, inner.right(), f_style);
                }
                _ => {}
            }
        }
    }
}

const PITCH_MIN_MIDI: u8 = 24;
const PITCH_SPAN_MIDI: usize = 84; // C1..B7

#[inline]
fn pitch_column(midi: u8, width: usize) -> usize {
    let clamped = midi.clamp(PITCH_MIN_MIDI, PITCH_MIN_MIDI + PITCH_SPAN_MIDI as u8 - 1);
    ((usize::from(clamped - PITCH_MIN_MIDI) * width.saturating_sub(1)) / PITCH_SPAN_MIDI)
        .min(width.saturating_sub(1))
}

fn render_live_keyboard(
    frame: &mut Frame<'_>,
    area: Rect,
    tele: &ChipTelemetry,
    extras: Option<&TrackerExtras<'_>>,
    flags: TimelineStyle,
) {
    if area.width < 52 || area.height < 4 {
        return;
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" LIVE KEYBOARD (C1 - B7) ")
        .border_style(Style::default().fg(ink(DIVIDER, flags.ascii)));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width < 49 || inner.height < 2 {
        return;
    }

    let w = usize::from(inner.width);

    // Collect active voice colors per MIDI note (C1..B7)
    let voice_count = tele.voice_count.min(tele.voices.len());
    let solo_mask = extras.map_or(0, |e| e.solo_mask);
    let muted_mask = extras.map_or(0, |e| e.muted_mask);
    let voice_colors = [PLAYING, INFO, FOCUS, WARNING];
    let mut active_notes: [Option<(usize, ratatui::style::Color)>; PITCH_SPAN_MIDI] =
        [None; PITCH_SPAN_MIDI];
    for idx in 0..voice_count {
        let v = &tele.voices[idx];
        let is_solo = idx < 64 && (solo_mask & (1_u64 << idx)) != 0;
        let is_muted = v.muted
            || (idx < 64 && (muted_mask & (1_u64 << idx)) != 0)
            || (solo_mask != 0 && !is_solo);
        if is_muted || (!v.gate && v.volume == 0) {
            continue;
        }
        if (PITCH_MIN_MIDI..PITCH_MIN_MIDI + PITCH_SPAN_MIDI as u8).contains(&v.midi_note) {
            let slot = usize::from(v.midi_note - PITCH_MIN_MIDI);
            if active_notes[slot].is_none() {
                active_notes[slot] = Some((idx, voice_colors[idx % voice_colors.len()]));
            }
        }
    }

    let buf = frame.buffer_mut();
    let white_idle = Style::default().fg(ink(MUTED, flags.ascii));
    let black_idle = Style::default().fg(ink(DIVIDER, flags.ascii));
    let white_glyph = if flags.ascii { "_" } else { "▄" };
    let black_glyph = if flags.ascii { "#" } else { "▀" };

    for (slot, &note) in active_notes.iter().enumerate() {
        let midi = PITCH_MIN_MIDI + slot as u8;
        let semi = midi % 12;
        let is_black = matches!(semi, 1 | 3 | 6 | 8 | 10);
        let x = inner.x + pitch_column(midi, w) as u16;
        if is_black {
            let (ch, style) = if let Some((voice, color)) = note {
                (
                    format!("{}", voice + 1),
                    Style::default()
                        .fg(ink(color, flags.ascii))
                        .add_modifier(Modifier::BOLD),
                )
            } else {
                (black_glyph.to_owned(), black_idle)
            };
            buf.set_stringn(x, inner.y, &ch, 1, style);
        } else if let Some((voice, color)) = note {
            let sym = format!("{}", voice + 1);
            buf.set_stringn(
                x,
                inner.y + 1,
                &sym,
                1,
                Style::default()
                    .fg(ink(color, flags.ascii))
                    .add_modifier(Modifier::BOLD),
            );
        } else if semi == 0 {
            let oct = (midi / 12).saturating_sub(1);
            let label = format!("C{oct}");
            let max_len = usize::from(inner.right().saturating_sub(x)).min(2);
            buf.set_stringn(x, inner.y + 1, &label, max_len, white_idle);
        } else {
            buf.set_stringn(x, inner.y + 1, white_glyph, 1, white_idle);
        }
    }
}

fn render_pitch_graph(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TimelineState,
    tele: &ChipTelemetry,
    flags: TimelineStyle,
) {
    if area.width < 20 || area.height < 4 {
        return;
    }
    let block = Block::default()
        .borders(Borders::ALL)
        .title(" LIVE PITCH GRAPH (C1 - B7) ")
        .border_style(Style::default().fg(ink(DIVIDER, flags.ascii)));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width < 16 || inner.height < 2 {
        return;
    }

    let w = usize::from(inner.width);
    let buf = frame.buffer_mut();
    let header_style = Style::default().fg(ink(MUTED, flags.ascii));
    for oct in 1..=7u8 {
        let midi = (oct + 1) * 12;
        let x = pitch_column(midi, w).min(w.saturating_sub(2));
        buf.set_stringn(
            inner.x + x as u16,
            inner.y,
            format!("C{oct}"),
            2,
            header_style,
        );
    }

    let body_rows = usize::from(inner.height.saturating_sub(1));
    let total = state.chip_history.len();
    let start = total.saturating_sub(body_rows);
    let voice_count = tele.voice_count.min(tele.voices.len());
    let voice_colors = [PLAYING, INFO, FOCUS, WARNING];
    let grid_dot = if flags.ascii { "." } else { "·" };
    let grid_style = Style::default().fg(ink(DIVIDER, flags.ascii));

    for (row_offset, entry) in state.chip_history.iter().skip(start).enumerate() {
        let y = 1 + row_offset as u16;
        if y >= inner.height {
            break;
        }
        let hist_idx = start + row_offset;
        let prev_entry = hist_idx
            .checked_sub(1)
            .and_then(|i| state.chip_history.get(i));
        let is_latest = hist_idx + 1 == total;
        let row_rect = Rect {
            x: inner.x,
            y: inner.y + y,
            width: inner.width,
            height: 1,
        };
        if is_latest {
            buf.set_style(
                row_rect,
                Style::default().bg(ink(
                    if flags.ascii { SURFACE } else { PLAYING_ROW },
                    flags.ascii,
                )),
            );
        } else if row_offset % 2 == 1 {
            buf.set_style(row_rect, Style::default().bg(ink(SURFACE, flags.ascii)));
        }

        for oct in 1..=7u8 {
            let midi = (oct + 1) * 12;
            let gx = pitch_column(midi, w);
            buf.set_stringn(inner.x + gx as u16, inner.y + y, grid_dot, 1, grid_style);
        }

        for ch in 0..voice_count {
            let c = &entry.cells[ch];
            if c.midi_note == 0 || (c.volume == 0 && !c.gate) {
                continue;
            }
            let px = pitch_column(c.midi_note, w);
            let color = voice_colors[ch % voice_colors.len()];
            let prev = prev_entry.map(|p| &p.cells[ch]);
            let is_onset = match prev {
                None => true,
                Some(p) => {
                    (!p.gate && c.gate) || (p.volume == 0 && !p.gate) || c.midi_note != p.midi_note
                }
            };
            let ch_sym = if is_onset {
                if ch < 9 {
                    format!("{}", ch + 1)
                } else {
                    "*".to_owned()
                }
            } else if flags.ascii {
                "|".to_owned()
            } else if c.gate {
                "┃".to_owned()
            } else {
                "│".to_owned()
            };
            let style =
                Style::default()
                    .fg(ink(color, flags.ascii))
                    .add_modifier(if is_onset && c.gate {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    });
            buf.set_stringn(inner.x + px as u16, inner.y + y, &ch_sym, 1, style);
        }
    }
}

fn format_pan_tag(left: u8, right: u8) -> String {
    if left == 0 && right == 0 {
        return "  ·  ".to_owned();
    }
    let max_lr = i16::from(left.max(right)).max(1);
    let pan = ((i16::from(right) - i16::from(left)) * 50) / max_lr;
    if pan.abs() <= 8 {
        "  C  ".to_owned()
    } else if pan < 0 {
        format!(" L{:<2} ", (-pan).min(50))
    } else {
        format!(" R{:<2} ", pan.min(50))
    }
}

fn system_banner_text(tele: &ChipTelemetry) -> Option<String> {
    match tele.system {
        ChipSystemTelemetry::Nes {
            expansion,
            discrete_voices,
        } => {
            let exp = expansion
                .map(|e| format!(" + {} ({discrete_voices} discrete taps)", e.label()))
                .unwrap_or_default();
            Some(format!("2A03 APU: SQ1 | SQ2 | TRI | NSE | DMC{exp}"))
        }
        ChipSystemTelemetry::GameBoy { wave_active } => Some(format!(
            "LR35902 DMG: PU1 (SWP) · PU2 · WAVE [{}] · LFSR",
            if wave_active { "LIVE" } else { "idle" }
        )),
        ChipSystemTelemetry::Snes {
            echo_enabled,
            stereo_spread,
            echo_delay,
            echo_feedback,
            ..
        } => Some(format!(
            "S-DSP 8ch BRR · Echo: {} (EDL {} · {}ms · EFB {:+}) · Spread {stereo_spread}%",
            if echo_enabled { "ON" } else { "OFF" },
            echo_delay,
            u16::from(echo_delay) * 16,
            echo_feedback,
        )),
        ChipSystemTelemetry::Sid {
            filter_cutoff,
            filter_resonance,
            filter_mode_bits,
        } => {
            let mode = match filter_mode_bits & 0x07 {
                0x01 => "LP",
                0x02 => "BP",
                0x04 => "HP",
                0x03 => "LP+BP",
                0x05 => "Notch",
                _ => "Bypass",
            };
            Some(format!(
                "MOS 6581/8580 SID · Filter: {mode} @{filter_cutoff} · Res {filter_resonance}/15"
            ))
        }
        ChipSystemTelemetry::Ym2149 { noise_period } => Some(format!(
            "YM2149 PSG · 3x Tone/Noise/Env · Noise ${noise_period:02X}"
        )),
        ChipSystemTelemetry::Opl { ops_per_voice } => {
            Some(format!("YMF262 OPL3 · 9x {ops_per_voice}-Op FM Synth"))
        }
        ChipSystemTelemetry::Hvl { speed_mult } => {
            Some(format!("Amiga Paula HVL/AHX · Speed {speed_mult}x"))
        }
        ChipSystemTelemetry::Vgm {
            has_ym2612,
            has_psg,
            has_ym2413,
            dac_active,
            gd3_has_jp,
        } => {
            let mut chips = Vec::new();
            if has_ym2612 {
                chips.push("YM2612");
            }
            if has_ym2413 {
                chips.push("YM2413");
            }
            if has_psg {
                chips.push("SN76489");
            }
            let dac = if dac_active { " · DAC" } else { "" };
            let jp = if gd3_has_jp { " · Alt+G EN/JP" } else { "" };
            Some(format!("SEGA VGM · {}{dac}{jp}", chips.join(" + ")))
        }
        ChipSystemTelemetry::Generic => None,
    }
}

fn nes_voice_bank_label(tele: &ChipTelemetry, idx: usize, raw_name: &str) -> String {
    if let ChipSystemTelemetry::Nes { expansion, .. } = tele.system {
        if idx < 5 {
            return format!("APU {raw_name}");
        }
        if let Some(exp) = expansion {
            return format!("{} {raw_name}", exp.label());
        }
    }
    raw_name.to_owned()
}

fn render_gb_wave_panel(
    frame: &mut Frame<'_>,
    area: Rect,
    tele: &ChipTelemetry,
    wave_scope: Option<&[f32; CHANNEL_SCOPE_SAMPLES]>,
    is_muted: bool,
    flags: TimelineStyle,
) {
    if area.width < 18 || area.height < 4 {
        return;
    }
    let ch3 = tele.voices.get(2);
    let note = ch3.map_or_else(|| "---".to_owned(), |v| format_midi_note(v.midi_note));
    let freq = ch3
        .filter(|v| v.freq_hz > 10.0 && v.freq_hz.is_finite())
        .map_or_else(|| "--- Hz".to_owned(), |v| format!("{:.1} Hz", v.freq_hz));
    let status = if is_muted {
        "MUTED"
    } else if ch3.is_some_and(|v| v.gate) {
        "LIVE"
    } else {
        "IDLE"
    };
    let title = format!(" CH3 WAVE TRACE · {note} · {freq} [{status}] ");
    let border_fg = if is_muted {
        MUTED
    } else if ch3.is_some_and(|v| v.gate) {
        INFO
    } else {
        DIVIDER
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .title(title)
        .border_style(Style::default().fg(ink(border_fg, flags.ascii)));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if let Some(samples) = wave_scope {
        draw_multirow_scope(frame, inner, samples, is_muted, INFO, flags);
    }
}

fn render_snes_stereo_bus(
    frame: &mut Frame<'_>,
    area: Rect,
    tele: &ChipTelemetry,
    muted_mask: u64,
    solo_mask: u64,
    flags: TimelineStyle,
) {
    if area.width < 22 || area.height < 4 {
        return;
    }
    let (
        echo_enabled,
        spread,
        delay,
        feedback,
        eon_mask,
        fir_taps,
        brr_srcs,
        brr_starts,
        brr_loops,
    ) = match tele.system {
        ChipSystemTelemetry::Snes {
            echo_enabled,
            stereo_spread,
            echo_delay,
            echo_feedback,
            echo_on_mask,
            fir_taps,
            brr_sources,
            brr_start_addrs,
            brr_loop_addrs,
        } => (
            echo_enabled,
            stereo_spread,
            echo_delay,
            echo_feedback,
            echo_on_mask,
            fir_taps,
            brr_sources,
            brr_start_addrs,
            brr_loop_addrs,
        ),
        _ => (false, 0, 0, 0, 0, [0; 8], [0; 8], [0; 8], [0; 8]),
    };
    let title = format!(
        " S-DSP STEREO BUS · Echo {} EDL:{delay} EFB:{feedback:+} · Spread {spread}% ",
        if echo_enabled { "ON" } else { "OFF" }
    );
    let block = Block::default()
        .borders(Borders::ALL)
        .title(title)
        .border_style(Style::default().fg(ink(DIVIDER, flags.ascii)));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    if inner.width < 12 || inner.height == 0 {
        return;
    }

    let fill_ch = if flags.ascii { "#" } else { "█" };
    let empty_ch = if flags.ascii { "-" } else { "·" };
    let show_fir_row = inner.height >= 10 && inner.width >= 30;
    let voice_rows = if show_fir_row {
        tele.voice_count
            .min(8)
            .min(usize::from(inner.height.saturating_sub(2)))
    } else {
        tele.voice_count.min(8).min(usize::from(inner.height))
    };
    let show_brr = inner.width >= 48;
    let side_w =
        usize::from(inner.width.saturating_sub(if show_brr { 28 } else { 11 }) / 2).clamp(3, 12);
    let count = voice_rows;
    let buf = frame.buffer_mut();

    for idx in 0..count {
        let v = &tele.voices[idx];
        let is_solo = (solo_mask & (1_u64 << idx)) != 0;
        let is_muted =
            v.muted || (muted_mask & (1_u64 << idx)) != 0 || (solo_mask != 0 && !is_solo);
        let (vl, vr) = if is_muted {
            (0, 0)
        } else {
            v.stereo_levels().unwrap_or((v.volume, v.volume))
        };
        let fl = ((usize::from(vl.min(15)) * side_w) + 7) / 15;
        let fr = ((usize::from(vr.min(15)) * side_w) + 7) / 15;
        let l_bar = format!("{}{}", empty_ch.repeat(side_w - fl), fill_ch.repeat(fl));
        let r_bar = format!("{}{}", fill_ch.repeat(fr), empty_ch.repeat(side_w - fr));
        let pan = if is_muted {
            "MUT".to_owned()
        } else {
            format_pan_tag(vl, vr).trim().to_owned()
        };
        let echo_flag = if (eon_mask & (1_u8 << idx)) != 0 {
            'E'
        } else {
            '.'
        };
        let row_str = if show_brr {
            format!(
                "D{} L[{l_bar}|{r_bar}]R {pan:<3} S{:02X}@{:04X}/{:04X} {echo_flag}",
                idx + 1,
                brr_srcs[idx],
                brr_starts[idx],
                brr_loops[idx],
            )
        } else {
            format!("D{} L[{l_bar}|{r_bar}]R {pan:<3}", idx + 1)
        };
        let color = if is_muted {
            MUTED
        } else if is_solo {
            FOCUS
        } else if v.gate {
            PLAYING
        } else {
            DIVIDER
        };
        buf.set_stringn(
            inner.x,
            inner.y + idx as u16,
            &row_str,
            usize::from(inner.width),
            Style::default().fg(ink(color, flags.ascii)),
        );
    }

    if show_fir_row {
        let fir_y = inner.y + count as u16 + 1;
        if fir_y < inner.bottom() {
            let glyphs = if flags.ascii {
                ['.', ':', '-', '=', '+', '*', '#', '@']
            } else {
                ['▁', '▂', '▃', '▄', '▅', '▆', '▇', '█']
            };
            let curve: String = fir_taps
                .iter()
                .map(|&tap| {
                    let mag = i16::from(tap).unsigned_abs().min(127);
                    let level = ((mag * 7) / 127) as usize;
                    glyphs[level.min(7)]
                })
                .collect();
            let taps_str = fir_taps
                .iter()
                .map(|t| format!("{t:+}"))
                .collect::<Vec<_>>()
                .join(" ");
            let fir_line = format!("FIR [{curve}] {taps_str}");
            buf.set_stringn(
                inner.x,
                fir_y,
                &fir_line,
                usize::from(inner.width),
                Style::default().fg(ink(if echo_enabled { INFO } else { MUTED }, flags.ascii)),
            );
        }
    }
}

fn render_fm_inspector(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TimelineState,
    tele: &ChipTelemetry,
    detail: &FmVoiceDetail,
    flags: TimelineStyle,
) {
    if area.width < 36 || area.height < 4 {
        return;
    }
    let ch = state
        .selected_channel
        .min(tele.voice_count.saturating_sub(1));
    let pan_str = match detail.pan {
        1 => "L--",
        2 => "--R",
        3 => "L*R",
        _ => "---",
    };
    let title = format!(
        "FM CH{:02}  {}-OP  ALG:{}  FB:{}  PAN:{}",
        ch + 1,
        detail.op_count,
        detail.algorithm,
        detail.feedback,
        pan_str
    );
    line(frame, area, 0, 0, &title, FOCUS, flags.ascii);

    let show_diagram = area.width >= 82 && area.height >= 5;
    let (diag_w, tbl_x) = if show_diagram {
        (30_u16, 30_u16)
    } else {
        (0, 0)
    };
    if show_diagram {
        let diag_lines = fm_routing_diagram(detail, flags.ascii);
        for (i, dline) in diag_lines
            .iter()
            .take(usize::from(area.height.saturating_sub(2)))
            .enumerate()
        {
            frame.buffer_mut().set_stringn(
                area.x,
                area.y + 1 + i as u16,
                dline,
                usize::from(diag_w.saturating_sub(1)),
                Style::default().fg(ink(INFO, flags.ascii)),
            );
        }
    }

    let tbl_area = Rect {
        x: area.x + tbl_x,
        y: area.y + 1,
        width: area.width.saturating_sub(tbl_x),
        height: area.height.saturating_sub(2),
    };
    if tbl_area.width >= 28 && tbl_area.height >= 2 {
        let hdr = if tbl_area.width >= 48 {
            "OP   MUL  TL  AR  DR  SL  RR  WS  FLAGS"
        } else {
            "OP  MUL TL AR DR SL RR"
        };
        line(frame, tbl_area, 0, 0, hdr, MUTED, flags.ascii);
        let op_count = usize::from(detail.op_count).clamp(1, 4);
        for (op_i, op) in detail
            .ops
            .iter()
            .take(op_count)
            .take(usize::from(tbl_area.height.saturating_sub(1)))
            .enumerate()
        {
            let chg = state.fm_op_changed.get(op_i).copied().unwrap_or(false);
            let mark = if chg { '*' } else { ' ' };
            let flags_str = if tbl_area.width >= 48 {
                let mut f = String::with_capacity(6);
                if op.am {
                    f.push('A');
                }
                if op.vib {
                    f.push('V');
                }
                if op.eg_typ {
                    f.push('S');
                }
                if op.ksr {
                    f.push('K');
                }
                if f.is_empty() { "-".to_owned() } else { f }
            } else {
                String::new()
            };
            let row = if tbl_area.width >= 48 {
                format!(
                    "{mark}{:02}  {:>3} {:>3} {:>3} {:>3} {:>3} {:>3}  {:>2}  {}",
                    op_i + 1,
                    op.mult,
                    op.tl,
                    op.ar,
                    op.dr,
                    op.sl,
                    op.rr,
                    op.waveform,
                    flags_str
                )
            } else {
                format!(
                    "{mark}{:02} {:>3} {:>2} {:>2} {:>2} {:>2} {:>2}",
                    op_i + 1,
                    op.mult,
                    op.tl,
                    op.ar,
                    op.dr,
                    op.sl,
                    op.rr,
                )
            };
            let mut st = Style::default().fg(ink(if chg { WARNING } else { TEXT }, flags.ascii));
            if chg {
                st = st.add_modifier(Modifier::BOLD);
            }
            frame.buffer_mut().set_stringn(
                tbl_area.x,
                tbl_area.y + 1 + op_i as u16,
                &row,
                usize::from(tbl_area.width),
                st,
            );
        }
    }

    if area.height >= 2 {
        let div = if flags.ascii { "-" } else { "─" }.repeat(usize::from(area.width));
        frame.buffer_mut().set_stringn(
            area.x,
            area.bottom().saturating_sub(1),
            &div,
            usize::from(area.width),
            Style::default().fg(ink(DIVIDER, flags.ascii)),
        );
    }
}

fn fm_routing_diagram(detail: &FmVoiceDetail, ascii: bool) -> Vec<String> {
    let arrow = if ascii { "->" } else { "─►" };
    let fb = detail.feedback;
    if detail.op_count <= 2 {
        if detail.algorithm == 0 {
            vec![
                format!("FB:{fb} (FM Series)"),
                format!("[OP1]{arrow}[OP2]{arrow} OUT"),
            ]
        } else {
            vec![
                format!("FB:{fb} (Additive)"),
                "[OP1]─┐".to_string(),
                format!("      ├─{arrow} OUT"),
                "[OP2]─┘".to_string(),
            ]
        }
    } else {
        match detail.algorithm & 7 {
            0 => vec![
                format!("ALG0 FB:{fb} (Serial)"),
                format!("[1]{arrow}[2]{arrow}[3]{arrow}[4]{arrow}OUT"),
            ],
            1 => vec![
                format!("ALG1 FB:{fb}"),
                "[1]─┐".to_owned(),
                format!("    ├─{arrow}[3]{arrow}[4]{arrow}OUT"),
                "[2]─┘".to_owned(),
            ],
            2 => vec![
                format!("ALG2 FB:{fb}"),
                "[1]──────┐".to_owned(),
                format!("[2]{arrow}[3]──┴─{arrow}[4]{arrow}OUT"),
            ],
            3 => vec![
                format!("ALG3 FB:{fb}"),
                format!("[1]{arrow}[2]─┐"),
                format!("[3]─────┴─{arrow}[4]{arrow}OUT"),
            ],
            4 => vec![
                format!("ALG4 FB:{fb} (2+2)"),
                format!("[1]{arrow}[2]─┐"),
                format!("[3]{arrow}[4]─┴─{arrow}OUT"),
            ],
            5 => vec![
                format!("ALG5 FB:{fb} (1->3)"),
                "     ┌─[2]─┐".to_string(),
                format!("[1]──┼─[3]─┼─{arrow}OUT"),
                "     └─[4]─┘".to_string(),
            ],
            6 => vec![
                format!("ALG6 FB:{fb}"),
                format!("[1]{arrow}[2]─┐"),
                format!("[3]    ├─{arrow}OUT"),
                "[4]────┘".to_owned(),
            ],
            _ => vec![
                format!("ALG7 FB:{fb} (Organ)"),
                format!("[1]+[2]+[3]+[4]{arrow}OUT"),
            ],
        }
    }
}

fn render_system_aux_and_pitch(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &TimelineState,
    tele: &ChipTelemetry,
    extras: Option<&TrackerExtras<'_>>,
    flags: TimelineStyle,
) {
    let scopes = extras.map_or(&[][..], |e| e.channel_scopes);
    let muted_mask = extras.map_or(0, |e| e.muted_mask);
    let solo_mask = extras.map_or(0, |e| e.solo_mask);

    if let Some(detail) = tele.fm_details.get(
        state
            .selected_channel
            .min(tele.voice_count.saturating_sub(1)),
    ) && area.height >= 11
    {
        let fm_h = (u16::from(detail.op_count).clamp(2, 4) + 3).min(area.height.saturating_sub(5));
        let chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(fm_h), Constraint::Min(5)])
            .split(area);
        render_fm_inspector(frame, chunks[0], state, tele, detail, flags);
        render_pitch_graph(frame, chunks[1], state, tele, flags);
        return;
    }

    match tele.system {
        ChipSystemTelemetry::GameBoy { .. } if scopes.len() >= 3 && area.height >= 10 => {
            let wave_h = if area.height >= 14 { 6 } else { 4 };
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(wave_h), Constraint::Min(5)])
                .split(area);
            let ch3_muted = tele.voices.get(2).is_some_and(|v| v.muted)
                || (muted_mask & (1_u64 << 2)) != 0
                || (solo_mask != 0 && (solo_mask & (1_u64 << 2)) == 0);
            render_gb_wave_panel(frame, chunks[0], tele, scopes.get(2), ch3_muted, flags);
            render_pitch_graph(frame, chunks[1], state, tele, flags);
        }
        ChipSystemTelemetry::Snes { .. } if area.height >= 13 => {
            let extra_fir = if area.height >= 17 { 2 } else { 0 };
            let bus_h =
                (tele.voice_count.min(8) as u16 + 2 + extra_fir).min(area.height.saturating_sub(5));
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(bus_h), Constraint::Min(5)])
                .split(area);
            render_snes_stereo_bus(frame, chunks[0], tele, muted_mask, solo_mask, flags);
            render_pitch_graph(frame, chunks[1], state, tele, flags);
        }
        _ => {
            render_pitch_graph(frame, area, state, tele, flags);
        }
    }
}

pub(super) fn render(
    state: &mut TimelineState,
    frame: &mut Frame<'_>,
    area: Rect,
    tele: &ChipTelemetry,
    extras: Option<&TrackerExtras<'_>>,
    flags: TimelineStyle,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    state.last_channel_hits.clear();
    if state.chip_tele_live {
        push_chip_history(state, tele);
    }

    let voice_count = tele.voice_count.min(tele.voices.len());
    state.total_channels_hint.set(voice_count);
    if voice_count > 0 && state.selected_channel >= voice_count {
        state.selected_channel = voice_count - 1;
    }
    if state.chip_tele_live
        && let Some(detail) = tele.fm_details.get(state.selected_channel)
    {
        let mut changed = [false; 4];
        if let Some((prev_ch, prev)) = state.prev_fm_detail
            && prev_ch == state.selected_channel
        {
            for (i, slot) in changed.iter_mut().enumerate() {
                *slot = prev.ops[i] != detail.ops[i];
            }
        }
        state.fm_op_changed = changed;
        state.prev_fm_detail = Some((state.selected_channel, *detail));
    } else if !state.chip_tele_live {
        // Freeze static change indicators while paused/stopped/frozen.
    } else {
        state.prev_fm_detail = None;
        state.fm_op_changed = [false; 4];
    }
    let wide_split = area.width >= 180 && area.height >= 12 && voice_count > 0;
    let (table_area, right_top_area) = if wide_split {
        let cols = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Percentage(56), Constraint::Percentage(44)])
            .split(area);
        (cols[0], Some(cols[1]))
    } else {
        (area, None)
    };

    let mut y = 0u16;
    if table_area.height >= 4
        && let Some(bm_list) = extras.map(|e| e.bookmarks).filter(|b| !b.is_empty())
    {
        let names: Vec<String> = bm_list
            .iter()
            .take(5)
            .map(|b| safe_text(&b.label).into_owned())
            .collect();
        let header = format!("Bookmarks: {}", names.join(", "));
        line(frame, table_area, 0, y, &header, INFO, flags.ascii);
        y += 1;
    }

    if table_area.height >= 5
        && table_area.width >= 36
        && let Some(banner) = system_banner_text(tele)
    {
        line(frame, table_area, 0, y, &banner, FOCUS, flags.ascii);
        y += 1;
    }

    let scopes = extras.map_or(&[][..], |e| e.channel_scopes);
    let full_table = table_area.width >= 100;
    let show_inline_scope = table_area.width >= 96 && !scopes.is_empty();

    if y < table_area.height {
        let col_hdr = if full_table && show_inline_scope {
            "Channel  Voice             Status   Note   Frequency    Waveform    Scope                     Level"
        } else if full_table {
            "Channel  Voice             Status   Note   Frequency    Waveform    Level"
        } else if show_inline_scope {
            "Ch Voice            State   Note  Freq       Wave       Scope                Level"
        } else {
            "Ch Voice            State   Note  Freq       Wave       Level"
        };
        line(frame, table_area, 0, y, col_hdr, MUTED, flags.ascii);
        y += 1;
    }

    if voice_count == 0 && y < table_area.height {
        line(
            frame,
            table_area,
            0,
            y,
            "Waiting for chip register activity...",
            MUTED,
            flags.ascii,
        );
        return;
    }

    let solo_mask = extras.map_or(0, |e| e.solo_mask);
    let muted_mask = extras.map_or(0, |e| e.muted_mask);

    for idx in 0..voice_count {
        if y >= table_area.height {
            break;
        }
        let v = &tele.voices[idx];
        let is_solo = idx < 64 && (solo_mask & (1_u64 << idx)) != 0;
        let is_muted = v.muted
            || (idx < 64 && (muted_mask & (1_u64 << idx)) != 0)
            || (solo_mask != 0 && !is_solo);

        let name = v.name_str();
        let raw_name = if name.is_empty() {
            format!("Voice {}", idx + 1)
        } else {
            safe_text(name).into_owned()
        };
        let label = nes_voice_bank_label(tele, idx, &raw_name);
        let is_releasing = !v.gate && v.volume > 0;
        let state_tag = if is_muted {
            if full_table { "[MUTED]" } else { "[MUTE]" }
        } else if is_solo {
            "[SOLO]"
        } else if v.gate {
            "GATE"
        } else if is_releasing {
            "REL"
        } else {
            "SIL"
        };
        let note_str = format_midi_note(v.midi_note);
        let freq_str = if v.freq_hz > 10.0 && v.freq_hz.is_finite() {
            format!("{:7.1} Hz", v.freq_hz)
        } else {
            "       ---".to_owned()
        };
        let wf = if let Some((l, r)) = v.stereo_levels() {
            let base_wf = v.waveform_str();
            let short = if base_wf.is_empty() { "PCM" } else { base_wf };
            let pan = format_pan_tag(l, r);
            format!("{}{}", short.chars().take(4).collect::<String>(), pan)
        } else {
            let s = v.waveform_str();
            if s.is_empty() {
                "---".to_owned()
            } else {
                s.to_owned()
            }
        };

        let spark_w = if full_table { 24 } else { 18 };
        let reserved = match (full_table, show_inline_scope) {
            (true, true) => 94,
            (true, false) => 68,
            (false, true) => 79,
            (false, false) => 58,
        };
        let meter_slots = usize::from(table_area.width)
            .saturating_sub(reserved)
            .clamp(6, 72);
        let filled = ((usize::from(v.volume.min(15)) * meter_slots) + 7) / 15;
        let fill_ch = if flags.ascii { '#' } else { '█' };
        let empty_ch = if flags.ascii { '.' } else { '░' };
        let bar: String = (0..meter_slots)
            .map(|i| {
                if i < filled && !is_muted {
                    fill_ch
                } else {
                    empty_ch
                }
            })
            .collect();

        let has_discrete_tap = idx < 8 || !matches!(tele.system, ChipSystemTelemetry::Nes { .. });
        let spark = if is_muted {
            if flags.ascii { "-" } else { "─" }.repeat(spark_w)
        } else if !has_discrete_tap {
            let tag = "(shared mix)";
            format!("{tag:<spark_w$}")
        } else if let Some(sc) = scopes.get(idx) {
            scope_sparkline(sc, spark_w, flags.ascii)
        } else {
            " ".repeat(spark_w)
        };

        let is_selected = idx == state.selected_channel;
        let sel_mark = if is_selected { '>' } else { ' ' };
        let row_text = if full_table && show_inline_scope {
            format!(
                "{sel_mark}Ch {:02}   {:<16}  {:<7}  {:<5}  {:<11}  {:<10}  {:<24}  {bar}",
                idx + 1,
                label.chars().take(16).collect::<String>(),
                state_tag,
                note_str,
                freq_str,
                wf.chars().take(10).collect::<String>(),
                spark,
            )
        } else if full_table {
            format!(
                "{sel_mark}Ch {:02}   {:<16}  {:<7}  {:<5}  {:<11}  {:<10}  {bar}",
                idx + 1,
                label.chars().take(16).collect::<String>(),
                state_tag,
                note_str,
                freq_str,
                wf.chars().take(10).collect::<String>(),
            )
        } else if show_inline_scope {
            format!(
                "{sel_mark}{:02} {:<15} {:<7} {:<5} {:<10} {:<10} {:<18}  {bar}",
                idx + 1,
                label.chars().take(15).collect::<String>(),
                state_tag,
                note_str,
                freq_str,
                wf.chars().take(10).collect::<String>(),
                spark,
            )
        } else {
            format!(
                "{sel_mark}{:02} {:<15} {:<7} {:<5} {:<10} {:<10} {bar}",
                idx + 1,
                label.chars().take(15).collect::<String>(),
                state_tag,
                note_str,
                freq_str,
                wf.chars().take(10).collect::<String>(),
            )
        };

        let color = if is_muted {
            MUTED
        } else if is_selected || is_solo {
            FOCUS
        } else if v.gate {
            PLAYING
        } else if is_releasing {
            WARNING
        } else {
            MUTED
        };

        let row_rect = Rect {
            x: table_area.x,
            y: table_area.y + y,
            width: table_area.width,
            height: 1,
        };
        if v.gate && !is_muted {
            frame.buffer_mut().set_style(
                row_rect,
                Style::default().bg(ink(
                    if flags.ascii { SURFACE } else { PLAYING_ROW },
                    flags.ascii,
                )),
            );
        } else if idx % 2 == 1 {
            frame
                .buffer_mut()
                .set_style(row_rect, Style::default().bg(ink(SURFACE, flags.ascii)));
        }
        let clipped: String = row_text
            .chars()
            .take(usize::from(table_area.width))
            .collect();
        let style = Style::default().fg(ink(color, flags.ascii)).add_modifier(
            if (v.gate && !is_muted) || is_selected {
                Modifier::BOLD
            } else {
                Modifier::empty()
            },
        );
        frame.buffer_mut().set_stringn(
            table_area.x,
            table_area.y + y,
            &clipped,
            usize::from(table_area.width),
            style,
        );
        if table_area.width >= 18 {
            state.last_channel_hits.push((
                Rect {
                    x: table_area.x,
                    y: table_area.y + y,
                    width: 24.min(table_area.width),
                    height: 1,
                },
                idx,
            ));
        }
        y += 1;
    }

    if let Some(right_col) = right_top_area {
        let left_lower_h = table_area.height.saturating_sub(y + 1);
        if left_lower_h >= 5 {
            let roll_rect = Rect {
                x: table_area.x,
                y: table_area.y + y + 1,
                width: table_area.width,
                height: left_lower_h,
            };
            render_register_roll(frame, roll_rect, state, tele, flags);
        }
        let right_chunks = Layout::default()
            .direction(Direction::Vertical)
            .constraints([Constraint::Length(4), Constraint::Min(6)])
            .split(right_col);
        render_live_keyboard(frame, right_chunks[0], tele, extras, flags);
        render_system_aux_and_pitch(frame, right_chunks[1], state, tele, extras, flags);
        return;
    }

    let remaining_h = area.height.saturating_sub(y + 1);
    if remaining_h >= 6 {
        let lower_area = Rect {
            x: area.x,
            y: area.y + y + 1,
            width: area.width,
            height: remaining_h,
        };
        let (scopes_rect, roll_container) =
            if !show_inline_scope && !scopes.is_empty() && remaining_h >= 12 {
                let scope_h = if remaining_h >= 18 {
                    if voice_count > 4 { 10 } else { 8 }
                } else if voice_count > 4 {
                    8
                } else {
                    6
                };
                let chunks = Layout::default()
                    .direction(Direction::Vertical)
                    .constraints([Constraint::Length(scope_h), Constraint::Min(5)])
                    .split(lower_area);
                (Some(chunks[0]), chunks[1])
            } else {
                (None, lower_area)
            };

        if let Some(sr) = scopes_rect {
            render_voice_scopes(frame, sr, tele, scopes, muted_mask, solo_mask, flags);
        }

        if roll_container.width >= 110 {
            let cols = Layout::default()
                .direction(Direction::Horizontal)
                .constraints([Constraint::Percentage(56), Constraint::Percentage(44)])
                .split(roll_container);
            render_register_roll(frame, cols[0], state, tele, flags);
            render_system_aux_and_pitch(frame, cols[1], state, tele, extras, flags);
        } else if let Some(detail) = tele.fm_details.get(
            state
                .selected_channel
                .min(tele.voice_count.saturating_sub(1)),
        ) && roll_container.height >= 10
        {
            let fm_h = (u16::from(detail.op_count).clamp(2, 4) + 3)
                .min(roll_container.height.saturating_sub(4));
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(fm_h), Constraint::Min(4)])
                .split(roll_container);
            render_fm_inspector(frame, chunks[0], state, tele, detail, flags);
            render_register_roll(frame, chunks[1], state, tele, flags);
        } else {
            render_register_roll(frame, roll_container, state, tele, flags);
        }
    }
}
