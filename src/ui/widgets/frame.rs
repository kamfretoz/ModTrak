use std::borrow::Cow;

use ratatui::{
    Frame,
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    symbols,
    widgets::{Block, Borders},
};

use crate::persistence::UiDensity;
use crate::ui::{
    DIVIDER, FOCUS, MUTED, TEXT, WARNING,
    chassis::{self, ChassisLayout, SingleChassisSpec},
    text::{clip_ellipsis, display_width},
};

pub(in crate::ui) const ASCII_BORDER: symbols::border::Set = symbols::border::Set {
    top_left: "+",
    top_right: "+",
    bottom_left: "+",
    bottom_right: "+",
    horizontal_top: "-",
    horizontal_bottom: "-",
    vertical_left: "|",
    vertical_right: "|",
};

pub(in crate::ui) const fn ink_flag(ascii: bool, color: Color) -> Color {
    if ascii { Color::Reset } else { color }
}

pub(in crate::ui) fn border_style(ascii: bool, color: Color, active: bool) -> Style {
    let base = if ascii {
        Style::default()
    } else {
        Style::default().fg(color)
    };
    if active {
        base.add_modifier(Modifier::BOLD)
    } else {
        base
    }
}

pub(in crate::ui) fn rounded_block_flags(
    ascii_mode: bool,
    borders: Borders,
    color: Color,
    active: bool,
) -> Block<'static> {
    Block::default()
        .borders(borders)
        .border_style(border_style(ascii_mode, color, active))
        .border_set(if ascii_mode {
            ASCII_BORDER
        } else {
            symbols::border::ROUNDED
        })
}

pub(in crate::ui) struct PaneContext<'a> {
    pub windowed: bool,
    pub focused: bool,
    pub left_bottom: Option<(&'a str, Color)>,
    pub hints: &'a [(&'a str, &'a str)],
}

