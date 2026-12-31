use super::{
    FOCUS, INFO, MUTED, PITCHES, PLAYING, TEXT, TimelineState, TimelineStyle, WARNING, ink, line,
};
use crate::audio::midi::score::midi::{MidiTimeline, gm_program_name};
use ratatui::{
    Frame,
    layout::{Constraint, Rect},
    style::{Modifier, Style},
    widgets::{Cell, Row, Table, TableState},
};

fn format_vel_bar(vel: u8, ascii: bool) -> String {
    let filled = ((usize::from(vel) * 5 + 63) / 127).min(5);
    let mut out = String::with_capacity(10);
    let on = if ascii { '#' } else { '█' };
    let off = if ascii { '.' } else { '░' };
    for i in 0..5 {
        out.push(if i < filled { on } else { off });
    }
    let _ = std::fmt::Write::write_fmt(&mut out, format_args!(" {vel:3}"));
    out
}

pub(super) fn render(
    state: &mut TimelineState,
    frame: &mut Frame<'_>,
    area: Rect,
    notes: &MidiTimeline,
    audible: Option<f64>,
    flags: TimelineStyle,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let window = state.window_seconds();
    if state.follow
        && let Some(now) = audible.filter(|now| now.is_finite())
    {
        state.start_seconds = (now - window / 2.0).max(0.0);
    }
    let start = state.start_seconds.max(0.0);
    let end = start + window;
    let compact = area.width < 55;
    let wide = area.width >= 88;
    let visible: Vec<_> = notes
        .viewport(start, end)
        .filter(|note| state.channel.is_none_or(|channel| note.channel == channel))
        .collect();
    let body = Rect {
        height: area.height.saturating_sub(1),
        ..area
    };
    let widths: Vec<Constraint> = if compact {
        vec![
            Constraint::Length(4),
            Constraint::Length(6),
            Constraint::Length(6),
            Constraint::Length(5),
            Constraint::Length(2),
            Constraint::Length(3),
        ]
    } else if wide {
        vec![
            Constraint::Length(6),
            Constraint::Length(8),
            Constraint::Length(8),
            Constraint::Length(7),
            Constraint::Length(6),
            Constraint::Length(4),
            Constraint::Length(10),
            Constraint::Fill(1),
        ]
    } else {
        vec![
            Constraint::Length(6),
            Constraint::Length(8),
            Constraint::Length(8),
            Constraint::Length(6),
            Constraint::Length(6),
            Constraint::Length(4),
            Constraint::Length(4),
            Constraint::Fill(1),
        ]
    };
    let header_cols: Vec<&str> = if compact {
        vec!["ROW", "ONSET", "END", "PITCH", "CH", "VEL"]
    } else {
        vec![
            "ROW",
            "ONSET",
            "END",
            "DUR",
            "PITCH",
            "CH",
            "VEL",
            "INSTRUMENT",
        ]
    };
    let cursor_ch = if flags.ascii { '>' } else { '▸' };
    let active_ch = if flags.ascii { '*' } else { '●' };
    let rows = visible.iter().enumerate().map(|(index, note)| {
        let active = audible.is_some_and(|now| note.start_seconds <= now && now < note.end_seconds);
        let pitch = format!(
            "{}{}",
            PITCHES[usize::from(note.pitch % 12)],
            i32::from(note.pitch / 12) - 1
        );
        let marker = format!(
            "{}{}{}",
            if index == state.note_scroll {
                cursor_ch
            } else {
                ' '
            },
            if active { active_ch } else { ' ' },
            index + 1
        );
        let row_color = if active {
            PLAYING
        } else if note.channel == 9 {
            WARNING
        } else if note.channel % 2 == 1 {
            INFO
        } else {
            TEXT
        };
        let cells = if compact {
            vec![
                Cell::from(marker),
                Cell::from(format!("{:.2}", note.start_seconds)),
                Cell::from(format!("{:.2}", note.end_seconds)),
                Cell::from(pitch),
                Cell::from(format!("{}", note.channel + 1)),
                Cell::from(format!("{}", note.velocity)),
            ]
        } else {
            let dur = (note.end_seconds - note.start_seconds).max(0.0);
            let inst = if note.channel == 9 {
                "Drums"
            } else {
                notes
                    .channel_program_at(note.channel, note.start_seconds)
                    .map_or("Piano", |(p, _, _)| gm_program_name(p))
            };
            let vel_cell = if wide {
                format_vel_bar(note.velocity, flags.ascii)
            } else {
                format!("{:3}", note.velocity)
            };
            vec![
                Cell::from(marker),
                Cell::from(format!("{:.2}", note.start_seconds)),
                Cell::from(format!("{:.2}", note.end_seconds)),
                Cell::from(format!("{dur:.2}s")),
                Cell::from(pitch),
                Cell::from(format!("{:02}", note.channel + 1)),
                Cell::from(vel_cell),
                Cell::from(inst),
            ]
        };
        Row::new(cells).style(Style::default().fg(ink(row_color, flags.ascii)))
    });
    let table = Table::new(rows, widths)
        .column_spacing(1)
        .header(
            Row::new(header_cols).style(
                Style::default()
                    .fg(ink(MUTED, flags.ascii))
                    .add_modifier(Modifier::BOLD),
            ),
        )
        .row_highlight_style(Style::default().fg(ink(FOCUS, flags.ascii)));
    let selected = state.note_scroll.min(visible.len().saturating_sub(1));
    state.note_scroll = selected;
    let body_rows = usize::from(body.height.saturating_sub(1));
    state.note_page_size.set(body_rows.max(1));
    let offset = super::super::widgets::scroll::compute_offset(
        state.note_offset.get(),
        selected,
        visible.len(),
        body_rows,
        false,
    );
    state.note_offset.set(offset);
    let mut table_state = TableState::default()
        .with_selected((!visible.is_empty()).then_some(selected))
        .with_offset(offset);
    let table_area = super::super::widgets::scroll::content_area(body, visible.len(), body_rows);
    frame.render_stateful_widget(table, table_area, &mut table_state);
    if visible.is_empty() && body.height >= 2 {
        line(
            frame,
            body,
            0,
            1,
            "No notes in this window",
            MUTED,
            flags.ascii,
        );
    }
    super::super::widgets::scroll::render_scrollbar(
        frame,
        body,
        visible.len(),
        body_rows,
        table_state.offset(),
        flags.ascii,
    );
    let status = if visible.is_empty() {
        format!("0 / {} notes", notes.notes().len())
    } else {
        let start_row = table_state.offset() + 1;
        let end_row = (table_state.offset() + body_rows).min(visible.len());
        format!(
            "{start_row}-{end_row} of {} ({} total)",
            visible.len(),
            notes.notes().len()
        )
    };
    line(frame, area, 0, area.height - 1, &status, MUTED, flags.ascii);
}
