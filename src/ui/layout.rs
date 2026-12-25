use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Style},
};

use crate::persistence::UiDensity;
use crate::ui::{
    DIVIDER, FOCUS, INFO, PLAYING,
    chrome::{border_style, paint_line_chrome, render_bottom_border_chrome},
    legend,
};

/// Verbatim 7x81 backslanted 3D MODTRAK ASCII art (100% pure 7-bit ASCII).
pub(in crate::ui) const FULL_LOGO: [&str; 7] = [
    r#" _____ ______   ________  ________  _________  ________  ________  ___  __"#,
    r#"|\   _ \  _   \|\   __  \|\   ___ \|\___   ___\\   __  \|\   __  \|\  \|\  \"#,
    r#"\ \  \\\__\ \  \ \  \|\  \ \  \_|\ \|___ \  \_\ \  \|\  \ \  \|\  \ \  \/  /|_"#,
    r#" \ \  \\|__| \  \ \  \\\  \ \  \ \\ \   \ \  \ \ \   _  _\ \   __  \ \   ___  \"#,
    r#"  \ \  \    \ \  \ \  \\\  \ \  \_\\ \   \ \  \ \ \  \\  \\ \  \ \  \ \  \\ \  \"#,
    r#"   \ \__\    \ \__\ \_______\ \_______\   \ \__\ \ \__\\ _\\ \__\ \__\ \__\\ \__\"#,
    r#"    \|__|     \|__|\|_______|\|_______|    \|__|  \|__|\|__|\|__|\|__|\|__| \|__|"#,
];
pub(in crate::ui) const FULL_LOGO_WIDTH: u16 = 81;

/// Matching 6x77 South-East extruded companion MODTRAK logo for medium-width terminals (114..139 cols).
pub(in crate::ui) const COMPACT_LOGO: [&str; 6] = [
    r#" ____ ____     _____     ____       _______    _____     _____     __  __"#,
    r#"|\  _ \  _ \  |\  _ \   |\  _ \    |\__  __\  |\  _ \   |\  _ \   |\ \|\ \"#,
    r#"\ \ \\\_\ \ \ \ \ \|\ \ \ \ \_|\ \ \|__ \ \_\ \ \ \|\ \ \ \ \|\ \ \ \ \/ /|_"#,
    r#" \ \ \|_| \ \  \ \ \|\ \ \ \ \ \\ \     \ \ \  \ \  _ _\ \ \  __ \ \ \  __  \"#,
    r#"  \ \_\  \ \_\  \ \____\  \ \_____\      \ \_\  \ \_\ \_\ \ \_\ \_\ \ \_\ \_\"#,
    r#"   \|__|  \|__|  \|____|   \|_____|       \|_|   \|_| \|_| \|_|\|_|  \|_|\|_|"#,
];
pub(in crate::ui) const COMPACT_LOGO_WIDTH: u16 = 77;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::ui) enum LogoVariant {
    Full,
    Compact,
    None,
}

#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct ChassisLayout {
    pub area: Rect,
    pub deck: Rect,
    pub divider_y: u16,
    pub body: Rect,
    pub top_x: u16,
    pub bend_x: u16,
    pub logo_x: u16,
    pub logo: LogoVariant,
    pub density: UiDensity,
}

