use ratatui::{
    Frame,
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use modtrak_audio_core::tracker::ChannelMixOverride;

use crate::ui::{
    DIVIDER, ERROR, FOCUS, INFO, MUTED, PLAYING, TEXT, WARNING,
    chrome::ink_flag,
    clip_ellipsis, safe_text,
    timeline::{TimelineState, TrackerExtras},
};

pub(super) struct MixerView<'a> {
    pub ascii: bool,
    pub total_channels: usize,
    pub channel_mix: &'a [ChannelMixOverride],
    pub solo_mask: u64,
    pub mute_presets: &'a [Option<u64>; 4],
    pub extras: &'a TrackerExtras<'a>,
}

pub(super) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    state: &mut TimelineState,
    view: &MixerView<'_>,
) {
    if area.width < 12 || area.height < 6 {
        return;
    }
    let ink = |c: Color| ink_flag(view.ascii, c);
    let total = view.total_channels.min(view.channel_mix.len()).min(64);
    if total == 0 {
        frame.render_widget(
            Paragraph::new("No tracker channels active")
                .style(Style::default().fg(ink(MUTED))),
            area,
        );
        return;
    }
    if state.selected_channel >= total {
        state.selected_channel = total - 1;
    }

    // Top summary & mute preset bank bar (1 row)
    let mut muted_cnt = 0usize;
    let mut solo_cnt = 0usize;
    for ch in 0..total {
        if view.channel_mix[ch].muted {
            muted_cnt += 1;
        }
        if (view.solo_mask & (1u64 << ch)) != 0 {
            solo_cnt += 1;
        }
    }
    let mut top_spans = vec![
        Span::styled(
            format!(" MIXER ({total} ch)  "),
            Style::default()
                .fg(ink(INFO))
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(
            format!("Muted: {muted_cnt}  Solo: {solo_cnt}   Presets: "),
            Style::default().fg(ink(MUTED)),
        ),
    ];
    for (i, slot) in view.mute_presets.iter().enumerate() {
        let filled = slot.is_some();
        let lbl = if filled {
            format!("[{}] ", i + 1)
        } else {
            format!("({}) ", i + 1)
        };
        top_spans.push(Span::styled(
            lbl,
            Style::default().fg(ink(if filled { PLAYING } else { MUTED })),
        ));
    }
    frame.render_widget(
        Paragraph::new(Line::from(top_spans)),
        Rect::new(area.x, area.y, area.width, 1),
    );

    // Reserve 1 row top + 1 row bottom hints
    let body = Rect::new(
        area.x,
        area.y + 1,
        area.width,
        area.height.saturating_sub(2),
    );
    if body.height < 5 {
        return;
    }

    let strip_w: u16 = 9;
    let max_strips = usize::from((body.width / strip_w).max(1)).min(total);
    let first_ch = if state.selected_channel >= max_strips {
        state.selected_channel + 1 - max_strips
    } else {
        0
    };

    let fader_h = usize::from(body.height.saturating_sub(5)).clamp(2, 16);
    let (fill_ch, empty_ch, thumb_ch, vu_ch) = if view.ascii {
        ('#', '|', '=', ':')
    } else {
        ('█', '│', '━', '▓')
    };

    let buf = frame.buffer_mut();
    for slot_idx in 0..max_strips {
        let ch = first_ch + slot_idx;
        if ch >= total {
            break;
        }
        let x0 = body.x + (slot_idx as u16) * strip_w;
        let is_sel = ch == state.selected_channel;
        let mix = view.channel_mix[ch];
        let is_solo = (view.solo_mask & (1u64 << ch)) != 0;
        let eff_muted = mix.muted || (view.solo_mask != 0 && !is_solo);

        let header_color = if is_sel {
            FOCUS
        } else if eff_muted {
            MUTED
        } else {
            TEXT
        };
        let marker = if is_sel {
            if view.ascii { ">" } else { "▸" }
        } else {
            " "
        };
        buf.set_string(
            x0,
            body.y,
            format!("{marker}CH {:02}", ch + 1),
            Style::default()
                .fg(ink(header_color))
                .add_modifier(if is_sel {
                    Modifier::BOLD
                } else {
                    Modifier::empty()
                }),
        );

        // Optional embedded channel name (row 1)
        let name = view
            .extras
            .channel_names
            .get(ch)
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("");
        let safe_name = safe_text(name);
        let clipped_name = clip_ellipsis(&safe_name, usize::from(strip_w - 1), view.ascii);
        buf.set_string(
            x0 + 1,
            body.y + 1,
            clipped_name.as_ref(),
            Style::default().fg(ink(MUTED)),
        );

        // Fader + VU columns (fader_h rows starting at body.y + 2)
        let vol = mix.volume.clamp(0.0, 1.0);
        let fader_fill = ((vol * fader_h as f32).round() as usize).min(fader_h);
        let vu_l = view
            .extras
            .channel_vu_left
            .get(ch)
            .or_else(|| view.extras.channel_vu.get(ch))
            .copied()
            .unwrap_or(0);
        let vu_r = view
            .extras
            .channel_vu_right
            .get(ch)
            .or_else(|| view.extras.channel_vu.get(ch))
            .copied()
            .unwrap_or(0);
        let vu_l_fill = ((f32::from(vu_l) / 255.0) * fader_h as f32).round() as usize;
        let vu_r_fill = ((f32::from(vu_r) / 255.0) * fader_h as f32).round() as usize;

        for row in 0..fader_h {
            let y = body.y + 2 + row as u16;
            let from_bot = fader_h - 1 - row;
            let is_thumb = from_bot + 1 == fader_fill || (fader_fill == 0 && from_bot == 0);
            let fader_glyph = if is_thumb {
                thumb_ch
            } else if from_bot < fader_fill {
                fill_ch
            } else {
                empty_ch
            };
            let fader_color = if eff_muted {
                MUTED
            } else if is_thumb {
                FOCUS
            } else if from_bot < fader_fill {
                INFO
            } else {
                DIVIDER
            };
            let vu_color = |active: bool| -> Color {
                if !active || eff_muted {
                    DIVIDER
                } else if from_bot * 10 >= fader_h * 8 {
                    ERROR
                } else if from_bot * 10 >= fader_h * 6 {
                    WARNING
                } else {
                    PLAYING
                }
            };
            let l_on = from_bot < vu_l_fill;
            let r_on = from_bot < vu_r_fill;
            if let Some(cell) = buf.cell_mut((x0 + 2, y)) {
                cell.set_char(fader_glyph)
                    .set_fg(ink(fader_color));
            }
            if let Some(cell) = buf.cell_mut((x0 + 4, y)) {
                cell.set_char(if l_on { vu_ch } else { '·' })
                    .set_fg(ink(vu_color(l_on)));
            }
            if let Some(cell) = buf.cell_mut((x0 + 5, y)) {
                cell.set_char(if r_on { vu_ch } else { '·' })
                    .set_fg(ink(vu_color(r_on)));
            }
        }

        // Volume %, Pan, and [M]/[S] badges below fader
        let foot_y = body.y + 2 + fader_h as u16;
        let vol_pct = (vol * 100.0).round() as u16;
        buf.set_string(
            x0 + 1,
            foot_y,
            format!("{vol_pct:3}%"),
            Style::default().fg(ink(if eff_muted { MUTED } else { TEXT })),
        );
        let pan_str = match mix.pan {
            None => " Def ".to_owned(),
            Some(p) if p.abs() < 0.05 => "  C  ".to_owned(),
            Some(p) if p < 0.0 => format!(" L{:02} ", (-p * 64.0).round() as u8),
            Some(p) => format!(" R{:02} ", (p * 64.0).round() as u8),
        };
        if foot_y + 1 < body.bottom() {
            buf.set_string(
                x0 + 1,
                foot_y + 1,
                pan_str,
                Style::default().fg(ink(MUTED)),
            );
        }
        if foot_y + 2 < body.bottom() {
            let badge = match (mix.muted, is_solo) {
                (true, true) => ("[M][S]", WARNING),
                (true, false) => (" [M]  ", ERROR),
                (false, true) => (" [S]  ", PLAYING),
                (false, false) => ("  --  ", MUTED),
            };
            buf.set_string(
                x0 + 1,
                foot_y + 2,
                badge.0,
                Style::default()
                    .fg(ink(badge.1))
                    .add_modifier(if mix.muted || is_solo {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
            );
        }
    }

    // Bottom hint line
    let hint_y = area.bottom().saturating_sub(1);
    let hints = " h/l Ch  j/k Vol  [/] Pan  M Mute  S Solo  0 Reset  1-4 Recall  !@#$ Save Preset";
    frame.render_widget(
        Paragraph::new(clip_ellipsis(hints, usize::from(area.width), view.ascii).into_owned())
            .style(Style::default().fg(ink(MUTED))),
        Rect::new(area.x, hint_y, area.width, 1),
    );
}
