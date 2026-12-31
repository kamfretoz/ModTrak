use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum InterpolationMode {
    #[default]
    Auto,
    None,
    Linear,
    Cubic,
    Sinc8,
}

impl InterpolationMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::None => "None",
            Self::Linear => "Linear",
            Self::Cubic => "Cubic",
            Self::Sinc8 => "8-tap Sinc",
        }
    }

    pub const fn step(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Auto, true) | (Self::Linear, false) => Self::None,
            (Self::None, true) | (Self::Cubic, false) => Self::Linear,
            (Self::Linear, true) | (Self::Sinc8, false) => Self::Cubic,
            (Self::Cubic, true) | (Self::Auto, false) => Self::Sinc8,
            (Self::Sinc8, true) | (Self::None, false) => Self::Auto,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AmigaFilterMode {
    #[default]
    Auto,
    Off,
    A500,
    A1200,
    Unfiltered,
}

impl AmigaFilterMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Off => "Off",
            Self::A500 => "A500",
            Self::A1200 => "A1200",
            Self::Unfiltered => "Unfiltered",
        }
    }

    pub const fn step(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Auto, true) | (Self::A500, false) => Self::Off,
            (Self::Off, true) | (Self::A1200, false) => Self::A500,
            (Self::A500, true) | (Self::Unfiltered, false) => Self::A1200,
            (Self::A1200, true) | (Self::Auto, false) => Self::Unfiltered,
            (Self::Unfiltered, true) | (Self::Off, false) => Self::Auto,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LedFilterMode {
    #[default]
    Auto,
    On,
    Off,
}

impl LedFilterMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::On => "On",
            Self::Off => "Off",
        }
    }

    pub const fn step(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Auto, true) | (Self::Off, false) => Self::On,
            (Self::On, true) | (Self::Auto, false) => Self::Off,
            (Self::Off, true) | (Self::On, false) => Self::Auto,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TimingMode {
    #[default]
    Auto,
    PalCia,
    PalVblank,
    NtscCia,
    NtscVblank,
}

impl TimingMode {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::PalCia => "PAL (CIA)",
            Self::PalVblank => "PAL (VBlank)",
            Self::NtscCia => "NTSC (CIA)",
            Self::NtscVblank => "NTSC (VBlank)",
        }
    }

    pub const fn step(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Auto, true) | (Self::PalVblank, false) => Self::PalCia,
            (Self::PalCia, true) | (Self::NtscCia, false) => Self::PalVblank,
            (Self::PalVblank, true) | (Self::NtscVblank, false) => Self::NtscCia,
            (Self::NtscCia, true) | (Self::Auto, false) => Self::NtscVblank,
            (Self::NtscVblank, true) | (Self::PalCia, false) => Self::Auto,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LoopEndPolicy {
    #[default]
    Stop,
    LoopOnceFade,
    LoopForever,
}

impl LoopEndPolicy {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Stop => "Stop",
            Self::LoopOnceFade => "Loop + Fade",
            Self::LoopForever => "Loop Forever",
        }
    }

    pub const fn step(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Stop, true) | (Self::LoopForever, false) => Self::LoopOnceFade,
            (Self::LoopOnceFade, true) | (Self::Stop, false) => Self::LoopForever,
            (Self::LoopForever, true) | (Self::LoopOnceFade, false) => Self::Stop,
        }
    }
}

/// How embedded MIDI loop markers (`CC#111`, `loopStart`/`loopEnd`, EMIDI `CC#116`/`117`) behave.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MidiLoopPolicy {
    Off,
    #[default]
    LoopTwiceFade,
    Infinite,
}

impl MidiLoopPolicy {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::LoopTwiceFade => "Loop 2x + Fade",
            Self::Infinite => "Loop Forever",
        }
    }

    pub const fn step(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Off, true) | (Self::Infinite, false) => Self::LoopTwiceFade,
            (Self::LoopTwiceFade, true) | (Self::Off, false) => Self::Infinite,
            (Self::Infinite, true) | (Self::LoopTwiceFade, false) => Self::Off,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DitherMode {
    #[default]
    Auto,
    None,
    Rectangular,
    Triangular,
}

impl DitherMode {
    pub const ALL: [Self; 4] = [Self::Auto, Self::None, Self::Rectangular, Self::Triangular];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::None => "None",
            Self::Rectangular => "Rect 0.5-bit",
            Self::Triangular => "Triangular 1-bit",
        }
    }

    pub const fn openmpt_ctl_value(self) -> i64 {
        match self {
            Self::None => 0,
            Self::Auto => 1,
            Self::Rectangular => 2,
            Self::Triangular => 3,
        }
    }

    pub const fn step(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Auto, true) | (Self::Rectangular, false) => Self::None,
            (Self::None, true) | (Self::Triangular, false) => Self::Rectangular,
            (Self::Rectangular, true) | (Self::Auto, false) => Self::Triangular,
            (Self::Triangular, true) | (Self::None, false) => Self::Auto,
        }
    }
}

/// Zero-allocation deterministic PRNG dither generator for 16-bit PCM quantization.
#[derive(Debug, Clone, Copy)]
pub struct TpdfDither {
    state: u32,
}

impl Default for TpdfDither {
    fn default() -> Self {
        Self { state: 0x9E37_79B9 }
    }
}

impl TpdfDither {
    #[inline]
    fn next_unit(&mut self) -> f32 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.state = x;
        // Map u32 to [-0.5, 0.5)
        (x as f32) * (1.0 / 4_294_967_296.0) - 0.5
    }

    /// Quantize a normalized `[-1.0, 1.0]` sample to `i16` using the requested dither mode.
    #[inline]
    pub fn quantize_i16(&mut self, sample: f32, mode: DitherMode) -> i16 {
        let s = if sample.is_finite() {
            sample.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        let noise = match mode {
            DitherMode::None => 0.0,
            DitherMode::Rectangular => self.next_unit() * 0.5,
            DitherMode::Auto | DitherMode::Triangular => self.next_unit() + self.next_unit(),
        };
        let scaled = (s * 32_767.0 + noise).round().clamp(-32_768.0, 32_767.0);
        scaled as i16
    }
}

fn default_loop_count() -> u8 {
    1
}

