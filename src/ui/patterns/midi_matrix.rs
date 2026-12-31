use modtrak_audio_core::{MidiBackendId, midi::SoundFontInfo};
use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    widgets::{Cell, Row, Table, TableState},
};

use super::{
    DIVIDER, FOCUS, INFO, MUTED, PITCHES, PLAYING, TEXT, TimelineState, TimelineStyle, WARNING,
    ink, line,
};
use crate::audio::midi::score::midi::{MidiTimeline, gm_program_name};
use crate::ui::text::{format_seconds_mmss, safe_text};

pub(super) struct MidiMatrixParams<'a> {
    pub notes: &'a MidiTimeline,
    pub audible: Option<f64>,
    pub flags: TimelineStyle,
    pub muted_mask: u64,
    pub solo_mask: u64,
    pub midi_backend: Option<MidiBackendId>,
    pub soundfont_info: Option<&'a SoundFontInfo>,
}

fn format_note_name(pitch: u8) -> String {
    let name = PITCHES[usize::from(pitch % 12)];
    let oct = i16::from(pitch / 12) - 1;
    format!("{name}{oct}")
}

fn format_vol_cell(vol: Option<u8>, wide_bar: bool, ascii: bool) -> String {
    match (vol, wide_bar) {
        (None, true) => "  --     ".to_owned(),
        (None, false) => " --".to_owned(),
        (Some(v), false) => format!("{v:3}"),
        (Some(v), true) => {
            let filled = ((usize::from(v) * 5 + 63) / 127).min(5);
            let on = if ascii { '#' } else { '█' };
            let off = if ascii { '.' } else { '░' };
            let mut s = String::with_capacity(10);
            for i in 0..5 {
                s.push(if i < filled { on } else { off });
            }
            let _ = std::fmt::Write::write_fmt(&mut s, format_args!(" {v:3}"));
            s
        }
    }
}

fn format_pan(pan: Option<u8>) -> String {
    match pan {
        None => "--".to_owned(),
        Some(64) => "C".to_owned(),
        Some(v) if v < 64 => format!("L{}", 64 - v),
        Some(v) => format!("R{}", v - 64),
    }
}

fn cc_name(cc: u8) -> &'static str {
    match cc {
        1 => "Mod",
        7 => "Vol",
        10 => "Pan",
        11 => "Expr",
        64 => "Sust",
        71 => "Reso",
        74 => "Cut",
        91 => "Rev",
        93 => "Cho",
        _ => "CC",
    }
}

