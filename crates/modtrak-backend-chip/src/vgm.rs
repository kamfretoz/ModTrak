use std::io::Read;

use flate2::read::GzDecoder;
use modtrak_audio_core::chip::{
    ChipBackend, ChipBackendError, ChipMetadata, ChipSystemTelemetry, ChipTelemetry,
    ChipVoiceTelemetry, ChipVoiceVariant, FmOpParams, FmVoiceDetail, MAX_CHIP_VOICES,
    hz_to_midi_note, validate_chip_sample_rate,
};
use modtrak_audio_core::tracker::CHANNEL_SCOPE_SAMPLES;
use modtrak_audio_core::{CHUNK_FRAMES, ChipBackendId};

use crate::push_scope_ring;

const VGM_BASE_RATE: u32 = 44_100;
const MAX_VGZ_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
const DEFAULT_SN76489_CLOCK: u32 = 3_579_545;
const DEFAULT_YM2612_CLOCK: u32 = 7_670_454;
const DEFAULT_YM2413_CLOCK: u32 = 3_579_545;
const DEFAULT_YM2151_CLOCK: u32 = 3_579_545;
const DEFAULT_YM2608_CLOCK: u32 = 7_987_200;
const DEFAULT_YM2610_CLOCK: u32 = 8_000_000;
const DEFAULT_YM2203_CLOCK: u32 = 3_579_545;
const DEFAULT_YM3812_CLOCK: u32 = 3_579_545;
const DEFAULT_DMG_CLOCK: u32 = 4_194_304;

#[repr(C)]
struct OpaqueYm3812 {
    _private: [u8; 0],
}

#[repr(C)]
struct OpaqueYm2203 {
    _private: [u8; 0],
}

#[repr(C)]
struct OpaqueYm2151 {
    _private: [u8; 0],
}

#[repr(C)]
struct OpaqueYm2608 {
    _private: [u8; 0],
}

#[repr(C)]
struct OpaqueYm2610 {
    _private: [u8; 0],
}

#[repr(C)]
struct OpaqueYm2612 {
    _private: [u8; 0],
}

#[repr(C)]
struct OpaqueYm2413 {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn modtrak_ymfm_ym2612_create(sample_rate: u32, clock_hz: u32) -> *mut OpaqueYm2612;
    fn modtrak_ymfm_ym2612_destroy(state: *mut OpaqueYm2612);
    fn modtrak_ymfm_ym2612_reset(state: *mut OpaqueYm2612, sample_rate: u32, clock_hz: u32);
    fn modtrak_ymfm_ym2612_write(state: *mut OpaqueYm2612, port: u8, reg: u8, val: u8);
    fn modtrak_ymfm_ym2612_set_mute_mask(state: *mut OpaqueYm2612, mute_mask: u8);
    fn modtrak_ymfm_ym2612_generate(
        state: *mut OpaqueYm2612,
        out_l: *mut i16,
        out_r: *mut i16,
        out_ch6: *mut i16,
    );

    fn modtrak_ymfm_ym2413_create(sample_rate: u32, clock_hz: u32) -> *mut OpaqueYm2413;
    fn modtrak_ymfm_ym2413_destroy(state: *mut OpaqueYm2413);
    fn modtrak_ymfm_ym2413_reset(state: *mut OpaqueYm2413, sample_rate: u32, clock_hz: u32);
    fn modtrak_ymfm_ym2413_write(state: *mut OpaqueYm2413, reg: u8, val: u8);
    fn modtrak_ymfm_ym2413_set_mute_mask(state: *mut OpaqueYm2413, mute_mask: u16);
    fn modtrak_ymfm_ym2413_generate(
        state: *mut OpaqueYm2413,
        out_l: *mut i16,
        out_r: *mut i16,
        out_ch9: *mut i16,
    );

    fn modtrak_ymfm_ym2151_create(sample_rate: u32, clock_hz: u32) -> *mut OpaqueYm2151;
    fn modtrak_ymfm_ym2151_destroy(state: *mut OpaqueYm2151);
    fn modtrak_ymfm_ym2151_reset(state: *mut OpaqueYm2151, sample_rate: u32, clock_hz: u32);
    fn modtrak_ymfm_ym2151_write(state: *mut OpaqueYm2151, reg: u8, val: u8);
    fn modtrak_ymfm_ym2151_generate(state: *mut OpaqueYm2151, out_l: *mut i16, out_r: *mut i16);
    fn modtrak_ymfm_ym2151_sample_channels(state: *mut OpaqueYm2151, out: *mut i16, count: i32);

    fn modtrak_ymfm_ym2608_create(sample_rate: u32, clock_hz: u32) -> *mut OpaqueYm2608;
    fn modtrak_ymfm_ym2608_destroy(state: *mut OpaqueYm2608);
    fn modtrak_ymfm_ym2608_reset(state: *mut OpaqueYm2608, sample_rate: u32, clock_hz: u32);
    fn modtrak_ymfm_ym2608_write(state: *mut OpaqueYm2608, port: u8, reg: u8, val: u8);
    fn modtrak_ymfm_ym2608_write_rom(
        state: *mut OpaqueYm2608,
        which: u8,
        total_size: u32,
        offset: u32,
        data: *const u8,
        len: usize,
    );
    fn modtrak_ymfm_ym2608_generate(state: *mut OpaqueYm2608, out_l: *mut i16, out_r: *mut i16);
    fn modtrak_ymfm_ym2608_sample_channels(state: *mut OpaqueYm2608, out: *mut i16, count: i32);

    fn modtrak_ymfm_ym2610_create(sample_rate: u32, clock_hz: u32, is_b: u8) -> *mut OpaqueYm2610;
    fn modtrak_ymfm_ym2610_destroy(state: *mut OpaqueYm2610);
    fn modtrak_ymfm_ym2610_reset(state: *mut OpaqueYm2610, sample_rate: u32, clock_hz: u32);
    fn modtrak_ymfm_ym2610_write(state: *mut OpaqueYm2610, port: u8, reg: u8, val: u8);
    fn modtrak_ymfm_ym2610_write_rom(
        state: *mut OpaqueYm2610,
        which: u8,
        total_size: u32,
        offset: u32,
        data: *const u8,
        len: usize,
    );
    fn modtrak_ymfm_ym2610_generate(state: *mut OpaqueYm2610, out_l: *mut i16, out_r: *mut i16);
    fn modtrak_ymfm_ym2610_sample_channels(state: *mut OpaqueYm2610, out: *mut i16, count: i32);

    fn modtrak_ymfm_ym3812_create(sample_rate: u32, clock_hz: u32) -> *mut OpaqueYm3812;
    fn modtrak_ymfm_ym3812_destroy(state: *mut OpaqueYm3812);
    fn modtrak_ymfm_ym3812_reset(state: *mut OpaqueYm3812, sample_rate: u32, clock_hz: u32);
    fn modtrak_ymfm_ym3812_write(state: *mut OpaqueYm3812, reg: u8, val: u8);
    fn modtrak_ymfm_ym3812_generate(state: *mut OpaqueYm3812, out_l: *mut i16, out_r: *mut i16);
    fn modtrak_ymfm_ym3812_sample_channels(state: *mut OpaqueYm3812, out: *mut i16, count: i32);

    fn modtrak_ymfm_ym2203_create(sample_rate: u32, clock_hz: u32) -> *mut OpaqueYm2203;
    fn modtrak_ymfm_ym2203_destroy(state: *mut OpaqueYm2203);
    fn modtrak_ymfm_ym2203_reset(state: *mut OpaqueYm2203, sample_rate: u32, clock_hz: u32);
    fn modtrak_ymfm_ym2203_write(state: *mut OpaqueYm2203, reg: u8, val: u8);
    fn modtrak_ymfm_ym2203_generate(state: *mut OpaqueYm2203, out_l: *mut i16, out_r: *mut i16);
    fn modtrak_ymfm_ym2203_sample_channels(state: *mut OpaqueYm2203, out: *mut i16, count: i32);
}

struct YmfmYm2612Chip {
    ptr: *mut OpaqueYm2612,
    clock_hz: u32,
}

// SAFETY: `OpaqueYm2612` owns its own isolated `ymfm::ym2612` state with no thread-local or shared globals.
unsafe impl Send for YmfmYm2612Chip {}

impl Drop for YmfmYm2612Chip {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was allocated by `modtrak_ymfm_ym2612_create` and dropped once here.
            unsafe { modtrak_ymfm_ym2612_destroy(self.ptr) };
            self.ptr = std::ptr::null_mut();
        }
    }
}

impl YmfmYm2612Chip {
    fn new(sample_rate: u32, clock_hz: u32) -> Result<Self, ChipBackendError> {
        let clk = if clock_hz == 0 {
            DEFAULT_YM2612_CLOCK
        } else {
            clock_hz
        };
        // SAFETY: Valid primitive args; returns heap pointer or null on allocation failure.
        let ptr = unsafe { modtrak_ymfm_ym2612_create(sample_rate, clk) };
        if ptr.is_null() {
            return Err(ChipBackendError::Unavailable("ymfm YM2612 init failed"));
        }
        Ok(Self { ptr, clock_hz: clk })
    }

    fn reset(&mut self, sample_rate: u32) {
        // SAFETY: `self.ptr` is non-null while `Self` is alive.
        unsafe { modtrak_ymfm_ym2612_reset(self.ptr, sample_rate, self.clock_hz) };
    }

    fn write(&mut self, port: u8, reg: u8, val: u8) {
        // SAFETY: `self.ptr` is non-null while `Self` is alive.
        unsafe { modtrak_ymfm_ym2612_write(self.ptr, port, reg, val) };
    }

    fn set_mute_mask(&mut self, mask: u8) {
        // SAFETY: `self.ptr` is non-null while `Self` is alive.
        unsafe { modtrak_ymfm_ym2612_set_mute_mask(self.ptr, mask) };
    }

    fn generate(&mut self, ch_out: &mut [i16; 6]) -> (f32, f32) {
        let mut l = 0i16;
        let mut r = 0i16;
        // SAFETY: `self.ptr` is valid; `l`, `r`, and 6-element `ch_out` pointers remain valid for call.
        unsafe { modtrak_ymfm_ym2612_generate(self.ptr, &mut l, &mut r, ch_out.as_mut_ptr()) };
        (f32::from(l) / 32768.0, f32::from(r) / 32768.0)
    }
}

struct YmfmYm2413Chip {
    ptr: *mut OpaqueYm2413,
    clock_hz: u32,
}

// SAFETY: `OpaqueYm2413` owns its own isolated `ymfm::ym2413` state with no shared global state.
unsafe impl Send for YmfmYm2413Chip {}

impl Drop for YmfmYm2413Chip {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was allocated by `modtrak_ymfm_ym2413_create` and dropped once here.
            unsafe { modtrak_ymfm_ym2413_destroy(self.ptr) };
            self.ptr = std::ptr::null_mut();
        }
    }
}

impl YmfmYm2413Chip {
    fn new(sample_rate: u32, clock_hz: u32) -> Result<Self, ChipBackendError> {
        let clk = if clock_hz == 0 {
            DEFAULT_YM2413_CLOCK
        } else {
            clock_hz
        };
        // SAFETY: Valid primitive args; returns heap pointer or null on allocation failure.
        let ptr = unsafe { modtrak_ymfm_ym2413_create(sample_rate, clk) };
        if ptr.is_null() {
            return Err(ChipBackendError::Unavailable("ymfm YM2413 init failed"));
        }
        Ok(Self { ptr, clock_hz: clk })
    }

    fn reset(&mut self, sample_rate: u32) {
        // SAFETY: `self.ptr` is non-null while `Self` is alive.
        unsafe { modtrak_ymfm_ym2413_reset(self.ptr, sample_rate, self.clock_hz) };
    }

    fn write(&mut self, reg: u8, val: u8) {
        // SAFETY: `self.ptr` is non-null while `Self` is alive.
        unsafe { modtrak_ymfm_ym2413_write(self.ptr, reg, val) };
    }

    fn set_mute_mask(&mut self, mask: u16) {
        // SAFETY: `self.ptr` is non-null while `Self` is alive.
        unsafe { modtrak_ymfm_ym2413_set_mute_mask(self.ptr, mask) };
    }

    fn generate(&mut self, ch_out: &mut [i16; 9]) -> (f32, f32) {
        let mut l = 0i16;
        let mut r = 0i16;
        // SAFETY: `self.ptr` is valid; `l`, `r`, and 9-element `ch_out` pointers remain valid for call.
        unsafe { modtrak_ymfm_ym2413_generate(self.ptr, &mut l, &mut r, ch_out.as_mut_ptr()) };
        (f32::from(l) / 32768.0, f32::from(r) / 32768.0)
    }
}

/// Pure-Rust TI SN76489 / Sega PSG synthesizer with per-channel PCM output and GG stereo.
#[derive(Clone, Debug)]
struct Sn76489Psg {
    clock_hz: u32,
    sample_rate: u32,
    feedback_mask: u16,
    shift_width: u8,
    latched_ch: usize,
    latched_is_vol: bool,
    tone: [u16; 4],
    vol: [u8; 4],
    gg_stereo: u8,
    muted: [bool; 4],
    phase: [f64; 4],
    polarity: [bool; 4],
    lfsr: u16,
}

impl Sn76489Psg {
    fn new(clock_hz: u32, sample_rate: u32, feedback_mask: u16, shift_width: u8) -> Self {
        let clk = if clock_hz == 0 {
            DEFAULT_SN76489_CLOCK
        } else {
            clock_hz
        };
        let fb = if feedback_mask == 0 {
            0x0009
        } else {
            feedback_mask
        };
        let width = shift_width.clamp(12, 16);
        Self {
            clock_hz: clk,
            sample_rate: sample_rate.max(1),
            feedback_mask: fb,
            shift_width: width,
            latched_ch: 0,
            latched_is_vol: false,
            tone: [0; 4],
            vol: [15; 4],
            gg_stereo: 0xFF,
            muted: [false; 4],
            phase: [0.0; 4],
            polarity: [false; 4],
            lfsr: 1u16 << (width - 1),
        }
    }

    fn reset(&mut self) {
        self.latched_ch = 0;
        self.latched_is_vol = false;
        self.tone = [0; 4];
        self.vol = [15; 4];
        self.gg_stereo = 0xFF;
        self.phase = [0.0; 4];
        self.polarity = [false; 4];
        self.lfsr = 1u16 << (self.shift_width - 1);
    }

