use crate::persistence::Theme;
use ratatui::{
    Frame,
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier},
};
use std::borrow::Cow;
use std::cell::RefCell;
use std::sync::{LazyLock, RwLock};

pub(in crate::ui) const SURFACE: Color = Color::Rgb(21, 25, 28);
pub(in crate::ui) const RAISED: Color = Color::Rgb(40, 48, 53);
pub(in crate::ui) const TEXT: Color = Color::Rgb(229, 236, 236);
pub(in crate::ui) const MUTED: Color = Color::Rgb(169, 183, 186);
pub(in crate::ui) const DIVIDER: Color = Color::Rgb(102, 116, 120);
pub(in crate::ui) const FOCUS: Color = Color::Rgb(105, 221, 228);
pub(in crate::ui) const PLAYING: Color = Color::Rgb(121, 220, 164);
pub(in crate::ui) const SIGNAL_LOW: Color = Color::Rgb(82, 117, 101);
pub(in crate::ui) const PLAYING_ROW: Color = Color::Rgb(33, 52, 49);
// Focus-tinted selected-row background (16% from SURFACE toward FOCUS).
// Mapped onto each theme's SURFACE -> FOCUS axis by `themed_scalar`.
pub(in crate::ui) const SELECTED_ROW: Color = Color::Rgb(34, 56, 60);
pub(in crate::ui) const WARNING: Color = Color::Rgb(255, 208, 128);
pub(in crate::ui) const ERROR: Color = Color::Rgb(255, 135, 145);
pub(in crate::ui) const INFO: Color = Color::Rgb(157, 215, 225);

const CLASSIC: [Color; 12] = [
    SURFACE,
    RAISED,
    TEXT,
    MUTED,
    DIVIDER,
    FOCUS,
    PLAYING,
    SIGNAL_LOW,
    PLAYING_ROW,
    WARNING,
    ERROR,
    INFO,
];
const RETROWAVE: [Color; 12] = [
    Color::Rgb(17, 11, 34),
    Color::Rgb(36, 25, 70),
    Color::Rgb(244, 238, 255),
    Color::Rgb(167, 153, 204),
    Color::Rgb(118, 92, 165),
    Color::Rgb(45, 226, 230),
    Color::Rgb(255, 64, 178),
    Color::Rgb(148, 0, 211),
    Color::Rgb(46, 16, 68),
    Color::Rgb(255, 144, 31),
    Color::Rgb(255, 41, 117),
    Color::Rgb(78, 146, 255),
];
const VAPORWAVE: [Color; 12] = [
    Color::Rgb(28, 18, 46),
    Color::Rgb(52, 34, 82),
    Color::Rgb(249, 238, 250),
    Color::Rgb(199, 178, 214),
    Color::Rgb(138, 105, 170),
    Color::Rgb(255, 113, 206),
    Color::Rgb(5, 255, 161),
    Color::Rgb(185, 103, 255),
    Color::Rgb(43, 42, 76),
    Color::Rgb(255, 251, 150),
    Color::Rgb(255, 122, 158),
    Color::Rgb(1, 205, 254),
];
const CYBERPUNK: [Color; 12] = [
    Color::Rgb(10, 13, 20),
    Color::Rgb(24, 32, 48),
    Color::Rgb(226, 232, 240),
    Color::Rgb(148, 163, 184),
    Color::Rgb(94, 112, 144),
    Color::Rgb(252, 238, 10),
    Color::Rgb(0, 240, 255),
    Color::Rgb(14, 116, 144),
    Color::Rgb(20, 38, 52),
    Color::Rgb(255, 159, 28),
    Color::Rgb(255, 66, 100),
    Color::Rgb(56, 189, 248),
];
const VFD_PHOSPHOR: [Color; 12] = [
    Color::Rgb(8, 13, 14),
    Color::Rgb(22, 34, 36),
    Color::Rgb(234, 248, 245),
    Color::Rgb(136, 178, 174),
    Color::Rgb(78, 122, 120),
    Color::Rgb(46, 235, 230),
    Color::Rgb(52, 242, 178),
    Color::Rgb(38, 144, 142),
    Color::Rgb(16, 40, 39),
    Color::Rgb(255, 214, 58),
    Color::Rgb(255, 74, 58),
    Color::Rgb(92, 206, 255),
];

