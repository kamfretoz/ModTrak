//! Clean-room MIT Commander X16 (`.zsm` — ZeroSound Music) backend.
//!
//! Combines the in-tree `ymfm` YM2151 (OPM) core at 3.579545 MHz with a
//! pure-Rust 16-channel stereo VERA Programmable Sound Generator (PSG) and
//! optional VERA PCM FIFO decoder.

use modtrak_audio_core::chip::{
    ChipBackend, ChipBackendError, ChipMetadata, ChipSystemTelemetry, ChipTelemetry,
    ChipVoiceTelemetry, ChipVoiceVariant, MAX_CHIP_VOICES, hz_to_midi_note,
    validate_chip_sample_rate,
};
use modtrak_audio_core::tracker::CHANNEL_SCOPE_SAMPLES;
use modtrak_audio_core::{CHUNK_FRAMES, ChipBackendId};

use crate::push_scope_ring;
use crate::vgm::YmfmYm2151Chip;

const ZSM_HEADER_LEN: usize = 16;
const X16_YM2151_CLOCK: u32 = 3_579_545;
const VERA_PSG_CHANNELS: usize = 16;
const VERA_PSG_REGS: usize = VERA_PSG_CHANNELS * 4;
const VERA_PSG_SAMPLE_RATE: f64 = 25_000_000.0 / 512.0; // 48_828.125 Hz
const VERA_FREQ_SCALE: f64 = VERA_PSG_SAMPLE_RATE / 131_072.0; // ~0.372529 Hz per step
const DEFAULT_TICK_RATE_HZ: u8 = 60;
const MAX_PRESCAN_STEPS: usize = 1_000_000;
const DEFAULT_LOOP_DURATION_SECS: f64 = 180.0;

/// Returns `true` if `bytes` begins with a valid ZSM v1 header (`"zm"` magic).
pub fn is_zsm_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= ZSM_HEADER_LEN
        && bytes[0] == b'z'
        && bytes[1] == b'm'
        && (1..=0xFE).contains(&bytes[2])
}

#[derive(Clone, Debug)]
struct ZsmHeader {
    version: u8,
    loop_offset: usize,
    pcm_offset: usize,
    fm_mask: u8,
    psg_mask: u16,
    tick_rate_hz: u8,
}

impl ZsmHeader {
    fn parse(bytes: &[u8]) -> Result<Self, ChipBackendError> {
        if !is_zsm_bytes(bytes) {
            return Err(ChipBackendError::InvalidFile);
        }
        let read_u24 = |off: usize| -> usize {
            usize::from(bytes[off])
                | (usize::from(bytes[off + 1]) << 8)
                | (usize::from(bytes[off + 2]) << 16)
        };
        let loop_offset = read_u24(0x03);
        let pcm_offset = read_u24(0x06);
        let fm_mask = bytes[0x09];
        let psg_mask = u16::from_le_bytes([bytes[0x0A], bytes[0x0B]]);
        let tick_rate_hz = if bytes[0x0C] == 0 {
            DEFAULT_TICK_RATE_HZ
        } else {
            bytes[0x0C]
        };
        Ok(Self {
            version: bytes[2],
            loop_offset,
            pcm_offset,
            fm_mask,
            psg_mask,
            tick_rate_hz,
        })
    }
}

#[derive(Clone, Copy)]
struct VeraVoice {
    phase: f64,
    lfsr: u16,
    noise_bit: f32,
}

impl Default for VeraVoice {
    fn default() -> Self {
        Self {
            phase: 0.0,
            lfsr: 0xACE1,
            noise_bit: 1.0,
        }
    }
}

/// Pure-Rust 16-channel stereo VERA Programmable Sound Generator.
struct VeraPsg {
    regs: [u8; VERA_PSG_REGS],
    voices: [VeraVoice; VERA_PSG_CHANNELS],
    vol_table: [f32; 64],
}