pub(super) fn render(
    state: &mut TimelineState,
    frame: &mut Frame<'_>,
    area: Rect,
    params: MidiMatrixParams<'_>,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    if area.width < 40 || area.height < 4 {
        line(
            frame,
            area,
            0,
            0,
            &format!("Matrix needs 40x4 (have {}x{})", area.width, area.height),
            MUTED,
            params.flags.ascii,
        );
        return;
    }

    let now_secs = params
        .audible
        .unwrap_or_else(|| state.start_seconds.max(0.0))
        .max(0.0);
    let used_mask = params.notes.channel_used_mask();
    let channels: Vec<u8> = (0..16_u8)
        .filter(|&ch| (used_mask & (1_u16 << ch)) != 0 || state.channel == Some(ch))
        .collect();

    if channels.is_empty() {
        line(
            frame,
            area,
            0,
            0,
            "No active MIDI channels",
            MUTED,
            params.flags.ascii,
        );
        return;
    }

    let full_cols = area.width >= 105;
    let wide_vol = area.width >= 120;
    let mid_cols = area.width >= 80 && !full_cols;
    let show_log = area.width >= 80 && area.height >= 20;

    let (table_area, divider_y, log_area) = if show_log {
        let max_tbl =
            (u16::try_from(channels.len()).unwrap_or(16) + 2).min(area.height.saturating_sub(6));
        let tbl = Rect {
            height: max_tbl,
            ..area
        };
        let div_y = area.y + max_tbl;
        let log_y = div_y + 1;
        let log = Rect {
            x: area.x,
            y: log_y,
            width: area.width,
            height: area.bottom().saturating_sub(log_y),
        };
        (tbl, Some(div_y), Some(log))
    } else {
        (area, None, None)
    };

    let sf_active = params.midi_backend == Some(MidiBackendId::SoundFont);
    let active_notes = collect_active_notes(params.notes, now_secs);

    let rows: Vec<Row<'_>> = channels
        .iter()
        .map(|&ch| {
            let soloed = (params.solo_mask & (1_u64 << ch)) != 0;
            let muted =
                ((params.muted_mask & (1_u64 << ch)) != 0) || (params.solo_mask != 0 && !soloed);
            let selected = state.channel == Some(ch);
            let cursor = if selected {
                if params.flags.ascii { ">" } else { "▸" }
            } else {
                " "
            };
            let flag = if muted {
                "M"
            } else if soloed {
                "S"
            } else if ch == 9 {
                "*"
            } else {
                " "
            };
            let ch_label = format!("{cursor}{:02}{flag}", ch + 1);

            let (prog, msb, lsb) = params
                .notes
                .channel_program_at(ch, now_secs)
                .unwrap_or((0, 0, 0));
            let patch_name = if ch == 9 {
                "Drums"
            } else {
                gm_program_name(prog)
            };
            let prog_cell = format!("{prog:03} {patch_name}");
            let bank_cell = if sf_active && let Some(sf) = params.soundfont_info {
                let req_bank = if ch == 9 && msb == 0 {
                    128
                } else {
                    u16::from(msb)
                };
                let (resolved, fb, _) = sf.resolve_preset(req_bank, prog);
                if ch == 9 && msb == 0 {
                    "DRM OK".to_owned()
                } else if fb {
                    format!("{msb:03}>{resolved:03} [FB!]")
                } else {
                    format!("{msb:03}:{lsb:03} OK")
                }
            } else {
                format!("{msb:03}:{lsb:03}")
            };

            let vol = format_vol_cell(
                params.notes.channel_cc_at(ch, 7, now_secs),
                full_cols && wide_vol,
                params.flags.ascii,
            );
            let exp = params
                .notes
                .channel_cc_at(ch, 11, now_secs)
                .map_or_else(|| " --".to_owned(), |v| format!("{v:3}"));
            let pan = format_pan(params.notes.channel_cc_at(ch, 10, now_secs));
            let mod_w = params
                .notes
                .channel_cc_at(ch, 1, now_secs)
                .map_or_else(|| " --".to_owned(), |v| format!("{v:3}"));
            let rev = params
                .notes
                .channel_cc_at(ch, 91, now_secs)
                .map_or_else(|| " --".to_owned(), |v| format!("{v:3}"));
            let cho = params
                .notes
                .channel_cc_at(ch, 93, now_secs)
                .map_or_else(|| " --".to_owned(), |v| format!("{v:3}"));
            let pb = params.notes.channel_pitch_bend_at(ch, now_secs);
            let pb_cell = if pb == 0 {
                "  0".to_owned()
            } else {
                format!("{pb:+5}")
            };
            let sus = if params
                .notes
                .channel_cc_at(ch, 64, now_secs)
                .is_some_and(|v| v >= 64)
            {
                "ON"
            } else {
                "--"
            };
            let notes_cell = if muted {
                "MUTED".to_owned()
            } else if active_notes[usize::from(ch)].is_empty() {
                "---".to_owned()
            } else {
                active_notes[usize::from(ch)].join(" ")
            };

            let color = if muted {
                MUTED
            } else if selected {
                FOCUS
            } else if !active_notes[usize::from(ch)].is_empty() {
                PLAYING
            } else if soloed || ch == 9 {
                WARNING
            } else if ch % 2 == 1 {
                INFO
            } else {
                TEXT
            };
            let mut style = Style::default().fg(ink(color, params.flags.ascii));
            if muted {
                style = style.add_modifier(Modifier::DIM);
            } else if soloed || selected {
                style = style.add_modifier(Modifier::BOLD);
            }

            let cells = if full_cols {
                vec![
                    Cell::from(ch_label),
                    Cell::from(prog_cell),
                    Cell::from(bank_cell),
                    Cell::from(vol),
                    Cell::from(exp),
                    Cell::from(pan),
                    Cell::from(mod_w),
                    Cell::from(rev),
                    Cell::from(cho),
                    Cell::from(pb_cell),
                    Cell::from(sus.to_owned()),
                    Cell::from(notes_cell),
                ]
            } else if mid_cols {
                vec![
                    Cell::from(ch_label),
                    Cell::from(prog_cell),
                    Cell::from(bank_cell),
                    Cell::from(vol),
                    Cell::from(pan),
                    Cell::from(mod_w),
                    Cell::from(pb_cell),
                    Cell::from(sus.to_owned()),
                    Cell::from(notes_cell),
                ]
            } else {
                vec![
                    Cell::from(ch_label),
                    Cell::from(prog_cell),
                    Cell::from(vol),
                    Cell::from(pan),
                    Cell::from(notes_cell),
                ]
            };
            Row::new(cells).style(style)
        })
        .collect();

    use ratatui::layout::Constraint as C;
    let widths: Vec<C> = if full_cols {
        vec![
            C::Length(5),
            C::Length(17),
            C::Length(13),
            C::Length(if wide_vol { 10 } else { 4 }),
            C::Length(4),
            C::Length(4),
            C::Length(4),
            C::Length(4),
            C::Length(4),
            C::Length(6),
            C::Length(4),
            C::Min(8),
        ]
    } else if mid_cols {
        vec![
            C::Length(5),
            C::Length(16),
            C::Length(13),
            C::Length(4),
            C::Length(4),
            C::Length(4),
            C::Length(6),
            C::Length(4),
            C::Min(6),
        ]
    } else {
        vec![
            C::Length(5),
            C::Length(14),
            C::Length(4),
            C::Length(4),
            C::Min(5),
        ]
    };

    let header_titles: Vec<&str> = if full_cols {
        vec![
            "CH", "PROG", "BANK", "VOL", "EXP", "PAN", "MOD", "REV", "CHO", "PB", "SUS", "NOTES",
        ]
    } else if mid_cols {
        vec![
            "CH", "PROG", "BANK", "VOL", "PAN", "MOD", "PB", "SUS", "NOTES",
        ]
    } else {
        vec!["CH", "PROG", "VOL", "PAN", "NOTES"]
    };

    let body_rows = usize::from(table_area.height.saturating_sub(1));
    let selected = state.note_scroll.min(channels.len().saturating_sub(1));
    state.note_scroll = selected;
    state.note_page_size.set(body_rows.max(1));
    let offset = if log_area.is_some() {
        0
    } else {
        super::super::widgets::scroll::compute_offset(
            state.note_offset.get(),
            selected,
            channels.len(),
            body_rows,
            false,
        )
    };
    state.note_offset.set(offset);

    let table = Table::new(rows, widths).column_spacing(1).header(
        Row::new(header_titles).style(
            Style::default()
                .fg(ink(INFO, params.flags.ascii))
                .add_modifier(Modifier::BOLD),
        ),
    );
    let mut table_state = TableState::default().with_offset(offset);
    let render_tbl_area = if log_area.is_some() {
        table_area
    } else {
        super::super::widgets::scroll::content_area(table_area, channels.len(), body_rows)
    };
    frame.render_stateful_widget(table, render_tbl_area, &mut table_state);
    if log_area.is_none() {
        super::super::widgets::scroll::render_scrollbar(
            frame,
            table_area,
            offset,
            channels.len(),
            body_rows,
            params.flags.ascii,
        );
    }

    if let (Some(div_y), Some(log)) = (divider_y, log_area)
        && log.height >= 2
    {
        let rule_char = if params.flags.ascii { "-" } else { "─" };
        let rule = rule_char.repeat(usize::from(area.width));
        frame.buffer_mut().set_stringn(
            area.x,
            div_y,
            &rule,
            usize::from(area.width),
            Style::default().fg(ink(DIVIDER, params.flags.ascii)),
        );
        render_event_log(state, frame, log, params.notes, now_secs, params.flags);
    }
}