fn default_fadeout_secs() -> f32 {
    3.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TrackerDspConfig {
    pub interpolation: InterpolationMode,
    /// Stereo separation in percent (`0` = mono, `100` = default, `200` = wide).
    pub stereo_separation: u16,
    pub amiga_filter: AmigaFilterMode,
    pub led_filter: LedFilterMode,
    pub timing: TimingMode,
    /// `-1` = engine default, `0` = off, `1..=10` = ramp strength.
    pub volume_ramping: i8,
    /// OPL FM volume multiplier (`0.0..=4.0`, default `1.0`).
    pub opl_volume_factor: f32,
    pub loop_policy: LoopEndPolicy,
    #[serde(default = "default_loop_count")]
    pub loop_count: u8,
    #[serde(default = "default_fadeout_secs")]
    pub fadeout_secs: f32,
    #[serde(default)]
    pub dither: DitherMode,
}

impl Default for TrackerDspConfig {
    fn default() -> Self {
        Self {
            interpolation: InterpolationMode::Auto,
            stereo_separation: 100,
            amiga_filter: AmigaFilterMode::Auto,
            led_filter: LedFilterMode::Auto,
            timing: TimingMode::Auto,
            volume_ramping: -1,
            opl_volume_factor: 1.0,
            loop_policy: LoopEndPolicy::Stop,
            loop_count: 1,
            fadeout_secs: 3.0,
            dither: DitherMode::Auto,
        }
    }
}

impl TrackerDspConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.stereo_separation > 200 {
            return Err(format!(
                "stereo_separation {} out of range 0..=200",
                self.stereo_separation
            ));
        }
        if !(-1..=10).contains(&self.volume_ramping) {
            return Err(format!(
                "volume_ramping {} out of range -1..=10",
                self.volume_ramping
            ));
        }
        if !self.opl_volume_factor.is_finite() || !(0.0..=4.0).contains(&self.opl_volume_factor) {
            return Err(format!(
                "opl_volume_factor {} out of range 0.0..=4.0",
                self.opl_volume_factor
            ));
        }
        if !(1..=10).contains(&self.loop_count) {
            return Err(format!("loop_count {} out of range 1..=10", self.loop_count));
        }
        if !self.fadeout_secs.is_finite() || !(0.0..=15.0).contains(&self.fadeout_secs) {
            return Err(format!(
                "fadeout_secs {} out of range 0.0..=15.0",
                self.fadeout_secs
            ));
        }
        Ok(())
    }
}

/// Apply Mid/Side stereo separation (`0%` = mono, `100%` = unchanged, `200%` = 2x wide).
pub fn apply_stereo_separation(left: &mut [f32], right: &mut [f32], percent: u16) {
    crate::simd::apply_stereo_separation(left, right, percent);
}

/// Zero-shift sliding-cursor linear stereo resampler for backends whose internal sample rate
/// differs from the output device sample rate.
#[derive(Debug, Clone)]
pub struct LinearResampler {
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    cursor: usize,
    pos: f64,
}

impl LinearResampler {
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            buf_l: Vec::with_capacity(capacity),
            buf_r: Vec::with_capacity(capacity),
            cursor: 0,
            pos: 0.0,
        }
    }

    pub fn clear(&mut self) {
        self.buf_l.clear();
        self.buf_r.clear();
        self.cursor = 0;
        self.pos = 0.0;
    }

    pub fn push_planar(&mut self, left: &[f32], right: &[f32]) {
        let len = left.len().min(right.len());
        if len == 0 {
            return;
        }
        self.compact_if_needed();
        self.buf_l.extend_from_slice(&left[..len]);
        self.buf_r.extend_from_slice(&right[..len]);
    }

    pub fn has_pair(&self) -> bool {
        self.buf_l.len().saturating_sub(self.cursor) >= 2
    }

    pub fn resample(&mut self, dst_l: &mut [f32], dst_r: &mut [f32], step: f64) -> usize {
        if !self.has_pair() {
            return 0;
        }
        let produced = crate::simd::resample_linear_stereo(
            &self.buf_l[self.cursor..],
            &self.buf_r[self.cursor..],
            dst_l,
            dst_r,
            &mut self.pos,
            step,
        );
        let avail = self.buf_l.len() - self.cursor;
        let adv = (self.pos.floor() as usize).min(avail);
        self.cursor += adv;
        self.pos -= adv as f64;
        produced
    }

    fn compact_if_needed(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let remaining = self.buf_l.len() - self.cursor;
        if remaining == 0 {
            self.buf_l.clear();
            self.buf_r.clear();
            self.cursor = 0;
        } else if self.cursor >= 2048 || remaining <= 2 {
            self.buf_l.copy_within(self.cursor.., 0);
            self.buf_r.copy_within(self.cursor.., 0);
            self.buf_l.truncate(remaining);
            self.buf_r.truncate(remaining);
            self.cursor = 0;
        }
    }
}

fn default_target_lufs() -> f32 {
    -14.0
}

fn default_varispeed() -> f32 {
    1.0
}