fn channels(color: Color) -> [f32; 3] {
    match color {
        Color::Rgb(r, g, b) => [f32::from(r), f32::from(g), f32::from(b)],
        _ => [0.0; 3],
    }
}

fn themed_scalar(r: u8, g: u8, b: u8, palette: &[Color; 12]) -> Color {
    let source = [f32::from(r), f32::from(g), f32::from(b)];
    let base = channels(SURFACE);
    let mut closest = (f32::INFINITY, 1usize, 0.0_f32);
    for (index, anchor) in CLASSIC.iter().enumerate().skip(1) {
        let end = channels(*anchor);
        let direction = [end[0] - base[0], end[1] - base[1], end[2] - base[2]];
        let length =
            direction[0] * direction[0] + direction[1] * direction[1] + direction[2] * direction[2];
        let t = (((source[0] - base[0]) * direction[0]
            + (source[1] - base[1]) * direction[1]
            + (source[2] - base[2]) * direction[2])
            / length)
            .clamp(0.0, 1.0);
        let d0 = source[0] - base[0] - t * direction[0];
        let d1 = source[1] - base[1] - t * direction[1];
        let d2 = source[2] - base[2] - t * direction[2];
        let distance = d0 * d0 + d1 * d1 + d2 * d2;
        if distance < closest.0 {
            closest = (distance, index, t);
        }
    }
    let start = channels(palette[0]);
    let end = channels(palette[closest.1]);
    let out_r = (start[0] + closest.2 * (end[0] - start[0]))
        .round()
        .clamp(0.0, 255.0) as u8;
    let out_g = (start[1] + closest.2 * (end[1] - start[1]))
        .round()
        .clamp(0.0, 255.0) as u8;
    let out_b = (start[2] + closest.2 * (end[2] - start[2]))
        .round()
        .clamp(0.0, 255.0) as u8;
    Color::Rgb(out_r, out_g, out_b)
}

fn themed(color: Color, palette: &[Color; 12]) -> Color {
    let Color::Rgb(r, g, b) = color else {
        return color;
    };
    if let Some(index) = CLASSIC.iter().position(|anchor| *anchor == color) {
        return palette[index];
    }
    themed_scalar(r, g, b, palette)
}

type CustomPaletteEntry = ([Color; 12], Box<[[u8; 3]; 256]>);
static CUSTOM_PALETTE: RwLock<Option<CustomPaletteEntry>> = RwLock::new(None);

pub fn builtin_palette(theme: Theme) -> [Color; 12] {
    palette_for(theme).copied().unwrap_or(CLASSIC)
}

pub fn set_custom_palette(palette: Option<[Color; 12]>) {
    let next = palette.map(|pal| {
        let lut = Box::new(build_spectro_lut_from_palette(&pal));
        (pal, lut)
    });
    if let Ok(mut guard) = CUSTOM_PALETTE.write() {
        *guard = next;
    }
}

fn effective_palette(theme: Theme) -> Option<[Color; 12]> {
    if let Ok(guard) = CUSTOM_PALETTE.read()
        && let Some((pal, _)) = guard.as_ref()
    {
        return Some(*pal);
    }
    palette_for(theme).copied()
}

fn palette_for(theme: Theme) -> Option<&'static [Color; 12]> {
    match theme {
        Theme::Classic => None,
        Theme::RetroWave => Some(&RETROWAVE),
        Theme::Vaporwave => Some(&VAPORWAVE),
        Theme::Cyberpunk => Some(&CYBERPUNK),
        Theme::VfdPhosphor => Some(&VFD_PHOSPHOR),
    }
}

