use std::{
    cell::RefCell,
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
};

use super::super::{
    halfblock::HalfBlockCanvas,
    kitty::{GraphicPlacement, GraphicSlot, PixelTarget},
    palette::theme_colors,
    pixel_canvas::{PixelCanvas, Rgba},
    text::format_seconds_mmss,
};
use super::{
    FOCUS, INFO, MUTED, PITCHES, PLAYING, TEXT, TimelineState, TimelineStyle, WARNING, line,
};
use crate::audio::midi::score::midi::MidiTimeline;
use ratatui::{Frame, layout::Rect};

const LABEL: u16 = 5;

pub(super) struct MidiRenderParams<'a, 'g> {
    pub(super) notes: &'a MidiTimeline,
    pub(super) audible: Option<f64>,
    pub(super) flags: TimelineStyle,
    pub(super) show_header: bool,
    pub(super) bookmarks: &'a [crate::persistence::TrackBookmark],
    pub(super) muted_mask: u64,
    pub(super) solo_mask: u64,
    pub(super) gfx: Option<&'g mut PixelTarget<'g>>,
}

struct KittyPianoRollArgs<'a> {
    grid: Rect,
    notes: &'a MidiTimeline,
    start: f64,
    end: f64,
    window: f64,
    compact: bool,
    audible: Option<f64>,
}

