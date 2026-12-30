use std::{collections::VecDeque, f32::consts::TAU, sync::Arc};

use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex};

use super::{FLOOR_DB, analyzer::AnalysisError, simd};

pub const BANDS: usize = 64;
pub const RTA_BANDS: usize = 31;
pub const HISTORY_COLUMNS: usize = 300;
const WINDOW: usize = 2048;
const HOP: usize = 1024;

/// Standard ISO 1/3-octave center frequencies (k = -17..=13, ~20 Hz to ~20 kHz).
pub fn rta_center_hz(band: usize) -> f32 {
    1000.0 * 2.0_f32.powf((band as i32 - 17) as f32 / 3.0)
}

/// ISO 1/3-octave band bin edges for a `window`-point transform at `rate` Hz.
/// Bands with no FFT bins in range keep `(u16::MAX, 0)` and stay at `FLOOR_DB`.
pub fn rta_band_ranges(rate: u32, window: usize) -> [(u16, u16); RTA_BANDS] {
    let nyquist = rate as f32 / 2.0;
    let half_third = 2.0_f32.powf(1.0 / 6.0);
    let mut ranges = [(u16::MAX, 0_u16); RTA_BANDS];
    for (band, slot) in ranges.iter_mut().enumerate() {
        let center = rta_center_hz(band);
        let lo = center / half_third;
        let hi = (center * half_third).min(nyquist);
        if lo >= nyquist {
            continue;
        }
        for bin in 1..=window / 2 {
            let hz = bin as f32 * rate as f32 / window as f32;
            if hz >= lo && hz < hi {
                let bin_u16 = bin as u16;
                slot.0 = slot.0.min(bin_u16);
                slot.1 = slot.1.max(bin_u16 + 1);
            }
        }
    }
    ranges
}

/// Periodic Hann window of `N` taps.
pub fn hann<const N: usize>() -> [f32; N] {
    std::array::from_fn(|i| 0.5 - 0.5 * (TAU * i as f32 / N as f32).cos())
}

/// Coherent-gain normalisation for a windowed, mirrored real transform.
pub fn norm_scale(window: &[f32]) -> f32 {
    let gain = 2.0 / window.iter().sum::<f32>();
    0.25 * gain * gain
}

/// Log-spaced band edges (20 Hz..Nyquist, capped at 20 kHz) for a `window`-point transform.
/// Bands with no bins in range keep `(u16::MAX, 0)`, which the accumulator skips.
pub fn band_ranges(rate: u32, window: usize) -> [(u16, u16); BANDS] {
    let high = (rate as f32 / 2.0).min(20_000.0);
    let mut ranges = [(u16::MAX, 0_u16); BANDS];
    for bin in 0..=window / 2 {
        let hz = bin as f32 * rate as f32 / window as f32;
        if hz >= 20.0 && hz <= high {
            let band = ((hz / 20.0).ln() / (high / 20.0).ln() * BANDS as f32)
                .floor()
                .min((BANDS - 1) as f32) as usize;
            let (start, end) = &mut ranges[band];
            let bin_u16 = bin as u16;
            *start = (*start).min(bin_u16);
            *end = (*end).max(bin_u16 + 1);
        }
    }
    ranges
}

pub struct Spectral {
    rate: u32,
    enabled: bool,
    fft: Arc<dyn RealToComplex<f32>>,
    scratch: Vec<Complex<f32>>,
    input_l: Vec<f32>,
    input_r: Vec<f32>,
    spec_l: Vec<Complex<f32>>,
    spec_r: Vec<Complex<f32>>,
    window: [f32; WINDOW],
    norm_scale: f32,
    band_ranges: [(u16, u16); BANDS],
    rta_ranges: [(u16, u16); RTA_BANDS],
    pcm: [[f32; 2]; WINDOW],
    position: usize,
    filled: usize,
    hop: usize,
    bands: [f32; BANDS],
    bands_lr: [[f32; BANDS]; 2],
    rta_bands: [f32; RTA_BANDS],
    power_sum: [f32; BANDS],
    power_sum_lr: [[f32; BANDS]; 2],
    hops_in_bucket: u32,
    bucket: Option<u128>,
    history: VecDeque<Option<[f32; BANDS]>>,
    history_seq: u64,
}