impl VeraPsg {
    fn new() -> Self {
        // Approximate VERA's logarithmic 6-bit volume curve (0 = silent, 63 = full scale).
        let mut vol_table = [0.0_f32; 64];
        for (i, slot) in vol_table.iter_mut().enumerate().skip(1) {
            let db = (i as f32 - 63.0) * 0.5;
            *slot = 10.0_f32.powf(db / 20.0);
        }
        Self {
            regs: [0; VERA_PSG_REGS],
            voices: [VeraVoice::default(); VERA_PSG_CHANNELS],
            vol_table,
        }
    }

    fn reset(&mut self) {
        self.regs = [0; VERA_PSG_REGS];
        self.voices = [VeraVoice::default(); VERA_PSG_CHANNELS];
    }

    fn write_reg(&mut self, reg: usize, val: u8) {
        if reg < VERA_PSG_REGS {
            self.regs[reg] = val;
        }
    }

    fn voice_freq_hz(&self, ch: usize) -> f64 {
        let base = ch * 4;
        let word = u16::from_le_bytes([self.regs[base], self.regs[base + 1]]);
        f64::from(word) * VERA_FREQ_SCALE
    }

    fn voice_waveform(&self, ch: usize) -> u8 {
        self.regs[ch * 4 + 3] >> 6
    }

    fn voice_volume(&self, ch: usize) -> u8 {
        self.regs[ch * 4 + 2] & 0x3F
    }

    fn voice_pan(&self, ch: usize) -> (bool, bool) {
        let r = self.regs[ch * 4 + 2];
        ((r & 0x40) != 0, (r & 0x80) != 0)
    }

    fn step_sample(
        &mut self,
        sample_rate: f64,
        muted: &[bool; MAX_CHIP_VOICES],
        pair_out: &mut [f32; 8],
    ) -> (f32, f32) {
        let mut sum_l = 0.0_f32;
        let mut sum_r = 0.0_f32;
        *pair_out = [0.0; 8];
        let inv_sr = 1.0 / sample_rate.max(1.0);

        for ch in 0..VERA_PSG_CHANNELS {
            let base = ch * 4;
            let pan_vol = self.regs[base + 2];
            let left_en = (pan_vol & 0x40) != 0;
            let right_en = (pan_vol & 0x80) != 0;
            let vol_idx = (pan_vol & 0x3F) as usize;
            let gain = self.vol_table[vol_idx];
            if gain <= 0.0 || (!left_en && !right_en) {
                continue;
            }
            let freq_word = u16::from_le_bytes([self.regs[base], self.regs[base + 1]]);
            if freq_word == 0 {
                continue;
            }
            let wave_pw = self.regs[base + 3];
            let waveform = wave_pw >> 6;
            let pw = f64::from(wave_pw & 0x3F) / 63.0 * 0.5;
            let inc = f64::from(freq_word) * VERA_FREQ_SCALE * inv_sr;

            let v = &mut self.voices[ch];
            v.phase += inc;
            if v.phase >= 1.0 {
                let wraps = v.phase.floor() as u32;
                v.phase -= f64::from(wraps);
                if waveform == 3 {
                    // 16-bit Galois LFSR for hardware-like noise
                    let lsb = v.lfsr & 1;
                    v.lfsr >>= 1;
                    if lsb != 0 {
                        v.lfsr ^= 0xB400;
                    }
                    v.noise_bit = if (v.lfsr & 1) != 0 { 1.0 } else { -1.0 };
                }
            }

            let raw = match waveform {
                0 => {
                    // Pulse: pw = 0x3F -> 50% duty cycle square wave.
                    let duty = pw.max(1.0 / 128.0);
                    if v.phase < duty { 1.0 } else { -1.0 }
                }
                1 => (v.phase * 2.0 - 1.0) as f32, // Sawtooth
                2 => {
                    // Triangle
                    if v.phase < 0.5 {
                        (v.phase * 4.0 - 1.0) as f32
                    } else {
                        (3.0 - v.phase * 4.0) as f32
                    }
                }
                _ => v.noise_bit, // Noise
            };

            let pair_idx = ch / 2;
            if muted[8 + pair_idx] {
                continue;
            }
            let sample = raw * gain * (1.0 / 12.0);
            pair_out[pair_idx] += sample;
            if left_en {
                sum_l += sample;
            }
            if right_en {
                sum_r += sample;
            }
        }
        (sum_l, sum_r)
    }
}