fn apply_buffer_theme(buf: &mut Buffer, palette: &[Color; 12]) {
    let mut last_fg = (Color::Reset, Color::Reset);
    let mut last_bg = (Color::Reset, Color::Reset);
    let mut last_ul = (Color::Reset, Color::Reset);
    for cell in &mut buf.content {
        if matches!(cell.fg, Color::Rgb(..)) {
            cell.fg = if cell.fg == last_fg.0 {
                last_fg.1
            } else {
                let out = themed(cell.fg, palette);
                last_fg = (cell.fg, out);
                out
            };
        }
        if matches!(cell.bg, Color::Rgb(..)) {
            cell.bg = if cell.bg == last_bg.0 {
                last_bg.1
            } else {
                let out = themed(cell.bg, palette);
                last_bg = (cell.bg, out);
                out
            };
        }
        if matches!(cell.underline_color, Color::Rgb(..)) {
            cell.underline_color = if cell.underline_color == last_ul.0 {
                last_ul.1
            } else {
                let out = themed(cell.underline_color, palette);
                last_ul = (cell.underline_color, out);
                out
            };
        }
    }
}

fn apply_buffer_wipe(
    buf: &mut Buffer,
    area: Rect,
    next_pal: Option<&[Color; 12]>,
    prev_pal: Option<&[Color; 12]>,
    progress: f32,
) {
    let denom = (f32::from(area.width) + 2.0 * f32::from(area.height)).max(1.0);
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            let diag = (f32::from(x - area.x) + 2.0 * f32::from(y - area.y)) / denom;
            let Some(palette) = (if diag <= progress { next_pal } else { prev_pal }) else {
                continue;
            };
            if let Some(cell) = buf.cell_mut((x, y)) {
                if matches!(cell.fg, Color::Rgb(..)) {
                    cell.fg = themed(cell.fg, palette);
                }
                if matches!(cell.bg, Color::Rgb(..)) {
                    cell.bg = themed(cell.bg, palette);
                }
                if matches!(cell.underline_color, Color::Rgb(..)) {
                    cell.underline_color = themed(cell.underline_color, palette);
                }
            }
        }
    }
}

pub(in crate::ui) fn meter_lut() -> &'static [Color; 256] {
    static LUT: LazyLock<[Color; 256]> = LazyLock::new(|| {
        std::array::from_fn(|i| crate::ui::fx::meter_gradient_color(i as f32 / 255.0))
    });
    &LUT
}

pub(in crate::ui) fn spectro_lut() -> &'static [Color; 256] {
    static LUT: LazyLock<[Color; 256]> = LazyLock::new(|| {
        std::array::from_fn(|i| {
            let norm = i as f32 / 255.0;
            if norm < 0.35 {
                crate::ui::fx::lerp_color(SURFACE, SIGNAL_LOW, norm / 0.35)
            } else if norm < 0.70 {
                crate::ui::fx::lerp_color(SIGNAL_LOW, PLAYING, (norm - 0.35) / 0.35)
            } else if norm < 0.90 {
                crate::ui::fx::lerp_color(PLAYING, WARNING, (norm - 0.70) / 0.20)
            } else {
                crate::ui::fx::lerp_color(WARNING, ERROR, (norm - 0.90) / 0.10)
            }
        })
    });
    &LUT
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ThemeColors {
    pub surface: [u8; 3],
    pub raised: [u8; 3],
    pub text: [u8; 3],
    pub muted: [u8; 3],
    pub divider: [u8; 3],
    pub focus: [u8; 3],
    pub playing: [u8; 3],
    pub signal_low: [u8; 3],
    pub warning: [u8; 3],
    pub error: [u8; 3],
    pub info: [u8; 3],
}

const fn rgb_bytes(color: Color) -> [u8; 3] {
    match color {
        Color::Rgb(r, g, b) => [r, g, b],
        _ => [0, 0, 0],
    }
}

pub fn lerp_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        (f32::from(a[0]) + (f32::from(b[0]) - f32::from(a[0])) * t).round() as u8,
        (f32::from(a[1]) + (f32::from(b[1]) - f32::from(a[1])) * t).round() as u8,
        (f32::from(a[2]) + (f32::from(b[2]) - f32::from(a[2])) * t).round() as u8,
    ]
}

