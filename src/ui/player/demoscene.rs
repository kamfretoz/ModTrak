//! Classic Amiga/VGA audio-reactive demoscene effects.
//!
//! All colors use semantic `CLASSIC` palette anchors so `palette::apply_theme`
//! maps them cleanly to the active theme (Vaporwave, Retrowave, Cyberpunk, etc.).

use std::{collections::VecDeque, f32::consts::TAU, time::Instant};

use ratatui::{buffer::Buffer, layout::Rect, style::Color};

use crate::{
    analysis::analyzer::{BANDS, Levels},
    app::DemosceneMode,
    ui::palette::{
        DIVIDER, ERROR, FOCUS, INFO, MUTED, PLAYING, SIGNAL_LOW, SURFACE, TEXT, WARNING,
    },
};

const STAR_COUNT: usize = 110;
const TERRAIN_COLS: usize = 64;
const TERRAIN_DEPTH: usize = 18;

const UNICODE_RAMP: &[char] = &[' ', '·', '░', '▒', '▓', '█'];
const ASCII_RAMP: &[char] = &[' ', '.', ':', '-', '=', '+', '*', '#', '%', '@'];

/// Ordered semantic color ramp mapped to the active theme by `palette::apply_theme`.
const THEME_RAMP: [Color; 9] = [
    SURFACE,
    SIGNAL_LOW,
    DIVIDER,
    INFO,
    FOCUS,
    PLAYING,
    WARNING,
    ERROR,
    TEXT,
];

/// Persistent animation and audio-envelope state for demoscene effects.
pub struct DemosceneState {
    phase: f32,
    last_tick: Option<Instant>,
    bass: f32,
    mid: f32,
    treble: f32,
    energy: f32,
    prev_bass: f32,
    beat: f32,
    stars: Vec<[f32; 3]>,
    rng: u32,
    fire_w: usize,
    fire_h: usize,
    fire_buf: Vec<f32>,
    terrain_hist: VecDeque<[f32; TERRAIN_COLS]>,
    terrain_accum: f32,
    wave_lut: Vec<f32>,
}

impl Default for DemosceneState {
    fn default() -> Self {
        let mut state = Self {
            phase: 0.0,
            last_tick: None,
            bass: 0.0,
            mid: 0.0,
            treble: 0.0,
            energy: 0.0,
            prev_bass: 0.0,
            beat: 0.0,
            stars: Vec::with_capacity(STAR_COUNT),
            rng: 0x5EED_CAFE,
            fire_w: 0,
            fire_h: 0,
            fire_buf: Vec::new(),
            terrain_hist: VecDeque::with_capacity(TERRAIN_DEPTH),
            terrain_accum: 0.0,
            wave_lut: Vec::new(),
        };
        for _ in 0..STAR_COUNT {
            let star = state.spawn_star(true);
            state.stars.push(star);
        }
        state
    }
}

impl DemosceneState {
    fn next_rand01(&mut self) -> f32 {
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        (x as f32) / (u32::MAX as f32)
    }

    fn spawn_star(&mut self, random_z: bool) -> [f32; 3] {
        let x = self.next_rand01() * 2.0 - 1.0;
        let y = self.next_rand01() * 2.0 - 1.0;
        let z = if random_z {
            0.1 + self.next_rand01() * 0.9
        } else {
            1.0
        };
        [x, y, z]
    }