pub(super) fn render(
    state: &mut TimelineState,
    frame: &mut Frame<'_>,
    area: Rect,
    params: MidiRenderParams<'_, '_>,
) {
    let MidiRenderParams {
        notes,
        audible,
        flags,
        show_header,
        bookmarks,
        muted_mask,
        solo_mask,
        gfx,
    } = params;
    if area.height == 0 || area.width == 0 {
        return;
    }
    let window = state.window_seconds();
    if state.follow
        && let Some(now) = audible.filter(|seconds| seconds.is_finite())
    {
        state.start_seconds = (now - window / 2.0).max(0.0);
    }
    let start = if state.start_seconds.is_finite() {
        state.start_seconds.max(0.0)
    } else {
        0.0
    };
    let end = start + window;
    let compact = state.compact_pitch && !flags.ascii;
    let now_secs = audible.unwrap_or(start);
    let mut top = 0u16;
    if show_header {
        let channel = state.channel.map_or_else(
            || "All ch".to_owned(),
            |c| {
                if c == 9 {
                    "Ch10 drums".to_owned()
                } else {
                    format!("Ch{:02}", c + 1)
                }
            },
        );
        let status = if state.follow { "FOLLOW" } else { "BROWSE" };
        let density_tag = if compact { " 2x" } else { "" };
        let bpm = notes.tempo_at(now_secs);
        let (num, den) = notes.time_sig_at(now_secs);
        let poly = notes.active_polyphony_at(now_secs);
        let mode_str = notes
            .midi_mode()
            .map(|m| format!(" {}", m.label()))
            .unwrap_or_default();
        line(
            frame,
            area,
            0,
            0,
            &format!(
                "{channel} {status} {window:.0}s{density_tag} {bpm:.0}BPM {num}/{den}{mode_str} P{poly:02} {}",
                audible.map_or("--:--".to_owned(), format_seconds_mmss)
            ),
            TEXT,
            flags.ascii,
        );
        top = 1;
    }
    if let Some(lyric) = notes.lyric_at(now_secs)
        && area.height > top + 6
    {
        let mark = if flags.ascii { "~" } else { "♪" };
        let safe = crate::ui::text::safe_text(lyric);
        let raw_line = format!("{mark} {safe}");
        let clipped =
            crate::ui::text::clip_ellipsis(&raw_line, usize::from(area.width), flags.ascii);
        line(frame, area, 0, top, &clipped, INFO, flags.ascii);
        top += 1;
    }
    if notes.diagnostics().truncated && area.height > top {
        line(
            frame,
            area,
            0,
            top,
            "! PARTIAL timeline: note limit reached",
            WARNING,
            flags.ascii,
        );
        top += 1;
    }
    if notes.notes().is_empty() {
        line(frame, area, 0, top, "No MIDI notes", MUTED, flags.ascii);
        return;
    }
    if area.height <= top {
        return;
    }
    let ruler = Rect {
        y: area.y + top,
        height: 1,
        ..area
    };
    let grid_top = top + 1;
    let show_legend = notes.channel_used_mask() != 0 && area.height >= grid_top + 6;
    let footer_rows = 1 + u16::from(show_legend);
    let rows = area
        .height
        .saturating_sub(grid_top + footer_rows)
        .clamp(1, 128);
    let width = area.width.saturating_sub(LABEL);
    if width == 0 || rows == 0 {
        return;
    }
    let grid = Rect {
        x: area.x + LABEL,
        y: area.y + grid_top,
        width,
        height: rows,
    };
    let mut drew_bars = false;
    let mut last_bar_label_end = 0u16;
    for bar in notes.bars_in(start, end) {
        drew_bars = true;
        let x =
            ((bar.seconds - start) / window * f64::from(width.saturating_sub(1))).round() as u16;
        if x >= width {
            continue;
        }
        if bar.is_bar {
            let lbl = format!("B{}", bar.bar);
            if x >= last_bar_label_end
                && usize::from(LABEL + x) + lbl.len() <= usize::from(area.width)
            {
                line(frame, ruler, LABEL + x, 0, &lbl, MUTED, flags.ascii);
                last_bar_label_end = x + lbl.len() as u16 + 1;
            }
            let sym = if flags.ascii { "|" } else { "│" };
            for y in 0..rows {
                line(frame, grid, x, y, sym, MUTED, flags.ascii);
            }
        } else {
            for y in 0..rows {
                line(
                    frame,
                    grid,
                    x,
                    y,
                    if flags.ascii { "." } else { "·" },
                    super::DIVIDER,
                    flags.ascii,
                );
            }
        }
    }
    if !drew_bars {
        for tick in 0..=4_u16 {
            let x = (u32::from(tick) * u32::from(width.saturating_sub(1)) / 4) as u16;
            let label = format_seconds_mmss(start + window * f64::from(tick) / 4.0);
            if usize::from(LABEL + x) + 1 + label.len() <= usize::from(area.width) {
                line(frame, ruler, LABEL + x + 1, 0, &label, MUTED, flags.ascii);
            }
            for y in 0..rows {
                line(
                    frame,
                    grid,
                    x,
                    y,
                    if flags.ascii { "|" } else { ":" },
                    MUTED,
                    flags.ascii,
                );
            }
        }
    }
    let bm_pin = if flags.ascii { "*" } else { "◆" };
    for bm in bookmarks {
        if let Some(secs) = bm.seconds
            && secs >= start
            && secs <= end
        {
            let bx = ((secs - start) / window * f64::from(width.saturating_sub(1))).round() as u16;
            line(frame, ruler, LABEL + bx, 0, bm_pin, WARNING, flags.ascii);
        }
    }
    for y in 0..rows {
        let pitch = i32::from(state.top_pitch) - i32::from(y) * if compact { 2 } else { 1 };
        if !(0..=127).contains(&pitch) {
            continue;
        }
        let name = PITCHES[pitch as usize % 12];
        let label_color = if pitch % 12 == 0 { TEXT } else { MUTED };
        line(
            frame,
            area,
            0,
            grid_top + y,
            &format!("{name}{}", pitch / 12 - 1),
            label_color,
            flags.ascii,
        );
    }
    if !flags.ascii
        && let Some(target) = gfx
        && render_kitty_piano_roll(
            state,
            KittyPianoRollArgs {
                grid,
                notes,
                start,
                end,
                window,
                compact,
                audible,
            },
            target,
        )
    {
        if show_legend && area.height > grid_top + rows {
            render_channel_legend(
                frame,
                area,
                grid_top + rows,
                notes,
                now_secs,
                state.channel,
                muted_mask,
                solo_mask,
                flags.ascii,
            );
        }
        let hint_y = grid_top + rows + u16::from(show_legend);
        if area.height > hint_y {
            line(
                frame,
                area,
                0,
                hint_y,
                "c/C/0 ch  M/S/U mute/solo  H 2x pitch  Z/X zoom  ^ playhead",
                MUTED,
                flags.ascii,
            );
        }
        return;
    }
    if compact {
        let mut canvas = HalfBlockCanvas::new(width, rows);
        let pixel_rows = i32::from(rows) * 2;
        for note in notes.viewport(start, end) {
            if state.channel.is_some_and(|channel| note.channel != channel) {
                continue;
            }
            let py = i32::from(state.top_pitch) - i32::from(note.pitch);
            if py < 0 || py >= pixel_rows {
                continue;
            }
            let left = ((note.start_seconds.max(start) - start) / window * f64::from(width)).floor()
                as u16;
            let right = ((note.end_seconds.max(note.start_seconds).min(end) - start) / window
                * f64::from(width))
            .ceil() as u16;
            let right = right.max(left + 1).min(width);
            let active =
                audible.is_some_and(|now| note.start_seconds <= now && now < note.end_seconds);
            let spark = audible
                .filter(|_| active && !flags.ascii)
                .map_or(0.0, |now| {
                    (1.0 - (now - note.start_seconds) / 0.14).clamp(0.0, 1.0) as f32
                });
            let note_color = if active {
                if spark > 0.01 {
                    super::super::animations::lerp_color(PLAYING, TEXT, spark)
                } else {
                    PLAYING
                }
            } else if note.channel == 9 {
                WARNING
            } else if note.channel % 2 == 1 {
                INFO
            } else {
                TEXT
            };
            for x in left..right {
                canvas.set(usize::from(x), py as usize, note_color);
            }
        }
        canvas.blit(frame.buffer_mut(), grid, false);
    } else {
        for note in notes.viewport(start, end) {
            if state.channel.is_some_and(|channel| note.channel != channel) {
                continue;
            }
            let y = i32::from(state.top_pitch) - i32::from(note.pitch);
            if y < 0 || y >= i32::from(rows) {
                continue;
            }
            let left = ((note.start_seconds.max(start) - start) / window * f64::from(width)).floor()
                as u16;
            let right = ((note.end_seconds.max(note.start_seconds).min(end) - start) / window
                * f64::from(width))
            .ceil() as u16;
            let right = right.max(left + 1).min(width);
            let active =
                audible.is_some_and(|now| note.start_seconds <= now && now < note.end_seconds);
            let spark = audible
                .filter(|_| active && !flags.ascii)
                .map_or(0.0, |now| {
                    (1.0 - (now - note.start_seconds) / 0.14).clamp(0.0, 1.0) as f32
                });
            let note_color = if active {
                if spark > 0.01 {
                    super::super::animations::lerp_color(PLAYING, TEXT, spark)
                } else {
                    PLAYING
                }
            } else {
                TEXT
            };
            let mark = match note.channel {
                0..=8 => char::from(b'1' + note.channel),
                9..=15 => char::from(b'A' + note.channel - 9),
                _ => '?',
            };
            for x in left..right {
                let at = (grid.x + x, grid.y + y as u16);
                if let Some(cell) = frame.buffer_mut().cell_mut(at) {
                    let symbol = if x == left {
                        mark
                    } else if cell.symbol() != " " && cell.symbol() != ":" && cell.symbol() != "|" {
                        '*'
                    } else {
                        '='
                    };
                    let mut bytes = [0; 4];
                    cell.set_symbol(symbol.encode_utf8(&mut bytes))
                        .set_fg(super::ink(note_color, flags.ascii));
                }
            }
        }
    }
    if let Some(now) = audible.filter(|now| *now >= start && *now < end) {
        let x = ((now - start) / window * f64::from(width)).floor() as u16;
        for y in 0..rows {
            let at = (grid.x + x, grid.y + y);
            if let Some(cell) = frame.buffer_mut().cell_mut(at) {
                let mark = if cell.symbol() == " " || cell.symbol() == ":" || cell.symbol() == "|" {
                    '|'
                } else {
                    '*'
                };
                let mut bytes = [0; 4];
                cell.set_symbol(mark.encode_utf8(&mut bytes))
                    .set_fg(super::ink(FOCUS, flags.ascii));
            }
        }
        line(frame, ruler, LABEL + x, 0, "^", FOCUS, flags.ascii);
    }
    if show_legend && area.height > grid_top + rows {
        render_channel_legend(
            frame,
            area,
            grid_top + rows,
            notes,
            now_secs,
            state.channel,
            muted_mask,
            solo_mask,
            flags.ascii,
        );
    }
    let hint_y = grid_top + rows + u16::from(show_legend);
    if area.height > hint_y {
        line(
            frame,
            area,
            0,
            hint_y,
            "c/C/0 ch  M/S/U mute/solo  H 2x pitch  Z/X zoom  ^ playhead",
            MUTED,
            flags.ascii,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn render_channel_legend(
    frame: &mut Frame<'_>,
    area: Rect,
    y: u16,
    notes: &MidiTimeline,
    now_secs: f64,
    selected: Option<u8>,
    muted_mask: u64,
    solo_mask: u64,
    ascii: bool,
) {
    let mut active_vels = [0_u8; 16];
    for note in notes.viewport((now_secs - 0.05).max(0.0), now_secs + 0.05) {
        if note.start_seconds <= now_secs && now_secs < note.end_seconds {
            let idx = usize::from(note.channel & 0x0F);
            active_vels[idx] = active_vels[idx].max(note.velocity);
        }
    }
    let mask = notes.channel_used_mask();
    let mut x = 0u16;
    for ch in 0..16_u8 {
        if (mask & (1_u16 << ch)) == 0 {
            continue;
        }
        let is_solo = (solo_mask & (1_u64 << ch)) != 0;
        let is_muted = ((muted_mask & (1_u64 << ch)) != 0) || (solo_mask != 0 && !is_solo);
        let vel = active_vels[usize::from(ch)];
        let dot = if is_muted {
            'M'
        } else if vel > 80 {
            if ascii { '#' } else { '█' }
        } else if vel > 0 {
            if ascii { '=' } else { '▄' }
        } else if ascii {
            '.'
        } else {
            '·'
        };
        let inst = if ch == 9 {
            "Drums"
        } else {
            notes
                .channel_program_at(ch, now_secs)
                .map_or("Piano", |(p, _, _)| {
                    crate::audio::midi::score::midi::gm_program_name(p)
                })
        };
        let tag = if is_solo {
            "[S]"
        } else if is_muted {
            "[M]"
        } else {
            ""
        };
        let cc_tag = if selected == Some(ch) {
            let v = notes
                .channel_cc_at(ch, 7, now_secs)
                .map(|val| format!(" V{val}"))
                .unwrap_or_default();
            let p = notes
                .channel_cc_at(ch, 10, now_secs)
                .map(|val| format!(" P{val}"))
                .unwrap_or_default();
            format!("{v}{p}")
        } else {
            String::new()
        };
        let entry = format!("{:02}{dot}{tag}:{inst}{cc_tag}  ", ch + 1);
        let ew = u16::try_from(entry.len()).unwrap_or(u16::MAX);
        if x + 6 > area.width {
            break;
        }
        let color = if selected == Some(ch) {
            FOCUS
        } else if is_muted {
            MUTED
        } else if vel > 0 {
            PLAYING
        } else if ch == 9 {
            WARNING
        } else if ch % 2 == 1 {
            INFO
        } else {
            TEXT
        };
        let clipped = crate::ui::text::clip_ellipsis(
            &entry,
            usize::from(area.width.saturating_sub(x)),
            ascii,
        );
        line(frame, area, x, y, &clipped, color, ascii);
        x += ew;
    }
}

fn render_kitty_piano_roll(
    state: &TimelineState,
    args: KittyPianoRollArgs<'_>,
    target: &mut PixelTarget<'_>,
) -> bool {
    let KittyPianoRollArgs {
        grid,
        notes,
        start,
        end,
        window,
        compact,
        audible,
    } = args;
    let Some((pw, ph)) = target.plot_pixel_dims(grid) else {
        return false;
    };
    if pw < 16 || ph < 12 {
        return false;
    }

    let semitones = i32::from(grid.height) * if compact { 2 } else { 1 };
    let mut hasher = DefaultHasher::new();
    "midi_roll".hash(&mut hasher);
    (state.top_pitch, state.channel, compact, semitones).hash(&mut hasher);
    start.to_bits().hash(&mut hasher);
    window.to_bits().hash(&mut hasher);
    audible.map(f64::to_bits).hash(&mut hasher);
    (target.theme as u8).hash(&mut hasher);
    target.transparent_bg.hash(&mut hasher);
    (grid.x, grid.y, grid.width, grid.height, pw, ph).hash(&mut hasher);
    let mut note_count = 0usize;
    for note in notes.viewport(start, end) {
        if state.channel.is_some_and(|ch| note.channel != ch) {
            continue;
        }
        note_count += 1;
    }
    note_count.hash(&mut hasher);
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

            let row_h = ph as f32 / semitones.max(1) as f32;
            let sharp_bg = Rgba::with_alpha(tc.raised, 120);
            let c_line = Rgba::with_alpha(tc.divider, 75);
            for s in 0..semitones {
                let pitch = i32::from(state.top_pitch) - s;
                if !(0..=127).contains(&pitch) {
                    continue;
                }
                let y0 = (s as f32 * row_h).round() as i32;
                let y1 = (((s + 1) as f32 * row_h).round() as i32).max(y0 + 1);
                let semi = pitch.rem_euclid(12);
                if matches!(semi, 1 | 3 | 6 | 8 | 10) {
                    cache.1.fill_rect(0, y0, pw as i32, y1, sharp_bg);
                }
                if semi == 0 {
                    cache.1.draw_hline(0, pw as i32 - 1, y1 - 1, c_line);
                }
            }

            let tick_col = Rgba::with_alpha(tc.divider, 85);
            for tick in 0..=4_u32 {
                let x = ((tick * (pw.saturating_sub(1))) / 4) as i32;
                cache.1.draw_vline(x, 0, ph as i32 - 1, tick_col);
            }

            let pw_f = f64::from(pw);
            for note in notes.viewport(start, end) {
                if state.channel.is_some_and(|ch| note.channel != ch) {
                    continue;
                }
                let py = i32::from(state.top_pitch) - i32::from(note.pitch);
                if py < 0 || py >= semitones {
                    continue;
                }
                let y0 = (py as f32 * row_h).round() as i32;
                let y1 = (((py + 1) as f32 * row_h).round() as i32
                    - if row_h >= 4.0 { 1 } else { 0 })
                .max(y0 + 1);
                let x0 = (((note.start_seconds.max(start) - start) / window) * pw_f).floor() as i32;
                let x1 = (((note.end_seconds.max(note.start_seconds).min(end) - start) / window)
                    * pw_f)
                    .ceil() as i32;
                let x1 = x1.max(x0 + 2).min(pw as i32);
                let active =
                    audible.is_some_and(|now| note.start_seconds <= now && now < note.end_seconds);
                let col = if active {
                    tc.playing
                } else if note.channel == 9 {
                    tc.warning
                } else if note.channel % 2 == 1 {
                    tc.info
                } else {
                    tc.text
                };
                cache.1.fill_rect(x0, y0, x1, y1, Rgba::rgb(col));
                cache.1.draw_vline(x0, y0, y1 - 1, Rgba::rgb(tc.focus));
            }

            if let Some(now) = audible.filter(|now| *now >= start && *now < end) {
                let x = (((now - start) / window) * pw_f).floor() as i32;
                cache.1.draw_vline(x, 0, ph as i32 - 1, Rgba::rgb(tc.focus));
            }
            cache.0 = content_hash;
            cache.1.commit_shared()
        } else {
            cache.1.share_unchanged()
        }
    });

    target.frame_gfx.push(GraphicPlacement {
        slot: GraphicSlot::MainPlot,
        area: grid,
        content_hash,
        width: pw,
        height: ph,
        opaque: !target.transparent_bg,
        rgba,
    });
    true
}
