use std::collections::VecDeque;

use super::{simd, spectral::Spectral};

pub const WAVEFORM_FRAMES: usize = 4096;
pub use super::spectral::{BANDS, HISTORY_COLUMNS, RTA_BANDS, rta_center_hz};

#[derive(Debug, thiserror::Error)]
pub enum AnalysisError {
    #[error("analysis sample rate must exceed 40 Hz (received {0})")]
    InvalidSampleRate(u32),
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Levels {
    pub peak: [f32; 2],
    pub rms: [f32; 2],
    pub clipping: [bool; 2],
}

#[derive(Debug, Clone, Copy, Default)]
pub struct MinMax {
    pub min: [f32; 2],
    pub max: [f32; 2],
}

#[derive(Default)]
struct Meter {
    levels: Levels,
    peak: [f32; 2],
    sum_squares: [f32; 2],
    count: usize,
    clipping: [bool; 2],
}

impl Meter {
    fn reset(&mut self) {
        self.peak = [0.0; 2];
        self.sum_squares = [0.0; 2];
        self.clipping = [false; 2];
        self.count = 0;
        self.levels = Levels::default();
    }

    fn flush_if_ready(&mut self) {
        if self.count == 1024 {
            self.levels = Levels {
                peak: self.peak,
                rms: self.sum_squares.map(|sum| (sum / 1024.0).sqrt()),
                clipping: self.clipping,
            };
            self.peak = [0.0; 2];
            self.sum_squares = [0.0; 2];
            self.clipping = [false; 2];
            self.count = 0;
        }
    }
}

pub struct Analyzer {
    spectral: Spectral,
    waveform: VecDeque<[f32; 2]>,
    generation: Option<u64>,
    last_frame: Option<u64>,
    discontinuity: u64,
    meter: Meter,
}

impl Analyzer {
    /// Sample rate is the output device rate; invalid rates cannot be analyzed.
    pub fn new(sample_rate: u32) -> Result<Self, AnalysisError> {
        Ok(Self {
            spectral: Spectral::new(sample_rate)?,
            waveform: VecDeque::with_capacity(WAVEFORM_FRAMES),
            generation: None,
            last_frame: None,
            discontinuity: 0,
            meter: Meter::default(),
        })
    }

    /// Feed a post-gain stereo tap record on the UI thread, never in the audio callback.
    pub fn ingest(&mut self, generation: u64, device_frame: u64, stereo: [f32; 2]) {
        self.ingest_batch(generation, device_frame, &[stereo]);
    }

    /// Feed a contiguous post-gain stereo tap batch on the UI thread.
    pub fn ingest_batch(&mut self, generation: u64, first_device_frame: u64, samples: &[[f32; 2]]) {
        if samples.is_empty() {
            return;
        }
        if self.generation != Some(generation) {
            self.discontinuity = self.discontinuity.wrapping_add(1);
            self.reset();
            self.generation = Some(generation);
        } else if self.last_frame.and_then(|frame| frame.checked_add(1)) != Some(first_device_frame)
        {
            self.discontinuity = self.discontinuity.wrapping_add(1);
            self.waveform.clear();
            self.meter.reset();
            self.spectral.gap();
        }
        self.last_frame = Some(first_device_frame + (samples.len() as u64 - 1));

        if samples.len() <= 8 {
            let mut tiny = [[0.0_f32; 2]; 8];
            let mut offset = 0;
            while offset < samples.len() {
                let room = 1024 - self.meter.count;
                let step = (samples.len() - offset).min(room);
                let dst = &mut tiny[..step];
                simd::scalar::sanitize_and_meter(
                    &samples[offset..offset + step],
                    dst,
                    &mut self.meter.peak,
                    &mut self.meter.sum_squares,
                    &mut self.meter.clipping,
                );
                self.push_waveform(dst);
                self.meter.count += step;
                self.meter.flush_if_ready();
                self.spectral
                    .ingest_batch(first_device_frame + offset as u64, dst);
                offset += step;
            }
            return;
        }

        let mut sanitized = [[0.0_f32; 2]; 256];
        let mut offset = 0;
        while offset < samples.len() {
            let room = 1024 - self.meter.count;
            let step = (samples.len() - offset).min(room).min(sanitized.len());
            let dst = &mut sanitized[..step];
            simd::sanitize_and_meter(
                &samples[offset..offset + step],
                dst,
                &mut self.meter.peak,
                &mut self.meter.sum_squares,
                &mut self.meter.clipping,
            );
            self.push_waveform(dst);
            self.meter.count += step;
            self.meter.flush_if_ready();
            self.spectral
                .ingest_batch(first_device_frame + offset as u64, dst);
            offset += step;
        }
    }