/// Optional VERA PCM sample table entry parsed from a ZSM PCM block.
#[derive(Clone, Debug)]
struct PcmSample {
    is_16bit: bool,
    stereo: bool,
    data: Vec<u8>,
}

/// Lightweight VERA PCM FIFO playback engine.
struct VeraPcm {
    samples: Vec<PcmSample>,
    active: Option<usize>,
    pos_frames: f64,
    rate_reg: u8,
    volume: u8,
}

impl VeraPcm {
    fn new(bytes: &[u8], pcm_offset: usize) -> Self {
        let samples = parse_zsm_pcm_table(bytes, pcm_offset);
        Self {
            samples,
            active: None,
            pos_frames: 0.0,
            rate_reg: 32, // ~12.2 kHz default
            volume: 15,
        }
    }

    fn reset(&mut self) {
        self.active = None;
        self.pos_frames = 0.0;
        self.rate_reg = 32;
        self.volume = 15;
    }

    fn handle_extcmd(&mut self, payload: &[u8]) {
        if payload.is_empty() {
            return;
        }
        match payload[0] {
            0x00 if payload.len() >= 2 => self.rate_reg = payload[1],
            0x01 if payload.len() >= 2 => {
                let idx = usize::from(payload[1]);
                if idx < self.samples.len() {
                    self.active = Some(idx);
                    self.pos_frames = 0.0;
                }
            }
            0x02 if payload.len() >= 2 => self.volume = payload[1] & 0x0F,
            0x03 => self.active = None,
            _ => {}
        }
    }

    fn step_sample(&mut self, sample_rate: f64) -> (f32, f32) {
        let Some(idx) = self.active else {
            return (0.0, 0.0);
        };
        let Some(sample) = self.samples.get(idx) else {
            self.active = None;
            return (0.0, 0.0);
        };
        let frame_bytes = match (sample.is_16bit, sample.stereo) {
            (false, false) => 1,
            (false, true) | (true, false) => 2,
            (true, true) => 4,
        };
        let total_frames = sample.data.len() / frame_bytes;
        if total_frames == 0 {
            self.active = None;
            return (0.0, 0.0);
        }
        let fi = self.pos_frames as usize;
        if fi >= total_frames {
            self.active = None;
            return (0.0, 0.0);
        }
        let off = fi * frame_bytes;
        let (raw_l, raw_r) = match (sample.is_16bit, sample.stereo) {
            (false, false) => {
                let v = f32::from(sample.data[off] as i8) / 128.0;
                (v, v)
            }
            (false, true) => (
                f32::from(sample.data[off] as i8) / 128.0,
                f32::from(sample.data[off + 1] as i8) / 128.0,
            ),
            (true, false) => {
                let v = f32::from(i16::from_le_bytes([sample.data[off], sample.data[off + 1]]))
                    / 32768.0;
                (v, v)
            }
            (true, true) => (
                f32::from(i16::from_le_bytes([sample.data[off], sample.data[off + 1]])) / 32768.0,
                f32::from(i16::from_le_bytes([
                    sample.data[off + 2],
                    sample.data[off + 3],
                ])) / 32768.0,
            ),
        };
        let pcm_hz = (f64::from(self.rate_reg) / 128.0) * VERA_PSG_SAMPLE_RATE;
        self.pos_frames += pcm_hz / sample_rate.max(1.0);
        let gain = f32::from(self.volume) / 15.0 * 0.5;
        (raw_l * gain, raw_r * gain)
    }
}

