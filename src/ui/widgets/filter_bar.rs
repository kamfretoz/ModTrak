use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::ui::{
    ERROR, FOCUS, INFO, MUTED, TEXT, WARNING,
    chrome::ink_flag,
    display_width,
    hit_map::{FilterBarHit, FilterOwner},
    palette::RAISED,
    safe_text,
};

pub(in crate::ui) struct FilterBarSpec<'a> {
    pub query: &'a str,
    pub active: bool,
    pub matched: usize,
    pub total: usize,
    pub match_index: Option<usize>,
    pub owner: FilterOwner,
    pub ascii: bool,
    pub plain: bool,
    pub placeholder: Option<&'a str>,
}

pub(in crate::ui) fn render_if_visible(
    frame: &mut Frame<'_>,
    area: Rect,
    spec: &FilterBarSpec<'_>,
    min_height: u16,
) -> (Option<FilterBarHit>, Rect) {
    let show = (spec.active || !spec.query.is_empty()) && area.height >= min_height;
    if !show {
        return (None, area);
    }
    let hit = render(frame, Rect { height: 1, ..area }, spec);
    let rest = Rect {
        y: area.y + 1,
        height: area.height.saturating_sub(1),
        ..area
    };
    (hit, rest)
}

pub(in crate::ui) fn render(
    frame: &mut Frame<'_>,
    area: Rect,
    spec: &FilterBarSpec<'_>,
) -> Option<FilterBarHit> {
    if area.width < 6 || area.height == 0 {
        return None;
    }

    let bar = Rect { height: 1, ..area };
    let ink = |c| ink_flag(spec.ascii, c);

    let bg_style = if !spec.plain && spec.active {
        Style::default().bg(RAISED).fg(TEXT)
    } else {
        Style::default().fg(ink(TEXT))
    };

    frame.render_widget(Paragraph::new("").style(bg_style), bar);

    let clear_label = if spec.ascii { "[x]" } else { "[×]" };
    let clear_w = display_width(clear_label) as u16;
    let count_str = match spec.match_index {
        Some(idx) => {
            if spec.matched == 0 {
                "0/0".to_owned()
            } else {
                format!("{idx}/{}", spec.matched)
            }
        }
        None => format!("{}/{}", spec.matched, spec.total),
    };
    let count_w = display_width(&count_str) as u16;

    let show_clear = (!spec.query.is_empty() || spec.active) && bar.width >= clear_w + 10;
    let show_count = bar.width >= count_w + clear_w + 12;

    let mut right_used: u16 = 0;
    let mut clear_rect = None;

    if show_clear {
        let cx = bar.right().saturating_sub(clear_w);
        let rect = Rect {
            x: cx,
            y: bar.y,
            width: clear_w,
            height: 1,
        };
        let clear_color = if spec.matched == 0 && !spec.query.is_empty() {
            WARNING
        } else {
            MUTED
        };
        let style = bg_style.fg(ink(clear_color));
        frame
            .buffer_mut()
            .set_stringn(cx, bar.y, clear_label, usize::from(clear_w), style);
        clear_rect = Some(rect);
        right_used = right_used.saturating_add(clear_w + 1);
    }

    if show_count {
        let cx = bar.right().saturating_sub(right_used + count_w);
        let count_color = if spec.matched == 0 && !spec.query.is_empty() {
            ERROR
        } else {
            MUTED
        };
        let mut style = bg_style.fg(ink(count_color));
        if spec.matched == 0 && !spec.query.is_empty() {
            style = style.add_modifier(Modifier::BOLD);
        }
        frame
            .buffer_mut()
            .set_stringn(cx, bar.y, &count_str, usize::from(count_w), style);
        right_used = right_used.saturating_add(count_w + 1);
    }

    let left_budget = usize::from(bar.width.saturating_sub(right_used));
    if left_budget < 3 {
        return Some(FilterBarHit {
            bar,
            clear: clear_rect,
            owner: spec.owner,
        });
    }

    let prompt = "/ ";
    let prompt_w = display_width(prompt);
    let cursor = if spec.active {
        if spec.ascii { "_" } else { "▌" }
    } else {
        ""
    };
    let cursor_w = display_width(cursor);
    let safe_query = safe_text(spec.query);
    let query_budget = left_budget.saturating_sub(prompt_w + cursor_w);
    let visible_query = tail_clip(&safe_query, query_budget, spec.ascii);

    let prompt_style = bg_style
        .fg(ink(if spec.active { FOCUS } else { INFO }))
        .add_modifier(Modifier::BOLD);
    let query_style = if spec.active {
        bg_style.fg(ink(TEXT)).add_modifier(Modifier::BOLD)
    } else {
        bg_style.fg(ink(TEXT))
    };
    let cursor_style = bg_style.fg(ink(FOCUS)).add_modifier(Modifier::BOLD);

    let mut spans = vec![
        Span::styled(prompt, prompt_style),
        Span::styled(visible_query, query_style),
    ];
    if !cursor.is_empty() {
        spans.push(Span::styled(cursor, cursor_style));
    }
    if spec.active
        && spec.query.is_empty()
        && let Some(hint) = spec.placeholder
    {
        let rem = left_budget.saturating_sub(prompt_w + cursor_w + 1);
        if rem >= 8 {
            let clipped = crate::ui::clip_ellipsis(hint, rem, spec.ascii);
            spans.push(Span::styled(
                format!(" {clipped}"),
                bg_style.fg(ink(MUTED)),
            ));
        }
    }

    let left_rect = Rect {
        width: left_budget as u16,
        ..bar
    };
    frame.render_widget(Paragraph::new(Line::from(spans)).style(bg_style), left_rect);

    Some(FilterBarHit {
        bar,
        clear: clear_rect,
        owner: spec.owner,
    })
}