impl ChassisLayout {
    /// Compute the pinned chamfered chassis layout when the terminal is tall/wide enough
    /// and the user has the pinned header deck enabled.
    pub(in crate::ui) fn compute(
        content: Rect,
        frame_area: Rect,
        visual_deck: bool,
        show_logo: bool,
        deck_scale: f32,
        density: UiDensity,
    ) -> Option<Self> {
        if (!visual_deck && deck_scale <= 0.05)
            || deck_scale <= 0.05
            || frame_area.width < 80
            || frame_area.height < 22
            || content.width < 80
            || content.height < 14
        {
            return None;
        }

        let (logo, base_deck_h, logo_w): (LogoVariant, u16, u16) = match density {
            UiDensity::Compact => {
                if !show_logo {
                    (LogoVariant::None, 4, 0)
                } else if content.width >= 114 && content.height >= 16 {
                    (LogoVariant::Compact, 5, COMPACT_LOGO_WIDTH)
                } else {
                    (LogoVariant::None, 4, 0)
                }
            }
            UiDensity::Relaxed if content.height >= 22 => {
                if !show_logo {
                    (LogoVariant::None, 7, 0)
                } else if content.width >= 140 {
                    (LogoVariant::Full, 8, FULL_LOGO_WIDTH)
                } else if content.width >= 114 {
                    (LogoVariant::Compact, 7, COMPACT_LOGO_WIDTH)
                } else {
                    (LogoVariant::None, 7, 0)
                }
            }
            UiDensity::Normal | UiDensity::Relaxed => {
                if !show_logo {
                    (LogoVariant::None, 5, 0)
                } else if content.width >= 140 && content.height >= 19 {
                    (LogoVariant::Full, 6, FULL_LOGO_WIDTH)
                } else if content.width >= 114 {
                    (LogoVariant::Compact, 5, COMPACT_LOGO_WIDTH)
                } else {
                    (LogoVariant::None, 5, 0)
                }
            }
        };
        let deck_h = if deck_scale >= 0.99 {
            base_deck_h
        } else {
            ((f32::from(base_deck_h) * deck_scale).round().max(1.0) as u16).min(base_deck_h)
        };

        let y_top = content.y;
        let divider_y = y_top.saturating_add(1).saturating_add(deck_h);
        let bot_y = content.bottom().saturating_sub(1);
        if divider_y.saturating_add(2) > bot_y {
            return None;
        }

        let right_edge = content.right().saturating_sub(1);
        let (logo_x, top_x, bend_x) = match logo {
            LogoVariant::Full | LogoVariant::Compact => {
                let lx = content.right().saturating_sub(2 + logo_w);
                let tx = lx.saturating_sub(5);
                let bx = tx.saturating_add(deck_h).min(right_edge);
                (lx, tx, bx)
            }
            LogoVariant::None => (right_edge, right_edge, right_edge),
        };

        let deck = Rect {
            x: content.x.saturating_add(1),
            y: y_top.saturating_add(1),
            width: top_x.saturating_sub(content.x.saturating_add(1)),
            height: deck_h,
        };
        let body = Rect {
            x: content.x.saturating_add(1),
            y: divider_y.saturating_add(1),
            width: content.width.saturating_sub(2),
            height: bot_y.saturating_sub(divider_y.saturating_add(1)),
        };

        Some(Self {
            area: content,
            deck,
            divider_y,
            body,
            top_x,
            bend_x,
            logo_x,
            logo,
            density,
        })
    }

    /// X coordinate on Row 0 that the nav bar's right-side `[SPLIT] <Theme>` label aligns to
    /// when a top-right logo notch is present (keeps the space above the logo clean).
    pub(in crate::ui) const fn nav_right_limit(&self) -> Option<u16> {
        match self.logo {
            LogoVariant::Full | LogoVariant::Compact => Some(self.top_x.saturating_add(1)),
            LogoVariant::None => None,
        }
    }

    /// Rect on `divider_y` strictly to the left of the cyan `╰` bend (for Visualizer mode pills).
    pub(in crate::ui) fn divider_left_rect(&self) -> Rect {
        let x = self.area.x.saturating_add(1);
        let end_x = match self.logo {
            LogoVariant::Full | LogoVariant::Compact => self.bend_x,
            LogoVariant::None => self.area.right().saturating_sub(1),
        };
        Rect {
            x,
            y: self.divider_y,
            width: end_x.saturating_sub(x),
            height: 1,
        }
    }

    pub(in crate::ui) fn logo_rect(&self) -> Option<Rect> {
        let (w, lines_len) = match self.logo {
            LogoVariant::Full => (FULL_LOGO_WIDTH, FULL_LOGO.len() as u16),
            LogoVariant::Compact => (COMPACT_LOGO_WIDTH, COMPACT_LOGO.len() as u16),
            LogoVariant::None => return None,
        };
        let avail_w = self.area.right().saturating_sub(self.logo_x).min(w);
        let band_h = self.divider_y.saturating_sub(self.area.y);
        let y_off = band_h.saturating_sub(lines_len) / 2;
        let h = band_h.saturating_sub(y_off).min(lines_len);
        (avail_w > 0 && h > 0).then_some(Rect::new(
            self.logo_x,
            self.area.y.saturating_add(y_off),
            avail_w,
            h,
        ))
    }

