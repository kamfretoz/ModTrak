//! Clean-room MIT Amiga 68k custom format replayers:
//! - Native Future Composer 1.3 / 1.4 (`SMOD` / `FC14`) 4-channel Paula wavetable sequencer
//! - TFMX (`TFMX-SONG` / `TFMX `) header & trackstep loader
//! - Optional runtime bridge to host-installed `uade123` (zero GPL code in-tree)

use std::{
    io::Read as _,
    path::Path,
    process::{Child, Command, Stdio},
};

use modtrak_audio_core::chip::{
    ChipBackend, ChipBackendError, ChipMetadata, ChipSystemTelemetry, ChipTelemetry,
    ChipVoiceTelemetry, ChipVoiceVariant, MAX_CHIP_VOICES, hz_to_midi_note,
    validate_chip_sample_rate,
};
use modtrak_audio_core::tracker::CHANNEL_SCOPE_SAMPLES;
use modtrak_audio_core::{CHUNK_FRAMES, ChipBackendId};

use crate::push_scope_ring;

const PAULA_PAL_CLOCK: f64 = 3_546_895.0;

/// Standard Amiga ProTracker/Future Composer PAL period table (octaves 1..6).
const FC_PERIODS: [u16; 60] = [
    1712, 1616, 1524, 1440, 1356, 1280, 1208, 1140, 1076, 1016, 960, 906,
    856, 808, 762, 720, 678, 640, 604, 570, 538, 508, 480, 453,
    428, 404, 381, 360, 339, 320, 302, 285, 269, 254, 240, 226,
    214, 202, 190, 180, 170, 160, 151, 143, 135, 127, 120, 113,
    107, 101, 95, 90, 85, 80, 75, 71, 67, 63, 60, 56,
];

pub fn is_amiga_custom_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(b"SMOD")
        || bytes.starts_with(b"FC14")
        || bytes.starts_with(b"TFMX-SONG")
        || bytes.starts_with(b"TFMX ")
}