    fn advance_audio(
        &mut self,
        bands_db: &[f32; BANDS],
        levels: Levels,
        now: Instant,
        is_playing: bool,
        reduced_motion: bool,
    ) {
        let dt = match self.last_tick.replace(now) {
            Some(prev) if is_playing && !reduced_motion => {
                now.saturating_duration_since(prev).as_secs_f32().min(0.08)
            }
            _ => 0.0,
        };

        if reduced_motion {
            self.phase = 0.0;
            self.beat = 0.0;
            return;
        }
        if !is_playing {
            // Freeze animation & decay envelopes slightly so paused frames stay clean.
            self.beat *= 0.85;
            return;
        }

        let raw_bass = band_energy(bands_db, 1..8, -60.0, -6.0);
        let raw_mid = band_energy(bands_db, 10..28, -64.0, -10.0);
        let raw_treble = band_energy(bands_db, 32..58, -68.0, -16.0);
        let rms = ((levels.rms[0] + levels.rms[1]) * 0.5).max(0.0);
        let raw_energy = rms.sqrt().clamp(0.0, 1.0);

        // Fast attack / smooth decay envelopes
        self.bass = smooth_env(self.bass, raw_bass, dt, 22.0, 6.5);
        self.mid = smooth_env(self.mid, raw_mid, dt, 18.0, 6.0);
        self.treble = smooth_env(self.treble, raw_treble, dt, 24.0, 8.0);
        self.energy = smooth_env(self.energy, raw_energy, dt, 16.0, 5.0);

        // Simple kick/onset detector on rising bass edge
        let bass_jump = raw_bass - self.prev_bass;
        self.prev_bass = self.prev_bass + (raw_bass - self.prev_bass) * (dt * 9.0).min(1.0);
        if bass_jump > 0.075 && raw_bass > 0.32 {
            self.beat = self.beat.max((bass_jump * 4.0).clamp(0.45, 1.0));
        } else {
            self.beat = (self.beat - dt * 3.8).max(0.0);
        }

        // Advance phase proportional to audio energy + beat punch
        let speed = 0.55 + self.energy * 1.45 + self.beat * 1.1;
        self.phase += dt * speed;
        self.step_stars(dt);
        self.step_terrain(bands_db, dt);
    }

    fn step_stars(&mut self, dt: f32) {
        if dt <= 0.0 {
            return;
        }
        let warp = 0.22 + self.energy * 0.65 + self.bass * 0.75 + self.beat * 1.1;
        let dz = dt * warp;
        for i in 0..self.stars.len() {
            self.stars[i][2] -= dz;
            if self.stars[i][2] <= 0.04 {
                self.stars[i] = self.spawn_star(false);
            }
        }
    }

    fn step_terrain(&mut self, bands_db: &[f32; BANDS], dt: f32) {
        if dt <= 0.0 {
            return;
        }
        self.terrain_accum += dt * (4.0 + self.energy * 10.0 + self.beat * 6.0);
        if self.terrain_accum < 1.0 {
            return;
        }
        self.terrain_accum = self.terrain_accum.fract();
        let mut row = [0.0_f32; TERRAIN_COLS];
        for (i, slot) in row.iter_mut().enumerate() {
            let db = bands_db[i.min(BANDS - 1)];
            let norm = ((db + 66.0) / 56.0).clamp(0.0, 1.0);
            *slot = norm * norm;
        }
        if self.terrain_hist.len() >= TERRAIN_DEPTH {
            self.terrain_hist.pop_back();
        }
        self.terrain_hist.push_front(row);
    }
}

#[inline]
fn band_energy(bands_db: &[f32; BANDS], range: std::ops::Range<usize>, floor: f32, ceil: f32) -> f32 {
    let span = (ceil - floor).max(1.0);
    let mut sum = 0.0_f32;
    let mut peak = 0.0_f32;
    let mut count = 0u32;
    for &db in &bands_db[range] {
        let v = ((db - floor) / span).clamp(0.0, 1.0);
        sum += v;
        if v > peak {
            peak = v;
        }
        count += 1;
    }
    let avg = if count > 0 { sum / count as f32 } else { 0.0 };
    // Blend average and peak so transients pop without losing musical body.
    (avg * 0.55 + peak * 0.45).clamp(0.0, 1.0)
}

#[inline]
fn smooth_env(cur: f32, target: f32, dt: f32, attack: f32, decay: f32) -> f32 {
    let rate = if target > cur { attack } else { decay };
    cur + (target - cur) * (dt * rate).min(1.0)
}

