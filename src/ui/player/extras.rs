//! Extended visualizers: 88-Key Piano Strip, Chromagram & Chord/Key Detector,
//! Vintage 1970s Analog Glass VU + EM84 Magic-Eye, and Demoscene Copperbars/Plasma.

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
};

use crate::{
    analysis::{
        analyzer::{BANDS, Levels},
        chroma::{PITCH_NAMES, detect_chord},
    },
    ui::{
        chrome::ink_flag,
        palette::{DIVIDER, ERROR, FOCUS, INFO, MUTED, PLAYING, TEXT, WARNING},
    },
};

/// All 52 white keys in A0..=C8 (MIDI 21..=108).
const WHITE_KEYS_88: [u8; 52] = [
    21, 23, 24, 26, 28, 29, 31, 33, 35, 36, 38, 40, 41, 43, 45, 47, 48, 50, 52, 53, 55, 57, 59,
    60, 62, 64, 65, 67, 69, 71, 72, 74, 76, 77, 79, 81, 83, 84, 86, 88, 89, 91, 93, 95, 96, 98,
    100, 101, 103, 105, 107, 108,
];

const CHANNEL_COLORS: [Color; 8] = [
    Color::Rgb(86, 211, 100),
    Color::Rgb(88, 166, 255),
    Color::Rgb(255, 190, 66),
    Color::Rgb(247, 129, 102),
    Color::Rgb(210, 168, 255),
    Color::Rgb(57, 211, 211),
    Color::Rgb(255, 123, 182),
    Color::Rgb(165, 214, 255),
];

fn is_black_key(midi: u8) -> bool {
    matches!(midi % 12, 1 | 3 | 6 | 8 | 10)
}

fn midi_note_name(midi: u8) -> String {
    let pc = usize::from(midi % 12);
    let oct = i32::from(midi / 12) - 1;
    format!("{}{oct}", PITCH_NAMES[pc])
}