impl Spectral {
    pub fn new(rate: u32) -> Result<Self, AnalysisError> {
        if rate <= 40 {
            return Err(AnalysisError::InvalidSampleRate(rate));
        }
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(WINDOW);
        let window = hann::<WINDOW>();
        Ok(Self {
            rate,
            enabled: true,
            scratch: fft.make_scratch_vec(),
            input_l: fft.make_input_vec(),
            input_r: fft.make_input_vec(),
            spec_l: fft.make_output_vec(),
            spec_r: fft.make_output_vec(),
            fft,
            norm_scale: norm_scale(&window),
            window,
            band_ranges: band_ranges(rate, WINDOW),
            rta_ranges: rta_band_ranges(rate, WINDOW),
            pcm: [[0.0; 2]; WINDOW],
            position: 0,
            filled: 0,
            hop: 0,
            bands: [FLOOR_DB; BANDS],
            bands_lr: [[FLOOR_DB; BANDS]; 2],
            rta_bands: [FLOOR_DB; RTA_BANDS],
            power_sum: [0.0; BANDS],
            power_sum_lr: [[0.0; BANDS]; 2],
            hops_in_bucket: 0,
            bucket: None,
            history: VecDeque::with_capacity(HISTORY_COLUMNS),
            history_seq: 0,
        })
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        if self.enabled != enabled {
            self.reset();
            self.enabled = enabled;
        }
    }

    pub fn reset(&mut self) {
        self.gap();
        self.bucket = None;
        if !self.history.is_empty() {
            self.history.clear();
            self.history_seq = self.history_seq.wrapping_add(1);
        }
    }

    pub fn gap(&mut self) {
        self.position = 0;
        self.filled = 0;
        self.hop = 0;
        self.bands = [FLOOR_DB; BANDS];
        self.bands_lr = [[FLOOR_DB; BANDS]; 2];
        self.rta_bands = [FLOOR_DB; RTA_BANDS];
        self.power_sum = [0.0; BANDS];
        self.power_sum_lr = [[0.0; BANDS]; 2];
        self.hops_in_bucket = 0;
    }

    pub fn ingest_batch(&mut self, first_frame: u64, samples: &[[f32; 2]]) {
        if !self.enabled || samples.is_empty() {
            return;
        }
        let mut offset = 0;
        while offset < samples.len() {
            let remaining = samples.len() - offset;
            let until_transform = (WINDOW - self.filled)
                .max(HOP.saturating_sub(self.hop))
                .max(1);
            let step = remaining.min(until_transform);
            let last_frame = first_frame + offset as u64 + (step as u64 - 1);
            self.advance_bucket(self.bucket_for(last_frame));
            self.push_pcm(&samples[offset..offset + step]);
            self.filled = (self.filled + step).min(WINDOW);
            self.hop += step;
            if self.filled == WINDOW && self.hop >= HOP {
                self.hop = 0;
                self.transform();
            }
            offset += step;
        }
    }

    #[inline]
    fn bucket_for(&self, frame: u64) -> u128 {
        match frame.checked_mul(30) {
            Some(scaled) => u128::from(scaled / u64::from(self.rate)),
            None => u128::from(frame) * 30 / u128::from(self.rate),
        }
    }