    pub(in crate::ui) fn meta_rect(&self) -> Rect {
        let inner = crate::ui::density::deck_inner(self.deck, self.density);
        let (scope_w, left_pad, mid_gap) = crate::ui::density::deck_geometry(inner, self.density);
        let x = inner.x.saturating_add(left_pad + scope_w + mid_gap);
        Rect::new(x, inner.y, inner.right().saturating_sub(x), inner.height)
    }
}

/// Pulses the continuous chassis accent contour (top edge, chamfer slant, and logo ledge)
/// in lockstep on `row % 4 == 0` beats.
pub(in crate::ui) fn paint_slant_pulse(
    buf: &mut Buffer,
    layout: ChassisLayout,
    pulse: f32,
    ascii: bool,
) {
    if ascii || pulse <= 0.01 || matches!(layout.logo, LogoVariant::None) {
        return;
    }
    let y_top = layout.area.y;
    let right_edge = layout.area.right().saturating_sub(1);
    let quantized = (pulse.clamp(0.0, 1.0) * 12.0).round() / 12.0;
    let color =
        crate::ui::fx::lerp_color(FOCUS, crate::ui::TEXT, (quantized * 0.65).clamp(0.0, 1.0));
    for x in layout.area.x..=layout.top_x.min(right_edge) {
        if let Some(cell) = buf.cell_mut((x, y_top))
            && matches!(cell.symbol(), "╭" | "─" | "━" | "╮")
        {
            cell.set_fg(color);
        }
    }
    for y in y_top.saturating_add(1)..layout.divider_y {
        let step = y.saturating_sub(y_top.saturating_add(1));
        let left_x = layout.top_x.saturating_add(step);
        for x in [left_x, left_x.saturating_add(1)] {
            if x < right_edge
                && let Some(cell) = buf.cell_mut((x, y))
            {
                cell.set_fg(color);
            }
        }
    }
    for x in layout.bend_x..=right_edge {
        if let Some(cell) = buf.cell_mut((x, layout.divider_y))
            && matches!(cell.symbol(), "╰" | "─" | "━" | "╮" | "┤" | "┬" | "┼")
        {
            cell.set_fg(color);
        }
    }
}

#[derive(Clone, Copy)]
struct Glyphs {
    tl: &'static str,
    tr: &'static str,
    bl: &'static str,
    br: &'static str,
    h: &'static str,
    v: &'static str,
    t_left: &'static str,
    t_right: &'static str,
    t_down: &'static str,
    cross: &'static str,
}

const fn glyphs(ascii: bool) -> Glyphs {
    if ascii {
        Glyphs {
            tl: "+",
            tr: "+",
            bl: "+",
            br: "+",
            h: "-",
            v: "|",
            t_left: "+",
            t_right: "+",
            t_down: "+",
            cross: "+",
        }
    } else {
        Glyphs {
            tl: "╭",
            tr: "╮",
            bl: "╰",
            br: "╯",
            h: "─",
            v: "│",
            t_left: "├",
            t_right: "┤",
            t_down: "┬",
            cross: "┼",
        }
    }
}

fn put(buf: &mut Buffer, x: u16, y: u16, sym: &str, style: Style) {
    if let Some(cell) = buf.cell_mut((x, y)) {
        cell.set_symbol(sym).set_style(style);
    }
}