    fn push_waveform(&mut self, samples: &[[f32; 2]]) {
        if samples.len() >= WAVEFORM_FRAMES {
            self.waveform.clear();
            self.waveform
                .extend(&samples[samples.len() - WAVEFORM_FRAMES..]);
        } else {
            let drop = (self.waveform.len() + samples.len()).saturating_sub(WAVEFORM_FRAMES);
            if drop > 0 {
                self.waveform.drain(..drop);
            }
            self.waveform.extend(samples);
        }
    }

    pub fn set_frequency_enabled(&mut self, enabled: bool) {
        self.spectral.set_enabled(enabled);
    }

    pub const fn levels(&self) -> Levels {
        self.meter.levels
    }

    /// dBFS, floor -80; FFT is absent until a complete 2048-frame window arrives.
    pub fn bands_db(&self) -> &[f32; BANDS] {
        self.spectral.bands_db()
    }
    pub fn bands_lr_db(&self) -> &[[f32; BANDS]; 2] {
        self.spectral.bands_lr_db()
    }
    pub fn rta_bands_db(&self) -> &[f32; RTA_BANDS] {
        self.spectral.rta_bands_db()
    }
    /// Changes when the analyzed tap stream is no longer continuous.
    pub const fn discontinuity(&self) -> u64 {
        self.discontinuity
    }

    /// Completed time buckets, oldest first. None means missing data, not silence.
    pub fn history(&self) -> &VecDeque<Option<[f32; BANDS]>> {
        self.spectral.history()
    }
    pub const fn history_seq(&self) -> u64 {
        self.spectral.history_seq()
    }

    pub fn has_waveform_data(&self) -> bool {
        !self.waveform.is_empty()
    }

    /// Copy up to `out.len()` most recent stereo samples into `out` without heap allocation.
    pub fn fill_recent_stereo(&self, out: &mut [[f32; 2]]) -> usize {
        let count = out.len().min(self.waveform.len());
        if count == 0 {
            return 0;
        }
        let start = self.waveform.len() - count;
        for (dst, src) in out[..count].iter_mut().zip(self.waveform.range(start..)) {
            *dst = *src;
        }
        count
    }

    /// Reduce recent PCM to at most `columns` peak-preserving stereo extrema into `out`.
    pub fn fill_waveform(&self, columns: usize, out: &mut Vec<MinMax>) {
        let (front, back) = self.waveform.as_slices();
        simd::minmax_columns_into(front, back, columns, out);
    }

    /// Reduce recent PCM to at most `columns` peak-preserving stereo extrema.
    pub fn waveform(&self, columns: usize) -> Vec<MinMax> {
        let (front, back) = self.waveform.as_slices();
        simd::minmax_columns(front, back, columns)
    }

    fn reset(&mut self) {
        self.waveform.clear();
        self.meter.reset();
        self.spectral.reset();
    }
}

/// Spectrum and spectrogram of a single engine channel tap.
///
/// The tap is a contiguous window of that channel's own output, so this runs the
/// same 2048-point analyzer as the master mix rather than a second FFT. Samples
/// are duplicated across both sides because the transform packs L/R into the real
/// and imaginary parts and unfolds them again.
pub struct ChannelAnalyzer {
    spectral: Spectral,
    sample_rate: u32,
    frames: u64,
    scratch: Vec<[f32; 2]>,
}

impl ChannelAnalyzer {
    pub fn new(sample_rate: u32) -> Result<Self, AnalysisError> {
        Ok(Self {
            spectral: Spectral::new(sample_rate)?,
            sample_rate,
            frames: 0,
            scratch: Vec::with_capacity(WAVEFORM_FRAMES),
        })
    }

    pub const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Feeds one tap window. Repeated overlapping windows are expected.
    pub fn ingest(&mut self, samples: &[f32]) {
        if samples.is_empty() {
            return;
        }
        self.scratch.clear();
        self.scratch.extend(samples.iter().map(|&s| [s, s]));
        self.spectral
            .ingest_batch(self.frames, self.scratch.as_slice());
        self.frames = self.frames.wrapping_add(samples.len() as u64);
    }

    pub fn bands_db(&self) -> &[f32; BANDS] {
        self.spectral.bands_db()
    }

    pub fn history(&self) -> &VecDeque<Option<[f32; BANDS]>> {
        self.spectral.history()
    }

    pub const fn history_seq(&self) -> u64 {
        self.spectral.history_seq()
    }

    /// Drops accumulated history, e.g. when the source channel changes.
    pub fn reset(&mut self) {
        self.spectral.reset();
    }
}