/// Parses an optional ZSM PCM block starting at `pcm_offset`.
/// Returns an empty vector if `pcm_offset == 0` or the block is malformed/unrecognized.
fn parse_zsm_pcm_table(bytes: &[u8], pcm_offset: usize) -> Vec<PcmSample> {
    if pcm_offset == 0 || pcm_offset + 4 > bytes.len() {
        return Vec::new();
    }
    let block = &bytes[pcm_offset..];
    // Recognize optional "PC" magic header (`b"PC"`, count, reserved) or return empty safely.
    if block.len() < 4 || block[0] != b'P' || block[1] != b'C' {
        return Vec::new();
    }
    let count = usize::from(block[2]);
    let mut out = Vec::with_capacity(count.min(32));
    let mut cursor = 4;
    for _ in 0..count {
        if cursor + 7 > block.len() {
            break;
        }
        let flags = block[cursor];
        let rel_off = usize::from(block[cursor + 1])
            | (usize::from(block[cursor + 2]) << 8)
            | (usize::from(block[cursor + 3]) << 16);
        let len = usize::from(block[cursor + 4])
            | (usize::from(block[cursor + 5]) << 8)
            | (usize::from(block[cursor + 6]) << 16);
        cursor += 7;
        if let Some(end) = rel_off.checked_add(len)
            && end <= block.len()
        {
            out.push(PcmSample {
                is_16bit: (flags & 0x20) != 0,
                stereo: (flags & 0x10) != 0,
                data: block[rel_off..end].to_vec(),
            });
        }
    }
    out
}

fn prescan_stream_ticks(data: &[u8], stream_end: usize) -> (u64, bool) {
    let mut pos = ZSM_HEADER_LEN;
    let mut ticks = 0_u64;
    let mut steps = 0_usize;
    let mut saw_eof = false;

    while pos < stream_end && steps < MAX_PRESCAN_STEPS {
        steps += 1;
        let cmd = data[pos];
        pos += 1;
        match cmd {
            0x00..=0x3F => {
                // PSG register write: 1 data byte
                pos = pos.saturating_add(1);
            }
            0x40 => {
                // EXTCMD: next byte has ccnnnnnn
                if pos >= stream_end {
                    break;
                }
                let ext = data[pos];
                let len = usize::from(ext & 0x3F);
                pos = pos.saturating_add(1 + len);
            }
            0x41..=0x7F => {
                // YM2151 writes: n pairs of (reg, val)
                let count = usize::from(cmd & 0x3F);
                pos = pos.saturating_add(count * 2);
            }
            0x80 => {
                saw_eof = true;
                break;
            }
            0x81..=0xFF => {
                ticks += u64::from(cmd & 0x7F);
            }
        }
    }
    (ticks, saw_eof)
}

/// Commander X16 ZSM backend combining YM2151 (`ymfm`), VERA PSG, and VERA PCM.
pub struct ZsmChipBackend {
    data: Vec<u8>,
    header: ZsmHeader,
    stream_end: usize,
    sample_rate: u32,
    ym2151: YmfmYm2151Chip,
    vera_psg: VeraPsg,
    vera_pcm: VeraPcm,
    metadata: ChipMetadata,
    cursor: usize,
    pending_ticks: u64,
    sample_in_tick: f64,
    samples_per_tick: f64,
    rendered_frames: u64,
    max_frames: u64,
    finished: bool,
    muted: [bool; MAX_CHIP_VOICES],
    fm_regs: [u8; 256],
    scopes: [[f32; CHANNEL_SCOPE_SAMPLES]; MAX_CHIP_VOICES],
}