fn render_top_and_slant(
    buf: &mut Buffer,
    layout: ChassisLayout,
    ascii: bool,
    top_title: &str,
    top_right_badge: Option<(&str, Color)>,
) {
    let g = glyphs(ascii);
    let focus_st = border_style(ascii, FOCUS, true);
    let area = layout.area;
    let y_top = area.y;
    let right_edge = area.right().saturating_sub(1);

    put(buf, area.x, y_top, g.tl, focus_st);
    for x in area.x.saturating_add(1)..layout.top_x {
        put(buf, x, y_top, g.h, focus_st);
    }
    put(buf, layout.top_x, y_top, g.tr, focus_st);

    let top_span = layout.top_x.saturating_sub(area.x.saturating_add(3));
    if top_span > 0 {
        paint_line_chrome(
            buf,
            ascii,
            y_top,
            area.x.saturating_add(2),
            layout.top_x.saturating_sub(1),
            top_title,
            top_right_badge,
        );
    }

    for y in y_top.saturating_add(1)..layout.divider_y {
        put(buf, area.x, y, g.v, focus_st);
        match layout.logo {
            LogoVariant::Full | LogoVariant::Compact => {
                let step = y.saturating_sub(y_top.saturating_add(1));
                let left_x = layout.top_x.saturating_add(step);
                let next_x = left_x.saturating_add(1);
                if ascii {
                    if next_x < right_edge {
                        put(buf, next_x, y, "\\", focus_st);
                    }
                } else {
                    if left_x < right_edge {
                        put(buf, left_x, y, g.bl, focus_st);
                    }
                    if next_x < right_edge {
                        put(buf, next_x, y, g.tr, focus_st);
                    }
                }
            }
            LogoVariant::None => {
                put(buf, right_edge, y, g.v, focus_st);
            }
        }
    }

    render_logo(buf, layout, ascii);
}

fn render_logo(buf: &mut Buffer, layout: ChassisLayout, ascii: bool) {
    let lines: &[&str] = match layout.logo {
        LogoVariant::Full => &FULL_LOGO,
        LogoVariant::Compact => &COMPACT_LOGO,
        LogoVariant::None => return,
    };
    let y_top = layout.area.y;
    let band_h = layout.divider_y.saturating_sub(y_top);
    let y_off = band_h.saturating_sub(lines.len() as u16) / 2;
    let right_limit = layout.area.right();

    for (row_idx, line) in lines.iter().enumerate() {
        let y = y_top.saturating_add(y_off).saturating_add(row_idx as u16);
        if y >= layout.divider_y {
            break;
        }
        let color = match layout.logo {
            LogoVariant::Full => match row_idx {
                0..=3 => FOCUS,
                4 => INFO,
                _ => PLAYING,
            },
            LogoVariant::Compact => match row_idx {
                0..=2 => FOCUS,
                3 => INFO,
                _ => PLAYING,
            },
            LogoVariant::None => FOCUS,
        };
        let style = if ascii {
            Style::default()
        } else {
            Style::default().fg(color)
        };
        let mut sym_buf = [0u8; 4];
        for (col_idx, ch) in line.chars().enumerate() {
            if ch == ' ' {
                continue;
            }
            let x = layout.logo_x.saturating_add(col_idx as u16);
            if x >= right_limit {
                break;
            }
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_symbol(ch.encode_utf8(&mut sym_buf))
                    .set_style(style);
            }
        }
    }
}