pub fn theme_colors(theme: Theme) -> ThemeColors {
    let pal = effective_palette(theme).unwrap_or(CLASSIC);
    palette_to_theme_colors(&pal)
}

fn palette_to_theme_colors(pal: &[Color; 12]) -> ThemeColors {
    ThemeColors {
        surface: rgb_bytes(pal[0]),
        raised: rgb_bytes(pal[1]),
        text: rgb_bytes(pal[2]),
        muted: rgb_bytes(pal[3]),
        divider: rgb_bytes(pal[4]),
        focus: rgb_bytes(pal[5]),
        playing: rgb_bytes(pal[6]),
        signal_low: rgb_bytes(pal[7]),
        warning: rgb_bytes(pal[9]),
        error: rgb_bytes(pal[10]),
        info: rgb_bytes(pal[11]),
    }
}

fn build_spectro_lut_from_palette(pal: &[Color; 12]) -> [[u8; 3]; 256] {
    let tc = palette_to_theme_colors(pal);
    let surface = Color::Rgb(tc.surface[0], tc.surface[1], tc.surface[2]);
    let signal_low = Color::Rgb(tc.signal_low[0], tc.signal_low[1], tc.signal_low[2]);
    let playing = Color::Rgb(tc.playing[0], tc.playing[1], tc.playing[2]);
    let warning = Color::Rgb(tc.warning[0], tc.warning[1], tc.warning[2]);
    let error = Color::Rgb(tc.error[0], tc.error[1], tc.error[2]);
    std::array::from_fn(|i| {
        let norm = i as f32 / 255.0;
        let c = if norm < 0.35 {
            crate::ui::fx::lerp_color(surface, signal_low, norm / 0.35)
        } else if norm < 0.70 {
            crate::ui::fx::lerp_color(signal_low, playing, (norm - 0.35) / 0.35)
        } else if norm < 0.90 {
            crate::ui::fx::lerp_color(playing, warning, (norm - 0.70) / 0.20)
        } else {
            crate::ui::fx::lerp_color(warning, error, (norm - 0.90) / 0.10)
        };
        rgb_bytes(c)
    })
}

fn build_spectro_lut_rgb(theme: Theme) -> [[u8; 3]; 256] {
    let pal = palette_for(theme).copied().unwrap_or(CLASSIC);
    build_spectro_lut_from_palette(&pal)
}

pub fn spectro_lut_rgb(theme: Theme) -> Cow<'static, [[u8; 3]; 256]> {
    if let Ok(guard) = CUSTOM_PALETTE.read()
        && let Some((_, lut)) = guard.as_ref()
    {
        return Cow::Owned(**lut);
    }
    static CLASSIC_LUT: LazyLock<[[u8; 3]; 256]> =
        LazyLock::new(|| build_spectro_lut_rgb(Theme::Classic));
    static RETROWAVE_LUT: LazyLock<[[u8; 3]; 256]> =
        LazyLock::new(|| build_spectro_lut_rgb(Theme::RetroWave));
    static VAPORWAVE_LUT: LazyLock<[[u8; 3]; 256]> =
        LazyLock::new(|| build_spectro_lut_rgb(Theme::Vaporwave));
    static CYBERPUNK_LUT: LazyLock<[[u8; 3]; 256]> =
        LazyLock::new(|| build_spectro_lut_rgb(Theme::Cyberpunk));
    static VFD_PHOSPHOR_LUT: LazyLock<[[u8; 3]; 256]> =
        LazyLock::new(|| build_spectro_lut_rgb(Theme::VfdPhosphor));
    Cow::Borrowed(match theme {
        Theme::Classic => &CLASSIC_LUT,
        Theme::RetroWave => &RETROWAVE_LUT,
        Theme::Vaporwave => &VAPORWAVE_LUT,
        Theme::Cyberpunk => &CYBERPUNK_LUT,
        Theme::VfdPhosphor => &VFD_PHOSPHOR_LUT,
    })
}