/// Renders a live 88-key (A0..C8, MIDI 21..=108) piano keyboard strip with active
/// channel-colored pressed keys and an active note readout.
pub(super) fn render_keyboard(
    buf: &mut Buffer,
    area: Rect,
    active_notes: &[(u8, u8)], // (midi_pitch, channel_idx)
    ascii: bool,
) {
    if area.width < 16 || area.height < 4 {
        return;
    }
    let ink = |c: Color| ink_flag(ascii, c);

    // Map MIDI 0..128 -> active channel index
    let mut pressed = [None::<u8>; 128];
    for &(pitch, ch) in active_notes {
        if (21..=108).contains(&pitch) {
            pressed[usize::from(pitch)] = Some(ch);
        }
    }

    let all_whites = &WHITE_KEYS_88;
    let max_white_cols = usize::from(area.width.saturating_sub(2) / 2).max(7);
    let (start_w, visible_whites) = if all_whites.len() <= max_white_cols {
        (0usize, all_whites.len())
    } else {
        // Center around middle C4 (white index ~23)
        let center = 23usize;
        let half = max_white_cols / 2;
        let start = center
            .saturating_sub(half)
            .min(all_whites.len().saturating_sub(max_white_cols));
        (start, max_white_cols)
    };
    let whites = &all_whites[start_w..start_w + visible_whites];
    let key_width = 2u16;
    let total_w = (whites.len() as u16) * key_width;
    let x_origin = area.x + area.width.saturating_sub(total_w) / 2;
    let kb_h = area.height.saturating_sub(3).clamp(3, 8);
    let top_y = area.y + area.height.saturating_sub(kb_h + 2) / 2;
    let black_h = (kb_h * 3) / 5;

    // Header: active notes summary
    let mut active_list: Vec<u8> = active_notes
        .iter()
        .map(|&(p, _)| p)
        .filter(|&p| (21..=108).contains(&p))
        .collect();
    active_list.sort_unstable();
    active_list.dedup();
    let summary = if active_list.is_empty() {
        "88-Key Keyboard (A0–C8)  ·  Waiting for note triggers...".to_owned()
    } else {
        let names: Vec<String> = active_list.iter().take(10).map(|&p| midi_note_name(p)).collect();
        format!("88-Key Keyboard  ·  Active ({}): {}", active_list.len(), names.join(" "))
    };
    buf.set_stringn(
        area.x + 1,
        top_y.saturating_sub(1).max(area.y),
        &summary,
        usize::from(area.width.saturating_sub(2)),
        Style::default().fg(ink(INFO)).add_modifier(Modifier::BOLD),
    );

    let (w_idle, w_hit, b_idle, b_hit) = if ascii {
        ('|', '#', ':', '@')
    } else {
        ('░', '█', '▄', '▓')
    };

    for (wi, &midi_w) in whites.iter().enumerate() {
        let x = x_origin + (wi as u16) * key_width;
        let w_ch = pressed[usize::from(midi_w)];
        let w_color = w_ch.map_or(TEXT, |c| CHANNEL_COLORS[usize::from(c) % CHANNEL_COLORS.len()]);

        // Check if there's a sharp black key immediately above this white key
        let sharp = midi_w.saturating_add(1);
        let has_sharp = sharp <= 108 && is_black_key(sharp);
        let b_ch = if has_sharp {
            pressed[usize::from(sharp)]
        } else {
            None
        };
        let b_color = b_ch.map_or(MUTED, |c| CHANNEL_COLORS[usize::from(c) % CHANNEL_COLORS.len()]);

        for row in 0..kb_h {
            let y = top_y + row;
            if y >= area.bottom().saturating_sub(1) {
                break;
            }
            // Left cell of white key
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_char(if w_ch.is_some() { w_hit } else { w_idle })
                    .set_fg(ink(w_color));
            }
            // Right cell: black key in upper portion, white key in lower portion
            if let Some(cell) = buf.cell_mut((x + 1, y)) {
                if has_sharp && row < black_h {
                    cell.set_char(if b_ch.is_some() { b_hit } else { b_idle })
                        .set_fg(ink(b_color));
                } else {
                    cell.set_char(if w_ch.is_some() { w_hit } else { ' ' })
                        .set_fg(ink(w_color));
                }
            }
        }
        // Octave marker on C keys below keyboard
        let label_y = top_y + kb_h;
        if label_y < area.bottom() && midi_w.is_multiple_of(12) {
            let oct = i32::from(midi_w / 12) - 1;
            buf.set_string(
                x,
                label_y,
                format!("C{oct}"),
                Style::default().fg(ink(if w_ch.is_some() { FOCUS } else { MUTED })),
            );
        }
    }
}

/// Renders the 12-pitch-class live chromagram with chord + key recognition readout.
pub(super) fn render_chromagram(
    buf: &mut Buffer,
    area: Rect,
    chroma: &[f32; 12],
    key_estimate: Option<&str>,
    ascii: bool,
) {
    if area.width < 24 || area.height < 5 {
        return;
    }
    let ink = |c: Color| ink_flag(ascii, c);
    let chord = detect_chord(chroma);

    let chord_text = match &chord {
        Some(c) => format!("Chord: {} ({:.0}%)", c.name, c.confidence * 100.0),
        None => "Chord: --".to_owned(),
    };
    let key_text = match key_estimate {
        Some(k) => format!("Key: {k}"),
        None => "Key: analyzing...".to_owned(),
    };
    let header = format!(" {chord_text}   ·   {key_text}");
    buf.set_stringn(
        area.x,
        area.y,
        &header,
        usize::from(area.width),
        Style::default().fg(ink(FOCUS)).add_modifier(Modifier::BOLD),
    );

    let bar_top = area.y + 2;
    let bar_h = usize::from(area.height.saturating_sub(4)).max(1);
    let col_w = (area.width.saturating_sub(2) / 12).clamp(2, 6);
    let total_w = col_w * 12;
    let x_origin = area.x + area.width.saturating_sub(total_w) / 2;
    let (fill_ch, cap_ch, empty_ch) = if ascii {
        ('#', '=', '.')
    } else {
        ('█', '▀', '·')
    };

    let root_pc = chord.as_ref().map(|c| c.root);
    for pc in 0..12 {
        let energy = chroma[pc].clamp(0.0, 1.0);
        let filled = ((energy * bar_h as f32).round() as usize).min(bar_h);
        let is_root = root_pc == Some(pc);
        let x0 = x_origin + (pc as u16) * col_w;
        let bar_inner = col_w.saturating_sub(1).max(1);
        for row in 0..bar_h {
            let y = bar_top + row as u16;
            let from_bot = bar_h - 1 - row;
            let (ch, color) = if from_bot < filled {
                let c = if is_root {
                    FOCUS
                } else if energy > 0.75 {
                    PLAYING
                } else {
                    INFO
                };
                (if from_bot + 1 == filled { cap_ch } else { fill_ch }, c)
            } else {
                (empty_ch, DIVIDER)
            };
            for dx in 0..bar_inner {
                if let Some(cell) = buf.cell_mut((x0 + dx, y)) {
                    cell.set_char(ch).set_fg(ink(color));
                }
            }
        }
        let label_y = bar_top + bar_h as u16;
        if label_y < area.bottom() {
            buf.set_string(
                x0,
                label_y,
                format!("{:<2}", PITCH_NAMES[pc]),
                Style::default()
                    .fg(ink(if is_root { FOCUS } else { TEXT }))
                    .add_modifier(if is_root {
                        Modifier::BOLD
                    } else {
                        Modifier::empty()
                    }),
            );
        }
    }
}

