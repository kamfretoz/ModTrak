mod console;
mod meter;
mod perspective;
mod primitives;
mod scope_deck;

use std::{
    cell::RefCell,
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    time::Instant,
};

use modtrak_audio_core::MasterDspConfig;
use ratatui::layout::Rect;

use crate::{
    analysis::{
        amplitude_to_db,
        analyzer::{BANDS, Levels, MinMax},
    },
    app::VfdMode,
    persistence::Theme,
    ui::{
        kitty::{GraphicPlacement, KittySupport, PixelTarget},
        palette::{ThemeColors, theme_colors},
        pixel_canvas::{PixelCanvas, Rgba},
        player::{SignalStatus, spectrum::stereo_metrics},
        text::format_seconds_mmss,
    },
};

use primitives::{GlassRect, build_static_faceplate};

/// Log-spaced center frequency matching `analysis::spectral::band_ranges` (20 Hz..min(Nyquist, 20 kHz)).
pub(super) fn band_center_hz(idx: usize, count: usize, sample_rate: u32) -> u32 {
    let rate = sample_rate.max(8_000) as f32;
    let high = (rate * 0.5).min(20_000.0);
    let frac = (idx as f32 + 0.5) / count.max(1) as f32;
    (20.0 * (high / 20.0).powf(frac)).round() as u32
}

/// Compact uppercase Hz scale label for VFD spectrum axes (e.g. `67`, `1.5K`, `17K`).
pub(super) fn format_hz_label(hz: u32) -> String {
    if hz >= 10_000 {
        format!("{}K", (hz as f32 / 1_000.0).round() as u32)
    } else if hz >= 1_000 {
        let tenths = (hz as f32 / 100.0).round() as u32;
        if tenths.is_multiple_of(10) {
            format!("{}K", tenths / 10)
        } else {
            format!("{}.{}K", tenths / 10, tenths % 10)
        }
    } else {
        format!("{hz}")
    }
}

/// Live non-audio telemetry passed from `App` into the VFD renderer (zero fake placeholders).
#[derive(Clone, Copy, Debug)]
pub(crate) struct VfdTelemetry<'a> {
    pub track_title: &'a str,
    pub engine_label: Option<&'static str>,
    pub master_dsp: &'a MasterDspConfig,
    pub gain: f32,
    pub muted: bool,
    pub playback_secs: f64,
    pub sample_rate: u32,
    pub tracker_order: Option<usize>,
    pub tracker_row: Option<usize>,
    pub tracker_bpm: Option<u16>,
    pub repeat: crate::queue::Repeat,
    pub shuffle: bool,
    pub ab_loop: bool,
    pub order_loop: bool,
    pub sleep_active: bool,
    pub track_override: bool,
    pub recording: bool,
    pub status: SignalStatus,
    pub frozen: bool,
    pub reduced_motion: bool,
    pub mode: VfdMode,
}

/// Borrowed per-frame inputs for all VFD sub-mode renderers.
pub(in crate::ui) struct VfdFrame<'a> {
    pub bands: &'a [f32; BANDS],
    pub peaks: &'a [f32; BANDS],
    pub waveform: &'a [MinMax],
    pub levels: Levels,
    pub bal: &'a VfdBallistics,
    pub tel: &'a VfdTelemetry<'a>,
}

/// Smoothed VFD instrument ballistics held in `VisualState`.
#[derive(Clone, Debug)]
pub(in crate::ui) struct VfdBallistics {
    pub(super) vu_db: [f32; 2],
    pub(super) peak_db: [f32; 2],
    pub(super) peak_hold_secs: [f32; 2],
    pub(super) clip_hold_secs: f32,
    pub(super) arc_needle: [f32; 2],
    pub(super) corr: f32,
    pub(super) balance: f32,
    pub(super) dom_hz: u32,
    pub(super) dom_timer_secs: f32,
    last_tick: Option<Instant>,
}

impl Default for VfdBallistics {
    fn default() -> Self {
        Self {
            vu_db: [-60.0; 2],
            peak_db: [-60.0; 2],
            peak_hold_secs: [0.0; 2],
            clip_hold_secs: 0.0,
            arc_needle: [0.0; 2],
            corr: 1.0,
            balance: 0.0,
            dom_hz: 63,
            dom_timer_secs: 0.0,
            last_tick: None,
        }
    }
}