pub(in crate::ui) fn border_colors(theme: Theme) -> (Color, Color) {
    match effective_palette(theme) {
        None => (DIVIDER, FOCUS),
        Some(pal) => (themed(DIVIDER, &pal), themed(FOCUS, &pal)),
    }
}

pub(in crate::ui) fn apply_theme(frame: &mut Frame<'_>, theme: Theme) {
    apply_theme_wiped(frame, theme, None, 1.0);
}

pub(in crate::ui) fn apply_theme_wiped(
    frame: &mut Frame<'_>,
    theme: Theme,
    prev: Option<Theme>,
    progress: f32,
) {
    let next_pal = effective_palette(theme);
    let prev_pal = prev
        .filter(|&p| p != theme && progress < 1.0)
        .and_then(effective_palette);
    if next_pal.is_none() && prev_pal.is_none() {
        return;
    }
    if prev_pal.is_none() && (prev.is_none() || progress >= 1.0) {
        if let Some(ref palette) = next_pal {
            apply_buffer_theme(frame.buffer_mut(), palette);
        }
        return;
    }
    let area = frame.area();
    apply_buffer_wipe(
        frame.buffer_mut(),
        area,
        next_pal.as_ref(),
        prev_pal.as_ref(),
        progress,
    );
}

#[inline]
fn themed_cached(color: Color, palette: &[Color; 12], cache: &mut [(Color, Color); 256]) -> Color {
    let Color::Rgb(r, g, b) = color else {
        return color;
    };
    let slot = usize::from(r.wrapping_mul(31) ^ g.wrapping_mul(17) ^ b.wrapping_mul(13));
    let entry = &mut cache[slot];
    if entry.0 == color {
        return entry.1;
    }
    let out = themed_scalar_or_anchor(color, r, g, b, palette);
    *entry = (color, out);
    out
}

#[inline]
fn themed_scalar_or_anchor(color: Color, r: u8, g: u8, b: u8, palette: &[Color; 12]) -> Color {
    if let Some(index) = CLASSIC.iter().position(|anchor| *anchor == color) {
        return palette[index];
    }
    themed_scalar(r, g, b, palette)
}

fn apply_fused_post_pass(
    buf: &mut Buffer,
    palette: Option<&[Color; 12]>,
    border_emphasis: Option<(Color, Color)>,
    depth: ColorDepth,
    safe_glyphs: bool,
) {
    type ThemeCacheState = ([Color; 12], [(Color, Color); 256]);
    thread_local! {
        static THEME_CACHE: RefCell<ThemeCacheState> =
            const { RefCell::new((CLASSIC, [(Color::Reset, Color::Reset); 256])) };
    }
    THEME_CACHE.with(|cell| {
        let mut cache_guard = cell.borrow_mut();
        if let Some(pal) = palette
            && cache_guard.0 != *pal
        {
            cache_guard.0 = *pal;
            cache_guard.1 = [(Color::Reset, Color::Reset); 256];
        }
        let cache = &mut cache_guard.1;
        let mut last_fg = (Color::Reset, Color::Reset);
        let mut last_bg = (Color::Reset, Color::Reset);
        let mut last_ul = (Color::Reset, Color::Reset);
        for cell in &mut buf.content {
            if let Some(pal) = palette {
                if matches!(cell.fg, Color::Rgb(..)) {
                    cell.fg = if cell.fg == last_fg.0 {
                        last_fg.1
                    } else {
                        let out = themed_cached(cell.fg, pal, cache);
                        last_fg = (cell.fg, out);
                        out
                    };
                }
                if matches!(cell.bg, Color::Rgb(..)) {
                    cell.bg = if cell.bg == last_bg.0 {
                        last_bg.1
                    } else {
                        let out = themed_cached(cell.bg, pal, cache);
                        last_bg = (cell.bg, out);
                        out
                    };
                }
                if matches!(cell.underline_color, Color::Rgb(..)) {
                    cell.underline_color = if cell.underline_color == last_ul.0 {
                        last_ul.1
                    } else {
                        let out = themed_cached(cell.underline_color, pal, cache);
                        last_ul = (cell.underline_color, out);
                        out
                    };
                }
            }
            if let Some((focus, blended)) = border_emphasis
                && cell.fg == focus
                && cell.modifier.contains(Modifier::BOLD)
                && matches!(
                    cell.symbol(),
                    "┌" | "┐"
                        | "└"
                        | "┘"
                        | "╭"
                        | "╮"
                        | "╰"
                        | "╯"
                        | "│"
                        | "─"
                        | "├"
                        | "┤"
                        | "┬"
                        | "┴"
                        | "┼"
                )
            {
                cell.set_fg(blended);
            }
            if depth != ColorDepth::TrueColor {
                cell.fg = depth.map(cell.fg);
                cell.bg = depth.map(cell.bg);
                cell.underline_color = depth.map(cell.underline_color);
            }
            if safe_glyphs && let Some(replacement) = safe_glyph_for(cell.symbol()) {
                cell.set_symbol(replacement);
            }
        }
    });
}