/// Renders vintage 1970s warm-backlit Dual Analog Glass VU meters + an EM84 Magic-Eye tuning bar.
pub(super) fn render_analog_vu(
    buf: &mut Buffer,
    area: Rect,
    levels: Levels,
    session_peak: [f32; 2],
    ascii: bool,
) {
    if area.width < 26 || area.height < 6 {
        return;
    }
    let ink = |c: Color| ink_flag(ascii, c);
    let magic_eye_h = u16::from(area.height >= 9) * 2;
    let vu_h = area.height.saturating_sub(magic_eye_h);

    let half_w = area.width / 2;
    let left_rect = Rect::new(area.x, area.y, half_w.saturating_sub(1), vu_h);
    let right_rect = Rect::new(area.x + half_w, area.y, area.width - half_w, vu_h);

    draw_single_vu(buf, left_rect, "LEFT VU", levels.rms[0], session_peak[0], ascii);
    draw_single_vu(buf, right_rect, "RIGHT VU", levels.rms[1], session_peak[1], ascii);

    // EM84 Magic-Eye fluorescent dual-beam indicator at bottom
    if magic_eye_h > 0 {
        let eye_y = area.bottom().saturating_sub(1);
        let mono_lvl = ((levels.peak[0] + levels.peak[1]) * 0.5).clamp(0.0, 1.0);
        let eye_w = usize::from(area.width.saturating_sub(14)).max(8);
        let half = eye_w / 2;
        let beam = ((mono_lvl * half as f32).round() as usize).min(half);
        let (on_ch, off_ch) = if ascii { ('=', '-') } else { ('█', '░') };
        let mut bar = String::with_capacity(eye_w);
        for i in 0..half {
            bar.push(if i < beam { on_ch } else { off_ch });
        }
        for i in 0..half {
            let from_right = half - 1 - i;
            bar.push(if from_right < beam { on_ch } else { off_ch });
        }
        buf.set_string(
            area.x + 1,
            eye_y,
            "EM84 EYE [",
            Style::default().fg(ink(MUTED)),
        );
        buf.set_string(
            area.x + 11,
            eye_y,
            &bar,
            Style::default().fg(ink(if mono_lvl > 0.92 { ERROR } else { PLAYING })),
        );
        buf.set_string(
            area.x + 11 + bar.chars().count() as u16,
            eye_y,
            "]",
            Style::default().fg(ink(MUTED)),
        );
    }
}