impl ZsmChipBackend {
    pub fn from_bytes(bytes: &[u8], sample_rate: u32) -> Result<Self, ChipBackendError> {
        validate_chip_sample_rate(sample_rate)?;
        let header = ZsmHeader::parse(bytes)?;
        let stream_end = if header.pcm_offset >= ZSM_HEADER_LEN && header.pcm_offset <= bytes.len()
        {
            header.pcm_offset
        } else {
            bytes.len()
        };
        let (total_ticks, _) = prescan_stream_ticks(bytes, stream_end);
        let tick_hz = f64::from(header.tick_rate_hz.max(1));
        let has_loop = header.loop_offset >= ZSM_HEADER_LEN && header.loop_offset < stream_end;
        let duration_secs = if has_loop {
            DEFAULT_LOOP_DURATION_SECS
        } else {
            (total_ticks as f64 / tick_hz).max(0.0)
        };
        let samples_per_tick = f64::from(sample_rate) / tick_hz;
        let max_frames = (duration_secs * f64::from(sample_rate)).round() as u64;

        let active_fm = header.fm_mask.count_ones() as usize;
        let active_psg = header.psg_mask.count_ones() as usize;
        let chip_name = if active_fm > 0 && active_psg > 0 {
            "YM2151 (OPM) + VERA PSG".to_owned()
        } else if active_fm > 0 {
            "YM2151 (OPM)".to_owned()
        } else {
            "VERA PSG".to_owned()
        };

        let metadata = ChipMetadata {
            title: "Commander X16 ZSM".to_owned(),
            author: String::new(),
            copyright: String::new(),
            format: format!("ZSM v{}", header.version),
            chip_name,
            voice_count: (active_fm + active_psg).clamp(1, MAX_CHIP_VOICES),
            subsongs: vec!["Main".to_owned()],
            default_subsong: 0,
            duration_seconds: if duration_secs > 0.0 {
                Some(duration_secs)
            } else {
                None
            },
            subsong_durations: vec![if duration_secs > 0.0 {
                Some(duration_secs)
            } else {
                None
            }],
            ..ChipMetadata::default()
        };

        let ym2151 = YmfmYm2151Chip::new(sample_rate, X16_YM2151_CLOCK)?;
        let vera_pcm = VeraPcm::new(bytes, header.pcm_offset);

        Ok(Self {
            data: bytes.to_vec(),
            header,
            stream_end,
            sample_rate,
            ym2151,
            vera_psg: VeraPsg::new(),
            vera_pcm,
            metadata,
            cursor: ZSM_HEADER_LEN,
            pending_ticks: 0,
            sample_in_tick: 0.0,
            samples_per_tick,
            rendered_frames: 0,
            max_frames,
            finished: false,
            muted: [false; MAX_CHIP_VOICES],
            fm_regs: [0; 256],
            scopes: [[0.0; CHANNEL_SCOPE_SAMPLES]; MAX_CHIP_VOICES],
        })
    }

    fn reset_playback(&mut self) {
        self.ym2151.reset(self.sample_rate);
        self.vera_psg.reset();
        self.vera_pcm.reset();
        self.cursor = ZSM_HEADER_LEN;
        self.pending_ticks = 0;
        self.sample_in_tick = 0.0;
        self.rendered_frames = 0;
        self.finished = false;
        self.fm_regs = [0; 256];
        self.scopes = [[0.0; CHANNEL_SCOPE_SAMPLES]; MAX_CHIP_VOICES];
    }

    /// Processes ZSM stream commands until a tick delay (`pending_ticks > 0`) or EOF.
    fn advance_stream(&mut self) {
        let mut guard = 0_usize;
        while self.pending_ticks == 0 && !self.finished && guard < 4096 {
            guard += 1;
            if self.cursor >= self.stream_end {
                self.handle_eof();
                return;
            }
            let cmd = self.data[self.cursor];
            self.cursor += 1;
            match cmd {
                0x00..=0x3F => {
                    if self.cursor < self.stream_end {
                        let val = self.data[self.cursor];
                        self.cursor += 1;
                        self.vera_psg.write_reg(usize::from(cmd), val);
                    } else {
                        self.handle_eof();
                        return;
                    }
                }
                0x40 => {
                    if self.cursor >= self.stream_end {
                        self.handle_eof();
                        return;
                    }
                    let ext = self.data[self.cursor];
                    self.cursor += 1;
                    let ext_ch = ext >> 6;
                    let ext_len = usize::from(ext & 0x3F);
                    if let Some(end) = self.cursor.checked_add(ext_len)
                        && end <= self.stream_end
                    {
                        if ext_ch == 0 {
                            self.vera_pcm.handle_extcmd(&self.data[self.cursor..end]);
                        }
                        self.cursor = end;
                    } else {
                        self.handle_eof();
                        return;
                    }
                }
                0x41..=0x7F => {
                    let count = usize::from(cmd & 0x3F);
                    for _ in 0..count {
                        if self.cursor + 2 > self.stream_end {
                            self.handle_eof();
                            return;
                        }
                        let reg = self.data[self.cursor];
                        let val = self.data[self.cursor + 1];
                        self.cursor += 2;
                        self.fm_regs[usize::from(reg)] = val;
                        self.ym2151.write(reg, val);
                    }
                }
                0x80 => {
                    self.handle_eof();
                    return;
                }
                0x81..=0xFF => {
                    self.pending_ticks += u64::from(cmd & 0x7F);
                }
            }
        }
    }