#[inline]
fn ramp_char(intensity: f32, ascii: bool) -> char {
    let ramp = if ascii { ASCII_RAMP } else { UNICODE_RAMP };
    let idx = ((intensity.clamp(0.0, 1.0) * (ramp.len() - 1) as f32).round() as usize)
        .min(ramp.len() - 1);
    ramp[idx]
}

#[inline]
fn theme_color(intensity: f32, ascii: bool) -> Color {
    if ascii {
        return Color::Reset;
    }
    let max_idx = THEME_RAMP.len() - 1;
    let idx = ((intensity.clamp(0.0, 1.0) * max_idx as f32).round() as usize).min(max_idx);
    THEME_RAMP[idx]
}

/// Renders the selected audio-reactive demoscene effect inside `area`.
#[allow(clippy::too_many_arguments)]
pub(super) fn render(
    buf: &mut Buffer,
    area: Rect,
    state: &mut DemosceneState,
    mode: DemosceneMode,
    bands_db: &[f32; BANDS],
    levels: Levels,
    now: Instant,
    is_playing: bool,
    reduced_motion: bool,
    ascii: bool,
) {
    if area.width < 8 || area.height < 4 {
        return;
    }
    state.advance_audio(bands_db, levels, now, is_playing, reduced_motion);

    match mode {
        DemosceneMode::CopperPlasma => render_copper_plasma(buf, area, state, ascii),
        DemosceneMode::Starfield => render_starfield(buf, area, state, ascii),
        DemosceneMode::Tunnel => render_tunnel(buf, area, state, ascii),
        DemosceneMode::Fire => render_fire(buf, area, state, bands_db, is_playing, ascii),
        DemosceneMode::Metaballs => render_metaballs(buf, area, state, ascii),
        DemosceneMode::Rotozoom => render_rotozoom(buf, area, state, ascii),
        DemosceneMode::Terrain => render_terrain(buf, area, state, ascii),
    }
}

fn render_copper_plasma(buf: &mut Buffer, area: Rect, s: &mut DemosceneState, ascii: bool) {
    let t = s.phase;
    let h = area.height as f32;
    let bar_y = [
        h * (0.24 + 0.19 * (t * 1.3 + s.bass * 1.4).sin()),
        h * (0.50 + 0.21 * (t * 1.8 + 2.1 + s.mid * 1.6).sin()),
        h * (0.76 + 0.19 * (t * 2.2 + 4.2 + s.treble * 1.6).sin()),
    ];
    let col_count = usize::from(area.width);
    s.wave_lut.clear();
    s.wave_lut.reserve(col_count);
    for col in 0..col_count {
        s.wave_lut.push((col as f32 * 0.14 + t * 2.1).sin());
    }

    let copper_w = 1.6 + s.bass * 2.8 + s.beat * 2.6;
    let inv_copper_w = 1.0 / copper_w;
    let plasma_gain = 0.10 + s.energy * 0.72 + s.beat * 0.18;
    let copper_gain = 0.22 + s.energy * 0.50 + s.beat * 0.28;

    for row in 0..area.height {
        let y = area.y + row;
        let rf = row as f32;
        let mut copper = 0.0_f32;
        for &by in &bar_y {
            let d = (rf - by).abs();
            copper = copper.max((1.0 - d * inv_copper_w).max(0.0));
        }
        let wave2 = (rf * 0.28 - t * 1.6 + s.mid * 2.4).cos();
        let rf_phase = rf * 0.16 + t * 1.2;
        let copper_term = copper * copper_gain;

        for (col, &wave1) in s.wave_lut.iter().enumerate().take(col_count) {
            let x = area.x + col as u16;
            let wave3 = (col as f32 * 0.09 + rf_phase).sin();
            let plasma = ((wave1 + wave2 + wave3) * (1.0 / 3.0)) * 0.5 + 0.5;
            let intensity = (plasma * plasma_gain + copper_term).clamp(0.0, 1.0);
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_char(ramp_char(intensity, ascii))
                    .set_fg(theme_color(intensity, ascii));
            }
        }
    }
}

