use std::{
    cell::RefCell,
    collections::hash_map::DefaultHasher,
    fmt::Write as _,
    hash::{Hash, Hasher},
};

use super::super::{
    display_width,
    halfblock::HalfBlockCanvas,
    kitty::{GraphicPlacement, GraphicSlot, PixelTarget},
    palette::theme_colors,
    pixel_canvas::{PixelCanvas, Rgba},
    text::format_seconds_mmss,
};
use super::{
    DIVIDER, FOCUS, INFO, MUTED, PITCHES, PLAYING, TEXT, TimelineState, TimelineStyle, WARNING,
    line,
};
use crate::audio::midi::score::midi::MidiTimeline;
use ratatui::{Frame, layout::Rect};

const LABEL: u16 = 5;
const SIDEBAR_MIN_AREA_W: u16 = 110;
const SIDEBAR_VEL_W: u16 = 5;
const SIDEBAR_PAN_W: u16 = 5;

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
    muted_mask: u64,
    solo_mask: u64,
}

#[inline]
const fn is_midi_ch_muted(ch: u8, muted_mask: u64, solo_mask: u64) -> bool {
    let bit = 1_u64 << (ch & 0x0F);
    if solo_mask != 0 {
        (solo_mask & bit) == 0
    } else {
        (muted_mask & bit) != 0
    }
}

#[inline]
const fn is_midi_ch_soloed(ch: u8, solo_mask: u64) -> bool {
    (solo_mask & (1_u64 << (ch & 0x0F))) != 0
}

#[inline]
fn blend_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let mix = |ca: u8, cb: u8| -> u8 {
        (f32::from(ca) + (f32::from(cb) - f32::from(ca)) * t)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    [mix(a[0], b[0]), mix(a[1], b[1]), mix(a[2], b[2])]
}

/// Computes an initial `top_pitch` that centers a track's melodic range inside `semitones`,
/// or anchors 2 semitones above the highest note when the span exceeds the viewport height.
pub(super) fn auto_top_pitch(pitch_range: Option<(u8, u8)>, semitones: i32) -> u8 {
    let Some((lo, hi)) = pitch_range else {
        return 72;
    };
    let semitones = semitones.max(1);
    let lo_i = i32::from(lo);
    let hi_i = i32::from(hi);
    let span = hi_i - lo_i + 1;
    let target = if span <= semitones {
        hi_i + (semitones - span) / 2
    } else {
        hi_i + 2
    };
    target.clamp(0, 127) as u8
}

/// Computes the right-side MIDI channel sidebar width (`0` when narrow/compact or unused).
pub(super) fn sidebar_width(
    area_width: u16,
    area_height: u16,
    used_channels: usize,
    density: crate::persistence::UiDensity,
) -> u16 {
    if used_channels == 0
        || density == crate::persistence::UiDensity::Compact
        || area_width < SIDEBAR_MIN_AREA_W
        || area_height < 10
    {
        return 0;
    }
    ((u32::from(area_width) * 24) / 100).clamp(28, 44) as u16
}

struct LiveActivity {
    vels: [u8; 16],
    top_note: [Option<u8>; 16],
    sounding_pitches: [bool; 128],
}