fn draw_single_vu(
    buf: &mut Buffer,
    rect: Rect,
    label: &str,
    rms: f32,
    peak: f32,
    ascii: bool,
) {
    if rect.width < 12 || rect.height < 5 {
        return;
    }
    let ink = |c: Color| ink_flag(ascii, c);
    // Warm amber vintage dial tint
    let amber = if ascii {
        Color::Reset
    } else {
        Color::Rgb(245, 200, 110)
    };
    let db = if rms > 1e-4 {
        (20.0 * rms.log10()).clamp(-20.0, 3.0)
    } else {
        -20.0
    };
    let norm = ((db + 20.0) / 23.0).clamp(0.0, 1.0);
    let peak_db = if peak > 1e-4 {
        (20.0 * peak.log10()).clamp(-20.0, 3.0)
    } else {
        -20.0
    };

    buf.set_stringn(
        rect.x + 1,
        rect.y,
        format!("{label}  {db:+5.1} dB (Pk {peak_db:+4.1})"),
        usize::from(rect.width.saturating_sub(2)),
        Style::default().fg(amber).add_modifier(Modifier::BOLD),
    );

    // Scale labels across the top arc
    if rect.width >= 22 {
        buf.set_string(
            rect.x + 1,
            rect.y + 1,
            "-20  -10  -5   0",
            Style::default().fg(amber),
        );
        buf.set_string(
            rect.x + 18,
            rect.y + 1,
            "+3",
            Style::default().fg(ink(ERROR)).add_modifier(Modifier::BOLD),
        );
    }

    // Draw needle arc from bottom center pivot
    let pivot_x = rect.x as f32 + rect.width as f32 * 0.5;
    let pivot_y = (rect.bottom().saturating_sub(1)) as f32;
    let radius_x = (rect.width as f32 * 0.42).max(4.0);
    let radius_y = (rect.height.saturating_sub(3) as f32).max(2.0);

    // Static arc ticks
    let steps = 24;
    for i in 0..=steps {
        let f = i as f32 / steps as f32;
        let angle = std::f32::consts::PI * (0.82 - f * 0.64);
        let ax = (pivot_x + angle.cos() * radius_x).round() as u16;
        let ay = (pivot_y - angle.sin() * radius_y).round() as u16;
        if ax >= rect.x && ax < rect.right() && ay >= rect.y + 2 && ay < rect.bottom() {
            let tick_color = if f > 0.85 { ink(ERROR) } else { amber };
            if let Some(cell) = buf.cell_mut((ax, ay)) {
                cell.set_char(if ascii { '.' } else { '·' }).set_fg(tick_color);
            }
        }
    }

    // Moving needle ray
    let needle_angle = std::f32::consts::PI * (0.82 - norm * 0.64);
    let tip_x = pivot_x + needle_angle.cos() * radius_x;
    let tip_y = pivot_y - needle_angle.sin() * radius_y;
    let ray_steps = (radius_x.max(radius_y) * 2.0) as usize;
    let needle_color = if norm > 0.85 { ink(ERROR) } else { ink(FOCUS) };
    let needle_char = if ascii {
        if norm < 0.35 {
            '\\'
        } else if norm > 0.65 {
            '/'
        } else {
            '|'
        }
    } else if norm < 0.35 {
        '╲'
    } else if norm > 0.65 {
        '╱'
    } else {
        '│'
    };
    for s in 1..=ray_steps.max(4) {
        let t = s as f32 / ray_steps.max(4) as f32;
        let rx = (pivot_x + (tip_x - pivot_x) * t).round() as u16;
        let ry = (pivot_y + (tip_y - pivot_y) * t).round() as u16;
        if rx >= rect.x && rx < rect.right() && ry >= rect.y + 2 && ry < rect.bottom()
            && let Some(cell) = buf.cell_mut((rx, ry))
        {
            cell.set_char(needle_char).set_fg(needle_color);
        }
    }
    let px = pivot_x.round() as u16;
    let py = pivot_y.round() as u16;
    if px >= rect.x && px < rect.right() && py < rect.bottom()
        && let Some(cell) = buf.cell_mut((px, py))
    {
        cell.set_char(if ascii { 'o' } else { '●' }).set_fg(amber);
    }
}