fn render_starfield(buf: &mut Buffer, area: Rect, s: &DemosceneState, ascii: bool) {
    let cx = area.width as f32 * 0.5;
    let cy = area.height as f32 * 0.5;
    let scale_x = cx * (0.95 + s.beat * 0.18);
    let scale_y = cy * (0.95 + s.beat * 0.18);
    let trail_steps = if s.beat > 0.35 || s.bass > 0.65 { 3 } else { 2 };

    // Faint central horizon pulse on beat
    if s.beat > 0.2 && !ascii {
        let ch = if s.beat > 0.65 { '✦' } else { '·' };
        if let Some(cell) = buf.cell_mut((area.x + area.width / 2, area.y + area.height / 2)) {
            cell.set_char(ch).set_fg(WARNING);
        }
    }

    for &[sx, sy, sz] in &s.stars {
        for step in 0..trail_steps {
            let z = sz + step as f32 * (0.04 + s.bass * 0.05);
            if z <= 0.02 || z > 1.05 {
                continue;
            }
            let px = (cx + (sx / z) * scale_x).round() as i32;
            let py = (cy + (sy / z) * scale_y).round() as i32;
            if px < 0 || py < 0 || px >= i32::from(area.width) || py >= i32::from(area.height) {
                continue;
            }
            let depth = (1.0 - z).clamp(0.0, 1.0);
            let brightness = (depth * (0.55 + s.energy * 0.45 + s.beat * 0.2)
                - step as f32 * 0.28)
                .clamp(0.0, 1.0);
            let ch = if ascii {
                if brightness > 0.72 {
                    '*'
                } else if brightness > 0.4 {
                    '+'
                } else {
                    '.'
                }
            } else if step == 0 && brightness > 0.78 {
                '●'
            } else if step == 0 && brightness > 0.50 {
                '◆'
            } else if brightness > 0.30 {
                '•'
            } else {
                '·'
            };
            let fg = if ascii {
                Color::Reset
            } else if step == 0 && brightness > 0.80 {
                TEXT
            } else if step == 0 && s.beat > 0.45 {
                WARNING
            } else {
                theme_color(0.2 + brightness * 0.75, false)
            };
            if let Some(cell) = buf.cell_mut((area.x + px as u16, area.y + py as u16)) {
                cell.set_char(ch).set_fg(fg);
            }
        }
    }
}

fn render_tunnel(buf: &mut Buffer, area: Rect, s: &DemosceneState, ascii: bool) {
    let cx = area.width as f32 * 0.5;
    let cy = area.height as f32 * 0.5;
    let t = s.phase;
    let drift_x = (t * 0.9).sin() * area.width as f32 * 0.10;
    let drift_y = (t * 1.1).cos() * area.height as f32 * 0.10;
    let speed = t * (2.6 + s.bass * 1.2);
    let twist = s.mid * 1.2;

    for row in 0..area.height {
        let y = area.y + row;
        let dy = (row as f32 - cy + drift_y) * 2.0; // aspect ratio correction
        for col in 0..area.width {
            let x = area.x + col;
            let dx = col as f32 - cx + drift_x;
            let dist = (dx * dx + dy * dy).sqrt().max(0.5);
            let angle = dy.atan2(dx) + twist * (1.0 / (dist * 0.12 + 1.0));
            let depth = 18.0 / dist + speed;
            let stripes = (angle * (6.0 / TAU) * TAU).cos();
            let rings = (depth * 1.35).sin();
            let check = if stripes * rings > 0.0 { 1.0 } else { 0.25 };
            let fog = (dist / (cx.max(cy) * 0.95)).clamp(0.0, 1.0);
            let pulse = 0.22 + s.energy * 0.62 + s.beat * 0.25;
            let intensity = (check * fog * pulse).clamp(0.0, 1.0);
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_char(ramp_char(intensity, ascii))
                    .set_fg(theme_color(intensity, ascii));
            }
        }
    }
}