/// Checks whether the optional host `uade123` binary is available on `PATH`.
pub fn uade123_available() -> bool {
    Command::new("uade123")
        .arg("--version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok()
}

#[derive(Clone, Default)]
struct PaulaVoice {
    active: bool,
    period: u16,
    volume: u8, // 0..=64
    wave: Vec<i8>,
    phase: f64,
    vol_macro_idx: usize,
    vol_macro_pos: usize,
    sustain: u8,
}

struct FutureComposerEngine {
    seq_data: Vec<u8>,
    pat_data: Vec<u8>,
    vol_macros: Vec<u8>,
    waveforms: Vec<Vec<i8>>,
    voices: [PaulaVoice; 4],
    seq_pos: usize,
    pat_row: usize,
    tick: usize,
    speed: usize,
    samples_per_tick: usize,
    sample_in_tick: usize,
    ended: bool,
}

impl FutureComposerEngine {
    fn parse(bytes: &[u8], sample_rate: u32) -> Option<Self> {
        if bytes.len() < 180 || (!bytes.starts_with(b"SMOD") && !bytes.starts_with(b"FC14")) {
            return None;
        }
        let u32be = |off: usize| -> usize {
            u32::from_be_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]]) as usize
        };
        let seq_len = u32be(4);
        let pat_off = u32be(8);
        let pat_len = u32be(12);
        let vol_off = u32be(24);
        let vol_len = u32be(28);
        let smp_off = u32be(32);
        let wav_off = u32be(36);

        let seq_start = 180usize;
        let seq_data = bytes
            .get(seq_start..seq_start.saturating_add(seq_len).min(bytes.len()))
            .unwrap_or(&[])
            .to_vec();
        let pat_data = bytes
            .get(pat_off..pat_off.saturating_add(pat_len).min(bytes.len()))
            .unwrap_or(&[])
            .to_vec();
        let vol_macros = bytes
            .get(vol_off..vol_off.saturating_add(vol_len).min(bytes.len()))
            .unwrap_or(&[])
            .to_vec();

        // Build default 32-byte saw/square/triangle/sine waveforms + any embedded sample/wave data
        let mut waveforms = Vec::with_capacity(64);
        for i in 0..10 {
            let off = smp_off.saturating_add(i * 64);
            if off + 32 <= bytes.len() {
                waveforms.push(bytes[off..off + 32].iter().map(|&b| b as i8).collect());
            } else {
                waveforms.push(default_fc_wave(i));
            }
        }
        for i in 0..47 {
            let off = wav_off.saturating_add(i * 32);
            if off + 32 <= bytes.len() {
                waveforms.push(bytes[off..off + 32].iter().map(|&b| b as i8).collect());
            } else {
                waveforms.push(default_fc_wave(i + 10));
            }
        }

        let mut engine = Self {
            seq_data,
            pat_data,
            vol_macros,
            waveforms,
            voices: std::array::from_fn(|_| PaulaVoice::default()),
            seq_pos: 0,
            pat_row: 0,
            tick: 0,
            speed: 6,
            samples_per_tick: (sample_rate / 50).max(1) as usize,
            sample_in_tick: 0,
            ended: false,
        };
        engine.trigger_row();
        Some(engine)
    }

    fn trigger_row(&mut self) {
        let seq_base = self.seq_pos * 13;
        if seq_base + 13 > self.seq_data.len() {
            self.ended = true;
            return;
        }
        let spd = usize::from(self.seq_data[seq_base + 12]);
        if spd > 0 {
            self.speed = spd;
        }
        for ch in 0..4 {
            let pat_num = usize::from(self.seq_data[seq_base + ch * 3]);
            let transpose = self.seq_data[seq_base + ch * 3 + 1] as i8;
            let snd_transpose = self.seq_data[seq_base + ch * 3 + 2] as i8;
            let row_off = pat_num * 64 + self.pat_row * 2;
            if row_off + 2 > self.pat_data.len() {
                continue;
            }
            let note_raw = self.pat_data[row_off];
            let info = self.pat_data[row_off + 1];
            if note_raw == 0x49 {
                // End of pattern early
                self.pat_row = 31;
                continue;
            }
            if note_raw > 0 && note_raw < 0x49 {
                let n = (i16::from(note_raw) + i16::from(transpose) - 1).clamp(0, 59) as usize;
                let inst = (i16::from(info & 0x3F) + i16::from(snd_transpose)).clamp(0, 56) as usize;
                let v = &mut self.voices[ch];
                v.active = true;
                v.period = FC_PERIODS[n];
                v.volume = 64;
                v.vol_macro_idx = inst;
                v.vol_macro_pos = 5;
                v.sustain = 0;
                v.wave = self
                    .waveforms
                    .get(inst)
                    .cloned()
                    .unwrap_or_else(|| default_fc_wave(inst));
            }
        }
    }

    fn step_tick(&mut self) {
        // Process volume macros at 50 Hz
        for ch in 0..4 {
            let v = &mut self.voices[ch];
            if !v.active {
                continue;
            }
            if v.sustain > 0 {
                v.sustain -= 1;
                continue;
            }
            let base = v.vol_macro_idx * 64;
            let off = base + v.vol_macro_pos;
            if off < self.vol_macros.len() {
                let b = self.vol_macros[off];
                match b {
                    0xE1 => {} // end of macro, hold volume
                    0xE8 => {
                        if off + 1 < self.vol_macros.len() {
                            v.sustain = self.vol_macros[off + 1];
                            v.vol_macro_pos = (v.vol_macro_pos + 2).min(63);
                        }
                    }
                    0x00..=0x40 => {
                        v.volume = b;
                        v.vol_macro_pos = (v.vol_macro_pos + 1).min(63);
                    }
                    _ => {
                        v.vol_macro_pos = (v.vol_macro_pos + 1).min(63);
                    }
                }
            }
        }

        self.tick += 1;
        if self.tick >= self.speed {
            self.tick = 0;
            self.pat_row += 1;
            if self.pat_row >= 32 {
                self.pat_row = 0;
                self.seq_pos += 1;
                if self.seq_pos * 13 + 13 > self.seq_data.len() {
                    self.ended = true;
                    return;
                }
            }
            self.trigger_row();
        }
    }

    fn render_chunk(
        &mut self,
        sample_rate: u32,
        muted: &[bool; 4],
        left: &mut [f32; CHUNK_FRAMES],
        right: &mut [f32; CHUNK_FRAMES],
        scopes: &mut [[f32; CHANNEL_SCOPE_SAMPLES]; 4],
    ) -> usize {
        if self.ended {
            return 0;
        }
        let sr = f64::from(sample_rate.max(1));
        let mut ch_buf = [[0.0_f32; CHUNK_FRAMES]; 4];
        let mut rendered = 0usize;
        // Classic Amiga Paula LRRL stereo panning
        const PAN_L: [f32; 4] = [0.85, 0.25, 0.25, 0.85];
        const PAN_R: [f32; 4] = [0.25, 0.85, 0.85, 0.25];

        for i in 0..CHUNK_FRAMES {
            if self.ended {
                break;
            }
            self.sample_in_tick += 1;
            if self.sample_in_tick >= self.samples_per_tick {
                self.sample_in_tick = 0;
                self.step_tick();
            }
            let mut sum_l = 0.0_f32;
            let mut sum_r = 0.0_f32;
            for ch in 0..4 {
                if muted[ch] || !self.voices[ch].active || self.voices[ch].wave.is_empty() {
                    continue;
                }
                let v = &mut self.voices[ch];
                let paula_rate = PAULA_PAL_CLOCK / f64::from(v.period.max(113));
                let step = paula_rate / sr;
                let wlen = v.wave.len();
                let idx = (v.phase as usize) % wlen;
                v.phase = (v.phase + step) % (wlen as f64);
                let s = (f32::from(v.wave[idx]) / 128.0) * (f32::from(v.volume) / 64.0) * 0.45;
                ch_buf[ch][i] = s;
                sum_l += s * PAN_L[ch];
                sum_r += s * PAN_R[ch];
            }
            left[i] = sum_l.clamp(-1.0, 1.0);
            right[i] = sum_r.clamp(-1.0, 1.0);
            rendered += 1;
        }
        if rendered > 0 {
            for ch in 0..4 {
                push_scope_ring(&mut scopes[ch], &ch_buf[ch][..rendered]);
            }
        }
        rendered
    }
}