fn default_true_bool() -> bool {
    true
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Bs2bPreset {
    #[default]
    Off,
    Default,
    Cmoy,
    JanMeier,
}

impl Bs2bPreset {
    pub const ALL: [Self; 4] = [Self::Off, Self::Default, Self::Cmoy, Self::JanMeier];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Default => "Default (700 Hz / 4.5 dB)",
            Self::Cmoy => "CMoy (700 Hz / 6.0 dB)",
            Self::JanMeier => "Jan Meier (650 Hz / 9.5 dB)",
        }
    }

    pub const fn step(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Off, true) | (Self::Cmoy, false) => Self::Default,
            (Self::Default, true) | (Self::JanMeier, false) => Self::Cmoy,
            (Self::Cmoy, true) | (Self::Off, false) => Self::JanMeier,
            (Self::JanMeier, true) | (Self::Default, false) => Self::Off,
        }
    }

    /// Returns `(fcut_hz, feed_db)` for Bauer crossfeed, or `None` when disabled.
    pub const fn params(self) -> Option<(f64, f64)> {
        match self {
            Self::Off => None,
            Self::Default => Some((700.0, 4.5)),
            Self::Cmoy => Some((700.0, 6.0)),
            Self::JanMeier => Some((650.0, 9.5)),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ColorProfile {
    #[default]
    Off,
    Cassette,
    SoundBlaster8,
    CrtTv,
    GameBoySpeaker,
}

impl ColorProfile {
    pub const ALL: [Self; 5] = [
        Self::Off,
        Self::Cassette,
        Self::SoundBlaster8,
        Self::CrtTv,
        Self::GameBoySpeaker,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Cassette => "Cassette / VHS",
            Self::SoundBlaster8 => "Sound Blaster 8-bit",
            Self::CrtTv => "CRT TV Speaker",
            Self::GameBoySpeaker => "Game Boy Speaker",
        }
    }

    pub const fn step(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Off, true) | (Self::SoundBlaster8, false) => Self::Cassette,
            (Self::Cassette, true) | (Self::CrtTv, false) => Self::SoundBlaster8,
            (Self::SoundBlaster8, true) | (Self::GameBoySpeaker, false) => Self::CrtTv,
            (Self::CrtTv, true) | (Self::Off, false) => Self::GameBoySpeaker,
            (Self::GameBoySpeaker, true) | (Self::Cassette, false) => Self::Off,
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChipClockOverride {
    #[default]
    Auto,
    Pal,
    Ntsc,
}

impl ChipClockOverride {
    pub const ALL: [Self; 3] = [Self::Auto, Self::Pal, Self::Ntsc];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Pal => "PAL (50 Hz)",
            Self::Ntsc => "NTSC (60 Hz)",
        }
    }

    pub const fn step(self, forward: bool) -> Self {
        match (self, forward) {
            (Self::Auto, true) | (Self::Ntsc, false) => Self::Pal,
            (Self::Pal, true) | (Self::Auto, false) => Self::Ntsc,
            (Self::Ntsc, true) | (Self::Pal, false) => Self::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ChipDspConfig {
    pub sid_clock: ChipClockOverride,
    #[serde(default = "default_true_bool")]
    pub sid_filter: bool,
    pub snes_echo_mute: bool,
    pub nes_clock: ChipClockOverride,
}

impl Default for ChipDspConfig {
    fn default() -> Self {
        Self {
            sid_clock: ChipClockOverride::Auto,
            sid_filter: true,
            snes_echo_mute: false,
            nes_clock: ChipClockOverride::Auto,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MasterDspConfig {
    #[serde(default)]
    pub loudness_norm: bool,
    #[serde(default = "default_target_lufs")]
    pub target_lufs: f32,
    #[serde(default)]
    pub eq_enabled: bool,
    #[serde(default)]
    pub eq_low_db: f32,
    #[serde(default)]
    pub eq_mid_db: f32,
    #[serde(default)]
    pub eq_high_db: f32,
    #[serde(default)]
    pub reverb_mix: f32,
    #[serde(default)]
    pub chorus_mix: f32,
    #[serde(default)]
    pub stereo_swap: bool,
    #[serde(default)]
    pub bs2b: Bs2bPreset,
    #[serde(default)]
    pub color_profile: ColorProfile,
    #[serde(default = "default_varispeed")]
    pub varispeed: f32,
    #[serde(default)]
    pub vinyl_brake: bool,
    /// Optional equal-power crossfade duration in seconds (`0.0` = pure gapless).
    #[serde(default)]
    pub crossfade_secs: f32,
}

impl Default for MasterDspConfig {
    fn default() -> Self {
        Self {
            loudness_norm: false,
            target_lufs: -14.0,
            eq_enabled: false,
            eq_low_db: 0.0,
            eq_mid_db: 0.0,
            eq_high_db: 0.0,
            reverb_mix: 0.0,
            chorus_mix: 0.0,
            stereo_swap: false,
            bs2b: Bs2bPreset::Off,
            color_profile: ColorProfile::Off,
            varispeed: 1.0,
            vinyl_brake: false,
            crossfade_secs: 0.0,
        }
    }
}

impl MasterDspConfig {
    pub fn sanitized(&self) -> Self {
        let clamp_fin = |v: f32, lo: f32, hi: f32, fb: f32| {
            if v.is_finite() { v.clamp(lo, hi) } else { fb }
        };
        Self {
            loudness_norm: self.loudness_norm,
            target_lufs: clamp_fin(self.target_lufs, -24.0, -6.0, -14.0),
            eq_enabled: self.eq_enabled,
            eq_low_db: clamp_fin(self.eq_low_db, -12.0, 12.0, 0.0),
            eq_mid_db: clamp_fin(self.eq_mid_db, -12.0, 12.0, 0.0),
            eq_high_db: clamp_fin(self.eq_high_db, -12.0, 12.0, 0.0),
            reverb_mix: clamp_fin(self.reverb_mix, 0.0, 1.0, 0.0),
            chorus_mix: clamp_fin(self.chorus_mix, 0.0, 1.0, 0.0),
            stereo_swap: self.stereo_swap,
            bs2b: self.bs2b,
            color_profile: self.color_profile,
            varispeed: clamp_fin(self.varispeed, 0.5, 2.0, 1.0),
            vinyl_brake: self.vinyl_brake,
            crossfade_secs: clamp_fin(self.crossfade_secs, 0.0, 10.0, 0.0),
        }
    }

    pub fn validate(&self) -> Result<(), String> {
        if !self.target_lufs.is_finite() || !(-24.0..=-6.0).contains(&self.target_lufs) {
            return Err(format!(
                "target_lufs {} out of range -24..=-6",
                self.target_lufs
            ));
        }
        for (name, val) in [
            ("eq_low_db", self.eq_low_db),
            ("eq_mid_db", self.eq_mid_db),
            ("eq_high_db", self.eq_high_db),
        ] {
            if !val.is_finite() || !(-12.0..=12.0).contains(&val) {
                return Err(format!("{name} {val} out of range -12..=12"));
            }
        }
        for (name, val) in [
            ("reverb_mix", self.reverb_mix),
            ("chorus_mix", self.chorus_mix),
        ] {
            if !val.is_finite() || !(0.0..=1.0).contains(&val) {
                return Err(format!("{name} {val} out of range 0..=1"));
            }
        }
        if !self.varispeed.is_finite() || !(0.5..=2.0).contains(&self.varispeed) {
            return Err(format!("varispeed {} out of range 0.5..=2.0", self.varispeed));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
struct BiquadCoeffs {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
}

impl BiquadCoeffs {
    const BYPASS: Self = Self {
        b0: 1.0,
        b1: 0.0,
        b2: 0.0,
        a1: 0.0,
        a2: 0.0,
    };

    fn low_shelf(sample_rate: f64, freq: f64, db_gain: f64) -> Self {
        if db_gain.abs() < 0.01 {
            return Self::BYPASS;
        }
        let a = 10.0_f64.powf(db_gain / 40.0);
        let w0 = std::f64::consts::TAU * (freq / sample_rate.max(8_000.0)).clamp(0.001, 0.45);
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 * 0.5 * std::f64::consts::SQRT_2;
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        let b0 = a * ((a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha);
        let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w0);
        let b2 = a * ((a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha);
        let a0 = (a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
        let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos_w0);
        let a2 = (a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha;
        Self::normalize(b0, b1, b2, a0, a1, a2)
    }

    fn peaking(sample_rate: f64, freq: f64, q: f64, db_gain: f64) -> Self {
        if db_gain.abs() < 0.01 {
            return Self::BYPASS;
        }
        let a = 10.0_f64.powf(db_gain / 40.0);
        let w0 = std::f64::consts::TAU * (freq / sample_rate.max(8_000.0)).clamp(0.001, 0.45);
        let cos_w0 = w0.cos();
        let alpha = w0.sin() / (2.0 * q.max(0.2));
        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w0;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w0;
        let a2 = 1.0 - alpha / a;
        Self::normalize(b0, b1, b2, a0, a1, a2)
    }

    fn high_shelf(sample_rate: f64, freq: f64, db_gain: f64) -> Self {
        if db_gain.abs() < 0.01 {
            return Self::BYPASS;
        }
        let a = 10.0_f64.powf(db_gain / 40.0);
        let w0 = std::f64::consts::TAU * (freq / sample_rate.max(8_000.0)).clamp(0.001, 0.45);
        let cos_w0 = w0.cos();
        let sin_w0 = w0.sin();
        let alpha = sin_w0 * 0.5 * std::f64::consts::SQRT_2;
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        let b0 = a * ((a + 1.0) + (a - 1.0) * cos_w0 + two_sqrt_a_alpha);
        let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w0);
        let b2 = a * ((a + 1.0) + (a - 1.0) * cos_w0 - two_sqrt_a_alpha);
        let a0 = (a + 1.0) - (a - 1.0) * cos_w0 + two_sqrt_a_alpha;
        let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos_w0);
        let a2 = (a + 1.0) - (a - 1.0) * cos_w0 - two_sqrt_a_alpha;
        Self::normalize(b0, b1, b2, a0, a1, a2)
    }

    fn normalize(b0: f64, b1: f64, b2: f64, a0: f64, a1: f64, a2: f64) -> Self {
        let inv = 1.0 / a0;
        Self {
            b0: (b0 * inv) as f32,
            b1: (b1 * inv) as f32,
            b2: (b2 * inv) as f32,
            a1: (a1 * inv) as f32,
            a2: (a2 * inv) as f32,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct BiquadState {
    z1_l: f32,
    z2_l: f32,
    z1_r: f32,
    z2_r: f32,
}

impl BiquadState {
    #[inline]
    fn process(&mut self, c: &BiquadCoeffs, l: f32, r: f32) -> (f32, f32) {
        let yl = c.b0 * l + self.z1_l;
        self.z1_l = c.b1 * l - c.a1 * yl + self.z2_l;
        self.z2_l = c.b2 * l - c.a2 * yl;

        let yr = c.b0 * r + self.z1_r;
        self.z1_r = c.b1 * r - c.a1 * yr + self.z2_r;
        self.z2_r = c.b2 * r - c.a2 * yr;
        (yl, yr)
    }
}

#[derive(Debug, Clone)]
struct CombFilter {
    buf: Vec<f32>,
    idx: usize,
    filter_store: f32,
}

impl CombFilter {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(16)],
            idx: 0,
            filter_store: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, input: f32, feedback: f32, damp1: f32, damp2: f32) -> f32 {
        let out = self.buf[self.idx];
        self.filter_store = out * damp2 + self.filter_store * damp1;
        let next = input + self.filter_store * feedback;
        self.buf[self.idx] = if next.abs() < 1e-18 { 0.0 } else { next };
        self.idx = (self.idx + 1) % self.buf.len();
        out
    }
}

#[derive(Debug, Clone)]
struct AllpassFilter {
    buf: Vec<f32>,
    idx: usize,
}

impl AllpassFilter {
    fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(8)],
            idx: 0,
        }
    }

    #[inline]
    fn process(&mut self, input: f32) -> f32 {
        let buf_out = self.buf[self.idx];
        let out = -input + buf_out;
        let next = input + buf_out * 0.5;
        self.buf[self.idx] = if next.abs() < 1e-18 { 0.0 } else { next };
        self.idx = (self.idx + 1) % self.buf.len();
        out
    }
}

#[derive(Debug, Clone)]
struct StereoReverb {
    comb_l: [CombFilter; 4],
    comb_r: [CombFilter; 4],
    ap_l: [AllpassFilter; 2],
    ap_r: [AllpassFilter; 2],
}

impl StereoReverb {
    fn new(sample_rate: u32) -> Self {
        let scale = f64::from(sample_rate.max(8_000)) / 44_100.0;
        let scaled = |t: usize| ((t as f64) * scale).round().max(16.0) as usize;
        let spread = ((23.0 * scale).round() as usize).max(4);
        Self {
            comb_l: [
                CombFilter::new(scaled(1116)),
                CombFilter::new(scaled(1277)),
                CombFilter::new(scaled(1422)),
                CombFilter::new(scaled(1557)),
            ],
            comb_r: [
                CombFilter::new(scaled(1116) + spread),
                CombFilter::new(scaled(1277) + spread),
                CombFilter::new(scaled(1422) + spread),
                CombFilter::new(scaled(1557) + spread),
            ],
            ap_l: [
                AllpassFilter::new(scaled(556)),
                AllpassFilter::new(scaled(341)),
            ],
            ap_r: [
                AllpassFilter::new(scaled(556) + spread),
                AllpassFilter::new(scaled(341) + spread),
            ],
        }
    }

    #[inline]
    fn process_sample(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        let input = (in_l + in_r) * 0.025;
        let feedback = 0.82_f32;
        let damp1 = 0.35_f32;
        let damp2 = 1.0 - damp1;
        let mut out_l = 0.0_f32;
        let mut out_r = 0.0_f32;
        for c in &mut self.comb_l {
            out_l += c.process(input, feedback, damp1, damp2);
        }
        for c in &mut self.comb_r {
            out_r += c.process(input, feedback, damp1, damp2);
        }
        for ap in &mut self.ap_l {
            out_l = ap.process(out_l);
        }
        for ap in &mut self.ap_r {
            out_r = ap.process(out_r);
        }
        (out_l, out_r)
    }
}

#[derive(Debug, Clone)]
struct StereoChorus {
    buf_l: Vec<f32>,
    buf_r: Vec<f32>,
    write_idx: usize,
    phase: f64,
    phase_inc: f64,
    base_delay: f32,
    mod_depth: f32,
}

impl StereoChorus {
    fn new(sample_rate: u32) -> Self {
        let sr = f64::from(sample_rate.max(8_000));
        let len = (sr * 0.06).ceil().max(512.0) as usize;
        Self {
            buf_l: vec![0.0; len],
            buf_r: vec![0.0; len],
            write_idx: 0,
            phase: 0.0,
            phase_inc: std::f64::consts::TAU * 0.85 / sr,
            base_delay: (sr * 0.012) as f32,
            mod_depth: (sr * 0.004) as f32,
        }
    }

    #[inline]
    fn read_interp(buf: &[f32], write_idx: usize, delay_samples: f32) -> f32 {
        let len = buf.len();
        let max_d = (len - 2) as f32;
        let d = delay_samples.clamp(1.0, max_d);
        let d_floor = d.floor() as usize;
        let frac = d - d_floor as f32;
        let i0 = (write_idx + len - d_floor) % len;
        let i1 = (i0 + len - 1) % len;
        buf[i0] + (buf[i1] - buf[i0]) * frac
    }

    #[inline]
    fn process_sample(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        self.buf_l[self.write_idx] = in_l;
        self.buf_r[self.write_idx] = in_r;
        let s_l = self.phase.sin() as f32;
        let s_r = self.phase.cos() as f32;
        let wet_l = Self::read_interp(
            &self.buf_l,
            self.write_idx,
            self.base_delay + self.mod_depth * s_l,
        );
        let wet_r = Self::read_interp(
            &self.buf_r,
            self.write_idx,
            self.base_delay + self.mod_depth * s_r,
        );
        self.write_idx = (self.write_idx + 1) % self.buf_l.len();
        self.phase += self.phase_inc;
        if self.phase >= std::f64::consts::TAU {
            self.phase -= std::f64::consts::TAU;
        }
        (wet_l, wet_r)
    }
}

/// Bauer stereophonic-to-binaural (BS2B) headphone crossfeed filter.
#[derive(Debug, Clone, Copy, Default)]
struct Bs2bCrossfeed {
    a0_lo: f32,
    b1_lo: f32,
    a0_hi: f32,
    a1_hi: f32,
    b1_hi: f32,
    lo_l: f32,
    lo_r: f32,
    hi_l: f32,
    hi_r: f32,
    prev_l: f32,
    prev_r: f32,
    active: bool,
}

impl Bs2bCrossfeed {
    fn configure(&mut self, sample_rate: f64, preset: Bs2bPreset) {
        let Some((fcut, feed_db)) = preset.params() else {
            self.active = false;
            return;
        };
        let sr = sample_rate.max(8_000.0);
        let g_lo = 10.0_f64.powf(-(feed_db + 0.5) / 20.0);
        let g_hi = 1.0 - g_lo * 0.5;
        let x_lo = (-std::f64::consts::TAU * fcut / sr).exp();
        let x_hi = (-std::f64::consts::TAU * (fcut * 2.1) / sr).exp();
        self.b1_lo = x_lo as f32;
        self.a0_lo = (g_lo * (1.0 - x_lo)) as f32;
        self.b1_hi = x_hi as f32;
        self.a0_hi = g_hi as f32;
        self.a1_hi = -(g_hi * x_hi * 0.65) as f32;
        self.active = true;
    }

    #[inline]
    fn process_sample(&mut self, l: f32, r: f32) -> (f32, f32) {
        if !self.active {
            return (l, r);
        }
        let hi_l = self.a0_hi * l + self.a1_hi * self.prev_l + self.b1_hi * self.hi_l;
        let hi_r = self.a0_hi * r + self.a1_hi * self.prev_r + self.b1_hi * self.hi_r;
        self.prev_l = l;
        self.prev_r = r;
        self.hi_l = if hi_l.abs() < 1e-18 { 0.0 } else { hi_l };
        self.hi_r = if hi_r.abs() < 1e-18 { 0.0 } else { hi_r };

        let lo_l = self.a0_lo * l + self.b1_lo * self.lo_l;
        let lo_r = self.a0_lo * r + self.b1_lo * self.lo_r;
        self.lo_l = if lo_l.abs() < 1e-18 { 0.0 } else { lo_l };
        self.lo_r = if lo_r.abs() < 1e-18 { 0.0 } else { lo_r };

        (self.hi_l + self.lo_r, self.hi_r + self.lo_l)
    }
}

/// Zero-allocation retro output color processor (Cassette, Sound Blaster 8-bit, CRT TV, Game Boy).
#[derive(Debug, Clone)]
struct RetroColorProcessor {
    sample_rate: f64,
    profile: ColorProfile,
    tape_l: Vec<f32>,
    tape_r: Vec<f32>,
    tape_idx: usize,
    wow_phase: f64,
    flutter_phase: f64,
    lp_l: f32,
    lp_r: f32,
    lp_alpha: f32,
    zoh_counter: u32,
    zoh_step: u32,
    zoh_l: f32,
    zoh_r: f32,
    hiss_rng: u32,
    spk_hp: BiquadCoeffs,
    spk_lp: BiquadCoeffs,
    spk_state_hp: BiquadState,
    spk_state_lp: BiquadState,
}

impl RetroColorProcessor {
    fn new(sample_rate: u32) -> Self {
        let sr = f64::from(sample_rate.max(8_000));
        let tape_len = (sr * 0.012).ceil().max(128.0) as usize;
        let lp_alpha = (1.0 - (-std::f64::consts::TAU * 10_500.0 / sr).exp()) as f32;
        let zoh_step = (sr / 11_025.0).round().max(1.0) as u32;
        Self {
            sample_rate: sr,
            profile: ColorProfile::Off,
            tape_l: vec![0.0; tape_len],
            tape_r: vec![0.0; tape_len],
            tape_idx: 0,
            wow_phase: 0.0,
            flutter_phase: 0.0,
            lp_l: 0.0,
            lp_r: 0.0,
            lp_alpha,
            zoh_counter: 0,
            zoh_step,
            zoh_l: 0.0,
            zoh_r: 0.0,
            hiss_rng: 0x1357_9BDF,
            spk_hp: BiquadCoeffs::BYPASS,
            spk_lp: BiquadCoeffs::BYPASS,
            spk_state_hp: BiquadState::default(),
            spk_state_lp: BiquadState::default(),
        }
    }

    fn set_profile(&mut self, profile: ColorProfile) {
        if self.profile == profile {
            return;
        }
        self.profile = profile;
        self.spk_state_hp = BiquadState::default();
        self.spk_state_lp = BiquadState::default();
        match profile {
            ColorProfile::CrtTv => {
                self.spk_hp = BiquadCoeffs::low_shelf(self.sample_rate, 140.0, -9.0);
                self.spk_lp = BiquadCoeffs::high_shelf(self.sample_rate, 6_500.0, -8.0);
            }
            ColorProfile::GameBoySpeaker => {
                self.spk_hp = BiquadCoeffs::low_shelf(self.sample_rate, 480.0, -14.0);
                self.spk_lp = BiquadCoeffs::high_shelf(self.sample_rate, 4_200.0, -10.0);
            }
            _ => {
                self.spk_hp = BiquadCoeffs::BYPASS;
                self.spk_lp = BiquadCoeffs::BYPASS;
            }
        }
    }

    #[inline]
    fn next_hiss(&mut self) -> f32 {
        let mut x = self.hiss_rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.hiss_rng = x;
        ((x as f32) * (1.0 / 4_294_967_296.0) - 0.5) * 0.0028
    }

    #[inline]
    fn process_sample(&mut self, in_l: f32, in_r: f32) -> (f32, f32) {
        match self.profile {
            ColorProfile::Off => (in_l, in_r),
            ColorProfile::Cassette => {
                self.tape_l[self.tape_idx] = in_l;
                self.tape_r[self.tape_idx] = in_r;
                let base = (self.tape_l.len() as f32) * 0.5;
                let mod_s = (self.wow_phase.sin() as f32) * (self.sample_rate as f32 * 0.0012)
                    + (self.flutter_phase.sin() as f32) * (self.sample_rate as f32 * 0.00025);
                let delay = (base + mod_s).clamp(1.0, (self.tape_l.len() - 2) as f32);
                let wl = StereoChorus::read_interp(&self.tape_l, self.tape_idx, delay);
                let wr = StereoChorus::read_interp(&self.tape_r, self.tape_idx, delay);
                self.tape_idx = (self.tape_idx + 1) % self.tape_l.len();
                self.wow_phase = (self.wow_phase + std::f64::consts::TAU * 0.65 / self.sample_rate)
                    % std::f64::consts::TAU;
                self.flutter_phase =
                    (self.flutter_phase + std::f64::consts::TAU * 6.8 / self.sample_rate)
                        % std::f64::consts::TAU;
                let sat_l = (wl * 1.25).tanh() * 0.88;
                let sat_r = (wr * 1.25).tanh() * 0.88;
                self.lp_l += (sat_l - self.lp_l) * self.lp_alpha;
                self.lp_r += (sat_r - self.lp_r) * self.lp_alpha;
                let hiss = self.next_hiss();
                (self.lp_l + hiss, self.lp_r + hiss)
            }
            ColorProfile::SoundBlaster8 => {
                if self.zoh_counter == 0 {
                    self.zoh_l = (in_l.clamp(-1.0, 1.0) * 127.0).round() / 127.0;
                    self.zoh_r = (in_r.clamp(-1.0, 1.0) * 127.0).round() / 127.0;
                }
                self.zoh_counter = (self.zoh_counter + 1) % self.zoh_step;
                (self.zoh_l, self.zoh_r)
            }
            ColorProfile::CrtTv | ColorProfile::GameBoySpeaker => {
                let (l1, r1) = self.spk_state_hp.process(&self.spk_hp, in_l, in_r);
                self.spk_state_lp.process(&self.spk_lp, l1, r1)
            }
        }
    }
}

/// Zero-allocation realtime master DSP chain (3-band EQ, stereo Freeverb, chorus, BS2B, retro color, LUFS norm + soft limiter).
#[derive(Debug, Clone)]
pub struct MasterDspChain {
    sample_rate: f64,
    config: MasterDspConfig,
    eq_low: BiquadCoeffs,
    eq_mid: BiquadCoeffs,
    eq_high: BiquadCoeffs,
    eq_state: [BiquadState; 3],
    reverb: StereoReverb,
    chorus: StereoChorus,
    bs2b: Bs2bCrossfeed,
    color: RetroColorProcessor,
    loudness_gain: f32,
    measured_lufs: Option<f32>,
}

impl MasterDspChain {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: f64::from(sample_rate.max(8_000)),
            config: MasterDspConfig::default(),
            eq_low: BiquadCoeffs::BYPASS,
            eq_mid: BiquadCoeffs::BYPASS,
            eq_high: BiquadCoeffs::BYPASS,
            eq_state: [BiquadState::default(); 3],
            reverb: StereoReverb::new(sample_rate),
            chorus: StereoChorus::new(sample_rate),
            bs2b: Bs2bCrossfeed::default(),
            color: RetroColorProcessor::new(sample_rate),
            loudness_gain: 1.0,
            measured_lufs: None,
        }
    }

    pub fn set_config(&mut self, config: &MasterDspConfig) {
        let next = config.sanitized();
        if next == self.config {
            return;
        }
        self.config = next;
        if self.config.eq_enabled {
            self.eq_low =
                BiquadCoeffs::low_shelf(self.sample_rate, 120.0, f64::from(self.config.eq_low_db));
            self.eq_mid = BiquadCoeffs::peaking(
                self.sample_rate,
                1000.0,
                0.9,
                f64::from(self.config.eq_mid_db),
            );
            self.eq_high = BiquadCoeffs::high_shelf(
                self.sample_rate,
                8000.0,
                f64::from(self.config.eq_high_db),
            );
        } else {
            self.eq_low = BiquadCoeffs::BYPASS;
            self.eq_mid = BiquadCoeffs::BYPASS;
            self.eq_high = BiquadCoeffs::BYPASS;
        }
        self.bs2b.configure(self.sample_rate, self.config.bs2b);
        self.color.set_profile(self.config.color_profile);
        self.recompute_loudness_gain();
    }

    pub fn set_measured_lufs(&mut self, lufs: Option<f32>) {
        self.measured_lufs = lufs.filter(|v| v.is_finite());
        self.recompute_loudness_gain();
    }

    fn recompute_loudness_gain(&mut self) {
        if !self.config.loudness_norm {
            self.loudness_gain = 1.0;
            return;
        }
        if let Some(measured) = self.measured_lufs {
            let delta_db = (self.config.target_lufs - measured).clamp(-18.0, 18.0);
            self.loudness_gain = 10.0_f32.powf(delta_db / 20.0);
        } else {
            self.loudness_gain = 1.0;
        }
    }

    #[inline]
    fn soft_limit(sample: f32) -> f32 {
        let a = sample.abs();
        if a <= 0.95 {
            sample
        } else {
            sample.signum() * (0.95 + 0.05 * ((a - 0.95) * 20.0).tanh())
        }
    }

    pub fn process_block(&mut self, left: &mut [f32], right: &mut [f32]) {
        let active_eq = self.config.eq_enabled;
        let chorus_mix = self.config.chorus_mix;
        let reverb_mix = self.config.reverb_mix;
        let norm_active = self.config.loudness_norm;
        let swap = self.config.stereo_swap;
        let bs2b_active = self.bs2b.active;
        let color_active = self.config.color_profile != ColorProfile::Off;
        if !active_eq
            && chorus_mix <= 0.001
            && reverb_mix <= 0.001
            && !swap
            && !bs2b_active
            && !color_active
            && (!norm_active || (self.loudness_gain - 1.0).abs() <= 1e-4)
        {
            return;
        }
        let n = left.len().min(right.len());
        let gain = self.loudness_gain;
        for idx in 0..n {
            let mut l = left[idx];
            let mut r = right[idx];
            if !l.is_finite() {
                l = 0.0;
            }
            if !r.is_finite() {
                r = 0.0;
            }
            if swap {
                std::mem::swap(&mut l, &mut r);
            }
            if active_eq {
                (l, r) = self.eq_state[0].process(&self.eq_low, l, r);
                (l, r) = self.eq_state[1].process(&self.eq_mid, l, r);
                (l, r) = self.eq_state[2].process(&self.eq_high, l, r);
            }
            if chorus_mix > 0.001 {
                let (cl, cr) = self.chorus.process_sample(l, r);
                let dry = 1.0 - chorus_mix * 0.5;
                let wet = chorus_mix * 0.5;
                l = l * dry + cl * wet;
                r = r * dry + cr * wet;
            }
            if reverb_mix > 0.001 {
                let (rl, rr) = self.reverb.process_sample(l, r);
                l = l * (1.0 - reverb_mix * 0.35) + rl * reverb_mix;
                r = r * (1.0 - reverb_mix * 0.35) + rr * reverb_mix;
            }
            if color_active {
                (l, r) = self.color.process_sample(l, r);
            }
            if bs2b_active {
                (l, r) = self.bs2b.process_sample(l, r);
            }
            l *= gain;
            r *= gain;
            left[idx] = Self::soft_limit(l);
            right[idx] = Self::soft_limit(r);
        }
    }
}

/// Offline ITU-R BS.1770-4 / EBU R128 integrated loudness and sample-peak meter.
#[derive(Debug, Clone)]
pub struct EbuR128Meter {
    stage1_c: BiquadCoeffs,
    stage2_c: BiquadCoeffs,
    stage1_s: BiquadState,
    stage2_s: BiquadState,
    step_frames: usize,
    ring: [f64; 4],
    ring_idx: usize,
    cur_energy: f64,
    cur_frames: usize,
    block_lufs: Vec<f64>,
    peak_abs: f64,
}

impl EbuR128Meter {
    pub fn new(sample_rate: u32) -> Self {
        let sr = f64::from(sample_rate.max(8_000));
        // BS.1770-4 Stage 1 shelf & Stage 2 high-pass, bilinear-transformed for `sr`.
        let stage1_c = BiquadCoeffs::high_shelf(sr, 1500.0, 4.0);
        let f0 = 38.135_470_876_024_44_f64;
        let q = 0.500_327_037_323_877_3_f64;
        let k = (std::f64::consts::PI * f0 / sr).tan();
        let k2 = k * k;
        let a0 = 1.0 + k / q + k2;
        let stage2_c =
            BiquadCoeffs::normalize(1.0, -2.0, 1.0, a0, 2.0 * (k2 - 1.0), 1.0 - k / q + k2);
        let step_frames = ((sr * 0.1).round() as usize).max(1);
        Self {
            stage1_c,
            stage2_c,
            stage1_s: BiquadState::default(),
            stage2_s: BiquadState::default(),
            step_frames,
            ring: [0.0; 4],
            ring_idx: 0,
            cur_energy: 0.0,
            cur_frames: 0,
            block_lufs: Vec::new(),
            peak_abs: 0.0,
        }
    }

    pub fn feed_stereo(&mut self, left: &[f32], right: &[f32]) {
        let n = left.len().min(right.len());
        for i in 0..n {
            let raw_l = if left[i].is_finite() { left[i] } else { 0.0 };
            let raw_r = if right[i].is_finite() { right[i] } else { 0.0 };
            self.peak_abs = self
                .peak_abs
                .max(f64::from(raw_l.abs()))
                .max(f64::from(raw_r.abs()));
            let (s1l, s1r) = self.stage1_s.process(&self.stage1_c, raw_l, raw_r);
            let (kl, kr) = self.stage2_s.process(&self.stage2_c, s1l, s1r);
            self.cur_energy += f64::from(kl) * f64::from(kl) + f64::from(kr) * f64::from(kr);
            self.cur_frames += 1;
            if self.cur_frames >= self.step_frames {
                let mean_100ms = self.cur_energy / (self.step_frames as f64);
                self.ring[self.ring_idx] = mean_100ms;
                self.ring_idx = (self.ring_idx + 1) % 4;
                if self.block_lufs.len() < 3 && self.ring_idx == 0 {
                    // Push once the first 400 ms window has filled.
                }
                let block_power = (self.ring[0] + self.ring[1] + self.ring[2] + self.ring[3]) / 4.0;
                if block_power > 1e-12 {
                    self.block_lufs.push(block_power);
                }
                self.cur_energy = 0.0;
                self.cur_frames = 0;
            }
        }
    }

    /// Returns `(integrated_lufs, peak_dbfs)`.
    pub fn finish(&self) -> (f64, f64) {
        let peak_db = if self.peak_abs > 1e-12 {
            20.0 * self.peak_abs.log10()
        } else {
            -120.0
        };
        let abs_thresh = 10.0_f64.powf((-70.0 + 0.691) / 10.0);
        let mut abs_sum = 0.0_f64;
        let mut abs_cnt = 0usize;
        for &z in &self.block_lufs {
            if z > abs_thresh {
                abs_sum += z;
                abs_cnt += 1;
            }
        }
        if abs_cnt == 0 {
            if let Some(&z) = self.block_lufs.last() {
                let lufs = (-0.691 + 10.0 * z.max(1e-12).log10()).clamp(-70.0, 6.0);
                return (lufs, peak_db);
            }
            return (-70.0, peak_db);
        }
        let abs_lufs = -0.691 + 10.0 * (abs_sum / abs_cnt as f64).log10();
        let rel_thresh = 10.0_f64.powf((abs_lufs - 10.0 + 0.691) / 10.0);
        let mut rel_sum = 0.0_f64;
        let mut rel_cnt = 0usize;
        for &z in &self.block_lufs {
            if z > rel_thresh {
                rel_sum += z;
                rel_cnt += 1;
            }
        }
        let mean_z = if rel_cnt > 0 {
            rel_sum / rel_cnt as f64
        } else {
            abs_sum / abs_cnt as f64
        };
        let lufs = (-0.691 + 10.0 * mean_z.max(1e-12).log10()).clamp(-70.0, 6.0);
        (lufs, peak_db)
    }
}

/// Equal-power crossfade gains `(fade_out, fade_in)` for normalized progress `t in 0.0..=1.0`.
#[inline]
pub fn equal_power_gains(t: f32) -> (f32, f32) {
    let angle = t.clamp(0.0, 1.0) * std::f32::consts::FRAC_PI_2;
    (angle.cos(), angle.sin())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dither_quantization_bounds_and_modes() {
        let mut dither = TpdfDither::default();
        assert_eq!(dither.quantize_i16(0.0, DitherMode::None), 0);
        assert_eq!(dither.quantize_i16(1.0, DitherMode::None), 32_767);
        assert_eq!(dither.quantize_i16(-1.0, DitherMode::None), -32_767);
        assert_eq!(dither.quantize_i16(f32::NAN, DitherMode::None), 0);
        for _ in 0..64 {
            let q = dither.quantize_i16(0.0, DitherMode::Triangular);
            assert!((-2..=2).contains(&q));
        }
        assert_eq!(DitherMode::None.openmpt_ctl_value(), 0);
        assert_eq!(DitherMode::Auto.openmpt_ctl_value(), 1);
        assert_eq!(DitherMode::Rectangular.openmpt_ctl_value(), 2);
        assert_eq!(DitherMode::Triangular.openmpt_ctl_value(), 3);
    }

    #[test]
    fn master_dsp_stereo_swap_flips_channels() {
        let mut chain = MasterDspChain::new(48_000);
        chain.set_config(&MasterDspConfig {
            stereo_swap: true,
            ..MasterDspConfig::default()
        });
        let mut left = [0.25_f32, -0.5, 0.1, 0.0];
        let mut right = [-0.75_f32, 0.4, -0.2, 0.6];
        chain.process_block(&mut left, &mut right);
        assert!((left[0] + 0.75).abs() < 1e-6);
        assert!((right[0] - 0.25).abs() < 1e-6);
        assert!((left[3] - 0.6).abs() < 1e-6);
        assert!(right[3].abs() < 1e-6);
    }

    #[test]
    fn tracker_dsp_validate_loop_count_and_fadeout() {
        let mut cfg = TrackerDspConfig::default();
        assert!(cfg.validate().is_ok());
        cfg.loop_count = 0;
        assert!(cfg.validate().is_err());
        cfg.loop_count = 11;
        assert!(cfg.validate().is_err());
        cfg.loop_count = 3;
        cfg.fadeout_secs = -0.5;
        assert!(cfg.validate().is_err());
        cfg.fadeout_secs = 5.0;
        assert!(cfg.validate().is_ok());
    }

    #[test]
    fn bs2b_crossfeeds_hard_panned_low_frequency_signal() {
        let mut chain = MasterDspChain::new(48_000);
        chain.set_config(&MasterDspConfig {
            bs2b: Bs2bPreset::Default,
            ..MasterDspConfig::default()
        });
        let mut left = [0.0_f32; 512];
        let mut right = [0.0_f32; 512];
        for (i, s) in left.iter_mut().enumerate() {
            *s = (std::f32::consts::TAU * 200.0 * (i as f32) / 48_000.0).sin() * 0.5;
        }
        chain.process_block(&mut left, &mut right);
        let right_peak = right.iter().fold(0.0_f32, |m, &v| m.max(v.abs()));
        assert!(right_peak > 0.05 && right_peak < 0.5);
        assert!(left.iter().chain(&right).all(|v| v.is_finite()));
    }

    #[test]
    fn retro_color_profiles_stay_finite_and_bounded() {
        for profile in ColorProfile::ALL {
            let mut chain = MasterDspChain::new(48_000);
            chain.set_config(&MasterDspConfig {
                color_profile: profile,
                ..MasterDspConfig::default()
            });
            let mut left = [0.4_f32; 256];
            let mut right = [-0.4_f32; 256];
            chain.process_block(&mut left, &mut right);
            assert!(left.iter().chain(&right).all(|v| v.is_finite() && v.abs() <= 1.0));
        }
    }
}