/// Renders classic Amiga/VGA beat-synced Copperbars + Plasma sine interference.
/// Respects `reduced_motion` by freezing phase to a calm harmonic gradient.
pub(super) fn render_demoscene(
    buf: &mut Buffer,
    area: Rect,
    bands_db: &[f32; BANDS],
    levels: Levels,
    phase_secs: f32,
    reduced_motion: bool,
    ascii: bool,
) {
    if area.width < 8 || area.height < 4 {
        return;
    }
    let bass = ((bands_db[1..8].iter().sum::<f32>() / 7.0 + 72.0) / 72.0).clamp(0.0, 1.0);
    let mid = ((bands_db[12..28].iter().sum::<f32>() / 16.0 + 72.0) / 72.0).clamp(0.0, 1.0);
    let treble = ((bands_db[36..56].iter().sum::<f32>() / 20.0 + 72.0) / 72.0).clamp(0.0, 1.0);
    let energy = ((levels.rms[0] + levels.rms[1]) * 0.5).clamp(0.0, 1.0);
    let t = if reduced_motion { 0.0 } else { phase_secs };

    let h = area.height as f32;
    let ramp: &[char] = if ascii {
        &[' ', '.', ':', '-', '=', '+', '*', '#', '%', '@']
    } else {
        &[' ', '·', '░', '▒', '▓', '█']
    };

    // 3 copperbar centers oscillating smoothly with bass/mid/treble
    let bar_y = [
        h * (0.25 + 0.18 * (t * 1.4 + bass * 2.0).sin()),
        h * (0.50 + 0.20 * (t * 1.9 + 2.1 + mid * 2.0).sin()),
        h * (0.75 + 0.18 * (t * 2.3 + 4.2 + treble * 2.0).sin()),
    ];

    let col_count = usize::from(area.width);
    std::thread_local! {
        static WAVE1_SCRATCH: std::cell::RefCell<Vec<f32>> = const { std::cell::RefCell::new(Vec::new()) };
    }
    WAVE1_SCRATCH.with(|cell| {
        let mut wave1_lut = cell.borrow_mut();
        wave1_lut.clear();
        wave1_lut.reserve(col_count);
        for col in 0..col_count {
            wave1_lut.push((col as f32 * 0.14 + t * 2.2).sin());
        }
        let inv_copper_w = 1.0 / (2.2 + bass * 2.5);
        let energy_scale = 0.45 + energy * 0.55;
        let ramp_max = (ramp.len() - 1) as f32;

        for row in 0..area.height {
            let y = area.y + row;
            let rf = row as f32;
            let mut copper = 0.0_f32;
            for &by in &bar_y {
                let d = (rf - by).abs();
                copper = copper.max((1.0 - d * inv_copper_w).max(0.0));
            }
            let wave2 = (rf * 0.28 - t * 1.7 + mid * 3.0).cos();
            let rf_phase = rf * 0.16 + t * 1.3;
            let copper_term = copper * 0.75;
            for col in 0..col_count {
                let x = area.x + col as u16;
                let wave1 = wave1_lut[col];
                let wave3 = (col as f32 * 0.09 + rf_phase).sin();
                let plasma = ((wave1 + wave2 + wave3) * (1.0 / 3.0)) * 0.5 + 0.5;
                let intensity = (plasma * energy_scale + copper_term).clamp(0.0, 1.0);
                let idx = ((intensity * ramp_max).round() as usize).min(ramp.len() - 1);
                let color = if ascii {
                    Color::Reset
                } else {
                    let r = ((0.5 + 0.5 * (intensity * 5.0 + t * 0.6).sin()) * 255.0) as u8;
                    let g =
                        ((0.5 + 0.5 * (intensity * 4.0 + 2.1 + copper * 2.0).sin()) * 255.0) as u8;
                    let b =
                        ((0.5 + 0.5 * (intensity * 3.5 + 4.2 + treble * 2.0).cos()) * 255.0) as u8;
                    Color::Rgb(r, g, b)
                };
                if let Some(cell) = buf.cell_mut((x, y)) {
                    cell.set_char(ramp[idx]).set_fg(color);
                }
            }
        }
    });

    // Clean top-left tag
    let tag = if reduced_motion {
        " DEMOSCENE (STATIC) "
    } else {
        " DEMOSCENE COPPER+PLASMA "
    };
    buf.set_stringn(
        area.x + 1,
        area.y,
        tag,
        usize::from(area.width.saturating_sub(2)),
        Style::default()
            .fg(ink_flag(ascii, WARNING))
            .add_modifier(Modifier::BOLD),
    );
}