fn render_fire(
    buf: &mut Buffer,
    area: Rect,
    s: &mut DemosceneState,
    bands_db: &[f32; BANDS],
    is_playing: bool,
    ascii: bool,
) {
    let w = usize::from(area.width);
    let h = usize::from(area.height);
    if s.fire_w != w || s.fire_h != h || s.fire_buf.len() != w * h {
        s.fire_w = w;
        s.fire_h = h;
        s.fire_buf.clear();
        s.fire_buf.resize(w * h, 0.0);
    }

    if is_playing {
        // Seed the bottom row directly from live FFT spectrum columns.
        let base = (h - 1) * w;
        for col in 0..w {
            let band = (col * BANDS) / w.max(1);
            let db = bands_db[band.min(BANDS - 1)];
            let spec = ((db + 64.0) / 54.0).clamp(0.0, 1.0);
            let spark = s.next_rand01() * 0.22;
            let fuel = (spec * 0.95 + s.beat * 0.35 + spark).clamp(0.0, 1.0);
            s.fire_buf[base + col] = fuel;
        }

        // Propagate heat upward with cooling + slight random drift.
        let cool = 0.045 + (1.0 - s.energy) * 0.055;
        for row in 0..h.saturating_sub(1) {
            let dst = row * w;
            let src = (row + 1) * w;
            for col in 0..w {
                let left = s.fire_buf[src + col.saturating_sub(1)];
                let mid = s.fire_buf[src + col];
                let right = s.fire_buf[src + (col + 1).min(w - 1)];
                let below = if row + 2 < h {
                    s.fire_buf[(row + 2) * w + col]
                } else {
                    mid
                };
                let avg = (left + mid + right + below) * 0.25;
                s.fire_buf[dst + col] = (avg - cool * (0.65 + s.next_rand01() * 0.7)).max(0.0);
            }
        }
    }

    for row in 0..h {
        let y = area.y + row as u16;
        let off = row * w;
        for col in 0..w {
            let heat = s.fire_buf[off + col];
            if let Some(cell) = buf.cell_mut((area.x + col as u16, y)) {
                cell.set_char(ramp_char(heat, ascii))
                    .set_fg(theme_color(heat, ascii));
            }
        }
    }
}

fn render_metaballs(buf: &mut Buffer, area: Rect, s: &DemosceneState, ascii: bool) {
    let w = area.width as f32;
    let h = area.height as f32;
    let t = s.phase;
    let gain = 0.7 + s.energy * 0.55 + s.beat * 0.45;
    let balls = [
        (
            w * (0.50 + 0.30 * (t * 0.9).sin()),
            h * (0.50 + 0.28 * (t * 1.2).cos()),
            (4.5 + s.bass * 3.8 + s.beat * 2.0) * gain,
        ),
        (
            w * (0.50 + 0.32 * (t * 1.3 + 2.1).cos()),
            h * (0.50 + 0.26 * (t * 0.8 + 1.0).sin()),
            (4.0 + s.mid * 3.5) * gain,
        ),
        (
            w * (0.50 + 0.24 * (t * 1.7 + 4.2).sin()),
            h * (0.50 + 0.30 * (t * 1.5 + 3.0).cos()),
            (3.6 + s.treble * 3.2) * gain,
        ),
    ];

    for row in 0..area.height {
        let y = area.y + row;
        let py = row as f32;
        for col in 0..area.width {
            let x = area.x + col;
            let px = col as f32;
            let mut field = 0.0_f32;
            for &(bx, by, r2) in &balls {
                let dx = (px - bx) * 0.55; // aspect correction
                let dy = py - by;
                field += r2 / (dx * dx + dy * dy + 1.5);
            }
            let intensity = if field > 0.32 {
                ((field - 0.32) * 0.72).clamp(0.0, 1.0)
            } else {
                0.0
            };
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_char(ramp_char(intensity, ascii))
                    .set_fg(theme_color(intensity, ascii));
            }
        }
    }
}

