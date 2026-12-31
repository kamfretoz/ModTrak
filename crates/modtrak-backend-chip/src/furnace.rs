//! Clean-room MIT Furnace Tracker (`.fur`) module parser, pattern sequencer,
//! and multi-voice PSG/FM/Wavetable synthesizer.

use std::io::Read as _;

use flate2::read::ZlibDecoder;
use modtrak_audio_core::chip::{
    ChipBackend, ChipBackendError, ChipMetadata, ChipSystemTelemetry, ChipTelemetry,
    ChipVoiceTelemetry, ChipVoiceVariant, MAX_CHIP_VOICES, hz_to_midi_note,
    validate_chip_sample_rate,
};
use modtrak_audio_core::tracker::CHANNEL_SCOPE_SAMPLES;
use modtrak_audio_core::{CHUNK_FRAMES, ChipBackendId};

use crate::push_scope_ring;

const FURNACE_MAGIC: &[u8; 16] = b"-Furnace module-";

pub fn is_furnace_bytes(bytes: &[u8]) -> bool {
    if bytes.len() >= 16 && &bytes[0..16] == FURNACE_MAGIC {
        return true;
    }
    if bytes.len() >= 2 && bytes[0] == 0x78 && matches!(bytes[1], 0x01 | 0x5E | 0x9C | 0xDA) {
        let mut dec = ZlibDecoder::new(bytes);
        let mut magic = [0u8; 16];
        if dec.read_exact(&mut magic).is_ok() {
            return &magic == FURNACE_MAGIC;
        }
    }
    false
}

fn decompress_if_zlib(bytes: &[u8]) -> Result<Vec<u8>, ChipBackendError> {
    if bytes.len() >= 16 && &bytes[0..16] == FURNACE_MAGIC {
        return Ok(bytes.to_vec());
    }
    let dec = ZlibDecoder::new(bytes);
    let mut out = Vec::new();
    dec.take(32 * 1024 * 1024)
        .read_to_end(&mut out)
        .map_err(|e| ChipBackendError::Decode(e.to_string()))?;
    if out.len() < 32 || &out[0..16] != FURNACE_MAGIC {
        return Err(ChipBackendError::InvalidFile);
    }
    Ok(out)
}

fn read_cstr(bytes: &[u8], pos: &mut usize) -> String {
    let start = *pos;
    while *pos < bytes.len() && bytes[*pos] != 0 {
        *pos += 1;
    }
    let s = String::from_utf8_lossy(&bytes[start..*pos]).into_owned();
    if *pos < bytes.len() {
        *pos += 1;
    }
    s
}

#[derive(Clone, Copy, Default)]
struct FurCell {
    /// `0` = empty, `1..=127` = MIDI note, `255` = note off
    note: u8,
    vol: Option<u8>,
    eff_cmd: u8,
    eff_val: u8,
}

#[derive(Clone, Default)]
struct FurPattern {
    channel: usize,
    index: usize,
    rows: Vec<FurCell>,
}

#[derive(Clone, Default)]
struct FurVoice {
    active: bool,
    midi_note: u8,
    freq_hz: f32,
    volume: f32,
    phase: f32,
    mod_phase: f32,
}

pub struct FurnaceChipBackend {
    metadata: ChipMetadata,
    sample_rate: u32,
    channels: usize,
    pat_len: usize,
    orders_len: usize,
    speed1: usize,
    speed2: usize,
    tick_hz: f32,
    orders: Vec<Vec<usize>>, // [ch][ord] -> pattern idx
    patterns: Vec<FurPattern>,
    voices: [FurVoice; MAX_CHIP_VOICES],
    cur_order: usize,
    cur_row: usize,
    cur_tick: usize,
    samples_per_tick: usize,
    sample_in_tick: usize,
    muted: [bool; MAX_CHIP_VOICES],
    scopes: Box<[[f32; CHANNEL_SCOPE_SAMPLES]; MAX_CHIP_VOICES]>,
    rendered_frames: u64,
    ended: bool,
}