    fn advance_bucket(&mut self, bucket: u128) {
        if self.bucket.is_some_and(|previous| bucket < previous) {
            self.reset();
        }
        if let Some(previous) = self.bucket
            && bucket != previous
        {
            let distance = bucket.saturating_sub(previous).min(HISTORY_COLUMNS as u128);
            for offset in 0..distance {
                let column = if offset == 0 && self.hops_in_bucket > 0 {
                    let mut col = [FLOOR_DB; BANDS];
                    simd::power_to_db_64(
                        &self.power_sum,
                        1.0 / self.hops_in_bucket as f32,
                        &mut col,
                    );
                    Some(col)
                } else {
                    None
                };
                if self.history.len() == HISTORY_COLUMNS {
                    self.history.pop_front();
                }
                self.history.push_back(column);
                self.history_seq = self.history_seq.wrapping_add(1);
            }
            self.power_sum = [0.0; BANDS];
            self.hops_in_bucket = 0;
        }
        self.bucket = Some(bucket);
    }

    fn push_pcm(&mut self, mut chunk: &[[f32; 2]]) {
        if chunk.len() >= WINDOW {
            chunk = &chunk[chunk.len() - WINDOW..];
            self.pcm.copy_from_slice(chunk);
            self.position = 0;
            return;
        }
        let first = (WINDOW - self.position).min(chunk.len());
        self.pcm[self.position..self.position + first].copy_from_slice(&chunk[..first]);
        let rest = chunk.len() - first;
        if rest > 0 {
            self.pcm[..rest].copy_from_slice(&chunk[first..]);
        }
        self.position = (self.position + chunk.len()) % WINDOW;
    }

    pub fn bands_db(&self) -> &[f32; BANDS] {
        &self.bands
    }
    pub fn bands_lr_db(&self) -> &[[f32; BANDS]; 2] {
        &self.bands_lr
    }
    pub fn rta_bands_db(&self) -> &[f32; RTA_BANDS] {
        &self.rta_bands
    }
    pub fn history(&self) -> &VecDeque<Option<[f32; BANDS]>> {
        &self.history
    }
    pub const fn history_seq(&self) -> u64 {
        self.history_seq
    }

    fn transform(&mut self) {
        let mut bin_power = [0.0_f32; WINDOW / 2 + 1];
        let mut bin_l = [0.0_f32; WINDOW / 2 + 1];
        let mut bin_r = [0.0_f32; WINDOW / 2 + 1];
        let tail = WINDOW - self.position;
        simd::window_stereo_real(
            &self.pcm[self.position..],
            &self.window[..tail],
            &mut self.input_l[..tail],
            &mut self.input_r[..tail],
        );
        simd::window_stereo_real(
            &self.pcm[..self.position],
            &self.window[tail..],
            &mut self.input_l[tail..],
            &mut self.input_r[tail..],
        );
        if self
            .fft
            .process_with_scratch(&mut self.input_l, &mut self.spec_l, &mut self.scratch)
            .is_err()
            || self
                .fft
                .process_with_scratch(&mut self.input_r, &mut self.spec_r, &mut self.scratch)
                .is_err()
        {
            return;
        }
        simd::real_spectrum_power(
            &self.spec_l,
            &self.spec_r,
            self.norm_scale,
            &mut bin_l,
            &mut bin_r,
            &mut bin_power,
        );
        simd::accumulate_bands_and_db(
            &bin_power,
            &self.band_ranges,
            &mut self.bands,
            &mut self.power_sum,
        );
        simd::accumulate_bands_and_db(
            &bin_l,
            &self.band_ranges,
            &mut self.bands_lr[0],
            &mut self.power_sum_lr[0],
        );
        simd::accumulate_bands_and_db(
            &bin_r,
            &self.band_ranges,
            &mut self.bands_lr[1],
            &mut self.power_sum_lr[1],
        );
        for (i, &(start, end)) in self.rta_ranges.iter().enumerate() {
            if start >= end {
                self.rta_bands[i] = FLOOR_DB;
                continue;
            }
            let sum: f32 = bin_power[usize::from(start)..usize::from(end)]
                .iter()
                .copied()
                .sum();
            self.rta_bands[i] = if sum > 0.0 {
                (10.0 * sum.log10()).max(FLOOR_DB)
            } else {
                FLOOR_DB
            };
        }
        self.hops_in_bucket += 1;
    }
}