pub(in crate::ui) fn apply_post_passes(
    frame: &mut Frame<'_>,
    theme: Theme,
    prev: Option<Theme>,
    progress: f32,
    emphasis: f32,
    color_depth: ColorDepth,
    safe_glyphs: bool,
) {
    let wiping = prev.is_some_and(|p| p != theme && progress < 1.0 && palette_for(p).is_some());
    let area = frame.area();
    if wiping || frame.buffer_mut().area != area {
        apply_theme_wiped(frame, theme, prev, progress);
        crate::ui::motion::paint(frame, emphasis, theme);
        color_depth.apply(frame);
        if safe_glyphs {
            apply_safe_glyphs(frame);
        }
        return;
    }

    let palette = effective_palette(theme);
    let border_emphasis = if emphasis < 1.0 {
        if let (Color::Rgb(fr, fg, fb), focus @ Color::Rgb(r, g, b)) = border_colors(theme) {
            let blend = |start: u8, end: u8| {
                (f32::from(start) * (1.0 - emphasis) + f32::from(end) * emphasis).round() as u8
            };
            Some((focus, Color::Rgb(blend(fr, r), blend(fg, g), blend(fb, b))))
        } else {
            None
        }
    } else {
        None
    };

    if palette.is_none()
        && border_emphasis.is_none()
        && color_depth == ColorDepth::TrueColor
        && !safe_glyphs
    {
        return;
    }

    apply_fused_post_pass(
        frame.buffer_mut(),
        palette.as_ref(),
        border_emphasis,
        color_depth,
        safe_glyphs,
    );
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorDepth {
    TrueColor,
    Ansi256,
    Ansi16,
    #[default]
    Default,
}

fn rgb_to_ansi256(r: u8, g: u8, b: u8) -> Color {
    const CUBE: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let nearest = |v: u8| -> usize {
        CUBE.iter()
            .enumerate()
            .min_by_key(|&(_, &c)| (i32::from(v) - i32::from(c)).abs())
            .map_or(0, |(i, _)| i)
    };
    let (ri, gi, bi) = (nearest(r), nearest(g), nearest(b));
    let (cr, cg, cb) = (CUBE[ri], CUBE[gi], CUBE[bi]);
    let cube_dist = (i32::from(r) - i32::from(cr)).pow(2)
        + (i32::from(g) - i32::from(cg)).pow(2)
        + (i32::from(b) - i32::from(cb)).pow(2);

    let avg = ((u16::from(r) + u16::from(g) + u16::from(b)) / 3) as i32;
    let gray_idx = ((avg - 8 + 5) / 10).clamp(0, 23) as u8;
    let gray_val = 8 + i32::from(gray_idx) * 10;
    let gray_dist = (i32::from(r) - gray_val).pow(2)
        + (i32::from(g) - gray_val).pow(2)
        + (i32::from(b) - gray_val).pow(2);

    if gray_dist < cube_dist {
        Color::Indexed(232 + gray_idx)
    } else {
        Color::Indexed(16 + 36 * (ri as u8) + 6 * (gi as u8) + (bi as u8))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalHints<'a> {
    pub is_windows: bool,
    pub term: Option<&'a str>,
    pub colorterm: Option<&'a str>,
    pub no_color: bool,
    pub clicolor: Option<&'a str>,
    pub wt_session: Option<&'a str>,
    pub term_program: Option<&'a str>,
    pub conemu_pid: Option<&'a str>,
    pub msystem: Option<&'a str>,
    pub vt_enabled: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalCapabilities {
    pub color_depth: ColorDepth,
    pub auto_ascii: bool,
    pub safe_glyphs: bool,
    pub synchronized_output: bool,
    pub low_bandwidth: bool,
}

impl TerminalCapabilities {
    pub fn detect(hints: &TerminalHints<'_>) -> Self {
        if !hints.is_windows {
            return Self {
                color_depth: ColorDepth::from_hints(
                    hints.term,
                    hints.colorterm,
                    hints.no_color,
                    hints.clicolor,
                ),
                auto_ascii: hints.no_color || hints.term == Some("dumb"),
                safe_glyphs: false,
                synchronized_output: true,
                low_bandwidth: false,
            };
        }

        if hints.no_color
            || hints.clicolor == Some("0")
            || hints
                .term
                .is_some_and(|t| matches!(t, "dumb" | "vt100") || t.contains("mono"))
        {
            return Self {
                color_depth: ColorDepth::Default,
                auto_ascii: true,
                safe_glyphs: false,
                synchronized_output: false,
                low_bandwidth: true,
            };
        }

        let is_mintty = hints
            .term_program
            .is_some_and(|tp| tp.eq_ignore_ascii_case("mintty"));
        let is_gpu_term_program = hints.term_program.is_some() && !is_mintty;
        let is_msys_console = is_mintty
            || (hints.msystem.is_some()
                && hints.wt_session.is_none()
                && !is_gpu_term_program
                && hints.conemu_pid.is_none());

        if is_msys_console {
            let color_depth = match ColorDepth::from_hints(
                hints.term,
                hints.colorterm,
                hints.no_color,
                hints.clicolor,
            ) {
                ColorDepth::Default => ColorDepth::Ansi256,
                other => other,
            };
            return Self {
                color_depth,
                auto_ascii: false,
                safe_glyphs: false,
                synchronized_output: false,
                low_bandwidth: true,
            };
        }

        let has_modern_marker = hints.wt_session.is_some()
            || is_gpu_term_program
            || hints.conemu_pid.is_some()
            || matches!(hints.colorterm, Some("truecolor" | "24bit"));
        let modern_term_env = hints.term.is_some_and(|t| {
            t.contains("256color")
                || t.starts_with("xterm")
                || t.starts_with("screen")
                || t.starts_with("tmux")
        });

        if has_modern_marker || modern_term_env {
            let color_depth = if has_modern_marker {
                ColorDepth::TrueColor
            } else {
                ColorDepth::from_hints(hints.term, hints.colorterm, hints.no_color, hints.clicolor)
            };
            return Self {
                color_depth,
                auto_ascii: false,
                safe_glyphs: false,
                synchronized_output: hints.wt_session.is_some() || is_gpu_term_program,
                low_bandwidth: !has_modern_marker,
            };
        }

        if hints.vt_enabled {
            Self {
                color_depth: ColorDepth::Ansi256,
                auto_ascii: false,
                safe_glyphs: true,
                synchronized_output: false,
                low_bandwidth: true,
            }
        } else {
            Self {
                color_depth: ColorDepth::Ansi16,
                auto_ascii: true,
                safe_glyphs: false,
                synchronized_output: false,
                low_bandwidth: true,
            }
        }
    }
}

pub fn safe_glyph_for(sym: &str) -> Option<&'static str> {
    if sym.is_ascii() {
        return None;
    }
    match sym {
        "╭" => Some("┌"),
        "╮" => Some("┐"),
        "╯" => Some("┘"),
        "╰" => Some("└"),
        "━" => Some("─"),
        "┃" => Some("│"),
        "┄" => Some("-"),
        "⏮" => Some("<"),
        "⏭" => Some(">"),
        "⏸" => Some("‖"),
        "▶" | "▸" => Some(">"),
        "⇄" => Some("S"),
        "↻" => Some("R"),
        "↩" | "↵" => Some("←"),
        "✓" => Some("+"),
        "★" => Some("*"),
        "▁" => Some("_"),
        "▂" | "▃" => Some("▄"),
        "▅" | "▆" | "▇" | "▉" | "▊" | "▋" => Some("█"),
        "▍" | "▎" | "▏" => Some("▌"),
        _ => {
            let mut chars = sym.chars();
            let ch = chars.next()?;
            if chars.next().is_some() || !('\u{2800}'..='\u{28FF}').contains(&ch) {
                return None;
            }
            let bits = (ch as u32) - 0x2800;
            let top = (bits & 0x1B) != 0;
            let bottom = (bits & 0xE4) != 0;
            Some(match (top, bottom) {
                (true, true) => "█",
                (true, false) => "▀",
                (false, true) => "▄",
                (false, false) => " ",
            })
        }
    }
}

pub(in crate::ui) fn apply_safe_glyphs(frame: &mut Frame<'_>) {
    let area = frame.area();
    let buf = frame.buffer_mut();
    if buf.area == area {
        for cell in &mut buf.content {
            if let Some(replacement) = safe_glyph_for(cell.symbol()) {
                cell.set_symbol(replacement);
            }
        }
        return;
    }
    for y in area.y..area.bottom() {
        for x in area.x..area.right() {
            if let Some(cell) = buf.cell_mut((x, y))
                && let Some(replacement) = safe_glyph_for(cell.symbol())
            {
                cell.set_symbol(replacement);
            }
        }
    }
}

impl ColorDepth {
    pub fn from_hints(
        term: Option<&str>,
        colorterm: Option<&str>,
        no_color: bool,
        clicolor: Option<&str>,
    ) -> Self {
        if no_color
            || clicolor == Some("0")
            || term.is_some_and(|term| matches!(term, "dumb" | "vt100") || term.contains("mono"))
        {
            return Self::Default;
        }
        if matches!(colorterm, Some("truecolor" | "24bit")) {
            return Self::TrueColor;
        }
        match term {
            Some(term) if term.contains("256color") => Self::Ansi256,
            Some(term)
                if term.starts_with("xterm")
                    || term.starts_with("screen")
                    || term.starts_with("tmux")
                    || term.starts_with("linux") =>
            {
                Self::Ansi16
            }
            _ => Self::Default,
        }
    }

    fn map(self, color: Color) -> Color {
        let Color::Rgb(r, g, b) = color else {
            return color;
        };
        match self {
            Self::TrueColor => color,
            Self::Ansi256 => rgb_to_ansi256(r, g, b),
            Self::Ansi16 | Self::Default => Color::Reset,
        }
    }

    pub(in crate::ui) fn apply(self, frame: &mut Frame<'_>) {
        if self == Self::TrueColor {
            return;
        }
        let area = frame.area();
        let buf = frame.buffer_mut();
        if buf.area == area {
            for cell in &mut buf.content {
                cell.fg = self.map(cell.fg);
                cell.bg = self.map(cell.bg);
                cell.underline_color = self.map(cell.underline_color);
            }
            return;
        }
        for y in area.y..area.bottom() {
            for x in area.x..area.right() {
                if let Some(cell) = buf.cell_mut((x, y)) {
                    cell.fg = self.map(cell.fg);
                    cell.bg = self.map(cell.bg);
                    cell.underline_color = self.map(cell.underline_color);
                }
            }
        }
    }
}