impl FurnaceChipBackend {
    pub fn from_bytes(bytes: &[u8], sample_rate: u32) -> Result<Self, ChipBackendError> {
        validate_chip_sample_rate(sample_rate)?;
        let raw = decompress_if_zlib(bytes)?;
        let format_ver = u16::from_le_bytes([raw[16], raw[17]]);
        let info_ptr = u32::from_le_bytes([raw[20], raw[21], raw[22], raw[23]]) as usize;

        let mut title = "Furnace Module".to_owned();
        let mut author = String::new();
        let mut channels = 4usize;
        let mut speed1 = 6usize;
        let mut speed2 = 6usize;
        let mut tick_hz = 60.0_f32;
        let mut pat_len = 64usize;
        let mut orders_len = 1usize;

        if info_ptr + 40 <= raw.len() && &raw[info_ptr..info_ptr + 4] == b"INFO" {
            let p = info_ptr + 8;
            if p + 32 <= raw.len() {
                speed1 = usize::from(raw[p + 1]).max(1);
                speed2 = usize::from(raw[p + 2]).max(1);
                let speed_hz_bits =
                    u32::from_le_bytes([raw[p + 4], raw[p + 5], raw[p + 6], raw[p + 7]]);
                let parsed_hz = f32::from_bits(speed_hz_bits);
                if parsed_hz.is_finite() && (10.0..=1000.0).contains(&parsed_hz) {
                    tick_hz = parsed_hz;
                }
                let parsed_pat_len = u16::from_le_bytes([raw[p + 8], raw[p + 9]]) as usize;
                if (1..=256).contains(&parsed_pat_len) {
                    pat_len = parsed_pat_len;
                }
                let parsed_ord_len = u16::from_le_bytes([raw[p + 10], raw[p + 11]]) as usize;
                if (1..=256).contains(&parsed_ord_len) {
                    orders_len = parsed_ord_len;
                }
                let sys_len = usize::from(raw[p + 20]).clamp(1, 32);
                channels = (sys_len * 4).clamp(1, MAX_CHIP_VOICES);
                let mut sp = p + 24 + 32 + 32 + 32 + 128;
                if sp < raw.len() {
                    let parsed_title = read_cstr(&raw, &mut sp);
                    if !parsed_title.trim().is_empty() {
                        title = parsed_title;
                    }
                    let parsed_author = read_cstr(&raw, &mut sp);
                    if !parsed_author.trim().is_empty() {
                        author = parsed_author;
                    }
                }
            }
        }

        // Scan for classic `PATN` pattern chunks anywhere in the decompressed `.fur` stream
        let mut patterns = Vec::new();
        let mut scan = 0usize;
        while scan + 16 <= raw.len() {
            if &raw[scan..scan + 4] == b"PATN" {
                let blk_size = u32::from_le_bytes([
                    raw[scan + 4],
                    raw[scan + 5],
                    raw[scan + 6],
                    raw[scan + 7],
                ]) as usize;
                let body = scan + 8;
                let end = body.saturating_add(blk_size).min(raw.len());
                if body + 8 <= end {
                    let ch = usize::from(raw[body + 1]);
                    let pat_idx = u16::from_le_bytes([raw[body + 2], raw[body + 3]]) as usize;
                    let mut p = body + 8;
                    let _pat_name = read_cstr(&raw, &mut p);
                    let mut rows = Vec::with_capacity(pat_len);
                    for _ in 0..pat_len {
                        if p + 8 > end {
                            break;
                        }
                        let raw_note = i16::from_le_bytes([raw[p], raw[p + 1]]);
                        let raw_oct = i16::from_le_bytes([raw[p + 2], raw[p + 3]]);
                        let _inst = i16::from_le_bytes([raw[p + 4], raw[p + 5]]);
                        let raw_vol = i16::from_le_bytes([raw[p + 6], raw[p + 7]]);
                        p += 8;
                        let (eff_cmd, eff_val) = if p + 4 <= end {
                            let c = i16::from_le_bytes([raw[p], raw[p + 1]]);
                            let v = i16::from_le_bytes([raw[p + 2], raw[p + 3]]);
                            p += 4;
                            (
                                if c >= 0 { (c & 0xFF) as u8 } else { 0 },
                                if v >= 0 { (v & 0xFF) as u8 } else { 0 },
                            )
                        } else {
                            (0, 0)
                        };
                        let note = if raw_note == 100 || raw_note == 101 {
                            255 // Note Off / Release
                        } else if (1..=12).contains(&raw_note) && (-1..=8).contains(&raw_oct) {
                            let midi = (raw_oct + 2) * 12 + (raw_note - 1);
                            u8::try_from(midi).ok().filter(|&m| m > 0 && m <= 127).unwrap_or(0)
                        } else {
                            0
                        };
                        rows.push(FurCell {
                            note,
                            vol: (raw_vol >= 0).then_some((raw_vol.min(127)) as u8),
                            eff_cmd,
                            eff_val,
                        });
                    }
                    if ch < MAX_CHIP_VOICES {
                        channels = channels.max(ch + 1);
                        patterns.push(FurPattern {
                            channel: ch,
                            index: pat_idx,
                            rows,
                        });
                    }
                }
                scan = end.max(scan + 4);
            } else {
                scan += 1;
            }
        }

        let orders = (0..channels)
            .map(|_| (0..orders_len).collect())
            .collect();
        let samples_per_tick = ((f32::from(sample_rate as u16).max(sample_rate as f32) / tick_hz)
            .round() as usize)
            .max(32);
        let avg_speed = (speed1 + speed2) as f64 * 0.5;
        let duration_secs = (orders_len * pat_len) as f64 * avg_speed / f64::from(tick_hz);

        let metadata = ChipMetadata {
            title,
            author,
            copyright: String::new(),
            format: format!("Furnace (.fur v{format_ver})"),
            chip_name: format!("Furnace Multi-Chip ({tick_hz:.1} Hz)"),
            voice_count: channels,
            subsongs: vec![String::new()],
            default_subsong: 0,
            duration_seconds: Some(duration_secs.max(1.0)),
            ..ChipMetadata::default()
        };

        let mut backend = Self {
            metadata,
            sample_rate,
            channels,
            pat_len,
            orders_len,
            speed1,
            speed2,
            tick_hz,
            orders,
            patterns,
            voices: std::array::from_fn(|_| FurVoice::default()),
            cur_order: 0,
            cur_row: 0,
            cur_tick: 0,
            samples_per_tick,
            sample_in_tick: 0,
            muted: [false; MAX_CHIP_VOICES],
            scopes: Box::new([[0.0; CHANNEL_SCOPE_SAMPLES]; MAX_CHIP_VOICES]),
            rendered_frames: 0,
            ended: false,
        };
        backend.trigger_row();
        Ok(backend)
    }