    fn write(&mut self, data: u8) {
        if (data & 0x80) != 0 {
            let ch = usize::from((data >> 5) & 0x03);
            let is_vol = (data & 0x10) != 0;
            self.latched_ch = ch;
            self.latched_is_vol = is_vol;
            if is_vol {
                self.vol[ch] = data & 0x0F;
            } else if ch == 3 {
                self.tone[3] = u16::from(data & 0x07);
                self.lfsr = 1u16 << (self.shift_width - 1);
            } else {
                self.tone[ch] = (self.tone[ch] & 0x03F0) | u16::from(data & 0x0F);
            }
        } else if self.latched_is_vol {
            self.vol[self.latched_ch] = data & 0x0F;
        } else if self.latched_ch == 3 {
            self.tone[3] = u16::from(data & 0x07);
            self.lfsr = 1u16 << (self.shift_width - 1);
        } else {
            let hi = u16::from(data & 0x3F) << 4;
            self.tone[self.latched_ch] = (self.tone[self.latched_ch] & 0x000F) | hi;
        }
    }

    fn step_sample(&mut self, ch_pcm: &mut [f32; 4]) -> (f32, f32) {
        // 2 dB attenuation per volume step; step 15 is silent.
        let amp = |vol_reg: u8| -> f32 {
            if vol_reg >= 15 {
                0.0
            } else {
                10.0_f32.powf(-0.1 * f32::from(vol_reg)) * 0.22
            }
        };

        let ticks_per_sample = f64::from(self.clock_hz) / (16.0 * f64::from(self.sample_rate));
        let mut out_l = 0.0f32;
        let mut out_r = 0.0f32;

        for (ch, slot) in ch_pcm.iter_mut().enumerate().take(3) {
            let period = self.tone[ch];
            if period == 0 {
                self.polarity[ch] = true;
            } else {
                self.phase[ch] += ticks_per_sample;
                let p = f64::from(period);
                if self.phase[ch] >= p {
                    let flips = (self.phase[ch] / p).floor() as u64;
                    self.phase[ch] -= flips as f64 * p;
                    if (flips & 1) != 0 {
                        self.polarity[ch] = !self.polarity[ch];
                    }
                }
            }
            let raw = if self.muted[ch] {
                0.0
            } else {
                let s = if self.polarity[ch] { 1.0 } else { -1.0 };
                s * amp(self.vol[ch])
            };
            *slot = raw;
            if (self.gg_stereo & (0x10 << ch)) != 0 {
                out_l += raw;
            }
            if (self.gg_stereo & (0x01 << ch)) != 0 {
                out_r += raw;
            }
        }

        // Noise channel (Ch 3)
        let n_reg = self.tone[3] & 0x07;
        let n_period = match n_reg & 0x03 {
            0 => 16.0,
            1 => 32.0,
            2 => 64.0,
            _ => f64::from(self.tone[2].max(1)),
        };
        self.phase[3] += ticks_per_sample;
        let white_noise = (n_reg & 0x04) != 0;
        let width_shift = self.shift_width - 1;
        let steps = (self.phase[3] / n_period).floor() as usize;
        if steps > 0 {
            self.phase[3] -= steps as f64 * n_period;
            for _ in 0..steps.min(64) {
                let fb = if white_noise {
                    (self.lfsr & self.feedback_mask).count_ones() as u16 & 1
                } else {
                    self.lfsr & 1
                };
                self.lfsr = (self.lfsr >> 1) | (fb << width_shift);
            }
        }
        let noise_sample = if self.muted[3] {
            0.0
        } else {
            let s = if (self.lfsr & 1) != 0 { 1.0 } else { -1.0 };
            s * amp(self.vol[3])
        };
        ch_pcm[3] = noise_sample;
        if (self.gg_stereo & 0x80) != 0 {
            out_l += noise_sample;
        }
        if (self.gg_stereo & 0x08) != 0 {
            out_r += noise_sample;
        }
        (out_l, out_r)
    }

    fn channel_freq_hz(&self, ch: usize) -> f32 {
        if ch >= 3 {
            let n_period = match self.tone[3] & 0x03 {
                0 => 16.0,
                1 => 32.0,
                2 => 64.0,
                _ => f64::from(self.tone[2].max(1)),
            };
            return (f64::from(self.clock_hz) / (32.0 * n_period)) as f32;
        }
        let p = self.tone[ch];
        if p == 0 {
            0.0
        } else {
            (f64::from(self.clock_hz) / (32.0 * f64::from(p))) as f32
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Gd3Info {
    title_en: String,
    title_jp: Option<String>,
    author_en: String,
    author_jp: Option<String>,
    copyright: String,
}

#[derive(Clone, Debug)]
struct VgmHeader {
    version: u32,
    data_start: usize,
    data_end: usize,
    loop_pos: Option<usize>,
    total_samples: u32,
    loop_samples: u32,
    sn76489_clock: u32,
    sn76489_feedback: u16,
    sn76489_shift_width: u8,
    ym2413_clock: u32,
    ym2612_clock: u32,
    ym2151_clock: u32,
    ym2608_clock: u32,
    ym2610_clock: u32,
    ym2610_is_b: bool,
    ym2203_clock: u32,
    ym3812_clock: u32,
    ymf262_clock: u32,
    dmg_clock: u32,
    gd3: Gd3Info,
}

pub(crate) struct YmfmYm2151Chip {
    ptr: *mut OpaqueYm2151,
    clock_hz: u32,
}

// SAFETY: `OpaqueYm2151` owns its isolated `ymfm::ym2151` state with no shared globals.
unsafe impl Send for YmfmYm2151Chip {}

impl Drop for YmfmYm2151Chip {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was allocated by `modtrak_ymfm_ym2151_create` and dropped once here.
            unsafe { modtrak_ymfm_ym2151_destroy(self.ptr) };
            self.ptr = std::ptr::null_mut();
        }
    }
}

impl YmfmYm2151Chip {
    pub(crate) fn new(sample_rate: u32, clock_hz: u32) -> Result<Self, ChipBackendError> {
        let clk = if clock_hz == 0 {
            DEFAULT_YM2151_CLOCK
        } else {
            clock_hz
        };
        // SAFETY: Valid primitive args; returns heap pointer or null on failure.
        let ptr = unsafe { modtrak_ymfm_ym2151_create(sample_rate, clk) };
        if ptr.is_null() {
            return Err(ChipBackendError::Unavailable("ymfm YM2151 init failed"));
        }
        Ok(Self { ptr, clock_hz: clk })
    }

    pub(crate) fn reset(&mut self, sample_rate: u32) {
        // SAFETY: `self.ptr` is valid while `Self` is alive.
        unsafe { modtrak_ymfm_ym2151_reset(self.ptr, sample_rate, self.clock_hz) };
    }

    pub(crate) fn write(&mut self, reg: u8, val: u8) {
        // SAFETY: `self.ptr` is valid while `Self` is alive.
        unsafe { modtrak_ymfm_ym2151_write(self.ptr, reg, val) };
    }

    pub(crate) fn generate(&mut self) -> (f32, f32) {
        let mut l = 0i16;
        let mut r = 0i16;
        // SAFETY: `self.ptr`, `l`, and `r` are valid for the call.
        unsafe { modtrak_ymfm_ym2151_generate(self.ptr, &mut l, &mut r) };
        (f32::from(l) / 32768.0, f32::from(r) / 32768.0)
    }

    pub(crate) fn sample_channels(&mut self, out: &mut [i16]) {
        // SAFETY: `self.ptr` is valid and `out` buffer length is passed accurately.
        unsafe {
            modtrak_ymfm_ym2151_sample_channels(self.ptr, out.as_mut_ptr(), out.len() as i32)
        };
    }
}

use crate::opl::YmfmOpl3Chip;

struct YmfmYm3812Chip {
    ptr: *mut OpaqueYm3812,
    clock_hz: u32,
}

// SAFETY: `OpaqueYm3812` owns its isolated `ymfm::ym3812` state with no shared globals.
unsafe impl Send for YmfmYm3812Chip {}

impl Drop for YmfmYm3812Chip {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was allocated by `modtrak_ymfm_ym3812_create` and dropped once here.
            unsafe { modtrak_ymfm_ym3812_destroy(self.ptr) };
            self.ptr = std::ptr::null_mut();
        }
    }
}

impl YmfmYm3812Chip {
    fn new(sample_rate: u32, clock_hz: u32) -> Result<Self, ChipBackendError> {
        let clk = if clock_hz == 0 {
            DEFAULT_YM3812_CLOCK
        } else {
            clock_hz
        };
        // SAFETY: Valid primitive args; returns heap pointer or null on failure.
        let ptr = unsafe { modtrak_ymfm_ym3812_create(sample_rate, clk) };
        if ptr.is_null() {
            return Err(ChipBackendError::Unavailable("ymfm YM3812 init failed"));
        }
        Ok(Self { ptr, clock_hz: clk })
    }

    fn reset(&mut self, sample_rate: u32) {
        // SAFETY: `self.ptr` is valid while `Self` is alive.
        unsafe { modtrak_ymfm_ym3812_reset(self.ptr, sample_rate, self.clock_hz) };
    }

    fn write(&mut self, reg: u8, val: u8) {
        // SAFETY: `self.ptr` is valid while `Self` is alive.
        unsafe { modtrak_ymfm_ym3812_write(self.ptr, reg, val) };
    }

    fn generate(&mut self) -> (f32, f32) {
        let mut l = 0i16;
        let mut r = 0i16;
        // SAFETY: `self.ptr`, `l`, and `r` are valid for the call.
        unsafe { modtrak_ymfm_ym3812_generate(self.ptr, &mut l, &mut r) };
        (f32::from(l) / 32768.0, f32::from(r) / 32768.0)
    }

    fn sample_channels(&mut self, out: &mut [i16]) {
        // SAFETY: `self.ptr` is valid and `out` buffer length is passed accurately.
        unsafe {
            modtrak_ymfm_ym3812_sample_channels(self.ptr, out.as_mut_ptr(), out.len() as i32)
        };
    }
}

struct YmfmYm2203Chip {
    ptr: *mut OpaqueYm2203,
    clock_hz: u32,
}

// SAFETY: `OpaqueYm2203` owns its isolated `ymfm::ym2203` state with no shared globals.
unsafe impl Send for YmfmYm2203Chip {}

impl Drop for YmfmYm2203Chip {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was allocated by `modtrak_ymfm_ym2203_create` and dropped once here.
            unsafe { modtrak_ymfm_ym2203_destroy(self.ptr) };
            self.ptr = std::ptr::null_mut();
        }
    }
}

impl YmfmYm2203Chip {
    fn new(sample_rate: u32, clock_hz: u32) -> Result<Self, ChipBackendError> {
        let clk = if clock_hz == 0 {
            DEFAULT_YM2203_CLOCK
        } else {
            clock_hz
        };
        // SAFETY: Valid primitive args; returns heap pointer or null on failure.
        let ptr = unsafe { modtrak_ymfm_ym2203_create(sample_rate, clk) };
        if ptr.is_null() {
            return Err(ChipBackendError::Unavailable("ymfm YM2203 init failed"));
        }
        Ok(Self { ptr, clock_hz: clk })
    }

    fn reset(&mut self, sample_rate: u32) {
        // SAFETY: `self.ptr` is valid while `Self` is alive.
        unsafe { modtrak_ymfm_ym2203_reset(self.ptr, sample_rate, self.clock_hz) };
    }

    fn write(&mut self, reg: u8, val: u8) {
        // SAFETY: `self.ptr` is valid while `Self` is alive.
        unsafe { modtrak_ymfm_ym2203_write(self.ptr, reg, val) };
    }

    fn generate(&mut self) -> (f32, f32) {
        let mut l = 0i16;
        let mut r = 0i16;
        // SAFETY: `self.ptr`, `l`, and `r` are valid for the call.
        unsafe { modtrak_ymfm_ym2203_generate(self.ptr, &mut l, &mut r) };
        (f32::from(l) / 32768.0, f32::from(r) / 32768.0)
    }

    fn sample_channels(&mut self, out: &mut [i16]) {
        // SAFETY: `self.ptr` is valid and `out` buffer length is passed accurately.
        unsafe {
            modtrak_ymfm_ym2203_sample_channels(self.ptr, out.as_mut_ptr(), out.len() as i32)
        };
    }
}

struct YmfmYm2608Chip {
    ptr: *mut OpaqueYm2608,
    clock_hz: u32,
}

// SAFETY: `OpaqueYm2608` owns its isolated `ymfm::ym2608` state with no shared globals.
unsafe impl Send for YmfmYm2608Chip {}

impl Drop for YmfmYm2608Chip {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was allocated by `modtrak_ymfm_ym2608_create` and dropped once here.
            unsafe { modtrak_ymfm_ym2608_destroy(self.ptr) };
            self.ptr = std::ptr::null_mut();
        }
    }
}

impl YmfmYm2608Chip {
    fn new(sample_rate: u32, clock_hz: u32) -> Result<Self, ChipBackendError> {
        let clk = if clock_hz == 0 {
            DEFAULT_YM2608_CLOCK
        } else {
            clock_hz
        };
        // SAFETY: Valid primitive args; returns heap pointer or null on failure.
        let ptr = unsafe { modtrak_ymfm_ym2608_create(sample_rate, clk) };
        if ptr.is_null() {
            return Err(ChipBackendError::Unavailable("ymfm YM2608 init failed"));
        }
        Ok(Self { ptr, clock_hz: clk })
    }

    fn reset(&mut self, sample_rate: u32) {
        // SAFETY: `self.ptr` is valid while `Self` is alive.
        unsafe { modtrak_ymfm_ym2608_reset(self.ptr, sample_rate, self.clock_hz) };
    }

    fn write(&mut self, port: u8, reg: u8, val: u8) {
        // SAFETY: `self.ptr` is valid while `Self` is alive.
        unsafe { modtrak_ymfm_ym2608_write(self.ptr, port, reg, val) };
    }