fn collect_live_activity(
    notes: &MidiTimeline,
    now_secs: f64,
    selected_ch: Option<u8>,
    muted_mask: u64,
    solo_mask: u64,
) -> LiveActivity {
    let mut out = LiveActivity {
        vels: [0; 16],
        top_note: [None; 16],
        sounding_pitches: [false; 128],
    };
    for note in notes.viewport((now_secs - 0.05).max(0.0), now_secs + 0.05) {
        if note.start_seconds <= now_secs && now_secs < note.end_seconds {
            let ch = note.channel & 0x0F;
            let idx = usize::from(ch);
            out.vels[idx] = out.vels[idx].max(note.velocity);
            out.top_note[idx] = Some(match out.top_note[idx] {
                Some(prev) => prev.max(note.pitch),
                None => note.pitch,
            });
            if !is_midi_ch_muted(ch, muted_mask, solo_mask)
                && selected_ch.is_none_or(|sel| sel == ch)
                && usize::from(note.pitch) < 128
            {
                out.sounding_pitches[usize::from(note.pitch)] = true;
            }
        }
    }
    out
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
    if area.height <= top + 1 {
        return;
    }

    let used_mask = notes.channel_used_mask();
    let used_count = used_mask.count_ones() as usize;
    let pane_w = sidebar_width(
        area.width,
        area.height.saturating_sub(top),
        used_count,
        flags.density,
    );
    let roll_total_w = area.width.saturating_sub(pane_w);
    let show_bottom_legend = pane_w == 0 && used_mask != 0 && area.height >= top + 7;
    // Bottom legend gets a 1-row `─` separator above it so the pitch gutter never collides with chips.
    let footer_rows = if show_bottom_legend { 2u16 } else { 0u16 };
    let ruler = Rect {
        x: area.x,
        y: area.y + top,
        width: roll_total_w,
        height: 1,
    };
    let grid_top = top + 1;
    let rows = area
        .height
        .saturating_sub(grid_top + footer_rows)
        .clamp(1, 128);
    let width = roll_total_w.saturating_sub(LABEL);
    if width == 0 || rows == 0 {
        return;
    }

    let semitones = i32::from(rows) * if compact { 2 } else { 1 };
    if !state.pitch_manual {
        state.top_pitch = auto_top_pitch(notes.pitch_range(), semitones);
    }

    let grid = Rect {
        x: area.x + LABEL,
        y: area.y + grid_top,
        width,
        height: rows,
    };

    let activity = collect_live_activity(notes, now_secs, state.channel, muted_mask, solo_mask);

    // Draw musical bar labels on the top ruler (shared by Kitty and fallback modes).
    let mut drew_bars = false;
    let mut last_bar_label_end = 0u16;
    let mut lbl_buf = String::with_capacity(8);
    for bar in notes.bars_in(start, end) {
        drew_bars = true;
        if !bar.is_bar {
            continue;
        }
        let x =
            ((bar.seconds - start) / window * f64::from(width.saturating_sub(1))).round() as u16;
        if x >= width {
            continue;
        }
        lbl_buf.clear();
        let _ = write!(lbl_buf, "B{}", bar.bar);
        if x >= last_bar_label_end
            && usize::from(LABEL + x) + lbl_buf.len() <= usize::from(roll_total_w)
        {
            line(frame, ruler, LABEL + x, 0, &lbl_buf, MUTED, flags.ascii);
            last_bar_label_end = x + lbl_buf.len() as u16 + 1;
        }
    }
    if !drew_bars {
        for tick in 0..=4_u16 {
            let x = (u32::from(tick) * u32::from(width.saturating_sub(1)) / 4) as u16;
            let label = format_seconds_mmss(start + window * f64::from(tick) / 4.0);
            if usize::from(LABEL + x) + 1 + label.len() <= usize::from(roll_total_w) {
                line(frame, ruler, LABEL + x + 1, 0, &label, MUTED, flags.ascii);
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
    if let Some(now) = audible.filter(|now| *now >= start && *now < end) {
        let px = ((now - start) / window * f64::from(width.saturating_sub(1))).floor() as u16;
        let head_cap = if flags.ascii { "v" } else { "▾" };
        line(frame, ruler, LABEL + px, 0, head_cap, FOCUS, flags.ascii);
    }

    // Left piano-key pitch gutter with live sounding-key highlight and subtle black-key tone.
    let v_sep = if flags.ascii { "|" } else { "│" };
    let mut pitch_buf = String::with_capacity(6);
    for y in 0..rows {
        let pitch = i32::from(state.top_pitch) - i32::from(y) * if compact { 2 } else { 1 };
        let sounding = if compact {
            (0..=1).any(|d| {
                let p = pitch - d;
                (0..=127).contains(&p) && activity.sounding_pitches[p as usize]
            })
        } else {
            (0..=127).contains(&pitch) && activity.sounding_pitches[pitch as usize]
        };
        if (0..=127).contains(&pitch) {
            let semi = pitch.rem_euclid(12);
            let name = PITCHES[semi as usize];
            let is_sharp = matches!(semi, 1 | 3 | 6 | 8 | 10);
            let label_color = if sounding {
                PLAYING
            } else if semi == 0 {
                TEXT
            } else if is_sharp {
                DIVIDER
            } else {
                MUTED
            };
            pitch_buf.clear();
            let _ = write!(pitch_buf, "{name}{}", pitch / 12 - 1);
            line(
                frame,
                area,
                0,
                grid_top + y,
                &pitch_buf,
                label_color,
                flags.ascii,
            );
        }
        line(
            frame,
            area,
            LABEL - 1,
            grid_top + y,
            v_sep,
            DIVIDER,
            flags.ascii,
        );
    }

    let kitty_ok = !flags.ascii
        && gfx.is_some_and(|target| {
            render_kitty_piano_roll(
                state,
                KittyPianoRollArgs {
                    grid,
                    notes,
                    start,
                    end,
                    window,
                    compact,
                    audible,
                    muted_mask,
                    solo_mask,
                },
                target,
            )
        });

    if !kitty_ok {
        // Text/halfblock fallback: draw bar/beat rules into the grid buffer before notes.
        if drew_bars {
            for bar in notes.bars_in(start, end) {
                let x = ((bar.seconds - start) / window * f64::from(width.saturating_sub(1)))
                    .round() as u16;
                if x >= width {
                    continue;
                }
                if bar.is_bar {
                    let sym = if flags.ascii { "|" } else { "│" };
                    for y in 0..rows {
                        line(frame, grid, x, y, sym, MUTED, flags.ascii);
                    }
                } else if window <= 16.0 {
                    let sym = if flags.ascii { "." } else { "·" };
                    for y in 0..rows {
                        line(frame, grid, x, y, sym, DIVIDER, flags.ascii);
                    }
                }
            }
        } else {
            for tick in 0..=4_u16 {
                let x = (u32::from(tick) * u32::from(width.saturating_sub(1)) / 4) as u16;
                let sym = if flags.ascii { "|" } else { ":" };
                for y in 0..rows {
                    line(frame, grid, x, y, sym, MUTED, flags.ascii);
                }
            }
        }

        if compact {
            thread_local! {
                static ROLL_CANVAS: RefCell<HalfBlockCanvas> =
                    RefCell::new(HalfBlockCanvas::default());
            }
            ROLL_CANVAS.with(|cell| {
                let mut canvas = cell.borrow_mut();
                canvas.clear_resize(width, rows);
                let pixel_rows = i32::from(rows) * 2;
                for note in notes.viewport(start, end) {
                    if state.channel.is_some_and(|channel| note.channel != channel) {
                        continue;
                    }
                    let py = i32::from(state.top_pitch) - i32::from(note.pitch);
                    if py < 0 || py >= pixel_rows {
                        continue;
                    }
                    let left = ((note.start_seconds.max(start) - start) / window
                        * f64::from(width))
                    .floor() as u16;
                    let right = ((note.end_seconds.max(note.start_seconds).min(end) - start)
                        / window
                        * f64::from(width))
                    .ceil() as u16;
                    let right = right.max(left + 1).min(width);
                    let muted = is_midi_ch_muted(note.channel, muted_mask, solo_mask);
                    let active = !muted
                        && audible
                            .is_some_and(|now| note.start_seconds <= now && now < note.end_seconds);
                    let spark = audible
                        .filter(|_| active && !flags.ascii && !flags.reduced_motion)
                        .map_or(0.0, |now| {
                            (1.0 - (now - note.start_seconds) / 0.14).clamp(0.0, 1.0) as f32
                        });
                    let note_color = if muted {
                        DIVIDER
                    } else if active {
                        if spark > 0.01 {
                            super::super::animations::lerp_color(PLAYING, TEXT, spark)
                        } else {
                            PLAYING
                        }
                    } else if state.channel == Some(note.channel) {
                        FOCUS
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
            });
        } else {
            for note in notes.viewport(start, end) {
                if state.channel.is_some_and(|channel| note.channel != channel) {
                    continue;
                }
                let y = i32::from(state.top_pitch) - i32::from(note.pitch);
                if y < 0 || y >= i32::from(rows) {
                    continue;
                }
                let left = ((note.start_seconds.max(start) - start) / window * f64::from(width))
                    .floor() as u16;
                let right = ((note.end_seconds.max(note.start_seconds).min(end) - start) / window
                    * f64::from(width))
                .ceil() as u16;
                let right = right.max(left + 1).min(width);
                let muted = is_midi_ch_muted(note.channel, muted_mask, solo_mask);
                let active = !muted
                    && audible
                        .is_some_and(|now| note.start_seconds <= now && now < note.end_seconds);
                let spark = audible
                    .filter(|_| active && !flags.ascii && !flags.reduced_motion)
                    .map_or(0.0, |now| {
                        (1.0 - (now - note.start_seconds) / 0.14).clamp(0.0, 1.0) as f32
                    });
                let note_color = if muted {
                    DIVIDER
                } else if active {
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
                        } else if cell.symbol() != " "
                            && cell.symbol() != ":"
                            && cell.symbol() != "|"
                        {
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
                    let mark =
                        if cell.symbol() == " " || cell.symbol() == ":" || cell.symbol() == "|" {
                            '|'
                        } else {
                            '*'
                        };
                    let mut bytes = [0; 4];
                    cell.set_symbol(mark.encode_utf8(&mut bytes))
                        .set_fg(super::ink(FOCUS, flags.ascii));
                }
            }
        }
    }

    if pane_w > 0 {
        render_channel_sidebar(
            frame,
            area,
            SidebarParams {
                pane_x: roll_total_w,
                pane_w,
                top_y: top,
                bottom_y: area.height,
                notes,
                now_secs,
                selected: state.channel,
                muted_mask,
                solo_mask,
                ascii: flags.ascii,
            },
            &activity,
        );
    } else if show_bottom_legend {
        let div_y = grid_top + rows;
        let h_rule = if flags.ascii { "-" } else { "─" };
        let join_up = if flags.ascii { "+" } else { "┴" };
        for cx in 0..roll_total_w {
            let sym = if cx == LABEL - 1 { join_up } else { h_rule };
            line(frame, area, cx, div_y, sym, DIVIDER, flags.ascii);
        }
        let legend_y = div_y + 1;
        if area.height > legend_y {
            render_channel_legend(
                frame,
                area,
                legend_y,
                notes,
                now_secs,
                state.channel,
                muted_mask,
                solo_mask,
                flags.ascii,
                &activity,
            );
        }
    }
}

struct SidebarParams<'a> {
    pane_x: u16,
    pane_w: u16,
    top_y: u16,
    bottom_y: u16,
    notes: &'a MidiTimeline,
    now_secs: f64,
    selected: Option<u8>,
    muted_mask: u64,
    solo_mask: u64,
    ascii: bool,
}

fn render_pan_bar(frame: &mut Frame<'_>, area: Rect, x: u16, y: u16, pan: u8, ascii: bool) {
    let pos = ((usize::from(pan) * 4 + 63) / 127).min(4);
    for i in 0..usize::from(SIDEBAR_PAN_W) {
        let (sym, color) = if i == pos {
            (if ascii { "*" } else { "●" }, FOCUS)
        } else {
            (if ascii { "-" } else { "─" }, DIVIDER)
        };
        line(frame, area, x + i as u16, y, sym, color, ascii);
    }
}

fn write_midi_pitch(out: &mut String, pitch: u8) {
    let name = PITCHES[usize::from(pitch % 12)];
    let oct = i16::from(pitch / 12) - 1;
    let _ = write!(out, "{name}{oct}");
}

/// Adaptive right-side MIDI channel mixer on wide terminals (Option B).
fn render_channel_sidebar(
    frame: &mut Frame<'_>,
    area: Rect,
    params: SidebarParams<'_>,
    activity: &LiveActivity,
) {
    let SidebarParams {
        pane_x,
        pane_w,
        top_y,
        bottom_y,
        notes,
        now_secs,
        selected,
        muted_mask,
        solo_mask,
        ascii,
    } = params;
    let inner_x = pane_x + 2;
    let max_right = pane_x.saturating_add(pane_w).min(area.width);
    let inner_w = max_right.saturating_sub(inner_x);
    if inner_w < 12 || bottom_y <= top_y + 3 {
        return;
    }

    let mask = notes.channel_used_mask();
    let total_used = mask.count_ones() as usize;
    let active_count = (0..16_u8)
        .filter(|&ch| {
            (mask & (1_u16 << ch)) != 0
                && !is_midi_ch_muted(ch, muted_mask, solo_mask)
                && activity.vels[usize::from(ch)] > 0
        })
        .count();

    let v_sep = if ascii { "|" } else { "│" };
    let h_rule = if ascii { "-" } else { "─" };
    let join_left = if ascii { "+" } else { "├" };
    let rule_y = top_y + 2;

    for dy in top_y..bottom_y {
        let sym = if dy == rule_y { join_left } else { v_sep };
        line(frame, area, pane_x, dy, sym, DIVIDER, ascii);
    }
    for cx in (pane_x + 1)..max_right {
        line(frame, area, cx, rule_y, h_rule, DIVIDER, ascii);
    }

    let title = format!("CHANNELS ({active_count}/{total_used})");
    line(
        frame,
        area,
        inner_x,
        top_y,
        &crate::ui::text::clip_ellipsis(&title, usize::from(inner_w), ascii),
        TEXT,
        ascii,
    );

    // Column plan: "▸01  C#4  " (10) + VEL(5) + [PAN(5) if wide] + PROG(remaining).
    let note_off = 5u16;
    let vel_off = 10u16;
    let show_pan = inner_w >= 34;
    let pan_off = show_pan.then_some(vel_off + SIDEBAR_VEL_W + 2);
    let prog_off = pan_off.map_or(vel_off + SIDEBAR_VEL_W + 2, |p| p + SIDEBAR_PAN_W + 2);

    line(frame, area, inner_x, top_y + 1, "CH", MUTED, ascii);
    line(
        frame,
        area,
        inner_x + note_off,
        top_y + 1,
        "NOTE",
        MUTED,
        ascii,
    );
    line(
        frame,
        area,
        inner_x + vel_off,
        top_y + 1,
        "VEL",
        MUTED,
        ascii,
    );
    if let Some(po) = pan_off {
        line(frame, area, inner_x + po, top_y + 1, "PAN", MUTED, ascii);
    }
    if inner_w > prog_off + 3 {
        line(
            frame,
            area,
            inner_x + prog_off,
            top_y + 1,
            "PROGRAM",
            MUTED,
            ascii,
        );
    }

    let mut y = rule_y + 1;
    let mut ch_buf = String::with_capacity(8);
    let mut note_buf = String::with_capacity(6);
    for ch in 0..16_u8 {
        if (mask & (1_u16 << ch)) == 0 {
            continue;
        }
        if y >= bottom_y {
            break;
        }
        let is_solo = is_midi_ch_soloed(ch, solo_mask);
        let is_muted = is_midi_ch_muted(ch, muted_mask, solo_mask);
        let is_sel = selected == Some(ch);
        let vel = if is_muted {
            0
        } else {
            activity.vels[usize::from(ch)]
        };
        let lead = if is_solo {
            'S'
        } else if is_muted {
            'M'
        } else if is_sel {
            if ascii { '>' } else { '▸' }
        } else {
            ' '
        };
        let color = if is_sel {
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

        ch_buf.clear();
        let _ = write!(ch_buf, "{lead}{:02}", ch + 1);
        line(frame, area, inner_x, y, &ch_buf, color, ascii);

        note_buf.clear();
        if is_muted {
            note_buf.push_str("MUT");
        } else if let Some(p) = activity.top_note[usize::from(ch)] {
            write_midi_pitch(&mut note_buf, p);
        } else {
            note_buf.push_str("---");
        }
        let note_col = if is_muted || activity.top_note[usize::from(ch)].is_none() {
            DIVIDER
        } else {
            color
        };
        line(
            frame,
            area,
            inner_x + note_off,
            y,
            &note_buf,
            note_col,
            ascii,
        );

        super::super::animations::render_subcell_bar(
            frame.buffer_mut(),
            area.x + inner_x + vel_off,
            area.y + y,
            SIDEBAR_VEL_W,
            f32::from(vel) / 127.0,
            None,
            ascii,
        );

        if let Some(po) = pan_off {
            let pan = notes.channel_cc_at(ch, 10, now_secs).unwrap_or(64);
            render_pan_bar(frame, area, inner_x + po, y, pan, ascii);
        }

        if inner_w > prog_off {
            let rem = usize::from(inner_w.saturating_sub(prog_off));
            let inst = if ch == 9 {
                "Drums"
            } else {
                notes
                    .channel_program_at(ch, now_secs)
                    .map_or("Piano", |(p, _, _)| {
                        crate::audio::midi::score::midi::gm_program_name(p)
                    })
            };
            let clipped = crate::ui::text::clip_ellipsis(inst, rem, ascii);
            line(frame, area, inner_x + prog_off, y, &clipped, color, ascii);
        }
        y += 1;
    }
}

/// Compact single-row channel chip strip used on narrow/compact terminals.
/// Uses `display_width` so chips never shift horizontally when notes fire,
/// eliminates the `01M[M]:` double-tag, and discloses hidden overflow as `+N`.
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
    activity: &LiveActivity,
) {
    let mask = notes.channel_used_mask();
    let total_used = mask.count_ones() as usize;
    let mut x = 1u16;
    let mut shown = 0usize;
    let mut chip = String::with_capacity(32);
    for ch in 0..16_u8 {
        if (mask & (1_u16 << ch)) == 0 {
            continue;
        }
        let is_solo = is_midi_ch_soloed(ch, solo_mask);
        let is_muted = is_midi_ch_muted(ch, muted_mask, solo_mask);
        let vel = if is_muted {
            0
        } else {
            activity.vels[usize::from(ch)]
        };
        let indicator = if is_muted {
            'M'
        } else if is_solo {
            'S'
        } else if vel > 0 {
            if ascii { '*' } else { '●' }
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
        chip.clear();
        let _ = write!(chip, "{:02} {indicator} {inst}", ch + 1);
        if selected == Some(ch) {
            if let Some(v) = notes.channel_cc_at(ch, 7, now_secs) {
                let _ = write!(chip, " V{v}");
            }
            if let Some(p) = notes.channel_cc_at(ch, 10, now_secs) {
                let _ = write!(chip, " P{p}");
            }
        }
        let chip_w = u16::try_from(display_width(&chip)).unwrap_or(u16::MAX);
        let remaining_after = total_used.saturating_sub(shown + 1);
        let reserve = if remaining_after > 0 { 5u16 } else { 0u16 };
        if x + 8 + reserve > area.width {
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
        let avail = usize::from(area.width.saturating_sub(x + reserve));
        let clipped = crate::ui::text::clip_ellipsis(&chip, avail, ascii);
        let drawn_w = u16::try_from(display_width(&clipped)).unwrap_or(chip_w);
        line(frame, area, x, y, &clipped, color, ascii);
        x = x.saturating_add(drawn_w).saturating_add(3);
        shown += 1;
    }
    if shown < total_used {
        let hidden = total_used - shown;
        chip.clear();
        let _ = write!(chip, "+{hidden}");
        let more_w = u16::try_from(display_width(&chip)).unwrap_or(0);
        if x + more_w <= area.width {
            line(frame, area, x, y, &chip, MUTED, ascii);
        }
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
        muted_mask,
        solo_mask,
    } = args;
    let Some((pw, ph)) = target.plot_pixel_dims(grid) else {
        return false;
    };
    if pw < 16 || ph < 12 {
        return false;
    }

    let semitones = i32::from(grid.height) * if compact { 2 } else { 1 };
    let mut hasher = DefaultHasher::new();
    "midi_roll_v2".hash(&mut hasher);
    (
        state.top_pitch,
        state.channel,
        compact,
        semitones,
        muted_mask,
        solo_mask,
    )
        .hash(&mut hasher);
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
            let sharp_bg = Rgba::with_alpha(tc.raised, 105);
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

            // Align vertical gridlines to actual musical bars/beats from `notes.bars_in`.
            let pw_f = f64::from(pw);
            let bar_col = Rgba::with_alpha(tc.divider, 115);
            let beat_col = Rgba::with_alpha(tc.divider, 38);
            let mut drew_bars = false;
            for bar in notes.bars_in(start, end) {
                drew_bars = true;
                let x = (((bar.seconds - start) / window) * pw_f).round() as i32;
                if x < 0 || x >= pw as i32 {
                    continue;
                }
                if bar.is_bar {
                    cache.1.draw_vline(x, 0, ph as i32 - 1, bar_col);
                } else if window <= 16.0 {
                    cache.1.draw_vline(x, 0, ph as i32 - 1, beat_col);
                }
            }
            if !drew_bars {
                for tick in 0..=4_u32 {
                    let x = ((tick * (pw.saturating_sub(1))) / 4) as i32;
                    cache.1.draw_vline(x, 0, ph as i32 - 1, bar_col);
                }
            }

            let muted_fill = blend_rgb(tc.surface, tc.divider, 0.55);
            let muted_edge = blend_rgb(tc.surface, tc.divider, 0.72);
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

                let muted = is_midi_ch_muted(note.channel, muted_mask, solo_mask);
                let active = !muted
                    && audible
                        .is_some_and(|now| note.start_seconds <= now && now < note.end_seconds);
                let vel_norm = f32::from(note.velocity.max(1)) / 127.0;
                let (fill_rgb, edge_rgb) = if muted {
                    (muted_fill, muted_edge)
                } else if active {
                    let c = blend_rgb(tc.surface, tc.playing, 0.70 + 0.30 * vel_norm);
                    let e = blend_rgb(c, tc.text, 0.40);
                    (c, e)
                } else {
                    let base = if state.channel == Some(note.channel) {
                        tc.focus
                    } else if note.channel == 9 {
                        tc.warning
                    } else if note.channel % 2 == 1 {
                        tc.info
                    } else {
                        blend_rgb(tc.surface, tc.text, 0.82)
                    };
                    let c = blend_rgb(tc.surface, base, 0.50 + 0.46 * vel_norm);
                    let e = blend_rgb(c, tc.text, 0.28);
                    (c, e)
                };
                cache.1.fill_rect(x0, y0, x1, y1, Rgba::rgb(fill_rgb));
                cache.1.draw_vline(x0, y0, y1 - 1, Rgba::rgb(edge_rgb));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_top_pitch_centers_narrow_range_and_preserves_high_headroom() {
        // Narrow 12-semitone melody (C4..B4 = 60..71) in a 36-semitone viewport: centered.
        assert_eq!(auto_top_pitch(Some((60, 71)), 36), 83);
        // Wide 60-semitone song (36..95) in a 36-semitone viewport: 2 semitones headroom above 95.
        assert_eq!(auto_top_pitch(Some((36, 95)), 36), 97);
        // Near MIDI ceiling (127): clamps cleanly.
        assert_eq!(auto_top_pitch(Some((90, 126)), 24), 127);
        // Empty track falls back to C5 (72).
        assert_eq!(auto_top_pitch(None, 36), 72);
    }

    #[test]
    fn sidebar_width_activates_on_wide_screens_and_leaves_roll_dominant() {
        assert_eq!(
            sidebar_width(90, 40, 8, crate::persistence::UiDensity::Normal),
            0
        );
        assert_eq!(
            sidebar_width(160, 40, 8, crate::persistence::UiDensity::Compact),
            0
        );
        let w160 = sidebar_width(160, 40, 8, crate::persistence::UiDensity::Normal);
        assert!((28..=44).contains(&w160));
        assert!(160 - w160 >= 110);
    }
}