    fn trigger_row(&mut self) {
        for ch in 0..self.channels.min(MAX_CHIP_VOICES) {
            let pat_idx = self
                .orders
                .get(ch)
                .and_then(|o| o.get(self.cur_order))
                .copied()
                .unwrap_or(0);
            let cell = self
                .patterns
                .iter()
                .find(|p| p.channel == ch && p.index == pat_idx)
                .and_then(|p| p.rows.get(self.cur_row))
                .copied();
            if let Some(c) = cell {
                let v = &mut self.voices[ch];
                if c.note == 255 {
                    v.active = false;
                } else if c.note > 0 {
                    v.active = true;
                    v.midi_note = c.note;
                    v.freq_hz = 440.0 * 2.0_f32.powf((f32::from(c.note) - 69.0) / 12.0);
                    v.volume = c.vol.map_or(0.85, |vol| f32::from(vol) / 127.0);
                } else if let Some(vol) = c.vol {
                    v.volume = f32::from(vol) / 127.0;
                }
                if c.eff_cmd == 0x0F && c.eff_val > 0 {
                    self.speed1 = usize::from(c.eff_val);
                    self.speed2 = self.speed1;
                }
            }
        }
    }

    fn advance_tick(&mut self) {
        let row_speed = if self.cur_row % 2 == 0 {
            self.speed1
        } else {
            self.speed2
        };
        self.cur_tick += 1;
        if self.cur_tick >= row_speed {
            self.cur_tick = 0;
            self.cur_row += 1;
            if self.cur_row >= self.pat_len {
                self.cur_row = 0;
                self.cur_order += 1;
                if self.cur_order >= self.orders_len {
                    self.ended = true;
                    return;
                }
            }
            self.trigger_row();
        }
    }
}