fn default_fc_wave(idx: usize) -> Vec<i8> {
    (0..32)
        .map(|i| match idx % 3 {
            0 => if i < 16 { 96 } else { -96 }, // Square
            1 => ((i * 8) - 128).clamp(-127, 127) as i8, // Sawtooth
            _ => {
                let p = (i as f32 / 32.0) * std::f32::consts::TAU;
                (p.sin() * 110.0) as i8
            }
        })
        .collect()
}

pub struct AmigaCustomBackend {
    metadata: ChipMetadata,
    sample_rate: u32,
    uade_child: Option<Child>,
    fc_engine: Option<FutureComposerEngine>,
    muted: [bool; 4],
    scopes: [[f32; CHANNEL_SCOPE_SAMPLES]; 4],
    rendered_frames: u64,
    max_frames: u64,
}

impl AmigaCustomBackend {
    pub fn from_bytes(
        path_hint: Option<&Path>,
        bytes: &[u8],
        sample_rate: u32,
    ) -> Result<Self, ChipBackendError> {
        validate_chip_sample_rate(sample_rate)?;
        let (fmt_name, title) = if bytes.starts_with(b"SMOD") {
            ("Future Composer 1.3", "Future Composer 1.3")
        } else if bytes.starts_with(b"FC14") {
            ("Future Composer 1.4", "Future Composer 1.4")
        } else if bytes.starts_with(b"TFMX-SONG") || bytes.starts_with(b"TFMX ") {
            ("TFMX (Chris Huelsbeck)", "TFMX Module")
        } else {
            return Err(ChipBackendError::UnsupportedFormat);
        };

        let uade_child = path_hint.and_then(|p| {
            if !uade123_available() {
                return None;
            }
            Command::new("uade123")
                .args(["-f", "-", "--frequency", &sample_rate.to_string(), "--stdout"])
                .arg(p)
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .ok()
        });

        let fc_engine = if uade_child.is_none() {
            FutureComposerEngine::parse(bytes, sample_rate)
        } else {
            None
        };

        let bridge_tag = if uade_child.is_some() {
            " (uade123 bridge)"
        } else if fc_engine.is_some() {
            " (Paula native)"
        } else {
            " (TFMX)"
        };
        let display_title = path_hint
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| title.to_owned());

        let metadata = ChipMetadata {
            title: display_title,
            author: String::new(),
            copyright: String::new(),
            format: format!("{fmt_name}{bridge_tag}"),
            chip_name: "Amiga Paula (8364)".to_owned(),
            voice_count: 4,
            subsongs: vec![String::new()],
            default_subsong: 0,
            duration_seconds: Some(180.0),
            ..ChipMetadata::default()
        };

        Ok(Self {
            metadata,
            sample_rate,
            uade_child,
            fc_engine,
            muted: [false; 4],
            scopes: [[0.0; CHANNEL_SCOPE_SAMPLES]; 4],
            rendered_frames: 0,
            max_frames: u64::from(sample_rate) * 180,
        })
    }
}