    fn write_rom(&mut self, which: u8, total_size: u32, offset: u32, data: &[u8]) {
        // SAFETY: `self.ptr` is valid and `data` slice bounds are passed accurately.
        unsafe {
            modtrak_ymfm_ym2608_write_rom(
                self.ptr,
                which,
                total_size,
                offset,
                data.as_ptr(),
                data.len(),
            );
        }
    }

    fn generate(&mut self) -> (f32, f32) {
        let mut l = 0i16;
        let mut r = 0i16;
        // SAFETY: `self.ptr`, `l`, and `r` are valid for the call.
        unsafe { modtrak_ymfm_ym2608_generate(self.ptr, &mut l, &mut r) };
        (f32::from(l) / 32768.0, f32::from(r) / 32768.0)
    }

    fn sample_channels(&mut self, out: &mut [i16]) {
        // SAFETY: `self.ptr` is valid and `out` buffer length is passed accurately.
        unsafe {
            modtrak_ymfm_ym2608_sample_channels(self.ptr, out.as_mut_ptr(), out.len() as i32)
        };
    }
}

struct YmfmYm2610Chip {
    ptr: *mut OpaqueYm2610,
    clock_hz: u32,
    is_b: bool,
}

// SAFETY: `OpaqueYm2610` owns its isolated `ymfm::ym2610` state with no shared globals.
unsafe impl Send for YmfmYm2610Chip {}

impl Drop for YmfmYm2610Chip {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            // SAFETY: `self.ptr` was allocated by `modtrak_ymfm_ym2610_create` and dropped once here.
            unsafe { modtrak_ymfm_ym2610_destroy(self.ptr) };
            self.ptr = std::ptr::null_mut();
        }
    }
}

impl YmfmYm2610Chip {
    fn new(sample_rate: u32, clock_hz: u32, is_b: bool) -> Result<Self, ChipBackendError> {
        let clk = if clock_hz == 0 {
            DEFAULT_YM2610_CLOCK
        } else {
            clock_hz
        };
        // SAFETY: Valid primitive args; returns heap pointer or null on failure.
        let ptr = unsafe { modtrak_ymfm_ym2610_create(sample_rate, clk, u8::from(is_b)) };
        if ptr.is_null() {
            return Err(ChipBackendError::Unavailable("ymfm YM2610 init failed"));
        }
        Ok(Self {
            ptr,
            clock_hz: clk,
            is_b,
        })
    }

    fn reset(&mut self, sample_rate: u32) {
        // SAFETY: `self.ptr` is valid while `Self` is alive.
        unsafe { modtrak_ymfm_ym2610_reset(self.ptr, sample_rate, self.clock_hz) };
    }

    fn write(&mut self, port: u8, reg: u8, val: u8) {
        // SAFETY: `self.ptr` is valid while `Self` is alive.
        unsafe { modtrak_ymfm_ym2610_write(self.ptr, port, reg, val) };
    }

    fn write_rom(&mut self, which: u8, total_size: u32, offset: u32, data: &[u8]) {
        // SAFETY: `self.ptr` is valid and `data` slice bounds are passed accurately.
        unsafe {
            modtrak_ymfm_ym2610_write_rom(
                self.ptr,
                which,
                total_size,
                offset,
                data.as_ptr(),
                data.len(),
            );
        }
    }

    fn generate(&mut self) -> (f32, f32) {
        let mut l = 0i16;
        let mut r = 0i16;
        // SAFETY: `self.ptr`, `l`, and `r` are valid for the call.
        unsafe { modtrak_ymfm_ym2610_generate(self.ptr, &mut l, &mut r) };
        (f32::from(l) / 32768.0, f32::from(r) / 32768.0)
    }

    fn sample_channels(&mut self, out: &mut [i16]) {
        // SAFETY: `self.ptr` is valid and `out` buffer length is passed accurately.
        unsafe {
            modtrak_ymfm_ym2610_sample_channels(self.ptr, out.as_mut_ptr(), out.len() as i32)
        };
    }
}

pub(crate) struct DmgApu {
    pub(crate) clock_hz: u32,
    sample_rate: u32,
    pub(crate) regs: [u8; 0x30],
    phase: [f64; 4],
    wave_idx: usize,
    lfsr: u16,
    frame_seq_phase: f64,
    frame_seq_step: u8,
    active: [bool; 4],
    len_enabled: [bool; 4],
    len_counter: [u16; 4],
    env_vol: [u8; 4],
    env_add: [bool; 4],
    env_period: [u8; 4],
    env_timer: [u8; 4],
    pub(crate) muted: [bool; 4],
}

impl DmgApu {
    pub(crate) fn new(clock_hz: u32, sample_rate: u32) -> Self {
        Self {
            clock_hz: if clock_hz == 0 {
                DEFAULT_DMG_CLOCK
            } else {
                clock_hz
            },
            sample_rate: sample_rate.max(1),
            regs: [0; 0x30],
            phase: [0.0; 4],
            wave_idx: 0,
            lfsr: 0x7FFF,
            frame_seq_phase: 0.0,
            frame_seq_step: 0,
            active: [false; 4],
            len_enabled: [false; 4],
            len_counter: [0; 4],
            env_vol: [0; 4],
            env_add: [false; 4],
            env_period: [0; 4],
            env_timer: [0; 4],
            muted: [false; 4],
        }
    }

    pub(crate) fn reset(&mut self) {
        self.regs.fill(0);
        self.phase = [0.0; 4];
        self.wave_idx = 0;
        self.lfsr = 0x7FFF;
        self.frame_seq_phase = 0.0;
        self.frame_seq_step = 0;
        self.active = [false; 4];
        self.len_enabled = [false; 4];
        self.len_counter = [0; 4];
        self.env_vol = [0; 4];
        self.env_add = [false; 4];
        self.env_period = [0; 4];
        self.env_timer = [0; 4];
    }

    fn trigger(&mut self, ch: usize) {
        if self.len_counter[ch] == 0 {
            self.len_counter[ch] = if ch == 2 { 256 } else { 64 };
        }
        match ch {
            0 | 1 | 3 => {
                let env_reg = match ch {
                    0 => 0x02,
                    1 => 0x07,
                    _ => 0x11,
                };
                let env = self.regs[env_reg];
                self.env_vol[ch] = (env >> 4) & 0x0F;
                self.env_add[ch] = (env & 0x08) != 0;
                self.env_period[ch] = env & 0x07;
                self.env_timer[ch] = self.env_period[ch];
                self.active[ch] = (env & 0xF8) != 0;
                if ch == 3 {
                    self.lfsr = 0x7FFF;
                }
            }
            2 => {
                self.wave_idx = 0;
                self.active[2] = (self.regs[0x0A] & 0x80) != 0;
            }
            _ => {}
        }
    }