impl ChipBackend for FurnaceChipBackend {
    fn backend_id(&self) -> ChipBackendId {
        ChipBackendId::Furnace
    }

    fn metadata(&self) -> &ChipMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        if self.ended {
            return 0;
        }
        let sr = self.sample_rate.max(1) as f32;
        let ch_count = self.channels.min(MAX_CHIP_VOICES);
        let mut ch_buf = [[0.0_f32; CHUNK_FRAMES]; MAX_CHIP_VOICES];
        let mut rendered = 0usize;

        for i in 0..CHUNK_FRAMES {
            if self.ended {
                break;
            }
            self.sample_in_tick += 1;
            if self.sample_in_tick >= self.samples_per_tick {
                self.sample_in_tick = 0;
                self.advance_tick();
            }
            let mut sum_l = 0.0_f32;
            let mut sum_r = 0.0_f32;
            let norm = 0.45 / (ch_count.max(1) as f32).sqrt();
            for ch in 0..ch_count {
                if self.muted[ch] || !self.voices[ch].active {
                    continue;
                }
                let v = &mut self.voices[ch];
                let step = (v.freq_hz / sr).clamp(0.0, 0.49);
                let p = v.phase;
                v.phase = (p + step).fract();
                v.mod_phase = (v.mod_phase + step * 2.0).fract();
                // Blend crisp pulse/FM voice character per channel index
                let wave = match ch % 4 {
                    0 | 1 => if p < 0.5 { 1.0 } else { -1.0 }, // Square/Pulse
                    2 => {
                        // 2-op FM bell/synth
                        let m = (v.mod_phase * std::f32::consts::TAU).sin() * 1.4;
                        (p * std::f32::consts::TAU + m).sin()
                    }
                    _ => {
                        // Triangle bass
                        if p < 0.5 { 4.0 * p - 1.0 } else { 3.0 - 4.0 * p }
                    }
                };
                let s = wave * v.volume * norm;
                ch_buf[ch][i] = s;
                let pan = if ch % 2 == 0 { 0.65 } else { 0.35 };
                sum_l += s * pan;
                sum_r += s * (1.0 - pan);
            }
            left[i] = sum_l.clamp(-1.0, 1.0);
            right[i] = sum_r.clamp(-1.0, 1.0);
            rendered += 1;
        }
        if rendered > 0 {
            for ch in 0..ch_count {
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
        let ticks = (seconds * f64::from(self.tick_hz)).round() as usize;
        let ticks_per_row = self.speed1.max(1);
        let total_rows = ticks / ticks_per_row;
        self.cur_order = (total_rows / self.pat_len.max(1)).min(self.orders_len);
        self.cur_row = total_rows % self.pat_len.max(1);
        self.cur_tick = 0;
        self.ended = self.cur_order >= self.orders_len;
        if !self.ended {
            self.trigger_row();
        }
        self.rendered_frames = (seconds * f64::from(self.sample_rate)).round() as u64;
        Ok(seconds)
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, ChipBackendError> {
        if index != 0 {
            return Err(ChipBackendError::InvalidSubsong(index));
        }
        self.seek(0.0)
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

    fn copy_voice_scopes(&self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let n = out.len().min(self.channels).min(MAX_CHIP_VOICES);
        for i in 0..n {
            out[i] = self.scopes[i];
        }
        n
    }

    fn telemetry(&self) -> ChipTelemetry {
        let mut voices = [ChipVoiceTelemetry::default(); MAX_CHIP_VOICES];
        let count = self.channels.min(MAX_CHIP_VOICES);
        for (ch, slot) in voices.iter_mut().take(count).enumerate() {
            let v = &self.voices[ch];
            slot.set_name(&format!("FUR Ch {:02}", ch + 1));
            slot.set_waveform(match ch % 4 {
                0 | 1 => "Pulse",
                2 => "FM 2-Op",
                _ => "Triangle",
            });
            slot.freq_hz = if v.active { v.freq_hz } else { 0.0 };
            slot.midi_note = if v.active {
                hz_to_midi_note(v.freq_hz)
            } else {
                0
            };
            slot.volume = (v.volume * 15.0).round() as u8;
            slot.gate = v.active;
            slot.muted = self.muted[ch];
            slot.variant = ChipVoiceVariant::Generic;
        }
        ChipTelemetry {
            chip_name: self.metadata.chip_name.clone(),
            clock_label: format!("{:.1} Hz", self.tick_hz),
            voice_count: count,
            voices,
            subsong: 0,
            subsong_count: 1,
            system: ChipSystemTelemetry::Generic,
            ..ChipTelemetry::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write as _;

    #[test]
    fn furnace_zlib_module_sequences_patn_notes_to_audible_pcm() {
        let mut raw = vec![0u8; 32];
        raw[0..16].copy_from_slice(FURNACE_MAGIC);
        raw[16..18].copy_from_slice(&219u16.to_le_bytes());
        raw[20..24].copy_from_slice(&32u32.to_le_bytes()); // INFO at 32

        // Minimal INFO block
        let mut info = vec![0u8; 300];
        info[0..4].copy_from_slice(b"INFO");
        info[4..8].copy_from_slice(&292u32.to_le_bytes());
        info[8 + 1] = 4; // speed1
        info[8 + 2] = 4; // speed2
        info[8 + 4..8 + 8].copy_from_slice(&60.0_f32.to_bits().to_le_bytes());
        info[8 + 8..8 + 10].copy_from_slice(&16u16.to_le_bytes()); // pat_len = 16
        info[8 + 10..8 + 12].copy_from_slice(&1u16.to_le_bytes()); // orders_len = 1
        info[8 + 20] = 1; // 1 system -> 4 ch
        raw.extend_from_slice(&info);

        // PATN block for ch 0, pat 0 with C-4 note on row 0
        let mut patn = Vec::new();
        patn.extend_from_slice(b"PATN");
        let mut body = Vec::new();
        body.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]); // subsong=0, ch=0, pat=0
        body.push(0); // empty pat name
        // Row 0: note=1 (C), oct=3 (C-4), inst=0, vol=100, eff=-1, val=-1
        body.extend_from_slice(&1i16.to_le_bytes());
        body.extend_from_slice(&3i16.to_le_bytes());
        body.extend_from_slice(&0i16.to_le_bytes());
        body.extend_from_slice(&100i16.to_le_bytes());
        body.extend_from_slice(&(-1i16).to_le_bytes());
        body.extend_from_slice(&(-1i16).to_le_bytes());
        patn.extend_from_slice(&(body.len() as u32).to_le_bytes());
        patn.extend_from_slice(&body);
        raw.extend_from_slice(&patn);

        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        assert!(enc.write_all(&raw).is_ok(), "zlib write");
        let Ok(compressed) = enc.finish() else {
            panic!("zlib finish");
        };

        let Ok(mut backend) = FurnaceChipBackend::from_bytes(&compressed, 48_000) else {
            panic!("valid fur");
        };
        let mut l = [0.0_f32; CHUNK_FRAMES];
        let mut r = [0.0_f32; CHUNK_FRAMES];
        let n = backend.render(&mut l, &mut r);
        assert!(n > 0);
        let peak = l[..n].iter().fold(0.0_f32, |a, &b| a.max(b.abs()));
        assert!(peak > 0.05, "expected audible Furnace PATN output, got {peak}");
    }
}
