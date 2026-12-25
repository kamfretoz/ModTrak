use super::{FOCUS, MUTED, PITCHES, PLAYING, TEXT, TimelineState, TimelineStyle, ink, line};
use crate::audio::midi::score::midi::MidiTimeline;
use ratatui::{
    Frame,
    layout::{Constraint, Rect},
    style::{Modifier, Style},
    widgets::{Cell, Row, Table, TableState},
};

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
    let visible: Vec<_> = notes
        .viewport(start, end)
        .filter(|note| state.channel.is_none_or(|channel| note.channel == channel))
        .collect();
    let body = Rect {
        height: area.height.saturating_sub(1),
        ..area
    };
    let widths = if compact {
        [
            Constraint::Length(4),
            Constraint::Length(6),
            Constraint::Length(6),
            Constraint::Length(5),
            Constraint::Length(2),
            Constraint::Length(3),
        ]
    } else {
        [
            Constraint::Length(6),
            Constraint::Length(9),
            Constraint::Length(9),
            Constraint::Length(8),
            Constraint::Length(4),
            Constraint::Length(4),
        ]
    };
    let rows = visible.iter().enumerate().map(|(index, note)| {
        let active = audible.is_some_and(|now| note.start_seconds <= now && now < note.end_seconds);
        let pitch = format!(
            "{}{}",
            PITCHES[usize::from(note.pitch % 12)],
            i32::from(note.pitch / 12) - 1
        );
        let marker = format!(
            "{}{}{}",
            if index == state.note_scroll { '>' } else { ' ' },
            if active { '*' } else { ' ' },
            index + 1
        );
        Row::new([
            Cell::from(marker),
            Cell::from(format!("{:.2}", note.start_seconds)),
            Cell::from(format!("{:.2}", note.end_seconds)),
            Cell::from(pitch),
            Cell::from(format!("{}", note.channel + 1)),
            Cell::from(format!("{}", note.velocity)),
        ])
        .style(Style::default().fg(ink(if active { PLAYING } else { TEXT }, flags.ascii)))
    });
    let table = Table::new(rows, widths)
        .column_spacing(1)
        .header(
            Row::new(["ROW", "ONSET", "END", "PITCH", "CH", "VEL"]).style(
                Style::default()
                    .fg(ink(TEXT, flags.ascii))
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