pub(in crate::ui) struct SingleChassisSpec<'a> {
    pub top_title: &'a str,
    pub top_right_badge: Option<(&'a str, Color)>,
    pub divider_title: Option<&'a str>,
    pub divider_badge: Option<(&'a str, Color)>,
    pub left_bottom: Option<(&'a str, Color)>,
    pub center_bottom: Option<(&'a str, Color)>,
    pub hints: &'a [(&'a str, &'a str)],
}

pub(in crate::ui) fn render_single_chassis(
    buf: &mut Buffer,
    layout: ChassisLayout,
    ascii: bool,
    spec: &SingleChassisSpec<'_>,
) {
    let g = glyphs(ascii);
    let focus_st = border_style(ascii, FOCUS, true);
    let div_st = border_style(ascii, DIVIDER, false);
    let area = layout.area;
    let right_edge = area.right().saturating_sub(1);
    let bot_y = area.bottom().saturating_sub(1);

    render_top_and_slant(buf, layout, ascii, spec.top_title, spec.top_right_badge);

    put(buf, area.x, layout.divider_y, g.t_left, focus_st);
    match layout.logo {
        LogoVariant::Full | LogoVariant::Compact => {
            for x in area.x.saturating_add(1)..layout.bend_x {
                put(buf, x, layout.divider_y, g.h, div_st);
            }
            put(buf, layout.bend_x, layout.divider_y, g.bl, focus_st);
            for x in layout.bend_x.saturating_add(1)..right_edge {
                put(buf, x, layout.divider_y, g.h, focus_st);
            }
            put(buf, right_edge, layout.divider_y, g.tr, focus_st);

            if let Some(title) = spec.divider_title {
                paint_line_chrome(
                    buf,
                    ascii,
                    layout.divider_y,
                    area.x.saturating_add(2),
                    layout.bend_x.saturating_sub(1),
                    title,
                    None,
                );
            }
            if let Some((badge, color)) = spec.divider_badge {
                paint_line_chrome(
                    buf,
                    ascii,
                    layout.divider_y,
                    layout.bend_x.saturating_add(2),
                    right_edge.saturating_sub(1),
                    "",
                    Some((badge, color)),
                );
            }
        }
        LogoVariant::None => {
            for x in area.x.saturating_add(1)..right_edge {
                put(buf, x, layout.divider_y, g.h, div_st);
            }
            put(buf, right_edge, layout.divider_y, g.t_right, focus_st);
            if spec.divider_title.is_some() || spec.divider_badge.is_some() {
                paint_line_chrome(
                    buf,
                    ascii,
                    layout.divider_y,
                    area.x.saturating_add(2),
                    right_edge.saturating_sub(1),
                    spec.divider_title.unwrap_or(""),
                    spec.divider_badge,
                );
            }
        }
    }

    for y in layout.divider_y.saturating_add(1)..bot_y {
        put(buf, area.x, y, g.v, focus_st);
        put(buf, right_edge, y, g.v, focus_st);
    }
    put(buf, area.x, bot_y, g.bl, focus_st);
    for x in area.x.saturating_add(1)..right_edge {
        put(buf, x, bot_y, g.h, focus_st);
    }
    put(buf, right_edge, bot_y, g.br, focus_st);

    let hints = legend::offer(spec.hints, true, layout.deck, layout.density);
    render_bottom_border_chrome(
        buf,
        ascii,
        area,
        spec.left_bottom,
        spec.center_bottom,
        layout.density,
        hints,
    );
}

#[derive(Clone, Copy, Debug)]
pub(in crate::ui) struct SplitChassisRects {
    pub left_area: Rect,
    pub left_inner: Rect,
    pub right_area: Rect,
    pub right_inner: Rect,
}

pub(in crate::ui) struct SplitPaneSpec<'a> {
    pub title: &'a str,
    pub badge: Option<(&'a str, Color)>,
    pub bottom: Option<(&'a str, Color)>,
    pub hints: &'a [(&'a str, &'a str)],
}

pub(in crate::ui) struct SplitChassisSpec<'a> {
    pub top_title: &'a str,
    pub top_right_badge: Option<(&'a str, Color)>,
    pub left_w: u16,
    pub gutter_w: u16,
    pub left_focused: bool,
    pub left: SplitPaneSpec<'a>,
    pub right: SplitPaneSpec<'a>,
}

pub(in crate::ui) fn render_split_chassis(
    buf: &mut Buffer,
    layout: ChassisLayout,
    ascii: bool,
    spec: &SplitChassisSpec<'_>,
) -> SplitChassisRects {
    let g = glyphs(ascii);
    let focus_st = border_style(ascii, FOCUS, true);
    let div_st = border_style(ascii, DIVIDER, false);
    let left_st = if spec.left_focused { focus_st } else { div_st };
    let right_st = if spec.left_focused { div_st } else { focus_st };

    let area = layout.area;
    let right_edge = area.right().saturating_sub(1);
    let bot_y = area.bottom().saturating_sub(1);
    let left_right_x = area.x.saturating_add(spec.left_w.saturating_sub(1));
    let right_left_x = area
        .x
        .saturating_add(spec.left_w)
        .saturating_add(spec.gutter_w);

    render_top_and_slant(buf, layout, ascii, spec.top_title, spec.top_right_badge);

    let has_slant = layout.logo != LogoVariant::None;
    put(buf, area.x, layout.divider_y, g.t_left, left_st);
    for x in area.x.saturating_add(1)..right_edge {
        let on_ledge = has_slant && x > layout.bend_x;
        let is_bend = has_slant && x == layout.bend_x;
        let is_left_join = x == left_right_x;
        let is_right_join = x == right_left_x;
        let (sym, st) = if is_bend && (is_left_join || is_right_join) {
            (g.cross, focus_st)
        } else if is_bend {
            (g.bl, focus_st)
        } else if is_left_join {
            (g.t_down, if on_ledge { focus_st } else { left_st })
        } else if is_right_join {
            (g.t_down, if on_ledge { focus_st } else { right_st })
        } else if on_ledge {
            (g.h, focus_st)
        } else if x < left_right_x {
            (g.h, left_st)
        } else if x > right_left_x {
            (g.h, right_st)
        } else {
            (g.h, div_st)
        };
        put(buf, x, layout.divider_y, sym, st);
    }
    put(
        buf,
        right_edge,
        layout.divider_y,
        if has_slant { g.tr } else { g.t_right },
        if has_slant { focus_st } else { right_st },
    );

    paint_line_chrome(
        buf,
        ascii,
        layout.divider_y,
        area.x.saturating_add(2),
        left_right_x.saturating_sub(1),
        spec.left.title,
        spec.left.badge,
    );

    if has_slant && layout.bend_x > right_left_x && layout.bend_x < right_edge.saturating_sub(2) {
        if layout.bend_x.saturating_sub(right_left_x) >= 18 {
            paint_line_chrome(
                buf,
                ascii,
                layout.divider_y,
                right_left_x.saturating_add(2),
                layout.bend_x.saturating_sub(1),
                spec.right.title,
                None,
            );
            if spec.right.badge.is_some() {
                paint_line_chrome(
                    buf,
                    ascii,
                    layout.divider_y,
                    layout.bend_x.saturating_add(2),
                    right_edge.saturating_sub(1),
                    "",
                    spec.right.badge,
                );
            }
        } else {
            paint_line_chrome(
                buf,
                ascii,
                layout.divider_y,
                layout.bend_x.saturating_add(2),
                right_edge.saturating_sub(1),
                spec.right.title,
                spec.right.badge,
            );
        }
    } else {
        paint_line_chrome(
            buf,
            ascii,
            layout.divider_y,
            right_left_x.saturating_add(2),
            right_edge.saturating_sub(1),
            spec.right.title,
            spec.right.badge,
        );
    }

    for y in layout.divider_y.saturating_add(1)..bot_y {
        put(buf, area.x, y, g.v, left_st);
        put(buf, left_right_x, y, g.v, left_st);
        put(buf, right_left_x, y, g.v, right_st);
        put(buf, right_edge, y, g.v, right_st);
    }

    put(buf, area.x, bot_y, g.bl, left_st);
    for x in area.x.saturating_add(1)..left_right_x {
        put(buf, x, bot_y, g.h, left_st);
    }
    put(buf, left_right_x, bot_y, g.br, left_st);

    put(buf, right_left_x, bot_y, g.bl, right_st);
    for x in right_left_x.saturating_add(1)..right_edge {
        put(buf, x, bot_y, g.h, right_st);
    }
    put(buf, right_edge, bot_y, g.br, right_st);

    let lower_y = layout.divider_y;
    let lower_h = area.bottom().saturating_sub(lower_y);
    let left_area = Rect {
        x: area.x,
        y: lower_y,
        width: spec.left_w,
        height: lower_h,
    };
    let right_area = Rect {
        x: right_left_x,
        y: lower_y,
        width: area.right().saturating_sub(right_left_x),
        height: lower_h,
    };
    let left_hints = legend::offer(
        spec.left.hints,
        spec.left_focused,
        layout.deck,
        layout.density,
    );
    let right_hints = legend::offer(
        spec.right.hints,
        !spec.left_focused,
        layout.deck,
        layout.density,
    );
    render_bottom_border_chrome(
        buf,
        ascii,
        left_area,
        spec.left.bottom,
        None,
        layout.density,
        left_hints,
    );
    render_bottom_border_chrome(
        buf,
        ascii,
        right_area,
        spec.right.bottom,
        None,
        layout.density,
        right_hints,
    );

    let body_y = layout.divider_y.saturating_add(1);
    let body_h = bot_y.saturating_sub(body_y);
    SplitChassisRects {
        left_area,
        left_inner: Rect {
            x: area.x.saturating_add(1),
            y: body_y,
            width: spec.left_w.saturating_sub(2),
            height: body_h,
        },
        right_area,
        right_inner: Rect {
            x: right_left_x.saturating_add(1),
            y: body_y,
            width: right_area.width.saturating_sub(2),
            height: body_h,
        },
    }
}