    fn clock_frame_sequencer(&mut self) {
        let step = self.frame_seq_step;
        self.frame_seq_step = (self.frame_seq_step + 1) & 7;
        // 256 Hz length counters on steps 0, 2, 4, 6
        if (step & 1) == 0 {
            for ch in 0..4 {
                if self.len_enabled[ch] && self.len_counter[ch] > 0 {
                    self.len_counter[ch] -= 1;
                    if self.len_counter[ch] == 0 {
                        self.active[ch] = false;
                    }
                }
            }
        }
        // 64 Hz volume envelopes on step 7
        if step == 7 {
            for ch in [0usize, 1, 3] {
                if self.active[ch] && self.env_period[ch] > 0 {
                    if self.env_timer[ch] > 0 {
                        self.env_timer[ch] -= 1;
                    }
                    if self.env_timer[ch] == 0 {
                        self.env_timer[ch] = self.env_period[ch];
                        if self.env_add[ch] {
                            self.env_vol[ch] = (self.env_vol[ch] + 1).min(15);
                        } else {
                            self.env_vol[ch] = self.env_vol[ch].saturating_sub(1);
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn write(&mut self, reg: u8, val: u8) {
        let idx = usize::from(reg);
        if idx >= self.regs.len() {
            return;
        }
        self.regs[idx] = val;
        match idx {
            0x01 => self.len_counter[0] = 64 - u16::from(val & 0x3F),
            0x02 if (val & 0xF8) == 0 => self.active[0] = false,
            0x04 => {
                self.len_enabled[0] = (val & 0x40) != 0;
                if (val & 0x80) != 0 {
                    self.trigger(0);
                }
            }
            0x06 => self.len_counter[1] = 64 - u16::from(val & 0x3F),
            0x07 if (val & 0xF8) == 0 => self.active[1] = false,
            0x09 => {
                self.len_enabled[1] = (val & 0x40) != 0;
                if (val & 0x80) != 0 {
                    self.trigger(1);
                }
            }
            0x0A if (val & 0x80) == 0 => self.active[2] = false,
            0x0B => self.len_counter[2] = 256 - u16::from(val),
            0x0E => {
                self.len_enabled[2] = (val & 0x40) != 0;
                if (val & 0x80) != 0 {
                    self.trigger(2);
                }
            }
            0x10 => self.len_counter[3] = 64 - u16::from(val & 0x3F),
            0x11 if (val & 0xF8) == 0 => self.active[3] = false,
            0x13 => {
                self.len_enabled[3] = (val & 0x40) != 0;
                if (val & 0x80) != 0 {
                    self.trigger(3);
                }
            }
            0x16 if (val & 0x80) == 0 => {
                self.active = [false; 4];
                self.env_vol = [0; 4];
                self.len_counter = [0; 4];
            }
            _ => {}
        }
    }

    pub(crate) fn pulse_freq(&self, lo_reg: usize, hi_reg: usize) -> f32 {
        let raw = u16::from(self.regs[lo_reg]) | (u16::from(self.regs[hi_reg] & 0x07) << 8);
        if raw >= 2048 {
            0.0
        } else {
            131_072.0 / f32::from(2048 - raw)
        }
    }

    pub(crate) fn wave_freq(&self) -> f32 {
        let raw = u16::from(self.regs[0x0D]) | (u16::from(self.regs[0x0E] & 0x07) << 8);
        if raw >= 2048 {
            0.0
        } else {
            65_536.0 / f32::from(2048 - raw)
        }
    }

    pub(crate) fn step_sample(&mut self, ch_pcm: &mut [f32; 4]) -> (f32, f32) {
        const DUTY: [[f32; 8]; 4] = [
            [-1.0, -1.0, -1.0, -1.0, -1.0, -1.0, -1.0, 1.0],
            [1.0, -1.0, -1.0, -1.0, -1.0, -1.0, -1.0, 1.0],
            [1.0, -1.0, -1.0, -1.0, -1.0, 1.0, 1.0, 1.0],
            [-1.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0, -1.0],
        ];
        if (self.regs[0x16] & 0x80) == 0 {
            ch_pcm.fill(0.0);
            return (0.0, 0.0);
        }
        let sr = f64::from(self.sample_rate);
        self.frame_seq_phase += 512.0 / sr;
        while self.frame_seq_phase >= 1.0 {
            self.frame_seq_phase -= 1.0;
            self.clock_frame_sequencer();
        }
        let nr51 = self.regs[0x15];
        let mut out_l = 0.0f32;
        let mut out_r = 0.0f32;

        // CH1 & CH2 Pulse
        for (ch, (duty_reg, lo_reg, hi_reg)) in
            [(0x01usize, 0x03usize, 0x04usize), (0x06, 0x08, 0x09)]
                .into_iter()
                .enumerate()
        {
            let freq = self.pulse_freq(lo_reg, hi_reg);
            let vol = self.env_vol[ch];
            let raw = if self.muted[ch] || !self.active[ch] || vol == 0 || freq <= 0.0 {
                0.0
            } else {
                self.phase[ch] = (self.phase[ch] + (f64::from(freq) * 8.0) / sr) % 8.0;
                let duty_idx = usize::from((self.regs[duty_reg] >> 6) & 0x03);
                let step = (self.phase[ch] as usize) & 7;
                DUTY[duty_idx][step] * (f32::from(vol) / 15.0) * 0.22
            };
            ch_pcm[ch] = raw;
            if (nr51 & (0x10 << ch)) != 0 {
                out_l += raw;
            }
            if (nr51 & (0x01 << ch)) != 0 {
                out_r += raw;
            }
        }

        // CH3 Wave (32 x 4-bit samples at 0xFF30..0xFF3F => regs[0x20..0x30])
        let wave_on = self.active[2] && (self.regs[0x0A] & 0x80) != 0;
        let wave_freq = self.wave_freq();
        let wave_shift = match (self.regs[0x0C] >> 5) & 0x03 {
            0 => 4,
            1 => 0,
            2 => 1,
            _ => 2,
        };
        let wave_raw = if self.muted[2] || !wave_on || wave_shift == 4 || wave_freq <= 0.0 {
            0.0
        } else {
            self.phase[2] += (f64::from(wave_freq) * 32.0) / sr;
            let adv = self.phase[2].floor() as usize;
            if adv > 0 {
                self.phase[2] -= adv as f64;
                self.wave_idx = (self.wave_idx + adv) & 31;
            }
            let byte = self.regs[0x20 + (self.wave_idx >> 1)];
            let nibble = if (self.wave_idx & 1) == 0 {
                byte >> 4
            } else {
                byte & 0x0F
            };
            let shifted = nibble >> wave_shift;
            ((f32::from(shifted) / 7.5) - 1.0) * 0.22
        };
        ch_pcm[2] = wave_raw;
        if (nr51 & 0x40) != 0 {
            out_l += wave_raw;
        }
        if (nr51 & 0x04) != 0 {
            out_r += wave_raw;
        }

        // CH4 Noise LFSR
        let n_vol = self.env_vol[3];
        let nr43 = self.regs[0x12];
        let div = f64::from((nr43 & 0x07).max(1)) * 0.5;
        let shift = (nr43 >> 4) & 0x0F;
        let n_freq = f64::from(self.clock_hz) / (8.0 * div * 2.0_f64.powi(i32::from(shift) + 1));
        let n_raw = if self.muted[3] || !self.active[3] || n_vol == 0 {
            0.0
        } else {
            self.phase[3] += n_freq / sr;
            let steps = self.phase[3].floor() as usize;
            if steps > 0 {
                self.phase[3] -= steps as f64;
                let width7 = (nr43 & 0x08) != 0;
                for _ in 0..steps.min(64) {
                    let xor_bit = (self.lfsr ^ (self.lfsr >> 1)) & 1;
                    self.lfsr = (self.lfsr >> 1) | (xor_bit << 14);
                    if width7 {
                        self.lfsr = (self.lfsr & !(1 << 6)) | (xor_bit << 6);
                    }
                }
            }
            let s = if (self.lfsr & 1) == 0 { 1.0 } else { -1.0 };
            s * (f32::from(n_vol) / 15.0) * 0.18
        };
        ch_pcm[3] = n_raw;
        if (nr51 & 0x80) != 0 {
            out_l += n_raw;
        }
        if (nr51 & 0x08) != 0 {
            out_r += n_raw;
        }

        (out_l.clamp(-1.0, 1.0), out_r.clamp(-1.0, 1.0))
    }
}

fn read_u32_le(data: &[u8], off: usize) -> u32 {
    data.get(off..off + 4)
        .and_then(|s| s.try_into().ok())
        .map_or(0, u32::from_le_bytes)
}

fn read_u16_le(data: &[u8], off: usize) -> u16 {
    data.get(off..off + 2)
        .and_then(|s| s.try_into().ok())
        .map_or(0, u16::from_le_bytes)
}

pub fn is_vgz_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= 2 && bytes[0] == 0x1F && bytes[1] == 0x8B
}

pub fn is_vgm_bytes(bytes: &[u8]) -> bool {
    bytes.get(0..4) == Some(b"Vgm ") || is_vgz_bytes(bytes)
}

fn maybe_decompress_vgm(bytes: &[u8]) -> Result<Vec<u8>, ChipBackendError> {
    if !is_vgz_bytes(bytes) {
        return Ok(bytes.to_vec());
    }
    let mut decoder = GzDecoder::new(bytes);
    let mut out = Vec::new();
    let mut chunk = [0u8; 16 * 1024];
    loop {
        let n = decoder
            .read(&mut chunk)
            .map_err(|_| ChipBackendError::InvalidFile)?;
        if n == 0 {
            break;
        }
        if out.len().saturating_add(n) > MAX_VGZ_DECOMPRESSED_BYTES {
            return Err(ChipBackendError::InvalidFile);
        }
        out.extend_from_slice(&chunk[..n]);
    }
    Ok(out)
}

fn parse_gd3(data: &[u8], offset: usize) -> Gd3Info {
    if offset.checked_add(12).is_none_or(|end| end > data.len())
        || data.get(offset..offset + 4) != Some(b"Gd3 ")
    {
        return Gd3Info::default();
    }
    let payload_len = usize::try_from(read_u32_le(data, offset + 8)).unwrap_or(0);
    let start = offset + 12;
    let end = start.saturating_add(payload_len).min(data.len());
    let slice = &data[start..end];

    let mut units = Vec::with_capacity(slice.len() / 2);
    for pair in slice.as_chunks::<2>().0 {
        units.push(u16::from_le_bytes(*pair));
    }
    let mut fields: [String; 11] = std::array::from_fn(|_| String::new());
    let mut field_idx = 0usize;
    let mut seg_start = 0usize;
    for (i, &u) in units.iter().enumerate() {
        if u == 0 {
            fields[field_idx] = String::from_utf16_lossy(&units[seg_start..i])
                .trim()
                .to_owned();
            field_idx += 1;
            seg_start = i + 1;
            if field_idx >= fields.len() {
                break;
            }
        }
    }
    let [
        track_en,
        track_jp,
        game_en,
        game_jp,
        _sys_en,
        _sys_jp,
        author_en,
        author_jp,
        date,
        _ripper,
        notes,
    ] = fields;

    let title_en = match (track_en.is_empty(), game_en.is_empty()) {
        (false, false) => format!("{track_en} ({game_en})"),
        (false, true) => track_en,
        (true, false) => game_en,
        (true, true) => String::new(),
    };
    let jp_title_joined = match (track_jp.is_empty(), game_jp.is_empty()) {
        (false, false) => Some(format!("{track_jp} ({game_jp})")),
        (false, true) => Some(track_jp),
        (true, false) => Some(game_jp),
        (true, true) => None,
    };
    let jp_author = (!author_jp.is_empty()).then_some(author_jp);
    let copyright = [date.as_str(), notes.as_str()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" | ");

    Gd3Info {
        title_en,
        title_jp: jp_title_joined,
        author_en,
        author_jp: jp_author,
        copyright,
    }
}

fn parse_vgm_header(data: &[u8]) -> Result<VgmHeader, ChipBackendError> {
    if data.len() < 0x40 || data.get(0..4) != Some(b"Vgm ") {
        return Err(ChipBackendError::InvalidFile);
    }
    let eof_rel = read_u32_le(data, 0x04);
    let data_end = if eof_rel == 0 {
        data.len()
    } else {
        usize::try_from(0x04u64.saturating_add(u64::from(eof_rel)))
            .unwrap_or(data.len())
            .min(data.len())
    };
    let version = read_u32_le(data, 0x08);
    let sn76489_clock = read_u32_le(data, 0x0C) & 0x3FFF_FFFF;
    let ym2413_clock = read_u32_le(data, 0x10) & 0x3FFF_FFFF;
    let gd3_rel = read_u32_le(data, 0x14);
    let gd3 = if gd3_rel > 0 {
        let abs = usize::try_from(0x14u64.saturating_add(u64::from(gd3_rel))).unwrap_or(data.len());
        parse_gd3(data, abs)
    } else {
        Gd3Info::default()
    };
    let total_samples = read_u32_le(data, 0x18);
    let loop_rel = read_u32_le(data, 0x1C);
    let loop_samples = read_u32_le(data, 0x20);
    let (sn76489_feedback, sn76489_shift_width) = if version >= 0x0110 {
        (
            read_u16_le(data, 0x28),
            data.get(0x2A).copied().unwrap_or(16),
        )
    } else {
        (0x0009, 16)
    };
    let ym2612_clock = if version >= 0x0110 && data.len() >= 0x30 {
        read_u32_le(data, 0x2C) & 0x3FFF_FFFF
    } else {
        0
    };
    let ym2151_clock = if data.len() >= 0x34 {
        read_u32_le(data, 0x30) & 0x3FFF_FFFF
    } else {
        0
    };
    let data_start = if version >= 0x0150 && data.len() >= 0x38 {
        let rel = read_u32_le(data, 0x34);
        if rel == 0 {
            0x40
        } else {
            usize::try_from(0x34u64.saturating_add(u64::from(rel))).unwrap_or(0x40)
        }
    } else {
        0x40
    };
    let ym2203_clock = if version >= 0x0151 && data_start >= 0x48 && data.len() >= 0x48 {
        read_u32_le(data, 0x44) & 0x3FFF_FFFF
    } else {
        0
    };
    let ym2608_clock = if version >= 0x0151 && data_start >= 0x4C && data.len() >= 0x4C {
        read_u32_le(data, 0x48) & 0x3FFF_FFFF
    } else {
        0
    };
    let (ym2610_clock, ym2610_is_b) =
        if version >= 0x0151 && data_start >= 0x50 && data.len() >= 0x50 {
            let raw = read_u32_le(data, 0x4C);
            (raw & 0x3FFF_FFFF, (raw & 0x8000_0000) != 0)
        } else {
            (0, false)
        };
    let ym3812_clock = if version >= 0x0151 && data_start >= 0x54 && data.len() >= 0x54 {
        read_u32_le(data, 0x50) & 0x3FFF_FFFF
    } else {
        0
    };
    let ymf262_clock = if version >= 0x0151 && data_start >= 0x60 && data.len() >= 0x60 {
        read_u32_le(data, 0x5C) & 0x3FFF_FFFF
    } else {
        0
    };
    let dmg_clock = if version >= 0x0161 && data_start >= 0x84 && data.len() >= 0x84 {
        read_u32_le(data, 0x80) & 0x3FFF_FFFF
    } else {
        0
    };
    if data_start >= data_end || data_start < 0x40 {
        return Err(ChipBackendError::InvalidFile);
    }
    if ym2612_clock == 0
        && sn76489_clock == 0
        && ym2413_clock == 0
        && ym2151_clock == 0
        && ym2608_clock == 0
        && ym2610_clock == 0
        && ym2203_clock == 0
        && ym3812_clock == 0
        && ymf262_clock == 0
        && dmg_clock == 0
    {
        return Err(ChipBackendError::UnsupportedFormat);
    }

    let loop_pos = (loop_rel > 0)
        .then(|| usize::try_from(0x1Cu64.saturating_add(u64::from(loop_rel))).ok())
        .flatten()
        .filter(|&pos| pos >= data_start && pos < data_end);

    Ok(VgmHeader {
        version,
        data_start,
        data_end,
        loop_pos,
        total_samples,
        loop_samples,
        sn76489_clock,
        sn76489_feedback,
        sn76489_shift_width,
        ym2413_clock,
        ym2612_clock,
        ym2151_clock,
        ym2608_clock,
        ym2610_clock,
        ym2610_is_b,
        ym2203_clock,
        ym3812_clock,
        ymf262_clock,
        dmg_clock,
        gd3,
    })
}

pub struct VgmChipBackend {
    data: Vec<u8>,
    header: VgmHeader,
    metadata: ChipMetadata,
    sample_rate: u32,
    cursor: usize,
    wait_vgm_samples: u32,
    sample_phase: f64,
    rendered_frames: u64,
    total_target_frames: u64,
    loop_count: u32,
    finished: bool,
    ym2612: Option<YmfmYm2612Chip>,
    ym2612_regs: [[u8; 256]; 2],
    ym2612_muted: [bool; 6],
    ym2413: Option<YmfmYm2413Chip>,
    ym2413_regs: [u8; 64],
    ym2413_muted: [bool; 9],
    psg: Option<Sn76489Psg>,
    ym2151: Option<YmfmYm2151Chip>,
    ym2151_regs: [u8; 256],
    ym2151_muted: [bool; 8],
    ym2608: Option<YmfmYm2608Chip>,
    ym2608_regs: [[u8; 256]; 2],
    ym2608_muted: [bool; 9],
    ym2610: Option<YmfmYm2610Chip>,
    ym2610_regs: Box<[[u8; 256]; 2]>,
    ym2610_muted: [bool; 9],
    ym2203: Option<YmfmYm2203Chip>,
    ym2203_regs: [u8; 256],
    ym2203_muted: [bool; 6],
    ym3812: Option<YmfmYm3812Chip>,
    ym3812_regs: [u8; 256],
    ym3812_muted: [bool; 9],
    ymf262: Option<YmfmOpl3Chip>,
    ymf262_regs: Box<[[u8; 256]; 2]>,
    ymf262_muted: [bool; 18],
    dmg: Option<DmgApu>,
    dmg_scratch: [f32; 4],
    data_banks: [Vec<u8>; 4],
    pcm_pos: usize,
    voice_scopes: Vec<[f32; CHANNEL_SCOPE_SAMPLES]>,
    ch6_scratch: [i16; 6],
    ch9_scratch: [i16; 9],
    psg_scratch: [f32; 4],
}

impl VgmChipBackend {
    pub fn from_bytes(bytes: &[u8], sample_rate: u32) -> Result<Self, ChipBackendError> {
        validate_chip_sample_rate(sample_rate)?;
        let data = maybe_decompress_vgm(bytes)?;
        let header = parse_vgm_header(&data)?;
        let has_ym2612 = header.ym2612_clock > 0;
        let has_ym2413 = header.ym2413_clock > 0;
        let has_psg = header.sn76489_clock > 0;
        let has_ym2151 = header.ym2151_clock > 0;
        let has_ym2608 = header.ym2608_clock > 0;
        let has_ym2610 = header.ym2610_clock > 0;
        let has_ym2203 = header.ym2203_clock > 0;
        let has_ym3812 = header.ym3812_clock > 0;
        let has_ymf262 = header.ymf262_clock > 0;
        let has_dmg = header.dmg_clock > 0;

        let ym2612 = if has_ym2612 {
            Some(YmfmYm2612Chip::new(sample_rate, header.ym2612_clock)?)
        } else {
            None
        };
        let ym2413 = if has_ym2413 {
            Some(YmfmYm2413Chip::new(sample_rate, header.ym2413_clock)?)
        } else {
            None
        };
        let psg = if has_psg {
            Some(Sn76489Psg::new(
                header.sn76489_clock,
                sample_rate,
                header.sn76489_feedback,
                header.sn76489_shift_width,
            ))
        } else {
            None
        };
        let ym2151 = if has_ym2151 {
            Some(YmfmYm2151Chip::new(sample_rate, header.ym2151_clock)?)
        } else {
            None
        };
        let ym2608 = if has_ym2608 {
            Some(YmfmYm2608Chip::new(sample_rate, header.ym2608_clock)?)
        } else {
            None
        };
        let ym2610 = if has_ym2610 {
            Some(YmfmYm2610Chip::new(
                sample_rate,
                header.ym2610_clock,
                header.ym2610_is_b,
            )?)
        } else {
            None
        };
        let ym2203 = if has_ym2203 {
            Some(YmfmYm2203Chip::new(sample_rate, header.ym2203_clock)?)
        } else {
            None
        };
        let ym3812 = if has_ym3812 {
            Some(YmfmYm3812Chip::new(sample_rate, header.ym3812_clock)?)
        } else {
            None
        };
        let ymf262 = if has_ymf262 {
            Some(YmfmOpl3Chip::new(sample_rate)?)
        } else {
            None
        };
        let dmg = if has_dmg {
            Some(DmgApu::new(header.dmg_clock, sample_rate))
        } else {
            None
        };

        let voice_count = (if has_ym2612 { 6 } else { 0 })
            + (if has_ym2413 { 9 } else { 0 })
            + (if has_psg { 4 } else { 0 })
            + (if has_ym2151 { 8 } else { 0 })
            + (if has_ym2608 { 9 } else { 0 })
            + (if has_ym2610 { 10 } else { 0 })
            + (if has_ym2203 { 6 } else { 0 })
            + (if has_ym3812 { 9 } else { 0 })
            + (if has_ymf262 { 18 } else { 0 })
            + (if has_dmg { 4 } else { 0 });
        let exposed_voices = voice_count.min(MAX_CHIP_VOICES);

        let mut chip_parts = Vec::new();
        if has_ym2612 {
            chip_parts.push("YM2612");
        }
        if has_ym2413 {
            chip_parts.push("YM2413");
        }
        if has_psg {
            chip_parts.push("SN76489");
        }
        if has_ym2151 {
            chip_parts.push("YM2151");
        }
        if has_ym2608 {
            chip_parts.push("YM2608");
        }
        if has_ym2610 {
            chip_parts.push(if header.ym2610_is_b {
                "YM2610B"
            } else {
                "YM2610"
            });
        }
        if has_ym2203 {
            chip_parts.push("YM2203");
        }
        if has_ym3812 {
            chip_parts.push("YM3812");
        }
        if has_ymf262 {
            chip_parts.push("YMF262");
        }
        if has_dmg {
            chip_parts.push("LR35902 DMG");
        }

        let effective_vgm_samples = if header.loop_pos.is_some() && header.loop_samples > 0 {
            u64::from(header.total_samples).saturating_add(u64::from(header.loop_samples))
        } else {
            u64::from(header.total_samples)
        };
        let duration_secs = if effective_vgm_samples > 0 {
            Some((effective_vgm_samples as f64 / f64::from(VGM_BASE_RATE)).max(1.0))
        } else {
            Some(120.0)
        };
        let total_target_frames =
            duration_secs.map_or(0, |d| (d * f64::from(sample_rate)).round() as u64);

        let metadata = ChipMetadata {
            title: header.gd3.title_en.clone(),
            author: header.gd3.author_en.clone(),
            title_jp: header.gd3.title_jp.clone(),
            author_jp: header.gd3.author_jp.clone(),
            copyright: header.gd3.copyright.clone(),
            format: format!(
                "VGM v{}.{:02}",
                (header.version >> 8) & 0xFF,
                header.version & 0xFF
            ),
            chip_name: chip_parts.join(" + "),
            subsongs: vec!["Main".to_owned()],
            subsong_durations: vec![duration_secs],
            default_subsong: 0,
            duration_seconds: duration_secs,
            voice_count: exposed_voices,
        };

        let cursor = header.data_start;
        Ok(Self {
            data,
            header,
            metadata,
            sample_rate,
            cursor,
            wait_vgm_samples: 0,
            sample_phase: 0.0,
            rendered_frames: 0,
            total_target_frames,
            loop_count: 0,
            finished: false,
            ym2612,
            ym2612_regs: [[0; 256]; 2],
            ym2612_muted: [false; 6],
            ym2413,
            ym2413_regs: [0; 64],
            ym2413_muted: [false; 9],
            psg,
            ym2151,
            ym2151_regs: [0; 256],
            ym2151_muted: [false; 8],
            ym2608,
            ym2608_regs: [[0; 256]; 2],
            ym2608_muted: [false; 9],
            ym2610,
            ym2610_regs: Box::new([[0; 256]; 2]),
            ym2610_muted: [false; 9],
            ym2203,
            ym2203_regs: [0; 256],
            ym2203_muted: [false; 6],
            ym3812,
            ym3812_regs: [0; 256],
            ym3812_muted: [false; 9],
            ymf262,
            ymf262_regs: Box::new([[0; 256]; 2]),
            ymf262_muted: [false; 18],
            dmg,
            dmg_scratch: [0.0; 4],
            data_banks: std::array::from_fn(|_| Vec::new()),
            pcm_pos: 0,
            voice_scopes: vec![[0.0; CHANNEL_SCOPE_SAMPLES]; exposed_voices],
            ch6_scratch: [0; 6],
            ch9_scratch: [0; 9],
            psg_scratch: [0.0; 4],
        })
    }

    fn reset_chips_and_stream(&mut self) {
        self.cursor = self.header.data_start;
        self.wait_vgm_samples = 0;
        self.sample_phase = 0.0;
        self.rendered_frames = 0;
        self.loop_count = 0;
        self.finished = false;
        self.ym2612_regs = [[0; 256]; 2];
        self.ym2413_regs = [0; 64];
        self.ym2151_regs = [0; 256];
        self.ym2608_regs = [[0; 256]; 2];
        *self.ym2610_regs = [[0; 256]; 2];
        self.ym2203_regs = [0; 256];
        self.ym3812_regs = [0; 256];
        *self.ymf262_regs = [[0; 256]; 2];
        for bank in &mut self.data_banks {
            bank.clear();
        }
        self.pcm_pos = 0;
        if let Some(ym) = &mut self.ym2612 {
            ym.reset(self.sample_rate);
        }
        if let Some(opll) = &mut self.ym2413 {
            opll.reset(self.sample_rate);
        }
        if let Some(psg) = &mut self.psg {
            psg.reset();
        }
        if let Some(opm) = &mut self.ym2151 {
            opm.reset(self.sample_rate);
        }
        if let Some(opna) = &mut self.ym2608 {
            opna.reset(self.sample_rate);
        }
        if let Some(opnb) = &mut self.ym2610 {
            opnb.reset(self.sample_rate);
        }
        if let Some(opn) = &mut self.ym2203 {
            opn.reset(self.sample_rate);
        }
        if let Some(opl2) = &mut self.ym3812 {
            opl2.reset(self.sample_rate);
        }
        if let Some(opl3) = &mut self.ymf262 {
            opl3.reset(self.sample_rate);
        }
        if let Some(dmg) = &mut self.dmg {
            dmg.reset();
        }
        for scope in &mut self.voice_scopes {
            scope.fill(0.0);
        }
    }

    fn apply_ym2612_write(&mut self, port: usize, reg: u8, val: u8) {
        if port < 2 {
            self.ym2612_regs[port][usize::from(reg)] = val;
        }
        if let Some(ym) = &mut self.ym2612 {
            ym.write(port as u8, reg, val);
        }
    }

    fn step_vgm_sample(&mut self) {
        let mut guard = 0usize;
        while self.wait_vgm_samples == 0 && !self.finished && guard < 4096 {
            guard += 1;
            if self.cursor >= self.header.data_end {
                if let Some(loop_pos) = self.header.loop_pos
                    && self.loop_count < 1
                {
                    self.cursor = loop_pos;
                    self.loop_count += 1;
                    continue;
                }
                self.finished = true;
                break;
            }
            let cmd = self.data[self.cursor];
            self.cursor += 1;
            match cmd {
                0x4F => {
                    if let Some(&v) = self.data.get(self.cursor)
                        && let Some(psg) = &mut self.psg
                    {
                        psg.gg_stereo = v;
                    }
                    self.cursor = self.cursor.saturating_add(1);
                }
                0x50 => {
                    if let Some(&v) = self.data.get(self.cursor)
                        && let Some(psg) = &mut self.psg
                    {
                        psg.write(v);
                    }
                    self.cursor = self.cursor.saturating_add(1);
                }
                0x51 => {
                    if let (Some(&reg), Some(&val)) =
                        (self.data.get(self.cursor), self.data.get(self.cursor + 1))
                    {
                        if usize::from(reg) < self.ym2413_regs.len() {
                            self.ym2413_regs[usize::from(reg)] = val;
                        }
                        if let Some(opll) = &mut self.ym2413 {
                            opll.write(reg, val);
                        }
                    }
                    self.cursor = self.cursor.saturating_add(2);
                }
                0x52 | 0x53 => {
                    let port = usize::from(cmd == 0x53);
                    if let (Some(&reg), Some(&val)) =
                        (self.data.get(self.cursor), self.data.get(self.cursor + 1))
                    {
                        self.apply_ym2612_write(port, reg, val);
                    }
                    self.cursor = self.cursor.saturating_add(2);
                }
                0x61 => {
                    let wait = u32::from(read_u16_le(&self.data, self.cursor));
                    self.cursor = self.cursor.saturating_add(2);
                    self.wait_vgm_samples = wait;
                }
                0x62 => self.wait_vgm_samples = 735,
                0x63 => self.wait_vgm_samples = 882,
                0x66 => {
                    if let Some(loop_pos) = self.header.loop_pos
                        && self.loop_count < 1
                    {
                        self.cursor = loop_pos;
                        self.loop_count += 1;
                    } else {
                        self.finished = true;
                    }
                }
                0x67 => {
                    // Data block: 0x67 0x66 tt <u32 size> <bytes...>
                    if self.data.get(self.cursor) == Some(&0x66) {
                        let kind = self.data.get(self.cursor + 1).copied().unwrap_or(0);
                        let size =
                            usize::try_from(read_u32_le(&self.data, self.cursor + 2)).unwrap_or(0);
                        let payload_start = self.cursor.saturating_add(6);
                        let payload_end =
                            payload_start.saturating_add(size).min(self.header.data_end);
                        if usize::from(kind) < self.data_banks.len() && payload_end >= payload_start
                        {
                            self.data_banks[usize::from(kind)]
                                .extend_from_slice(&self.data[payload_start..payload_end]);
                        } else if matches!(kind, 0x81..=0x83)
                            && payload_end >= payload_start.saturating_add(8)
                        {
                            let total_size = read_u32_le(&self.data, payload_start);
                            let offset = read_u32_le(&self.data, payload_start + 4);
                            let rom_slice = &self.data[payload_start + 8..payload_end];
                            match kind {
                                0x81 => {
                                    if let Some(opna) = &mut self.ym2608 {
                                        opna.write_rom(1, total_size, offset, rom_slice);
                                    }
                                }
                                0x82 => {
                                    if let Some(opnb) = &mut self.ym2610 {
                                        opnb.write_rom(0, total_size, offset, rom_slice);
                                    }
                                }
                                0x83 => {
                                    if let Some(opnb) = &mut self.ym2610 {
                                        opnb.write_rom(1, total_size, offset, rom_slice);
                                    }
                                }
                                _ => {}
                            }
                        }
                        self.cursor = payload_end;
                    } else {
                        self.cursor = self.header.data_end;
                    }
                }
                0x68 => {
                    // PCM RAM write: 11 operand bytes after command byte
                    self.cursor = self.cursor.saturating_add(11).min(self.header.data_end);
                }
                0x70..=0x7F => {
                    self.wait_vgm_samples = u32::from(cmd & 0x0F) + 1;
                }
                0x80..=0x8F => {
                    if let Some(&pcm) = self.data_banks[0].get(self.pcm_pos) {
                        self.apply_ym2612_write(0, 0x2A, pcm);
                        self.pcm_pos = self.pcm_pos.saturating_add(1);
                    }
                    self.wait_vgm_samples = u32::from(cmd & 0x0F);
                }
                0xE0 => {
                    self.pcm_pos =
                        usize::try_from(read_u32_le(&self.data, self.cursor)).unwrap_or(0);
                    self.cursor = self.cursor.saturating_add(4);
                }
                0x54 => {
                    if let (Some(&reg), Some(&val)) =
                        (self.data.get(self.cursor), self.data.get(self.cursor + 1))
                    {
                        self.ym2151_regs[usize::from(reg)] = val;
                        if let Some(opm) = &mut self.ym2151 {
                            let wval = if reg == 0x08 && self.ym2151_muted[usize::from(val & 0x07)]
                            {
                                val & 0x07
                            } else {
                                val
                            };
                            opm.write(reg, wval);
                        }
                    }
                    self.cursor = self.cursor.saturating_add(2);
                }
                0x55 => {
                    if let (Some(&reg), Some(&val)) =
                        (self.data.get(self.cursor), self.data.get(self.cursor + 1))
                    {
                        self.ym2203_regs[usize::from(reg)] = val;
                        if let Some(opn) = &mut self.ym2203 {
                            let mut wval = val;
                            if reg == 0x28 {
                                let ch = usize::from(val & 0x03);
                                if ch < 3 && self.ym2203_muted[ch] {
                                    wval &= 0x0F;
                                }
                            } else if (0x08..=0x0A).contains(&reg)
                                && self.ym2203_muted[3 + usize::from(reg - 0x08)]
                            {
                                wval = 0;
                            }
                            opn.write(reg, wval);
                        }
                    }
                    self.cursor = self.cursor.saturating_add(2);
                }
                0x56 | 0x57 => {
                    let port = usize::from(cmd == 0x57);
                    if let (Some(&reg), Some(&val)) =
                        (self.data.get(self.cursor), self.data.get(self.cursor + 1))
                    {
                        self.ym2608_regs[port][usize::from(reg)] = val;
                        if let Some(opna) = &mut self.ym2608 {
                            let mut wval = val;
                            if port == 0 && reg == 0x28 {
                                let code = val & 0x07;
                                let ch = if code < 3 {
                                    Some(usize::from(code))
                                } else if (4..=6).contains(&code) {
                                    Some(usize::from(code - 1))
                                } else {
                                    None
                                };
                                if ch.is_some_and(|c| self.ym2608_muted[c]) {
                                    wval &= 0x0F;
                                }
                            } else if port == 0
                                && (0x08..=0x0A).contains(&reg)
                                && self.ym2608_muted[6 + usize::from(reg - 0x08)]
                            {
                                wval = 0;
                            }
                            opna.write(port as u8, reg, wval);
                        }
                    }
                    self.cursor = self.cursor.saturating_add(2);
                }
                0x58 | 0x59 => {
                    let port = usize::from(cmd == 0x59);
                    if let (Some(&reg), Some(&val)) =
                        (self.data.get(self.cursor), self.data.get(self.cursor + 1))
                    {
                        self.ym2610_regs[port][usize::from(reg)] = val;
                        if let Some(opnb) = &mut self.ym2610 {
                            let fm_count = if opnb.is_b { 6 } else { 4 };
                            let mut wval = val;
                            if port == 0 && reg == 0x28 {
                                let code = val & 0x07;
                                let ch = if opnb.is_b {
                                    match code {
                                        0..=2 => Some(usize::from(code)),
                                        4..=6 => Some(usize::from(code - 1)),
                                        _ => None,
                                    }
                                } else {
                                    match code {
                                        1 => Some(0),
                                        2 => Some(1),
                                        5 => Some(2),
                                        6 => Some(3),
                                        _ => None,
                                    }
                                };
                                if ch.is_some_and(|c| self.ym2610_muted[c]) {
                                    wval &= 0x0F;
                                }
                            } else if port == 0
                                && (0x08..=0x0A).contains(&reg)
                                && self.ym2610_muted[fm_count + usize::from(reg - 0x08)]
                            {
                                wval = 0;
                            }
                            opnb.write(port as u8, reg, wval);
                        }
                    }
                    self.cursor = self.cursor.saturating_add(2);
                }
                0x5A => {
                    if let (Some(&reg), Some(&val)) =
                        (self.data.get(self.cursor), self.data.get(self.cursor + 1))
                    {
                        self.ym3812_regs[usize::from(reg)] = val;
                        if let Some(opl2) = &mut self.ym3812 {
                            let mut wval = val;
                            if (0xB0..=0xB8).contains(&reg)
                                && self.ym3812_muted[usize::from(reg - 0xB0)]
                            {
                                wval &= !0x20;
                            }
                            opl2.write(reg, wval);
                        }
                    }
                    self.cursor = self.cursor.saturating_add(2);
                }
                0x5E | 0x5F => {
                    let port = usize::from(cmd == 0x5F);
                    if let (Some(&reg), Some(&val)) =
                        (self.data.get(self.cursor), self.data.get(self.cursor + 1))
                    {
                        self.ymf262_regs[port][usize::from(reg)] = val;
                        if let Some(opl3) = &mut self.ymf262 {
                            let mut wval = val;
                            if (0xB0..=0xB8).contains(&reg)
                                && self.ymf262_muted[port * 9 + usize::from(reg - 0xB0)]
                            {
                                wval &= !0x20;
                            }
                            opl3.write_register_buffered(
                                (u16::from(port as u8) << 8) | u16::from(reg),
                                wval,
                            );
                        }
                    }
                    self.cursor = self.cursor.saturating_add(2);
                }
                0xB3 => {
                    if let (Some(&reg), Some(&val)) =
                        (self.data.get(self.cursor), self.data.get(self.cursor + 1))
                        && let Some(dmg) = &mut self.dmg
                    {
                        dmg.write(reg, val);
                    }
                    self.cursor = self.cursor.saturating_add(2);
                }
                // Standard VGM command operand lengths for skipping unsupported secondary chips cleanly.
                0x30..=0x3F | 0x4E => self.cursor = self.cursor.saturating_add(1),
                0x40..=0x4D | 0x5B..=0x5D | 0xA0..=0xB2 | 0xB4..=0xBF => {
                    self.cursor = self.cursor.saturating_add(2);
                }
                0xC0..=0xDF => self.cursor = self.cursor.saturating_add(3),
                0xE1..=0xFF => self.cursor = self.cursor.saturating_add(4),
                _ => {
                    self.cursor = self.header.data_end;
                }
            }
        }
        if self.wait_vgm_samples > 0 {
            self.wait_vgm_samples -= 1;
        }
    }

    fn opl_channel_fm_detail(regs: &[u8; 256], ch: usize) -> FmVoiceDetail {
        const MOD_OFF: [usize; 9] = [0x00, 0x01, 0x02, 0x08, 0x09, 0x0A, 0x10, 0x11, 0x12];
        const CAR_OFF: [usize; 9] = [0x03, 0x04, 0x05, 0x0B, 0x0C, 0x0D, 0x13, 0x14, 0x15];
        let decode_op = |off: usize| {
            let r20 = regs[0x20 + off];
            let r40 = regs[0x40 + off];
            let r60 = regs[0x60 + off];
            let r80 = regs[0x80 + off];
            let re0 = regs[0xE0 + off];
            FmOpParams {
                dt: 0,
                mult: r20 & 0x0F,
                tl: r40 & 0x3F,
                ksr: (r20 & 0x10) != 0,
                ksl: (r40 >> 6) & 0x03,
                ar: (r60 >> 4) & 0x0F,
                am: (r20 & 0x80) != 0,
                dr: r60 & 0x0F,
                sl: (r80 >> 4) & 0x0F,
                rr: r80 & 0x0F,
                vib: (r20 & 0x40) != 0,
                eg_typ: (r20 & 0x20) != 0,
                waveform: re0 & 0x07,
                raw_regs: [r20, r40, r60, r80, re0, 0],
            }
        };
        let rc0 = regs[0xC0 + ch];
        let pan = (rc0 >> 4) & 0x03;
        FmVoiceDetail {
            op_count: 2,
            algorithm: rc0 & 0x01,
            feedback: (rc0 >> 1) & 0x07,
            pan: if pan == 0 { 3 } else { pan },
            ops: [
                decode_op(MOD_OFF[ch]),
                decode_op(CAR_OFF[ch]),
                FmOpParams::default(),
                FmOpParams::default(),
            ],
        }
    }

    fn opn_channel_fm_detail(regs: &[u8; 256], c: usize) -> FmVoiceDetail {
        const SLOT_OFFSETS: [usize; 4] = [0, 8, 4, 12];
        let rb0 = regs[0xB0 + c];
        let rb4 = regs[0xB4 + c];
        let mut ops = [FmOpParams::default(); 4];
        for (op_i, &slot_off) in SLOT_OFFSETS.iter().enumerate() {
            let reg_off = slot_off + c;
            let r30 = regs[0x30 + reg_off];
            let r40 = regs[0x40 + reg_off];
            let r50 = regs[0x50 + reg_off];
            let r60 = regs[0x60 + reg_off];
            let r70 = regs[0x70 + reg_off];
            let r80 = regs[0x80 + reg_off];
            ops[op_i] = FmOpParams {
                dt: (r30 >> 4) & 0x07,
                mult: r30 & 0x0F,
                tl: r40 & 0x7F,
                ksr: ((r50 >> 6) & 0x03) != 0,
                ksl: (r50 >> 6) & 0x03,
                ar: r50 & 0x1F,
                am: (r60 & 0x80) != 0,
                dr: r60 & 0x1F,
                sl: (r80 >> 4) & 0x0F,
                rr: r80 & 0x0F,
                vib: false,
                eg_typ: (r70 & 0x1F) == 0,
                waveform: 0,
                raw_regs: [r30, r40, r50, r60, r70, r80],
            };
        }
        let pan = ((rb4 >> 7) & 1) | (((rb4 >> 6) & 1) << 1);
        FmVoiceDetail {
            op_count: 4,
            algorithm: rb0 & 0x07,
            feedback: (rb0 >> 3) & 0x07,
            pan,
            ops,
        }
    }

    fn build_ym2612_fm_details(&self) -> Vec<FmVoiceDetail> {
        let mut details = Vec::with_capacity(6);
        for ch in 0..6usize {
            let port = ch / 3;
            let c = ch % 3;
            details.push(Self::opn_channel_fm_detail(&self.ym2612_regs[port], c));
        }
        details
    }

    fn ym2612_channel_freq_hz(&self, ch: usize) -> f32 {
        let port = ch / 3;
        let c = ch % 3;
        let fnum_hi = self.ym2612_regs[port][0xA4 + c];
        let fnum_lo = self.ym2612_regs[port][0xA0 + c];
        let fnum = u32::from(fnum_lo) | (u32::from(fnum_hi & 0x07) << 8);
        let block = u32::from((fnum_hi >> 3) & 0x07);
        if fnum == 0 {
            return 0.0;
        }
        let clk = f64::from(self.header.ym2612_clock.max(1));
        ((f64::from(fnum) * clk / 144.0) * 2.0_f64.powi(block as i32) / (1u64 << 21) as f64) as f32
    }
}

impl ChipBackend for VgmChipBackend {
    fn backend_id(&self) -> ChipBackendId {
        ChipBackendId::Vgm
    }

    fn metadata(&self) -> &ChipMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        if self.finished
            || (self.total_target_frames > 0 && self.rendered_frames >= self.total_target_frames)
        {
            left.fill(0.0);
            right.fill(0.0);
            return 0;
        }
        let want = if self.total_target_frames > 0 {
            let rem = self
                .total_target_frames
                .saturating_sub(self.rendered_frames);
            CHUNK_FRAMES.min(usize::try_from(rem).unwrap_or(CHUNK_FRAMES))
        } else {
            CHUNK_FRAMES
        };
        if want == 0 {
            left.fill(0.0);
            right.fill(0.0);
            return 0;
        }

        let vgm_step = f64::from(VGM_BASE_RATE) / f64::from(self.sample_rate.max(1));
        let has_ym2612 = self.ym2612.is_some();
        let has_ym2413 = self.ym2413.is_some();
        let has_psg = self.psg.is_some();
        let ym2413_offset = if has_ym2612 { 6 } else { 0 };
        let psg_offset = ym2413_offset + if has_ym2413 { 9 } else { 0 };
        let ym2151_offset = psg_offset + if has_psg { 4 } else { 0 };
        let ym2608_offset = ym2151_offset + if self.ym2151.is_some() { 8 } else { 0 };
        let ym2610_offset = ym2608_offset + if self.ym2608.is_some() { 9 } else { 0 };
        let ym2610_fm_count = self
            .ym2610
            .as_ref()
            .map_or(0, |c| if c.is_b { 6 } else { 4 });
        let ym2203_offset = ym2610_offset
            + if self.ym2610.is_some() {
                ym2610_fm_count + 3
            } else {
                0
            };
        let ym3812_offset = ym2203_offset + if self.ym2203.is_some() { 6 } else { 0 };
        let ymf262_offset = ym3812_offset + if self.ym3812.is_some() { 9 } else { 0 };
        let dmg_offset = ymf262_offset + if self.ymf262.is_some() { 18 } else { 0 };
        let mut ch_tap = [0i16; 18];

        let scope_count = self.voice_scopes.len();
        let mut temp_scopes = [[0.0f32; CHUNK_FRAMES]; MAX_CHIP_VOICES];
        let mut rendered = 0usize;

        for i in 0..want {
            self.sample_phase += vgm_step;
            while self.sample_phase >= 1.0 && !self.finished {
                self.sample_phase -= 1.0;
                self.step_vgm_sample();
            }
            let mut sum_l = 0.0f32;
            let mut sum_r = 0.0f32;

            if let Some(ym) = &mut self.ym2612 {
                let (yl, yr) = ym.generate(&mut self.ch6_scratch);
                sum_l += yl;
                sum_r += yr;
                for (ch, &s) in self.ch6_scratch.iter().enumerate() {
                    if ch < scope_count {
                        temp_scopes[ch][i] = f32::from(s) / 32768.0;
                    }
                }
            }
            if let Some(opll) = &mut self.ym2413 {
                let (ol, or) = opll.generate(&mut self.ch9_scratch);
                sum_l += ol;
                sum_r += or;
                for (ch, &s) in self.ch9_scratch.iter().enumerate() {
                    let v = ym2413_offset + ch;
                    if v < scope_count {
                        temp_scopes[v][i] = f32::from(s) / 32768.0;
                    }
                }
            }
            if let Some(psg) = &mut self.psg {
                let (pl, pr) = psg.step_sample(&mut self.psg_scratch);
                sum_l += pl;
                sum_r += pr;
                for (ch, &s) in self.psg_scratch.iter().enumerate() {
                    let v = psg_offset + ch;
                    if v < scope_count {
                        temp_scopes[v][i] = s;
                    }
                }
            }
            if let Some(opm) = &mut self.ym2151 {
                let (ml, mr) = opm.generate();
                sum_l += ml;
                sum_r += mr;
                opm.sample_channels(&mut ch_tap[..8]);
                for (ch, &s) in ch_tap[..8].iter().enumerate() {
                    let v = ym2151_offset + ch;
                    if v < scope_count {
                        temp_scopes[v][i] = f32::from(s) / 32768.0;
                    }
                }
            }
            if let Some(opna) = &mut self.ym2608 {
                let (al, ar) = opna.generate();
                sum_l += al;
                sum_r += ar;
                opna.sample_channels(&mut ch_tap[..6]);
                for (ch, &s) in ch_tap[..6].iter().enumerate() {
                    let v = ym2608_offset + ch;
                    if v < scope_count {
                        temp_scopes[v][i] = f32::from(s) / 32768.0;
                    }
                }
            }
            if let Some(opnb) = &mut self.ym2610 {
                let (al, ar) = opnb.generate();
                sum_l += al;
                sum_r += ar;
                opnb.sample_channels(&mut ch_tap[..ym2610_fm_count]);
                for (ch, &s) in ch_tap[..ym2610_fm_count].iter().enumerate() {
                    let v = ym2610_offset + ch;
                    if v < scope_count {
                        temp_scopes[v][i] = f32::from(s) / 32768.0;
                    }
                }
            }
            if let Some(opn) = &mut self.ym2203 {
                let (ol, or) = opn.generate();
                sum_l += ol;
                sum_r += or;
                opn.sample_channels(&mut ch_tap[..3]);
                for (ch, &s) in ch_tap[..3].iter().enumerate() {
                    let v = ym2203_offset + ch;
                    if v < scope_count {
                        temp_scopes[v][i] = f32::from(s) / 32768.0;
                    }
                }
            }
            if let Some(opl2) = &mut self.ym3812 {
                let (ol, or) = opl2.generate();
                sum_l += ol;
                sum_r += or;
                opl2.sample_channels(&mut ch_tap[..9]);
                for (ch, &s) in ch_tap[..9].iter().enumerate() {
                    let v = ym3812_offset + ch;
                    if v < scope_count {
                        temp_scopes[v][i] = f32::from(s) / 32768.0;
                    }
                }
            }
            if let Some(opl3) = &mut self.ymf262 {
                let mut pair = [0i16; 2];
                opl3.generate(&mut pair);
                sum_l += f32::from(pair[0]) / 32768.0;
                sum_r += f32::from(pair[1]) / 32768.0;
                opl3.sample_channels(&mut ch_tap[..18]);
                for (ch, &s) in ch_tap[..18].iter().enumerate() {
                    let v = ymf262_offset + ch;
                    if v < scope_count {
                        temp_scopes[v][i] = f32::from(s) / 32768.0;
                    }
                }
            }
            if let Some(dmg) = &mut self.dmg {
                let (dl, dr) = dmg.step_sample(&mut self.dmg_scratch);
                sum_l += dl;
                sum_r += dr;
                for (ch, &s) in self.dmg_scratch.iter().enumerate() {
                    let v = dmg_offset + ch;
                    if v < scope_count {
                        temp_scopes[v][i] = s;
                    }
                }
            }

            left[i] = sum_l.clamp(-1.0, 1.0);
            right[i] = sum_r.clamp(-1.0, 1.0);
            rendered += 1;
            if self.finished {
                break;
            }
        }

        if rendered < CHUNK_FRAMES {
            left[rendered..].fill(0.0);
            right[rendered..].fill(0.0);
        }
        for (v, dst) in self.voice_scopes.iter_mut().enumerate() {
            push_scope_ring(dst, &temp_scopes[v][..rendered]);
        }
        self.rendered_frames = self.rendered_frames.saturating_add(rendered as u64);
        rendered
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, ChipBackendError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(ChipBackendError::InvalidSeek);
        }
        let clamped = self
            .duration_seconds()
            .map_or(seconds, |dur| seconds.min(dur.max(0.0)));
        let target_frames = (clamped * f64::from(self.sample_rate)).round() as u64;
        self.reset_chips_and_stream();

        let vgm_step = f64::from(VGM_BASE_RATE) / f64::from(self.sample_rate.max(1));
        for _ in 0..target_frames {
            self.sample_phase += vgm_step;
            while self.sample_phase >= 1.0 && !self.finished {
                self.sample_phase -= 1.0;
                self.step_vgm_sample();
            }
            if self.finished {
                break;
            }
        }
        self.rendered_frames = target_frames;
        Ok(self.position_seconds())
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, ChipBackendError> {
        if index != 0 {
            return Err(ChipBackendError::InvalidSubsong(index));
        }
        self.reset_chips_and_stream();
        Ok(0.0)
    }

    fn position_seconds(&self) -> f64 {
        self.rendered_frames as f64 / f64::from(self.sample_rate.max(1))
    }

    fn duration_seconds(&self) -> Option<f64> {
        self.metadata.duration_seconds
    }

    fn set_voice_mute(&mut self, voice: usize, muted: bool) {
        let mut offset = 0usize;
        if let Some(ym) = &mut self.ym2612 {
            if voice < offset + 6 {
                self.ym2612_muted[voice - offset] = muted;
                let mut mask = 0u8;
                for (i, &m) in self.ym2612_muted.iter().enumerate() {
                    if m {
                        mask |= 1u8 << i;
                    }
                }
                ym.set_mute_mask(mask);
                return;
            }
            offset += 6;
        }
        if let Some(opll) = &mut self.ym2413 {
            if voice < offset + 9 {
                self.ym2413_muted[voice - offset] = muted;
                let mut mask = 0u16;
                for (i, &m) in self.ym2413_muted.iter().enumerate() {
                    if m {
                        mask |= 1u16 << i;
                    }
                }
                opll.set_mute_mask(mask);
                return;
            }
            offset += 9;
        }
        if let Some(psg) = &mut self.psg {
            if voice < offset + 4 {
                psg.muted[voice - offset] = muted;
                return;
            }
            offset += 4;
        }
        if let Some(opm) = &mut self.ym2151 {
            if voice < offset + 8 {
                let ch = voice - offset;
                self.ym2151_muted[ch] = muted;
                if muted {
                    opm.write(0x08, ch as u8);
                }
                return;
            }
            offset += 8;
        }
        if let Some(opna) = &mut self.ym2608 {
            if voice < offset + 9 {
                let ch = voice - offset;
                self.ym2608_muted[ch] = muted;
                if ch < 6 {
                    if muted {
                        let code = if ch < 3 { ch as u8 } else { (ch + 1) as u8 };
                        opna.write(0, 0x28, code);
                    }
                } else {
                    let ssg = ch - 6;
                    let val = if muted {
                        0
                    } else {
                        self.ym2608_regs[0][0x08 + ssg]
                    };
                    opna.write(0, 0x08 + ssg as u8, val);
                }
                return;
            }
            offset += 9;
        }
        if let Some(opnb) = &mut self.ym2610 {
            let fm_count = if opnb.is_b { 6 } else { 4 };
            let count = fm_count + 3;
            if voice < offset + count {
                let ch = voice - offset;
                self.ym2610_muted[ch] = muted;
                if ch < fm_count {
                    if muted {
                        let code = if opnb.is_b {
                            if ch < 3 { ch as u8 } else { (ch + 1) as u8 }
                        } else {
                            [1u8, 2, 5, 6][ch]
                        };
                        opnb.write(0, 0x28, code);
                    }
                } else {
                    let ssg = ch - fm_count;
                    let val = if muted {
                        0
                    } else {
                        self.ym2610_regs[0][0x08 + ssg]
                    };
                    opnb.write(0, 0x08 + ssg as u8, val);
                }
                return;
            }
            offset += count;
        }
        if let Some(opn) = &mut self.ym2203 {
            if voice < offset + 6 {
                let ch = voice - offset;
                self.ym2203_muted[ch] = muted;
                if ch < 3 {
                    if muted {
                        opn.write(0x28, ch as u8);
                    }
                } else {
                    let ssg = ch - 3;
                    let val = if muted {
                        0
                    } else {
                        self.ym2203_regs[0x08 + ssg]
                    };
                    opn.write(0x08 + ssg as u8, val);
                }
                return;
            }
            offset += 6;
        }
        if let Some(opl2) = &mut self.ym3812 {
            if voice < offset + 9 {
                let ch = voice - offset;
                self.ym3812_muted[ch] = muted;
                if muted {
                    let val = self.ym3812_regs[0xB0 + ch] & !0x20;
                    opl2.write(0xB0 + ch as u8, val);
                }
                return;
            }
            offset += 9;
        }
        if let Some(opl3) = &mut self.ymf262 {
            if voice < offset + 18 {
                let ch = voice - offset;
                self.ymf262_muted[ch] = muted;
                if muted {
                    let port = ch / 9;
                    let c = ch % 9;
                    let val = self.ymf262_regs[port][0xB0 + c] & !0x20;
                    opl3.write_register_buffered(((port as u16) << 8) | (0xB0 + c as u16), val);
                }
                return;
            }
            offset += 18;
        }
        if let Some(dmg) = &mut self.dmg
            && voice >= offset
            && voice < offset + 4
        {
            dmg.muted[voice - offset] = muted;
        }
    }

    fn telemetry(&self) -> ChipTelemetry {
        let mut voices = [ChipVoiceTelemetry::default(); MAX_CHIP_VOICES];
        let mut v_idx = 0usize;
        let has_ym2612 = self.ym2612.is_some();
        let has_ym2413 = self.ym2413.is_some();
        let has_psg = self.psg.is_some();
        let dac_active = has_ym2612 && (self.ym2612_regs[0][0x2B] & 0x80) != 0;

        let mut fm_details = if has_ym2612 {
            let details = self.build_ym2612_fm_details();
            for (ch, detail) in details.iter().enumerate() {
                if v_idx >= MAX_CHIP_VOICES {
                    break;
                }
                let slot = &mut voices[v_idx];
                if ch == 5 && dac_active {
                    slot.set_name("FM6/DAC");
                    slot.set_waveform("PCM");
                    slot.variant = ChipVoiceVariant::Pcm {
                        left: if (self.ym2612_regs[1][0xB6] & 0x80) != 0 {
                            15
                        } else {
                            0
                        },
                        right: if (self.ym2612_regs[1][0xB6] & 0x40) != 0 {
                            15
                        } else {
                            0
                        },
                    };
                    slot.gate = (self.ym2612_regs[0][0x2A] ^ 0x80) != 0;
                } else {
                    slot.set_name(&format!("FM{}", ch + 1));
                    slot.set_waveform(&format!("Alg{}", detail.algorithm));
                    let freq = self.ym2612_channel_freq_hz(ch);
                    slot.freq_hz = freq;
                    slot.midi_note = hz_to_midi_note(freq);
                    slot.variant = ChipVoiceVariant::Fm {
                        operators: 4,
                        algorithm: detail.algorithm,
                        feedback: detail.feedback,
                    };
                    let peak = self
                        .voice_scopes
                        .get(v_idx)
                        .map_or(0.0, |s| s.iter().fold(0.0_f32, |m, &x| m.max(x.abs())));
                    slot.gate = peak > 0.005;
                    slot.volume = if self.ym2612_muted[ch] {
                        0
                    } else {
                        (peak * 30.0).round().clamp(0.0, 15.0) as u8
                    };
                }
                slot.muted = self.ym2612_muted[ch];
                v_idx += 1;
            }
            details
        } else {
            Vec::new()
        };

        if has_ym2413 {
            let rhythm = (self.ym2413_regs[0x0E] & 0x20) != 0;
            for ch in 0..9usize {
                if v_idx >= MAX_CHIP_VOICES {
                    break;
                }
                let slot = &mut voices[v_idx];
                if rhythm && ch >= 6 {
                    slot.set_name(&format!("OPLL R{}", ch - 5));
                    slot.set_waveform("RHYTHM");
                } else {
                    slot.set_name(&format!("OPLL {}", ch + 1));
                    slot.set_waveform("FM");
                }
                let fnum = u16::from(self.ym2413_regs[0x10 + ch])
                    | (u16::from(self.ym2413_regs[0x20 + ch] & 0x01) << 8);
                let block = (self.ym2413_regs[0x20 + ch] >> 1) & 0x07;
                let clk = f64::from(self.header.ym2413_clock.max(1));
                let freq = if fnum > 0 {
                    (f64::from(fnum) * clk / 72.0 * 2.0_f64.powi(i32::from(block))
                        / (1u64 << 18) as f64) as f32
                } else {
                    0.0
                };
                slot.freq_hz = freq;
                slot.midi_note = hz_to_midi_note(freq);
                slot.gate = (self.ym2413_regs[0x20 + ch] & 0x10) != 0;
                slot.muted = self.ym2413_muted[ch];
                slot.volume = if slot.muted || !slot.gate {
                    0
                } else {
                    15u8.saturating_sub(self.ym2413_regs[0x30 + ch] & 0x0F)
                };
                slot.variant = ChipVoiceVariant::Fm {
                    operators: 2,
                    algorithm: 0,
                    feedback: 0,
                };
                v_idx += 1;
            }
        }

        if let Some(psg) = &self.psg {
            for ch in 0..4usize {
                if v_idx >= MAX_CHIP_VOICES {
                    break;
                }
                let slot = &mut voices[v_idx];
                if ch < 3 {
                    slot.set_name(&format!("PSG Sq{}", ch + 1));
                    slot.set_waveform("Square");
                    slot.variant = ChipVoiceVariant::Pulse { sweep: false };
                } else {
                    slot.set_name("PSG Noise");
                    let white = (psg.tone[3] & 0x04) != 0;
                    slot.set_waveform(if white { "White" } else { "Period" });
                    slot.variant = ChipVoiceVariant::Noise;
                }
                let freq = psg.channel_freq_hz(ch);
                slot.freq_hz = freq;
                slot.midi_note = if ch < 3 { hz_to_midi_note(freq) } else { 0 };
                slot.muted = psg.muted[ch];
                slot.volume = if slot.muted {
                    0
                } else {
                    15u8.saturating_sub(psg.vol[ch] & 0x0F)
                };
                slot.gate = slot.volume > 0;
                v_idx += 1;
            }
        }

        if self.ym2151.is_some() {
            for ch in 0..8usize {
                if v_idx >= MAX_CHIP_VOICES {
                    break;
                }
                let slot = &mut voices[v_idx];
                slot.set_name(&format!("OPM Ch{}", ch + 1));
                slot.set_waveform("4-Op FM");
                let kc = self.ym2151_regs[0x28 + ch];
                let oct = (kc >> 4) & 0x07;
                let note_code = kc & 0x0F;
                slot.midi_note = ((oct + 1) * 12 + (note_code * 12 / 16)).min(127);
                slot.freq_hz = 440.0 * 2.0_f32.powf((f32::from(slot.midi_note) - 69.0) / 12.0);
                let alg = self.ym2151_regs[0x20 + ch] & 0x07;
                let fb = (self.ym2151_regs[0x20 + ch] >> 3) & 0x07;
                let tl = self.ym2151_regs[0x78 + ch] & 0x7F;
                slot.volume = ((127 - tl) / 8).min(15);
                slot.gate = slot.volume > 0;
                slot.variant = ChipVoiceVariant::Fm {
                    operators: 4,
                    algorithm: alg,
                    feedback: fb,
                };
                v_idx += 1;
            }
        }

        if self.ym2608.is_some() {
            for ch in 0..6usize {
                if v_idx >= MAX_CHIP_VOICES {
                    break;
                }
                let port = ch / 3;
                let c = ch % 3;
                let slot = &mut voices[v_idx];
                slot.set_name(&format!("OPNA FM{}", ch + 1));
                slot.set_waveform("4-Op FM");
                let rb0 = self.ym2608_regs[port][0xB0 + c];
                let fnum = u16::from(self.ym2608_regs[port][0xA0 + c])
                    | (u16::from(self.ym2608_regs[port][0xA4 + c] & 0x07) << 8);
                let block = (self.ym2608_regs[port][0xA4 + c] >> 3) & 0x07;
                let clk = f64::from(self.header.ym2608_clock.max(1));
                let freq = if fnum > 0 {
                    (f64::from(fnum) * clk / (144.0 * 2.0) * 2.0_f64.powi(i32::from(block))
                        / (1u64 << 20) as f64) as f32
                } else {
                    0.0
                };
                slot.freq_hz = freq;
                slot.midi_note = hz_to_midi_note(freq);
                slot.volume = if freq > 0.0 { 10 } else { 0 };
                slot.gate = slot.volume > 0;
                slot.variant = ChipVoiceVariant::Fm {
                    operators: 4,
                    algorithm: rb0 & 0x07,
                    feedback: (rb0 >> 3) & 0x07,
                };
                v_idx += 1;
            }
            for ch in 0..3usize {
                if v_idx >= MAX_CHIP_VOICES {
                    break;
                }
                let slot = &mut voices[v_idx];
                slot.set_name(&format!("OPNA SSG{}", ch + 1));
                slot.set_waveform("Square");
                let vol = self.ym2608_regs[0][0x08 + ch] & 0x0F;
                slot.volume = vol;
                slot.gate = vol > 0;
                slot.variant = ChipVoiceVariant::Pulse { sweep: false };
                v_idx += 1;
            }
        }

        if let Some(opnb) = &self.ym2610 {
            let fm_count = if opnb.is_b { 6 } else { 4 };
            let clk = f64::from(self.header.ym2610_clock.max(1));
            for ch in 0..fm_count {
                if v_idx >= MAX_CHIP_VOICES {
                    break;
                }
                let (port, c) = if opnb.is_b {
                    (ch / 3, ch % 3)
                } else {
                    (ch / 2, (ch % 2) + 1)
                };
                let regs = &self.ym2610_regs[port];
                let slot = &mut voices[v_idx];
                slot.set_name(&format!("OPNB FM{}", ch + 1));
                slot.set_waveform("4-Op FM");
                let rb0 = regs[0xB0 + c];
                let fnum = u16::from(regs[0xA0 + c]) | (u16::from(regs[0xA4 + c] & 0x07) << 8);
                let block = (regs[0xA4 + c] >> 3) & 0x07;
                let freq = if fnum > 0 {
                    (f64::from(fnum) * clk / (144.0 * 2.0) * 2.0_f64.powi(i32::from(block))
                        / (1u64 << 20) as f64) as f32
                } else {
                    0.0
                };
                slot.freq_hz = freq;
                slot.midi_note = hz_to_midi_note(freq);
                slot.volume = if freq > 0.0 { 10 } else { 0 };
                slot.gate = slot.volume > 0;
                slot.variant = ChipVoiceVariant::Fm {
                    operators: 4,
                    algorithm: rb0 & 0x07,
                    feedback: (rb0 >> 3) & 0x07,
                };
                if fm_details.len() == v_idx {
                    fm_details.push(Self::opn_channel_fm_detail(regs, c));
                }
                v_idx += 1;
            }
            for ch in 0..3usize {
                if v_idx >= MAX_CHIP_VOICES {
                    break;
                }
                let slot = &mut voices[v_idx];
                slot.set_name(&format!("OPNB SSG{}", ch + 1));
                slot.set_waveform("Square");
                let vol = self.ym2610_regs[0][0x08 + ch] & 0x0F;
                slot.volume = vol;
                slot.gate = vol > 0;
                slot.variant = ChipVoiceVariant::Pulse { sweep: false };
                v_idx += 1;
            }
        }

        if self.ym2203.is_some() {
            let clk = f64::from(self.header.ym2203_clock.max(1));
            for ch in 0..3usize {
                if v_idx >= MAX_CHIP_VOICES {
                    break;
                }
                let regs = &self.ym2203_regs;
                let slot = &mut voices[v_idx];
                slot.set_name(&format!("OPN FM{}", ch + 1));
                slot.set_waveform("4-Op FM");
                let rb0 = regs[0xB0 + ch];
                let fnum = u16::from(regs[0xA0 + ch]) | (u16::from(regs[0xA4 + ch] & 0x07) << 8);
                let block = (regs[0xA4 + ch] >> 3) & 0x07;
                let freq = if fnum > 0 {
                    (f64::from(fnum) * clk / 144.0 * 2.0_f64.powi(i32::from(block))
                        / (1u64 << 20) as f64) as f32
                } else {
                    0.0
                };
                slot.freq_hz = freq;
                slot.midi_note = hz_to_midi_note(freq);
                slot.volume = if freq > 0.0 { 10 } else { 0 };
                slot.gate = slot.volume > 0;
                slot.variant = ChipVoiceVariant::Fm {
                    operators: 4,
                    algorithm: rb0 & 0x07,
                    feedback: (rb0 >> 3) & 0x07,
                };
                if fm_details.len() == v_idx {
                    fm_details.push(Self::opn_channel_fm_detail(regs, ch));
                }
                v_idx += 1;
            }
            for ch in 0..3usize {
                if v_idx >= MAX_CHIP_VOICES {
                    break;
                }
                let slot = &mut voices[v_idx];
                slot.set_name(&format!("OPN SSG{}", ch + 1));
                slot.set_waveform("Square");
                let vol = self.ym2203_regs[0x08 + ch] & 0x0F;
                slot.volume = vol;
                slot.gate = vol > 0;
                slot.variant = ChipVoiceVariant::Pulse { sweep: false };
                v_idx += 1;
            }
        }

        if self.ym3812.is_some() {
            let clk = f64::from(self.header.ym3812_clock.max(1));
            for ch in 0..9usize {
                if v_idx >= MAX_CHIP_VOICES {
                    break;
                }
                let regs = &self.ym3812_regs;
                let fnum = u16::from(regs[0xA0 + ch]) | (u16::from(regs[0xB0 + ch] & 0x03) << 8);
                let block = (regs[0xB0 + ch] >> 2) & 0x07;
                let key_on = (regs[0xB0 + ch] & 0x20) != 0;
                let freq = if fnum > 0 {
                    (f64::from(fnum) * (clk / 72.0) * 2.0_f64.powi(i32::from(block))
                        / (1u64 << 20) as f64) as f32
                } else {
                    0.0
                };
                let detail = Self::opl_channel_fm_detail(regs, ch);
                let slot = &mut voices[v_idx];
                slot.set_name(&format!("OPL2 Ch{}", ch + 1));
                slot.set_waveform(if detail.algorithm == 0 {
                    "2-Op FM"
                } else {
                    "2-Op Add"
                });
                slot.freq_hz = freq;
                slot.midi_note = hz_to_midi_note(freq);
                slot.volume = if key_on {
                    ((63 - detail.ops[1].tl) / 4).min(15)
                } else {
                    0
                };
                slot.gate = key_on && slot.volume > 0;
                slot.variant = ChipVoiceVariant::Fm {
                    operators: 2,
                    algorithm: detail.algorithm,
                    feedback: detail.feedback,
                };
                if fm_details.len() == v_idx {
                    fm_details.push(detail);
                }
                v_idx += 1;
            }
        }

        if self.ymf262.is_some() {
            let clk = f64::from(self.header.ymf262_clock.max(1)) / 4.0;
            for ch in 0..18usize {
                if v_idx >= MAX_CHIP_VOICES {
                    break;
                }
                let port = ch / 9;
                let c = ch % 9;
                let regs = &self.ymf262_regs[port];
                let fnum = u16::from(regs[0xA0 + c]) | (u16::from(regs[0xB0 + c] & 0x03) << 8);
                let block = (regs[0xB0 + c] >> 2) & 0x07;
                let key_on = (regs[0xB0 + c] & 0x20) != 0;
                let freq = if fnum > 0 {
                    (f64::from(fnum) * (clk / 72.0) * 2.0_f64.powi(i32::from(block))
                        / (1u64 << 20) as f64) as f32
                } else {
                    0.0
                };
                let detail = Self::opl_channel_fm_detail(regs, c);
                let slot = &mut voices[v_idx];
                slot.set_name(&format!("OPL3 Ch{:02}", ch + 1));
                slot.set_waveform(if detail.algorithm == 0 {
                    "2-Op FM"
                } else {
                    "2-Op Add"
                });
                slot.freq_hz = freq;
                slot.midi_note = hz_to_midi_note(freq);
                slot.volume = if key_on {
                    ((63 - detail.ops[1].tl) / 4).min(15)
                } else {
                    0
                };
                slot.gate = key_on && slot.volume > 0;
                slot.variant = ChipVoiceVariant::Fm {
                    operators: 2,
                    algorithm: detail.algorithm,
                    feedback: detail.feedback,
                };
                if fm_details.len() == v_idx {
                    fm_details.push(detail);
                }
                v_idx += 1;
            }
        }

        if let Some(dmg) = &self.dmg {
            for ch in 0..4usize {
                if v_idx >= MAX_CHIP_VOICES {
                    break;
                }
                let slot = &mut voices[v_idx];
                match ch {
                    0 => {
                        slot.set_name("DMG PU1");
                        slot.set_waveform("Pulse+Swp");
                        slot.freq_hz = dmg.pulse_freq(0x03, 0x04);
                        slot.volume = (dmg.regs[0x02] >> 4) & 0x0F;
                        slot.variant = ChipVoiceVariant::Pulse { sweep: true };
                    }
                    1 => {
                        slot.set_name("DMG PU2");
                        slot.set_waveform("Pulse");
                        slot.freq_hz = dmg.pulse_freq(0x08, 0x09);
                        slot.volume = (dmg.regs[0x07] >> 4) & 0x0F;
                        slot.variant = ChipVoiceVariant::Pulse { sweep: false };
                    }
                    2 => {
                        slot.set_name("DMG WAVE");
                        slot.set_waveform("32x4 Wave");
                        slot.freq_hz = dmg.wave_freq();
                        let shift = (dmg.regs[0x0C] >> 5) & 0x03;
                        slot.volume = if (dmg.regs[0x0A] & 0x80) != 0 && shift != 0 {
                            match shift {
                                1 => 15,
                                2 => 8,
                                _ => 4,
                            }
                        } else {
                            0
                        };
                        slot.variant = ChipVoiceVariant::Wave;
                    }
                    _ => {
                        slot.set_name("DMG LFSR");
                        let w7 = (dmg.regs[0x12] & 0x08) != 0;
                        slot.set_waveform(if w7 { "7-bit" } else { "15-bit" });
                        slot.volume = (dmg.regs[0x11] >> 4) & 0x0F;
                        slot.variant = ChipVoiceVariant::Noise;
                    }
                }
                slot.muted = dmg.muted[ch];
                if slot.muted {
                    slot.volume = 0;
                }
                slot.midi_note = if ch < 3 {
                    hz_to_midi_note(slot.freq_hz)
                } else {
                    0
                };
                slot.gate = slot.volume > 0;
                v_idx += 1;
            }
        }

        let clock_label = if has_ym2612 {
            format!(
                "YM2612 {:.2} MHz{}",
                f64::from(self.header.ym2612_clock) / 1_000_000.0,
                if has_psg { " + PSG" } else { "" }
            )
        } else if self.ym2608.is_some() {
            format!(
                "YM2608 OPNA {:.2} MHz",
                f64::from(self.header.ym2608_clock) / 1_000_000.0
            )
        } else if let Some(opnb) = &self.ym2610 {
            format!(
                "{} OPNB {:.2} MHz",
                if opnb.is_b { "YM2610B" } else { "YM2610" },
                f64::from(self.header.ym2610_clock) / 1_000_000.0
            )
        } else if self.ym2151.is_some() {
            format!(
                "YM2151 OPM {:.2} MHz",
                f64::from(self.header.ym2151_clock) / 1_000_000.0
            )
        } else if self.ym2203.is_some() {
            format!(
                "YM2203 OPN {:.2} MHz",
                f64::from(self.header.ym2203_clock) / 1_000_000.0
            )
        } else if self.ymf262.is_some() {
            format!(
                "YMF262 OPL3 {:.2} MHz",
                f64::from(self.header.ymf262_clock) / 1_000_000.0
            )
        } else if self.ym3812.is_some() {
            format!(
                "YM3812 OPL2 {:.2} MHz",
                f64::from(self.header.ym3812_clock) / 1_000_000.0
            )
        } else if self.dmg.is_some() && !has_ym2413 && !has_psg {
            format!(
                "LR35902 DMG {:.2} MHz",
                f64::from(self.header.dmg_clock) / 1_000_000.0
            )
        } else if has_ym2413 {
            format!(
                "OPLL + PSG {:.2} MHz",
                f64::from(self.header.ym2413_clock) / 1_000_000.0
            )
        } else {
            format!(
                "SN76489 {:.2} MHz",
                f64::from(self.header.sn76489_clock) / 1_000_000.0
            )
        };

        let gd3_has_jp = self.header.gd3.title_jp.is_some() || self.header.gd3.author_jp.is_some();
        let system = if let Some(dmg) = &self.dmg
            && !has_ym2612
            && !has_ym2413
            && !has_psg
            && self.ym2151.is_none()
            && self.ym2608.is_none()
            && self.ym2610.is_none()
            && self.ym2203.is_none()
            && self.ym3812.is_none()
            && self.ymf262.is_none()
        {
            ChipSystemTelemetry::GameBoy {
                wave_active: (dmg.regs[0x0A] & 0x80) != 0,
            }
        } else {
            ChipSystemTelemetry::Vgm {
                has_ym2612,
                has_psg,
                has_ym2413,
                dac_active,
                gd3_has_jp,
            }
        };

        ChipTelemetry {
            chip_name: self.metadata.chip_name.clone(),
            clock_label,
            filter_summary: format!(
                "{}{}",
                self.metadata.format,
                if dac_active { " | DAC Active" } else { "" }
            ),
            subsong: 0,
            subsong_count: 1,
            voice_count: v_idx,
            voices,
            fm_details,
            system,
        }
    }

    fn copy_voice_scopes(&self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let count = out.len().min(self.voice_scopes.len());
        for (dst, src) in out.iter_mut().take(count).zip(&self.voice_scopes) {
            dst.copy_from_slice(src);
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dmg_rms(apu: &mut DmgApu, frames: usize) -> f32 {
        let mut ch = [0.0f32; 4];
        let mut energy = 0.0f64;
        for _ in 0..frames {
            let (l, r) = apu.step_sample(&mut ch);
            energy += f64::from(l) * f64::from(l) + f64::from(r) * f64::from(r);
        }
        (energy / (2.0 * frames.max(1) as f64)).sqrt() as f32
    }

    #[test]
    fn dmg_apu_envelope_decays_to_silence() {
        let mut apu = DmgApu::new(DEFAULT_DMG_CLOCK, 48_000);
        apu.write(0x16, 0x80); // NR52 sound on
        apu.write(0x15, 0xFF); // NR51 route all
        apu.write(0x01, 0x80); // NR11 50% duty
        apu.write(0x02, 0xF1); // NR12 vol=15, dec, period=1 (~0.23s decay)
        apu.write(0x03, 0x00); // NR13 freq lo
        apu.write(0x04, 0x86); // NR14 trigger, freq hi

        assert!(dmg_rms(&mut apu, 2_400) > 0.05);
        let _ = dmg_rms(&mut apu, 24_000);
        assert!(dmg_rms(&mut apu, 2_400) < 0.001);
    }

    #[test]
    fn dmg_apu_length_counter_shuts_off_channel() {
        let mut apu = DmgApu::new(DEFAULT_DMG_CLOCK, 48_000);
        apu.write(0x16, 0x80);
        apu.write(0x15, 0xFF);
        apu.write(0x01, 0x80 | 56); // length = 64 - 56 = 8 ticks (1/32s)
        apu.write(0x02, 0xF0); // constant vol=15, no envelope decay
        apu.write(0x03, 0x00);
        apu.write(0x04, 0xC6); // trigger + length enable

        assert!(dmg_rms(&mut apu, 400) > 0.05);
        let _ = dmg_rms(&mut apu, 4_800);
        assert!(dmg_rms(&mut apu, 1_200) < 0.001);
    }
}