    fn handle_eof(&mut self) {
        if self.header.loop_offset >= ZSM_HEADER_LEN && self.header.loop_offset < self.stream_end {
            self.cursor = self.header.loop_offset;
        } else {
            self.finished = true;
        }
    }
}

impl ChipBackend for ZsmChipBackend {
    fn backend_id(&self) -> ChipBackendId {
        ChipBackendId::CommanderX16Zsm
    }

    fn metadata(&self) -> &ChipMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        if self.finished || (self.max_frames > 0 && self.rendered_frames >= self.max_frames) {
            return 0;
        }
        let sr = f64::from(self.sample_rate.max(1));
        let limit = if self.max_frames > 0 {
            CHUNK_FRAMES.min((self.max_frames - self.rendered_frames) as usize)
        } else {
            CHUNK_FRAMES
        };
        let mut ch_buf = [[0.0_f32; CHUNK_FRAMES]; MAX_CHIP_VOICES];
        let mut fm_ch = [0_i16; 8];
        let mut psg_pairs = [0.0_f32; 8];
        let mut rendered = 0;

        for i in 0..limit {
            while self.pending_ticks == 0 && !self.finished {
                self.advance_stream();
            }
            if self.finished {
                break;
            }
            let (mut fm_l, mut fm_r) = self.ym2151.generate();
            self.ym2151.sample_channels(&mut fm_ch);
            let mut fm_muted_sum = 0.0_f32;
            for ch in 0..8 {
                let s = f32::from(fm_ch[ch]) / 32768.0;
                if self.muted[ch] {
                    fm_muted_sum += s;
                    ch_buf[ch][i] = 0.0;
                } else {
                    ch_buf[ch][i] = s;
                }
            }
            fm_l -= fm_muted_sum;
            fm_r -= fm_muted_sum;

            let (psg_l, psg_r) = self.vera_psg.step_sample(sr, &self.muted, &mut psg_pairs);
            for pair in 0..8 {
                ch_buf[8 + pair][i] = psg_pairs[pair];
            }
            let (pcm_l, pcm_r) = self.vera_pcm.step_sample(sr);

            left[i] = (fm_l * 0.75 + psg_l + pcm_l).clamp(-1.0, 1.0);
            right[i] = (fm_r * 0.75 + psg_r + pcm_r).clamp(-1.0, 1.0);
            rendered += 1;

            self.sample_in_tick += 1.0;
            while self.sample_in_tick >= self.samples_per_tick && self.pending_ticks > 0 {
                self.sample_in_tick -= self.samples_per_tick;
                self.pending_ticks -= 1;
            }
        }
        if rendered > 0 {
            for ch in 0..MAX_CHIP_VOICES {
                push_scope_ring(&mut self.scopes[ch], &ch_buf[ch][..rendered]);
            }
            self.rendered_frames += rendered as u64;
        }
        rendered
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, ChipBackendError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(ChipBackendError::InvalidSeek);
        }
        let target_frames = (seconds * f64::from(self.sample_rate)).round() as u64;
        if target_frames < self.rendered_frames {
            self.reset_playback();
        }
        let mut scratch_l = [0.0_f32; CHUNK_FRAMES];
        let mut scratch_r = [0.0_f32; CHUNK_FRAMES];
        while self.rendered_frames < target_frames && !self.finished {
            let n = self.render(&mut scratch_l, &mut scratch_r);
            if n == 0 {
                break;
            }
        }
        Ok(self.position_seconds())
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, ChipBackendError> {
        if index != 0 {
            return Err(ChipBackendError::InvalidSubsong(index));
        }
        self.reset_playback();
        Ok(self.metadata.duration_seconds.unwrap_or(0.0))
    }

    fn position_seconds(&self) -> f64 {
        self.rendered_frames as f64 / f64::from(self.sample_rate.max(1))
    }

    fn duration_seconds(&self) -> Option<f64> {
        self.metadata.duration_seconds
    }

    fn set_voice_mute(&mut self, voice: usize, muted: bool) {
        if voice < MAX_CHIP_VOICES {
            self.muted[voice] = muted;
        }
    }

    fn telemetry(&self) -> ChipTelemetry {
        let mut voices = [ChipVoiceTelemetry::default(); MAX_CHIP_VOICES];
        // Voices 0..8: YM2151 channels
        for (ch, slot) in voices.iter_mut().take(8).enumerate() {
            slot.set_name(&format!("FM {}", ch + 1));
            let pan_fb_con = self.fm_regs[0x20 + ch];
            let kc = self.fm_regs[0x28 + ch];
            let octave = (kc >> 4) & 0x07;
            let note_idx = kc & 0x0F;
            let midi_note = if note_idx < 12 && kc != 0 {
                (octave * 12 + note_idx + 13).min(127)
            } else {
                0
            };
            let level = self.scopes[ch]
                .iter()
                .fold(0.0_f32, |acc, &s| acc.max(s.abs()));
            slot.gate = level > 0.001;
            slot.muted = self.muted[ch];
            slot.midi_note = midi_note;
            slot.volume = (level.clamp(0.0, 1.0) * 15.0).round() as u8;
            slot.set_waveform("FM 4-op");
            slot.variant = ChipVoiceVariant::Fm {
                operators: 4,
                algorithm: pan_fb_con & 0x07,
                feedback: (pan_fb_con >> 3) & 0x07,
            };
        }
        // Voices 8..16: VERA PSG channel pairs
        for pair in 0..8 {
            let slot = &mut voices[8 + pair];
            slot.set_name(&format!("PSG {}-{}", pair * 2 + 1, pair * 2 + 2));
            let ch_a = pair * 2;
            let ch_b = ch_a + 1;
            let chosen = if self.vera_psg.voice_volume(ch_a) >= self.vera_psg.voice_volume(ch_b) {
                ch_a
            } else {
                ch_b
            };
            let (l_en, r_en) = self.vera_psg.voice_pan(chosen);
            let vol = self.vera_psg.voice_volume(chosen);
            let freq = self.vera_psg.voice_freq_hz(chosen);
            let wave = self.vera_psg.voice_waveform(chosen);
            let (label, variant) = match wave {
                0 => ("Pulse", ChipVoiceVariant::Pulse { sweep: false }),
                1 => ("Saw", ChipVoiceVariant::Sawtooth),
                2 => ("Triangle", ChipVoiceVariant::Triangle),
                _ => ("Noise", ChipVoiceVariant::Noise),
            };
            slot.gate = vol > 0 && (l_en || r_en) && freq > 0.0;
            slot.muted = self.muted[8 + pair];
            slot.freq_hz = freq as f32;
            slot.midi_note = hz_to_midi_note(freq as f32);
            slot.volume = (u16::from(vol) * 15 / 63) as u8;
            slot.set_waveform(label);
            slot.variant = variant;
        }
        ChipTelemetry {
            chip_name: self.metadata.chip_name.clone(),
            clock_label: "OPM 3.58 MHz / VERA 25 MHz".to_owned(),
            voices,
            voice_count: MAX_CHIP_VOICES,
            subsong: 0,
            subsong_count: self.metadata.subsongs.len(),
            system: ChipSystemTelemetry::Generic,
            ..ChipTelemetry::default()
        }
    }

    fn copy_voice_scopes(&self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let count = out.len().min(MAX_CHIP_VOICES);
        out[..count].copy_from_slice(&self.scopes[..count]);
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_zsm(loop_offset: u32, pcm_offset: u32, fm_mask: u8, psg_mask: u16, tick_hz: u8, stream: &[u8]) -> Vec<u8> {
        let mut out = vec![b'z', b'm', 0x01];
        out.extend_from_slice(&loop_offset.to_le_bytes()[..3]);
        out.extend_from_slice(&pcm_offset.to_le_bytes()[..3]);
        out.push(fm_mask);
        out.extend_from_slice(&psg_mask.to_le_bytes());
        out.push(tick_hz);
        out.extend_from_slice(&[0, 0, 0]);
        out.extend_from_slice(stream);
        out
    }

    #[test]
    fn recognizes_valid_zsm_header() {
        let zsm = build_zsm(0, 0, 0x01, 0x0001, 60, &[0x80]);
        assert!(is_zsm_bytes(&zsm));
        assert!(!is_zsm_bytes(b"zm"));
        assert!(!is_zsm_bytes(b"Vgm \x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00"));
    }

    #[test]
    fn vera_psg_renders_audible_waveforms() {
        let mut psg = VeraPsg::new();
        let muted = [false; MAX_CHIP_VOICES];
        let mut pairs = [0.0_f32; 8];
        // ~440 Hz -> 440 / 0.372529 = 1181 = 0x049D
        psg.write_reg(0, 0x9D);
        psg.write_reg(1, 0x04);
        psg.write_reg(2, 0xFF); // L+R enabled, max vol 63
        for wave in 0..4u8 {
            psg.write_reg(3, (wave << 6) | 0x3F);
            let mut peak = 0.0_f32;
            for _ in 0..256 {
                let (l, r) = psg.step_sample(48_000.0, &muted, &mut pairs);
                peak = peak.max(l.abs()).max(r.abs());
            }
            assert!(peak > 0.01, "expected audible VERA waveform {wave}, got {peak}");
        }
    }

    #[test]
    fn zsm_plays_vera_psg_and_respects_mute() {
        // PSG ch0: 440 Hz, L+R, vol 63, pulse 50%, wait 30 ticks, EOF
        let stream = [
            0x00, 0x9D, // freq lo
            0x01, 0x04, // freq hi
            0x02, 0xFF, // L+R + vol 63
            0x03, 0x3F, // pulse 50%
            0x9E, // wait 30 ticks (0.5 s at 60 Hz)
            0x80, // EOF
        ];
        let zsm = build_zsm(0, 0, 0, 0x0001, 60, &stream);
        let mut backend = match ZsmChipBackend::from_bytes(&zsm, 48_000) {
            Ok(b) => b,
            Err(e) => panic!("expected valid ZSM: {e}"),
        };
        assert_eq!(backend.backend_id(), ChipBackendId::CommanderX16Zsm);
        let dur = backend.duration_seconds().unwrap_or(0.0);
        assert!((dur - 0.5).abs() < 0.01, "expected ~0.5s duration, got {dur}");

        let mut l = [0.0_f32; CHUNK_FRAMES];
        let mut r = [0.0_f32; CHUNK_FRAMES];
        let n = backend.render(&mut l, &mut r);
        assert!(n > 0);
        let peak = l[..n]
            .iter()
            .chain(&r[..n])
            .fold(0.0_f32, |a, &s| a.max(s.abs()));
        assert!(peak > 0.01, "expected audible ZSM PSG output, got {peak}");

        backend.set_voice_mute(8, true);
        let n2 = backend.render(&mut l, &mut r);
        let muted_peak = l[..n2].iter().fold(0.0_f32, |a, &s| a.max(s.abs()));
        assert!(muted_peak < 1e-5, "expected muted PSG pair to be silent, got {muted_peak}");
    }

    #[test]
    fn zsm_loops_back_to_loop_offset() {
        let stream = [
            0x00, 0x9D, 0x01, 0x04, 0x02, 0xFF, 0x03, 0x3F, 0x82, // wait 2 ticks
            0x80, // EOF -> loop back to offset 16
        ];
        let zsm = build_zsm(16, 0, 0, 0x0001, 60, &stream);
        let mut backend = match ZsmChipBackend::from_bytes(&zsm, 48_000) {
            Ok(b) => b,
            Err(e) => panic!("expected valid looping ZSM: {e}"),
        };
        let mut l = [0.0_f32; CHUNK_FRAMES];
        let mut r = [0.0_f32; CHUNK_FRAMES];
        for _ in 0..8 {
            let n = backend.render(&mut l, &mut r);
            assert!(n > 0, "looping ZSM should not terminate early");
        }
    }
}