use crate::ui::text::tail_clip;

pub(in crate::ui) fn highlight_matches(
    text: &str,
    query: &str,
    base: Style,
    highlight: Style,
) -> Line<'static> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(str::to_lowercase)
        .filter(|t| !t.is_empty())
        .collect();
    if tokens.is_empty() || text.is_empty() {
        return Line::from(Span::styled(text.to_owned(), base));
    }

    let mut lowered = String::with_capacity(text.len());
    let mut byte_map: Vec<(usize, usize)> = Vec::with_capacity(text.len());
    for (byte_idx, ch) in text.char_indices() {
        let end = byte_idx + ch.len_utf8();
        for lc in ch.to_lowercase() {
            lowered.push(lc);
            for _ in 0..lc.len_utf8() {
                byte_map.push((byte_idx, end));
            }
        }
    }

    let mut intervals: Vec<(usize, usize)> = Vec::new();
    for token in &tokens {
        for (start, matched) in lowered.match_indices(token.as_str()) {
            let end = start + matched.len();
            if end > start && end <= byte_map.len() {
                let orig_start = byte_map[start].0;
                let orig_end = byte_map[end - 1].1;
                if orig_start < orig_end {
                    intervals.push((orig_start, orig_end));
                }
            }
        }
    }

    if intervals.is_empty() {
        return Line::from(Span::styled(text.to_owned(), base));
    }

    intervals.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::with_capacity(intervals.len());
    for (s, e) in intervals {
        if let Some(last) = merged.last_mut()
            && s <= last.1
        {
            last.1 = last.1.max(e);
            continue;
        }
        merged.push((s, e));
    }

    let mut spans = Vec::with_capacity(merged.len() * 2 + 1);
    let mut cursor = 0usize;
    for (s, e) in merged {
        if s > cursor {
            spans.push(Span::styled(text[cursor..s].to_owned(), base));
        }
        spans.push(Span::styled(text[s..e].to_owned(), highlight));
        cursor = e;
    }
    if cursor < text.len() {
        spans.push(Span::styled(text[cursor..].to_owned(), base));
    }
    Line::from(spans)
}

pub(in crate::ui) fn no_matches_message(_query: &str, _width: u16, _ascii: bool) -> String {
    "No matches".to_owned()
}