fn collect_active_notes(notes: &MidiTimeline, now_secs: f64) -> [Vec<String>; 16] {
    let mut per_ch: [Vec<String>; 16] = Default::default();
    for note in notes.viewport((now_secs - 0.05).max(0.0), now_secs + 0.05) {
        if note.start_seconds <= now_secs && now_secs < note.end_seconds {
            let idx = usize::from(note.channel & 0x0F);
            if per_ch[idx].len() < 4 {
                per_ch[idx].push(format_note_name(note.pitch));
            }
        }
    }
    per_ch
}

fn render_event_log(
    state: &mut TimelineState,
    frame: &mut Frame<'_>,
    area: Rect,
    notes: &MidiTimeline,
    now_secs: f64,
    flags: TimelineStyle,
) {
    line(
        frame,
        area,
        0,
        0,
        "CC & SYSEX EVENT STREAM",
        INFO,
        flags.ascii,
    );
    let mut entries: Vec<(f64, String, bool)> = Vec::new();
    for sysex in notes.sysex_events() {
        if sysex.seconds <= now_secs + 0.05 {
            entries.push((
                sysex.seconds,
                format!(
                    "{}  SYS   {}",
                    format_seconds_mmss(sysex.seconds),
                    safe_text(&sysex.description)
                ),
                true,
            ));
        }
    }
    for cc in notes.ccs() {
        if cc.seconds <= now_secs + 0.05 && state.channel.is_none_or(|ch| cc.channel == ch) {
            entries.push((
                cc.seconds,
                format!(
                    "{}  CH{:02}  CC#{:02} {:<4} = {:3}",
                    format_seconds_mmss(cc.seconds),
                    cc.channel + 1,
                    cc.cc,
                    cc_name(cc.cc),
                    cc.value
                ),
                false,
            ));
        }
    }
    if entries.is_empty() {
        if area.height >= 2 {
            line(
                frame,
                area,
                0,
                1,
                "No CC or SysEx events up to cursor",
                MUTED,
                flags.ascii,
            );
        }
        return;
    }
    entries.sort_by(|a, b| a.0.total_cmp(&b.0));
    let body_rows = usize::from(area.height.saturating_sub(1));
    let total = entries.len();
    let max_scroll = total.saturating_sub(body_rows);
    let start = if state.follow {
        max_scroll
    } else {
        state.note_scroll.min(max_scroll)
    };
    state.note_page_size.set(body_rows.max(1));
    for (row_idx, (_, text, is_sysex)) in entries.iter().skip(start).take(body_rows).enumerate() {
        line(
            frame,
            area,
            0,
            1 + row_idx as u16,
            text,
            if *is_sysex { WARNING } else { TEXT },
            flags.ascii,
        );
    }
}