impl VfdBallistics {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn update(
        &mut self,
        levels: Levels,
        bands: &[f32; BANDS],
        xy: &[[f32; 2]],
        tel: &VfdTelemetry<'_>,
        now: Instant,
    ) {
        let dt = self
            .last_tick
            .map_or(1.0 / 60.0, |prev| {
                now.saturating_duration_since(prev).as_secs_f32()
            })
            .clamp(0.001, 0.1);
        self.last_tick = Some(now);

        let playing = tel.status == SignalStatus::Playing;
        let reduced_motion = tel.reduced_motion;
        let sample_rate = tel.sample_rate;
        for ch in 0..2 {
            // Map linear peak amplitude directly to dBFS (0 dBFS = 0 VU threshold; >0 dBFS = overs).
            let target_vu = if playing && levels.peak[ch] > 1e-4 {
                amplitude_to_db(levels.peak[ch]).clamp(-44.0, 6.0)
            } else {
                -44.0
            };
            if reduced_motion || target_vu >= self.vu_db[ch] {
                self.vu_db[ch] = target_vu;
            } else {
                self.vu_db[ch] = (self.vu_db[ch] - 44.0 * dt).max(target_vu);
            }

            if self.vu_db[ch] >= self.peak_db[ch] {
                self.peak_db[ch] = self.vu_db[ch];
                self.peak_hold_secs[ch] = 0.45;
            } else if self.peak_hold_secs[ch] > 0.0 && !reduced_motion {
                self.peak_hold_secs[ch] = (self.peak_hold_secs[ch] - dt).max(0.0);
            } else if reduced_motion {
                self.peak_db[ch] = self.vu_db[ch];
            } else {
                self.peak_db[ch] = (self.peak_db[ch] - 18.0 * dt).max(self.vu_db[ch]);
            }

            let target_norm = vu_db_to_norm(self.vu_db[ch]);
            if reduced_motion {
                self.arc_needle[ch] = target_norm;
            } else {
                let speed = if target_norm > self.arc_needle[ch] {
                    22.0
                } else {
                    8.5
                };
                self.arc_needle[ch] += (target_norm - self.arc_needle[ch]) * (dt * speed).min(1.0);
            }
        }

        if playing && (levels.clipping[0] || levels.clipping[1]) {
            self.clip_hold_secs = 0.45;
        } else if reduced_motion {
            self.clip_hold_secs = 0.0;
        } else {
            self.clip_hold_secs = (self.clip_hold_secs - dt).max(0.0);
        }

        let (raw_corr, raw_bal) = if playing && !xy.is_empty() {
            stereo_metrics(xy)
        } else {
            (None, None)
        };
        if let Some(c) = raw_corr {
            if reduced_motion {
                self.corr = c;
            } else {
                self.corr += (c - self.corr) * (dt * 6.0).min(1.0);
            }
        }
        let target_bal = raw_bal.unwrap_or(0.0);
        if reduced_motion {
            self.balance = target_bal;
        } else {
            self.balance += (target_bal - self.balance) * (dt * 8.0).min(1.0);
        }

        // Dominant FFT frequency band at ~4 Hz update cadence for crisp 7-seg readability.
        self.dom_timer_secs = (self.dom_timer_secs - dt).max(0.0);
        if playing && self.dom_timer_secs <= 0.0 {
            let mut best_i = 1usize;
            let mut best_db = -80.0_f32;
            for i in 0..20 {
                let db = resample_band(bands, i, 20);
                if db > best_db {
                    best_db = db;
                    best_i = i;
                }
            }
            if best_db > -72.0 {
                self.dom_hz = band_center_hz(best_i, 20, sample_rate);
            }
            self.dom_timer_secs = 0.24;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct StaticKey {
    mode: VfdMode,
    theme: Theme,
    tc: ThemeColors,
    transparent_bg: bool,
    is_sixel: bool,
    sample_rate: u32,
    pw: u32,
    ph: u32,
    compact: bool,
}

#[derive(Default)]
struct VfdCache {
    static_key: Option<StaticKey>,
    static_bg: PixelCanvas,
    out: PixelCanvas,
    last_hash: u64,
}

pub(super) const fn ghost_rgba(rgb: [u8; 3], alpha: u8) -> Rgba {
    Rgba::with_alpha(rgb, alpha)
}

pub(super) fn vu_db_to_norm(db: f32) -> f32 {
    ((db + 40.0) / 43.0).clamp(0.0, 1.0)
}

pub(super) fn resample_band(bands: &[f32; BANDS], idx: usize, count: usize) -> f32 {
    let first = (idx * BANDS) / count.max(1);
    let last = (((idx + 1) * BANDS) / count.max(1))
        .max(first + 1)
        .min(BANDS);
    bands[first..last].iter().copied().fold(-80.0_f32, f32::max)
}

/// Formats seconds into a 4-digit `MM:SS` VFD counter (wraps at 99:59 -> 00:00).
pub(super) fn format_vfd_mmss(secs: f64) -> String {
    format_seconds_mmss(secs.max(0.0) % 6000.0)
}

/// Entry point for rendering the inline-graphics-exclusive VFD visualizer.
pub(in crate::ui) fn render_vfd(
    area: Rect,
    frame: &VfdFrame<'_>,
    target: &mut PixelTarget<'_>,
) -> bool {
    let Some((pw, ph)) = target.plot_pixel_dims(area) else {
        return false;
    };
    if pw < 160 || ph < 80 {
        return false;
    }

    let tel = frame.tel;
    let bal = frame.bal;
    let tc = theme_colors(target.theme);
    let is_sixel = target.kitty_support == KittySupport::Sixel;
    let compact = ph < 240;

    let mut hasher = DefaultHasher::new();
    "vfd".hash(&mut hasher);
    tc.hash(&mut hasher);
    (
        tel.mode as u8,
        target.theme as u8,
        target.transparent_bg,
        is_sixel,
        compact,
        pw,
        ph,
        area.x,
        area.y,
        area.width,
        area.height,
    )
        .hash(&mut hasher);
    (
        tel.status as u8,
        tel.frozen,
        tel.reduced_motion,
        tel.muted,
        (tel.gain * 100.0).round() as i32,
        tel.playback_secs.floor() as u64,
        (tel.playback_secs * 12.0).floor() as u64,
        tel.sample_rate,
        tel.tracker_order,
        tel.track_title,
        tel.engine_label,
    )
        .hash(&mut hasher);
    (
        tel.tracker_row,
        tel.tracker_bpm,
        tel.repeat as u8,
        tel.shuffle,
        tel.ab_loop,
        tel.order_loop,
        tel.sleep_active,
        tel.track_override,
        tel.recording,
    )
        .hash(&mut hasher);
    (
        tel.master_dsp.eq_enabled,
        (tel.master_dsp.eq_low_db * 10.0).round() as i32,
        (tel.master_dsp.eq_mid_db * 10.0).round() as i32,
        (tel.master_dsp.eq_high_db * 10.0).round() as i32,
        (tel.master_dsp.reverb_mix * 100.0).round() as i32,
        (tel.master_dsp.chorus_mix * 100.0).round() as i32,
        tel.master_dsp.loudness_norm,
        (tel.master_dsp.target_lufs * 10.0).round() as i32,
        frame.levels.rms[0] > 0.012,
        frame.levels.rms[1] > 0.012,
        frame.levels.clipping,
    )
        .hash(&mut hasher);
    (
        (bal.vu_db[0] * 4.0).round() as i32,
        (bal.vu_db[1] * 4.0).round() as i32,
        (bal.peak_db[0] * 4.0).round() as i32,
        (bal.peak_db[1] * 4.0).round() as i32,
        (bal.arc_needle[0] * 100.0).round() as i32,
        (bal.arc_needle[1] * 100.0).round() as i32,
        (bal.corr * 50.0).round() as i32,
        (bal.balance * 50.0).round() as i32,
        bal.clip_hold_secs > 0.0,
        bal.dom_hz,
    )
        .hash(&mut hasher);
    for i in 0..20 {
        (resample_band(frame.bands, i, 20) * 2.0)
            .round()
            .to_bits()
            .hash(&mut hasher);
        (resample_band(frame.peaks, i, 20) * 2.0)
            .round()
            .to_bits()
            .hash(&mut hasher);
    }
    if tel.mode == VfdMode::ScopeDeck && !frame.waveform.is_empty() {
        for p in frame
            .waveform
            .iter()
            .step_by((frame.waveform.len() / 24).max(1))
        {
            ((p.max[0].abs().max(p.min[0].abs())) * 32.0)
                .round()
                .to_bits()
                .hash(&mut hasher);
        }
    }
    let content_hash = hasher.finish();

    let key = StaticKey {
        mode: tel.mode,
        theme: target.theme,
        tc,
        transparent_bg: target.transparent_bg,
        is_sixel,
        sample_rate: tel.sample_rate.max(8_000),
        pw,
        ph,
        compact,
    };

    thread_local! {
        static CACHE: RefCell<VfdCache> = RefCell::new(VfdCache::default());
    }

    let rgba = CACHE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let cache = &mut *guard;
        let geom = GlassRect::from_dims(pw, ph);

        if cache.static_key != Some(key) {
            build_static_faceplate(
                &mut cache.static_bg,
                pw,
                ph,
                geom,
                &tc,
                target.transparent_bg,
                is_sixel,
            );
            match tel.mode {
                VfdMode::Console => {
                    console::draw_static(&mut cache.static_bg, geom, &tc, key.sample_rate, compact);
                }
                VfdMode::ScopeDeck => {
                    scope_deck::draw_static(&mut cache.static_bg, geom, &tc, key.sample_rate);
                }
                VfdMode::Perspective => {
                    perspective::draw_static(&mut cache.static_bg, geom, &tc, key.sample_rate);
                }
                VfdMode::PeakMonitor => {
                    meter::draw_peak_static(&mut cache.static_bg, geom, &tc);
                }
                VfdMode::ArcVu => meter::draw_arc_static(&mut cache.static_bg, geom, &tc),
            }
            cache.static_key = Some(key);
            cache.last_hash = 0;
        }

        if cache.last_hash != content_hash || cache.out.width != pw || cache.out.height != ph {
            cache.out.width = pw;
            cache.out.height = ph;
            if cache.out.data.len() != cache.static_bg.data.len() {
                cache.out.data.resize(cache.static_bg.data.len(), 0);
            }
            cache.out.data.copy_from_slice(&cache.static_bg.data);

            match tel.mode {
                VfdMode::Console => {
                    console::draw_lit(&mut cache.out, geom, &tc, frame, compact);
                }
                VfdMode::ScopeDeck => scope_deck::draw_lit(&mut cache.out, geom, &tc, frame),
                VfdMode::Perspective => perspective::draw_lit(&mut cache.out, geom, &tc, frame),
                VfdMode::PeakMonitor => {
                    meter::draw_peak_lit(&mut cache.out, geom, &tc, frame);
                }
                VfdMode::ArcVu => {
                    meter::draw_arc_lit(&mut cache.out, geom, &tc, frame);
                }
            }
            cache.last_hash = content_hash;
            cache.out.commit_shared()
        } else {
            cache.out.share_unchanged()
        }
    });

    target.frame_gfx.push(GraphicPlacement {
        slot: target.slot,
        area,
        content_hash,
        width: pw,
        height: ph,
        opaque: !target.transparent_bg,
        rgba,
    });
    true
}

/// Renders a standalone high-resolution VFD Track Card / Postcard directly to a PNG file.
pub(in crate::ui) fn render_vfd_postcard_png(
    frame: &VfdFrame<'_>,
    theme: Theme,
    width: u32,
    height: u32,
    path: &std::path::Path,
) -> std::io::Result<()> {
    let pw = width.max(320);
    let ph = height.max(160);
    let tc = theme_colors(theme);
    let geom = GlassRect::from_dims(pw, ph);
    let compact = ph < 240;
    let mut canvas = PixelCanvas::default();
    build_static_faceplate(&mut canvas, pw, ph, geom, &tc, false, false);
    let sr = frame.tel.sample_rate.max(8_000);
    match frame.tel.mode {
        VfdMode::Console => {
            console::draw_static(&mut canvas, geom, &tc, sr, compact);
            console::draw_lit(&mut canvas, geom, &tc, frame, compact);
        }
        VfdMode::ScopeDeck => {
            scope_deck::draw_static(&mut canvas, geom, &tc, sr);
            scope_deck::draw_lit(&mut canvas, geom, &tc, frame);
        }
        VfdMode::Perspective => {
            perspective::draw_static(&mut canvas, geom, &tc, sr);
            perspective::draw_lit(&mut canvas, geom, &tc, frame);
        }
        VfdMode::PeakMonitor => {
            meter::draw_peak_static(&mut canvas, geom, &tc);
            meter::draw_peak_lit(&mut canvas, geom, &tc, frame);
        }
        VfdMode::ArcVu => {
            meter::draw_arc_static(&mut canvas, geom, &tc);
            meter::draw_arc_lit(&mut canvas, geom, &tc, frame);
        }
    }
    canvas.write_png_file(path)
}