pub(in crate::ui) struct PanelChrome<'a> {
    pub chassis_title: &'a str,
    pub top_left: &'a str,
    pub top_right: Option<(&'a str, Color)>,
    pub left_bottom: Option<(&'a str, Color)>,
    pub center_bottom: Option<(&'a str, Color)>,
    pub frozen: bool,
    pub focused: bool,
    pub density: UiDensity,
    pub hints: &'a [(&'a str, &'a str)],
}

pub(in crate::ui) struct BorderChrome<'a> {
    pub top_left: &'a str,
    pub top_right: Option<(&'a str, Color)>,
    pub left_bottom: Option<(&'a str, Color)>,
    pub center_bottom: Option<(&'a str, Color)>,
    pub density: UiDensity,
    pub hints: &'a [(&'a str, &'a str)],
}

pub(in crate::ui) struct HintsSpec<'a> {
    pub y: u16,
    pub start_x: u16,
    pub max_width: usize,
    pub right_align: bool,
    pub right_edge: u16,
    pub hint_gap: usize,
    pub hints: &'a [(&'a str, &'a str)],
}

pub(in crate::ui) fn render_panel_frame(
    frame: &mut Frame<'_>,
    area: Rect,
    chassis_layout: Option<ChassisLayout>,
    ascii_mode: bool,
    windowed: bool,
    chrome: &PanelChrome<'_>,
) -> Rect {
    if let Some(layout) = chassis_layout {
        chassis::render_single_chassis(
            frame.buffer_mut(),
            layout,
            ascii_mode,
            &SingleChassisSpec {
                top_title: chrome.chassis_title,
                top_right_badge: chrome.frozen.then_some(("FROZEN", WARNING)),
                divider_title: (!chrome.top_left.is_empty()).then_some(chrome.top_left),
                divider_badge: chrome.top_right,
                left_bottom: chrome.left_bottom,
                center_bottom: chrome.center_bottom,
                hints: chrome.hints,
            },
        );
        layout.body
    } else if windowed {
        let border_color = if chrome.focused { FOCUS } else { DIVIDER };
        let block = rounded_block_flags(ascii_mode, Borders::ALL, border_color, chrome.focused);
        let inner = block.inner(area);
        frame.render_widget(block, area);
        render_border_chrome(
            frame.buffer_mut(),
            ascii_mode,
            area,
            &BorderChrome {
                top_left: chrome.top_left,
                top_right: chrome.top_right,
                left_bottom: chrome.left_bottom,
                center_bottom: chrome.center_bottom,
                density: chrome.density,
                hints: chrome.hints,
            },
        );
        inner
    } else {
        area
    }
}

pub(in crate::ui) fn render_centered_message(
    frame: &mut Frame<'_>,
    area: Rect,
    text: &str,
    ascii: bool,
    style: Style,
) {
    if area.width == 0 || area.height == 0 {
        return;
    }
    let msg_area = Rect {
        y: area.y + area.height / 2,
        height: 1,
        ..area
    };
    let clipped = clip_ellipsis(text, usize::from(area.width), ascii);
    frame.render_widget(
        ratatui::widgets::Paragraph::new(clipped)
            .alignment(ratatui::layout::Alignment::Center)
            .style(style),
        msg_area,
    );
}

pub(in crate::ui) fn write_bracketed(
    buf: &mut Buffer,
    x: u16,
    y: u16,
    text: &str,
    text_w: usize,
    text_style: Style,
    cap_style: Style,
) {
    buf.set_stringn(x, y, "[", 1, cap_style);
    buf.set_stringn(x + 1, y, text, text_w, text_style);
    buf.set_stringn(x + 1 + text_w as u16, y, "]", 1, cap_style);
}

pub(in crate::ui) fn paint_line_chrome(
    buf: &mut Buffer,
    ascii: bool,
    y: u16,
    start_x: u16,
    end_x: u16,
    left_title: &str,
    right_badge: Option<(&str, Color)>,
) {
    let avail = usize::from(end_x.saturating_sub(start_x));
    if avail < 2 {
        return;
    }

    let div_style = Style::default().fg(ink_flag(ascii, DIVIDER));
    let mut max_left = avail;
    if let Some((badge, color)) = right_badge {
        let bw = display_width(badge);
        let badge_w = bw + 2;
        if badge_w <= avail {
            max_left = avail.saturating_sub(badge_w + 1);
            let bx = end_x.saturating_sub(badge_w as u16);
            let cap_style = buf
                .cell((bx, y))
                .map_or(div_style, ratatui::buffer::Cell::style);
            write_bracketed(
                buf,
                bx,
                y,
                badge,
                bw,
                Style::default()
                    .fg(ink_flag(ascii, color))
                    .add_modifier(Modifier::BOLD),
                cap_style,
            );
        }
    }

    if !left_title.is_empty() && max_left >= 3 {
        let clipped = clip_ellipsis(left_title, max_left.saturating_sub(2), ascii);
        let cw = display_width(&clipped);
        if cw > 0 && cw + 2 <= max_left {
            let cap_style = buf
                .cell((start_x, y))
                .map_or(div_style, ratatui::buffer::Cell::style);
            write_bracketed(
                buf,
                start_x,
                y,
                &clipped,
                cw,
                Style::default()
                    .fg(ink_flag(ascii, TEXT))
                    .add_modifier(Modifier::BOLD),
                cap_style,
            );
        }
    }
}

pub(in crate::ui) fn render_border_chrome(
    buf: &mut Buffer,
    ascii_mode: bool,
    area: Rect,
    chrome: &BorderChrome<'_>,
) {
    if area.width < 6 || area.height < 2 {
        return;
    }
    paint_line_chrome(
        buf,
        ascii_mode,
        area.y,
        area.x + 2,
        area.right().saturating_sub(2),
        chrome.top_left,
        chrome.top_right,
    );
    render_bottom_border_chrome(
        buf,
        ascii_mode,
        area,
        chrome.left_bottom,
        chrome.center_bottom,
        chrome.density,
        chrome.hints,
    );
}

pub(in crate::ui) fn render_bottom_border_chrome(
    buf: &mut Buffer,
    ascii_mode: bool,
    area: Rect,
    left_bottom: Option<(&str, Color)>,
    center_bottom: Option<(&str, Color)>,
    density: UiDensity,
    hints: &[(&str, &str)],
) {
    if area.width < 6 || area.height < 2 {
        return;
    }
    let avail = usize::from(area.width.saturating_sub(4));
    let start_x = area.x + 2;
    let bot_y = area.bottom() - 1;

    let mut right_used = 0usize;
    let mut show_right: Option<(String, Color)> = None;
    let mut pack_limit = avail;

    if let Some((msg, color)) = left_bottom.filter(|(m, _)| !m.is_empty()) {
        if msg.starts_with('!') {
            let clipped = clip_ellipsis(msg, avail.saturating_sub(2), ascii_mode);
            let w = display_width(&clipped) + 2;
            right_used = w;
            pack_limit = avail.saturating_sub(w + 1);
            show_right = Some((clipped.into_owned(), color));
        } else {
            let help_w = display_width("[? help]");
            let clipped = clip_ellipsis(msg, avail.saturating_sub(help_w + 3), ascii_mode);
            let w = display_width(&clipped) + 2;
            if w + 1 + help_w <= avail && !clipped.is_empty() {
                right_used = w;
                pack_limit = avail.saturating_sub(w + 1);
                show_right = Some((clipped.into_owned(), color));
            }
        }
    }

    let hint_gap = crate::ui::density::hint_gap(density, pack_limit);
    let hints_w = render_border_hints(
        buf,
        ascii_mode,
        &HintsSpec {
            y: bot_y,
            start_x,
            max_width: pack_limit,
            right_align: false,
            right_edge: area.right(),
            hint_gap,
            hints,
        },
    );

    if let Some((c_msg, c_color)) = center_bottom.filter(|(m, _)| !m.is_empty()) {
        let gap_start = usize::from(start_x) + hints_w + usize::from(hints_w > 0);
        let gap_end = usize::from(area.right().saturating_sub(2))
            .saturating_sub(right_used + usize::from(right_used > 0));
        if gap_end > gap_start + 4 {
            let max_c = (gap_end - gap_start - 2).min(64);
            let clipped = clip_ellipsis(c_msg, max_c, ascii_mode);
            if !clipped.is_empty() {
                let cw = display_width(&clipped);
                let pw = cw + 2;
                let cx = gap_start + (gap_end - gap_start).saturating_sub(pw) / 2;
                let div_style = Style::default().fg(ink_flag(ascii_mode, DIVIDER));
                let cap_style = buf
                    .cell((cx as u16, bot_y))
                    .map_or(div_style, ratatui::buffer::Cell::style);
                write_bracketed(
                    buf,
                    cx as u16,
                    bot_y,
                    &clipped,
                    cw,
                    Style::default().fg(ink_flag(ascii_mode, c_color)),
                    cap_style,
                );
            }
        }
    }

    if let Some((text, color)) = show_right {
        let rx = area.right().saturating_sub(2 + right_used as u16);
        let tw = display_width(&text);
        let div_style = Style::default().fg(ink_flag(ascii_mode, DIVIDER));
        let cap_style = buf
            .cell((rx, bot_y))
            .map_or(div_style, ratatui::buffer::Cell::style);
        write_bracketed(
            buf,
            rx,
            bot_y,
            &text,
            tw,
            Style::default()
                .fg(ink_flag(ascii_mode, color))
                .add_modifier(Modifier::BOLD),
            cap_style,
        );
    }
}

pub(in crate::ui) fn format_hint_key(key: &str, ascii_mode: bool) -> Cow<'_, str> {
    const GLYPHS: [char; 5] = ['↵', '←', '→', '↑', '↓'];
    if ascii_mode && GLYPHS.iter().any(|glyph| key.contains(*glyph)) {
        Cow::Owned(
            key.replace('↵', "Enter")
                .replace('←', "<-")
                .replace('→', "->")
                .replace('↑', "Up")
                .replace('↓', "Dn"),
        )
    } else {
        Cow::Borrowed(key)
    }
}

fn pack_hints<'a>(
    ascii_mode: bool,
    max_width: usize,
    hint_gap: usize,
    hints: &[(&'a str, &'a str)],
) -> (usize, Vec<(Cow<'a, str>, &'a str)>) {
    let mut packed = Vec::with_capacity(hints.len());
    let mut hints_w = 0usize;
    let gap = hint_gap.max(1);
    let reserve_help = hints
        .last()
        .is_some_and(|&(k, l)| k == "?" && l == "help")
        .then(|| {
            let kf = format_hint_key("?", ascii_mode);
            let help_label_w = display_width(&kf) + 1 + display_width("help");
            let hw = gap.max(2) + help_label_w;
            (kf, hw, help_label_w)
        })
        .filter(|(_, hw, _)| *hw <= max_width);
    let (prefix, budget) = match &reserve_help {
        Some((_, hw, _)) => (&hints[..hints.len() - 1], max_width - *hw),
        None => (hints, max_width),
    };
    for &(key, label) in prefix {
        let k = format_hint_key(key, ascii_mode);
        let pair_w = display_width(&k) + 1 + display_width(label);
        let add_w = if packed.is_empty() {
            2 + pair_w
        } else {
            gap + pair_w
        };
        if hints_w + add_w <= budget {
            hints_w += add_w;
            packed.push((k, label));
        }
    }
    if let Some((kf, _, help_label_w)) = reserve_help {
        let add_w = if packed.is_empty() { 2 } else { gap } + help_label_w;
        hints_w += add_w;
        packed.push((kf, "help"));
    }
    (hints_w, packed)
}

pub(in crate::ui) fn render_border_hints(
    buf: &mut Buffer,
    ascii_mode: bool,
    spec: &HintsSpec<'_>,
) -> usize {
    let gap = spec.hint_gap.max(1);
    let (hints_w, packed) = pack_hints(ascii_mode, spec.max_width, gap, spec.hints);
    if packed.is_empty() {
        return 0;
    }

    let mut hx = if spec.right_align {
        spec.right_edge.saturating_sub(hints_w as u16)
    } else {
        spec.start_x
    };
    let div_style = buf[(hx, spec.y)].style();
    let key_style = Style::default()
        .fg(ink_flag(ascii_mode, WARNING))
        .add_modifier(Modifier::BOLD);
    let label_style = Style::default().fg(ink_flag(ascii_mode, MUTED));

    buf.set_stringn(hx, spec.y, "[", 1, div_style);
    hx += 1;
    let gap_str = " ".repeat(gap);
    for (idx, (key, label)) in packed.into_iter().enumerate() {
        if idx > 0 {
            buf.set_stringn(hx, spec.y, &gap_str, gap, div_style);
            hx += gap as u16;
        }
        let item_x = hx;
        let kw = display_width(&key);
        buf.set_stringn(hx, spec.y, &key, kw, key_style);
        hx += kw as u16;
        buf.set_stringn(hx, spec.y, " ", 1, label_style);
        hx += 1;
        let lw = display_width(label);
        buf.set_stringn(hx, spec.y, label, lw, label_style);
        hx += lw as u16;
        crate::ui::legend::record_hit(
            Rect::new(item_x, spec.y, hx.saturating_sub(item_x), 1),
            &key,
        );
    }
    buf.set_stringn(hx, spec.y, "]", 1, div_style);
    hints_w
}