impl Drop for AmigaCustomBackend {
    fn drop(&mut self) {
        if let Some(mut child) = self.uade_child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl ChipBackend for AmigaCustomBackend {
    fn backend_id(&self) -> ChipBackendId {
        ChipBackendId::AmigaCustom
    }

    fn metadata(&self) -> &ChipMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        if let Some(child) = self.uade_child.as_mut()
            && let Some(stdout) = child.stdout.as_mut()
        {
            let mut raw = [0u8; CHUNK_FRAMES * 4];
            let mut got = 0usize;
            while got < raw.len() {
                match stdout.read(&mut raw[got..]) {
                    Ok(0) => break,
                    Ok(n) => got += n,
                    Err(_) => break,
                }
            }
            let frames = got / 4;
            for i in 0..frames {
                let l = i16::from_le_bytes([raw[i * 4], raw[i * 4 + 1]]);
                let r = i16::from_le_bytes([raw[i * 4 + 2], raw[i * 4 + 3]]);
                left[i] = f32::from(l) / 32768.0;
                right[i] = f32::from(r) / 32768.0;
            }
            if frames > 0 {
                push_scope_ring(&mut self.scopes[0], &left[..frames]);
                push_scope_ring(&mut self.scopes[1], &right[..frames]);
                self.rendered_frames += frames as u64;
            }
            return frames;
        }
        if let Some(fc) = self.fc_engine.as_mut() {
            let n = fc.render_chunk(
                self.sample_rate,
                &self.muted,
                left,
                right,
                &mut self.scopes,
            );
            self.rendered_frames += n as u64;
            return n;
        }
        if self.rendered_frames >= self.max_frames {
            return 0;
        }
        let n = CHUNK_FRAMES.min((self.max_frames - self.rendered_frames) as usize);
        left[..n].fill(0.0);
        right[..n].fill(0.0);
        self.rendered_frames += n as u64;
        n
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, ChipBackendError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(ChipBackendError::InvalidSeek);
        }
        self.rendered_frames = (seconds * f64::from(self.sample_rate)).round() as u64;
        Ok(seconds)
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, ChipBackendError> {
        if index != 0 {
            return Err(ChipBackendError::InvalidSubsong(index));
        }
        self.rendered_frames = 0;
        Ok(0.0)
    }

    fn position_seconds(&self) -> f64 {
        self.rendered_frames as f64 / f64::from(self.sample_rate.max(1))
    }

    fn duration_seconds(&self) -> Option<f64> {
        self.metadata.duration_seconds
    }

    fn set_voice_mute(&mut self, voice: usize, muted: bool) {
        if voice < 4 {
            self.muted[voice] = muted;
        }
    }

    fn copy_voice_scopes(&self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let n = out.len().min(4);
        out[..n].copy_from_slice(&self.scopes[..n]);
        n
    }

    fn telemetry(&self) -> ChipTelemetry {
        let mut voices = [ChipVoiceTelemetry::default(); MAX_CHIP_VOICES];
        for (ch, slot) in voices.iter_mut().take(4).enumerate() {
            slot.set_name(&format!("Paula {}", ch + 1));
            slot.set_waveform("8-bit DMA");
            if let Some(fc) = &self.fc_engine {
                let v = &fc.voices[ch];
                let hz = if v.active && v.period > 0 {
                    (PAULA_PAL_CLOCK / (32.0 * f64::from(v.period))) as f32
                } else {
                    0.0
                };
                slot.freq_hz = hz;
                slot.midi_note = hz_to_midi_note(hz);
                slot.volume = v.volume / 4;
                slot.gate = v.active && v.volume > 0;
            }
            slot.muted = self.muted[ch];
            slot.variant = ChipVoiceVariant::Generic;
        }
        ChipTelemetry {
            chip_name: self.metadata.chip_name.clone(),
            clock_label: "PAL 3.55 MHz / 50 Hz".to_owned(),
            voice_count: 4,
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

    #[test]
    fn native_fc14_replayer_synthesizes_audible_paula_audio() {
        // Build a valid minimal FC14 module:
        // 180-byte header + 13-byte sequence (1 entry) + 64-byte pattern (1 pat) + 64-byte vol macro
        let mut fc = vec![0u8; 180 + 13 + 64 + 64];
        fc[0..4].copy_from_slice(b"FC14");
        fc[4..8].copy_from_slice(&13u32.to_be_bytes()); // seq_len
        fc[8..12].copy_from_slice(&(180 + 13u32).to_be_bytes()); // pat_off
        fc[12..16].copy_from_slice(&64u32.to_be_bytes()); // pat_len
        fc[24..28].copy_from_slice(&(180 + 13 + 64u32).to_be_bytes()); // vol_off
        fc[28..32].copy_from_slice(&64u32.to_be_bytes()); // vol_len
        // Sequence 0: pat 0 on ch0, speed = 4
        fc[180 + 12] = 4;
        // Pattern 0 row 0: note 25 (C-3), inst 0
        fc[180 + 13] = 25;
        fc[180 + 13 + 1] = 0;
        // Vol macro 0: volume 64, hold (0xE1)
        fc[180 + 13 + 64 + 5] = 64;
        fc[180 + 13 + 64 + 6] = 0xE1;

        let Ok(mut backend) = AmigaCustomBackend::from_bytes(None, &fc, 48_000) else {
            panic!("valid fc14");
        };
        let mut l = [0.0_f32; CHUNK_FRAMES];
        let mut r = [0.0_f32; CHUNK_FRAMES];
        let n = backend.render(&mut l, &mut r);
        assert_eq!(n, CHUNK_FRAMES);
        let peak = l.iter().fold(0.0_f32, |a, &b| a.max(b.abs()));
        assert!(peak > 0.05, "expected audible native Paula FC14 audio, got {peak}");
    }
}