fn render_rotozoom(buf: &mut Buffer, area: Rect, s: &DemosceneState, ascii: bool) {
    let cx = area.width as f32 * 0.5;
    let cy = area.height as f32 * 0.5;
    let t = s.phase;
    let angle = t * 0.75 + s.mid * 0.65;
    let ca = angle.cos();
    let sa = angle.sin();
    let zoom = 0.16 + 0.09 * (t * 0.85).sin() - s.beat * 0.04;
    let energy_gain = 0.25 + s.energy * 0.60 + s.beat * 0.20;

    for row in 0..area.height {
        let y = area.y + row;
        let dy = (row as f32 - cy) * 2.0;
        for col in 0..area.width {
            let x = area.x + col;
            let dx = col as f32 - cx;
            let u = (dx * ca - dy * sa) * zoom + t * 0.6;
            let v = (dx * sa + dy * ca) * zoom + t * 0.4;
            let checker = ((u.floor() as i32) ^ (v.floor() as i32)) & 1;
            let rings = ((u * u + v * v).sqrt() * 0.9).sin() * 0.5 + 0.5;
            let pattern = if checker == 0 {
                0.35 + rings * 0.65
            } else {
                0.08 + rings * 0.24
            };
            let intensity = (pattern * energy_gain).clamp(0.0, 1.0);
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_char(ramp_char(intensity, ascii))
                    .set_fg(theme_color(intensity, ascii));
            }
        }
    }
}

fn render_terrain(buf: &mut Buffer, area: Rect, s: &DemosceneState, ascii: bool) {
    let w = area.width as f32;
    let h = area.height as f32;
    let horizon = h * (0.28 + s.beat * 0.03);
    let levels = s.terrain_hist.len();

    // Subtle horizon glow
    let hy = (area.y + horizon.round() as u16).min(area.bottom().saturating_sub(1));
    for x in area.x..area.right() {
        if let Some(cell) = buf.cell_mut((x, hy)) {
            cell.set_char(if ascii { '-' } else { '─' })
                .set_fg(if ascii { Color::Reset } else { MUTED });
        }
    }

    // Draw back-to-front so closer ridges occlude farther ones.
    for depth_idx in (0..levels).rev() {
        let Some(slice) = s.terrain_hist.get(depth_idx) else {
            continue;
        };
        let z = (depth_idx as f32 + 1.0) / (TERRAIN_DEPTH as f32);
        let base_y = horizon + (h - horizon - 1.0) * (1.0 - z).powf(1.35);
        let height_scale = (h * 0.42) * (0.4 + (1.0 - z) * 0.75) * (0.8 + s.beat * 0.25);
        let shade = (1.0 - z * 0.75).clamp(0.15, 1.0);

        for col in 0..area.width {
            let u = (col as f32 / w.max(1.0)) * (TERRAIN_COLS - 1) as f32;
            let idx = (u as usize).min(TERRAIN_COLS - 1);
            let elev = slice[idx] * height_scale;
            let top_y = (base_y - elev).round().max(0.0) as u16;
            let bot_y = base_y.round().min(h - 1.0) as u16;
            let x = area.x + col;
            if top_y >= area.height {
                continue;
            }
            // Ridge crest
            if let Some(cell) = buf.cell_mut((x, area.y + top_y)) {
                cell.set_char(if ascii { '^' } else { '▀' })
                    .set_fg(theme_color((shade * 0.75 + slice[idx] * 0.35).clamp(0.0, 1.0), ascii));
            }
            // Filled slope below crest
            let fill_ch = ramp_char(shade * 0.55, ascii);
            let fill_fg = theme_color((shade * 0.5).clamp(0.0, 1.0), ascii);
            for ry in (top_y + 1)..=bot_y.min(area.height - 1) {
                if let Some(cell) = buf.cell_mut((x, area.y + ry)) {
                    cell.set_char(fill_ch).set_fg(fill_fg);
                }
            }
        }
    }
}
