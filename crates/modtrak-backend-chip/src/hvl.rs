use modtrak_audio_core::chip::{
    ChipBackend, ChipBackendError, ChipMetadata, ChipSystemTelemetry, ChipTelemetry,
    ChipVoiceTelemetry, ChipVoiceVariant, MAX_CHIP_VOICES, hz_to_midi_note,
    validate_chip_sample_rate,
};
use modtrak_audio_core::tracker::CHANNEL_SCOPE_SAMPLES;
use modtrak_audio_core::{CHUNK_FRAMES, ChipBackendId};

use crate::push_scope_ring;

const MAX_HVL_CHANNELS: usize = 16;

#[derive(Debug, Clone, Copy, Default)]
struct HvlStep {
    note: u8,
    instrument: u8,
    fx: u8,
    fx_param: u8,
    fxb: u8,
    fxb_param: u8,
}

#[derive(Debug, Clone, Copy, Default)]
struct HvlPListEntry {
    note: u8,
    fixed: bool,
    waveform: u8,
    #[allow(dead_code)]
    fx: [u8; 2],
    #[allow(dead_code)]
    fx_param: [u8; 2],
}

#[derive(Debug, Clone, Default)]
struct HvlInstrument {
    volume: u8,
    #[allow(dead_code)]
    square_lower: u8,
    #[allow(dead_code)]
    square_upper: u8,
    square_speed: u8,
    vibrato_delay: u8,
    vibrato_depth: u8,
    vibrato_speed: u8,
    a_frames: u8,
    a_vol: u8,
    d_frames: u8,
    d_vol: u8,
    s_frames: u8,
    r_frames: u8,
    r_vol: u8,
    plist_speed: u8,
    plist: Vec<HvlPListEntry>,
}

#[derive(Debug, Clone)]
struct HvlVoice {
    note: u8,
    period_hz: f32,
    phase: f32,
    waveform: u8,
    square_pos: f32,
    square_dir: f32,
    square_wait: u8,
    vol: f32,
    env_vol: f32,
    env_stage: u8, // 0=idle, 1=attack, 2=decay, 3=sustain, 4=release
    env_counter: u16,
    inst_idx: usize,
    plist_pos: usize,
    plist_wait: u8,
    vib_wait: u8,
    vib_phase: f32,
    pan: f32, // 0.0 left .. 1.0 right
    muted: bool,
    lfsr: u32,
}

impl Default for HvlVoice {
    fn default() -> Self {
        Self {
            note: 0,
            period_hz: 0.0,
            phase: 0.0,
            waveform: 2,
            square_pos: 0.5,
            square_dir: 1.0,
            square_wait: 0,
            vol: 0.0,
            env_vol: 0.0,
            env_stage: 0,
            env_counter: 0,
            inst_idx: 0,
            plist_pos: 0,
            plist_wait: 0,
            vib_wait: 0,
            vib_phase: 0.0,
            pan: 0.5,
            muted: false,
            lfsr: 0xACE1,
        }
    }
}

fn read_u16_be(bytes: &[u8], off: usize) -> Option<u16> {
    bytes
        .get(off..off + 2)
        .map(|b| u16::from_be_bytes([b[0], b[1]]))
}

fn note_to_hz(note: u8) -> f32 {
    if note == 0 {
        return 0.0;
    }
    let midi = f32::from(note.clamp(1, 60)) + 23.0;
    440.0 * 2.0_f32.powf((midi - 69.0) / 12.0)
}

pub struct HvlChipBackend {
    is_hvl: bool,
    title: String,
    channels: usize,
    track_len: usize,
    speed_mult: usize,
    restart_pos: usize,
    subsongs: Vec<usize>,
    positions: Vec<Vec<(u8, i8)>>,
    tracks: Vec<Vec<HvlStep>>,
    instruments: Vec<HvlInstrument>,
    voices: Vec<HvlVoice>,
    scopes: Vec<[f32; CHANNEL_SCOPE_SAMPLES]>,
    sample_rate: u32,
    metadata: ChipMetadata,
    current_subsong: usize,
    pos_idx: usize,
    row_idx: usize,
    tempo: usize,
    tick_in_row: usize,
    samples_per_tick: usize,
    sample_in_tick: usize,
    rendered_samples: u64,
    total_duration_secs: f64,
}

impl HvlChipBackend {
    pub fn from_bytes(bytes: &[u8], sample_rate: u32) -> Result<Self, ChipBackendError> {
        validate_chip_sample_rate(sample_rate)?;
        if bytes.len() < 14 {
            return Err(ChipBackendError::InvalidFile);
        }
        let is_hvl = match &bytes[0..4] {
            b"THX\0" | b"THX\x01" => false,
            b"HVL\0" | b"HVL\x01" => true,
            _ => return Err(ChipBackendError::InvalidFile),
        };
        let title_off = usize::from(read_u16_be(bytes, 4).ok_or(ChipBackendError::InvalidFile)?);
        let pos_len =
            usize::from(read_u16_be(bytes, 6).ok_or(ChipBackendError::InvalidFile)? & 0x0FFF);
        let speed_mult = usize::from(((bytes[6] >> 5) & 0x03) + 1);
        let no_track0 = (bytes[6] & 0x80) != 0;
        let channels = if is_hvl {
            usize::from((bytes[8] >> 2) + 4).min(MAX_HVL_CHANNELS)
        } else {
            4
        };
        let restart_pos =
            usize::from(read_u16_be(bytes, 8).ok_or(ChipBackendError::InvalidFile)? & 0x03FF);
        let track_len = usize::from(bytes[10]).clamp(1, 64);
        let track_count = usize::from(bytes[11]);
        let inst_count = usize::from(bytes[12]).min(63);
        let subsong_count = usize::from(bytes[13]);

        let mut p = 14usize;
        let mut subsongs = vec![0usize];
        for _ in 0..subsong_count {
            let start = usize::from(read_u16_be(bytes, p).unwrap_or(0));
            subsongs.push(start.min(pos_len.saturating_sub(1)));
            p += 2;
        }

        let mut positions = Vec::with_capacity(pos_len.max(1));
        for _ in 0..pos_len {
            let mut row = Vec::with_capacity(channels);
            for _ in 0..channels {
                let trk = *bytes.get(p).unwrap_or(&0);
                let tr = *bytes.get(p + 1).unwrap_or(&0) as i8;
                p += 2;
                row.push((trk, tr));
            }
            positions.push(row);
        }
        if positions.is_empty() {
            return Err(ChipBackendError::InvalidFile);
        }

        let mut tracks = Vec::with_capacity(track_count + 1);
        for t in 0..=track_count {
            let mut steps = vec![HvlStep::default(); track_len];
            if t == 0 && no_track0 {
                tracks.push(steps);
                continue;
            }
            for step in &mut steps {
                if is_hvl {
                    let Some(&b0) = bytes.get(p) else { break };
                    p += 1;
                    if b0 == 0x3F {
                        continue;
                    }
                    let b1 = *bytes.get(p).unwrap_or(&0);
                    let b2 = *bytes.get(p + 1).unwrap_or(&0);
                    let b3 = *bytes.get(p + 2).unwrap_or(&0);
                    let b4 = *bytes.get(p + 3).unwrap_or(&0);
                    p += 4;
                    *step = HvlStep {
                        note: b0 & 0x3F,
                        instrument: b1,
                        fx: b2 >> 4,
                        fx_param: b3,
                        fxb: b2 & 0x0F,
                        fxb_param: b4,
                    };
                } else {
                    let Some(&b0) = bytes.get(p) else { break };
                    let b1 = *bytes.get(p + 1).unwrap_or(&0);
                    let b2 = *bytes.get(p + 2).unwrap_or(&0);
                    p += 3;
                    *step = HvlStep {
                        note: (b0 >> 2) & 0x3F,
                        instrument: ((b0 & 0x03) << 4) | (b1 >> 4),
                        fx: b1 & 0x0F,
                        fx_param: b2,
                        fxb: 0,
                        fxb_param: 0,
                    };
                }
            }
            tracks.push(steps);
        }

        let mut instruments = vec![HvlInstrument::default()];
        for _ in 0..inst_count {
            if p + 22 > bytes.len() {
                break;
            }
            let volume = bytes[p].min(64);
            let a_frames = bytes[p + 2];
            let a_vol = bytes[p + 3].min(64);
            let d_frames = bytes[p + 4];
            let d_vol = bytes[p + 5].min(64);
            let s_frames = bytes[p + 6];
            let r_frames = bytes[p + 7];
            let r_vol = bytes[p + 8].min(64);
            let vib_delay = bytes[p + 12];
            let vib_depth = bytes[p + 13] & 0x0F;
            let vib_speed = bytes[p + 14];
            let square_lower = bytes[p + 15];
            let square_upper = bytes[p + 16];
            let square_speed = bytes[p + 17];
            let plist_speed = bytes[p + 20].max(1);
            let plist_len = usize::from(bytes[p + 21]);
            p += 22;

            let mut plist = Vec::with_capacity(plist_len);
            for _ in 0..plist_len {
                if p + 4 > bytes.len() {
                    break;
                }
                let e0 = bytes[p];
                let e1 = bytes[p + 1];
                let e2 = bytes[p + 2];
                let e3 = bytes[p + 3];
                p += 4;
                let fx0 = (e1 >> 5) & 0x07;
                let fx1 = (e1 >> 2) & 0x07;
                let wf = ((e1 & 0x03) << 1) | (e0 >> 7);
                let fixed = (e0 & 0x40) != 0;
                let note = e0 & 0x3F;
                plist.push(HvlPListEntry {
                    note,
                    fixed,
                    waveform: wf,
                    fx: [fx0, fx1],
                    fx_param: [e2, e3],
                });
            }

            instruments.push(HvlInstrument {
                volume,
                square_lower,
                square_upper,
                square_speed,
                vibrato_delay: vib_delay,
                vibrato_depth: vib_depth,
                vibrato_speed: vib_speed,
                a_frames,
                a_vol,
                d_frames,
                d_vol,
                s_frames,
                r_frames,
                r_vol,
                plist_speed,
                plist,
            });
        }

        let title = if title_off < bytes.len() {
            let slice = &bytes[title_off..];
            let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
            String::from_utf8_lossy(&slice[..end]).trim().to_owned()
        } else {
            String::new()
        };

        let mut voices = Vec::with_capacity(channels);
        for ch in 0..channels {
            let pan = match ch % 4 {
                0 | 3 => 0.25,
                _ => 0.75,
            };
            voices.push(HvlVoice {
                pan,
                ..HvlVoice::default()
            });
        }

        let tempo = 6usize;
        let tick_hz = 50 * speed_mult;
        let samples_per_tick = (sample_rate as usize / tick_hz.max(1)).max(1);
        let total_ticks = positions.len() * track_len * tempo;
        let total_duration_secs = (total_ticks as f64 / tick_hz as f64).max(5.0);
        let subsong_meta: Vec<String> = (0..subsongs.len())
            .map(|i| {
                if i == 0 {
                    "Main".to_owned()
                } else {
                    format!("Subsong {}", i + 1)
                }
            })
            .collect();

        let metadata = ChipMetadata {
            title: title.clone(),
            author: String::new(),
            title_jp: None,
            author_jp: None,
            copyright: String::new(),
            format: if is_hvl {
                "HivelyTracker (HVL)".to_owned()
            } else {
                "Abyss' Highest eXperience (AHX)".to_owned()
            },
            chip_name: format!("Amiga Paula Synth ({}ch)", channels),
            subsongs: subsong_meta,
            subsong_durations: Vec::new(),
            default_subsong: 0,
            duration_seconds: Some(total_duration_secs),
            voice_count: channels,
        };

        Ok(Self {
            is_hvl,
            title,
            channels,
            track_len,
            speed_mult,
            restart_pos: restart_pos.min(positions.len().saturating_sub(1)),
            subsongs,
            positions,
            tracks,
            instruments,
            voices,
            scopes: vec![[0.0; CHANNEL_SCOPE_SAMPLES]; channels],
            sample_rate,
            metadata,
            current_subsong: 0,
            pos_idx: 0,
            row_idx: 0,
            tempo,
            tick_in_row: 0,
            samples_per_tick,
            sample_in_tick: 0,
            rendered_samples: 0,
            total_duration_secs,
        })
    }

    fn trigger_row(&mut self) {
        let Some(pos_row) = self.positions.get(self.pos_idx) else {
            return;
        };
        let mut pat_break: Option<usize> = None;
        let mut pos_jump: Option<usize> = None;

        for ch in 0..self.channels {
            let (trk_idx, transpose) = pos_row.get(ch).copied().unwrap_or((0, 0));
            let step = self
                .tracks
                .get(usize::from(trk_idx))
                .and_then(|t| t.get(self.row_idx))
                .copied()
                .unwrap_or_default();

            let voice = &mut self.voices[ch];
            if step.instrument > 0 && usize::from(step.instrument) < self.instruments.len() {
                voice.inst_idx = usize::from(step.instrument);
                let inst = &self.instruments[voice.inst_idx];
                voice.vol = f32::from(inst.volume) / 64.0;
                voice.plist_pos = 0;
                voice.plist_wait = 0;
                voice.vib_wait = inst.vibrato_delay;
                voice.env_stage = 1;
                voice.env_counter = 0;
                voice.env_vol = if inst.a_frames == 0 {
                    f32::from(inst.a_vol) / 64.0
                } else {
                    0.0
                };
            }
            if step.note > 0 {
                let transposed = (i16::from(step.note) + i16::from(transpose)).clamp(1, 60) as u8;
                voice.note = transposed;
                voice.period_hz = note_to_hz(transposed);
                if voice.env_stage == 0 {
                    voice.env_stage = 1;
                    voice.env_counter = 0;
                }
            }

            for (fx, param) in [(step.fx, step.fx_param), (step.fxb, step.fxb_param)] {
                match fx {
                    0x0B => pos_jump = Some(usize::from(param)),
                    0x0C => voice.vol = f32::from(param.min(64)) / 64.0,
                    0x0D => pat_break = Some(usize::from(param)),
                    0x0F if param > 0 => self.tempo = usize::from(param.min(31)),
                    _ => {}
                }
            }
        }

        if let Some(target_pos) = pos_jump {
            self.pos_idx = target_pos.min(self.positions.len().saturating_sub(1));
            self.row_idx = 0;
        } else if let Some(target_row) = pat_break {
            self.pos_idx += 1;
            if self.pos_idx >= self.positions.len() {
                self.pos_idx = self.restart_pos;
            }
            self.row_idx = target_row.min(self.track_len.saturating_sub(1));
        }
    }

    fn tick(&mut self) {
        if self.tick_in_row == 0 {
            self.trigger_row();
        }
        for voice in &mut self.voices {
            let inst = self.instruments.get(voice.inst_idx);
            if let Some(inst) = inst {
                // Envelope step
                match voice.env_stage {
                    1 => {
                        let target = f32::from(inst.a_vol) / 64.0;
                        if inst.a_frames == 0 || voice.env_counter >= u16::from(inst.a_frames) {
                            voice.env_vol = target;
                            voice.env_stage = 2;
                            voice.env_counter = 0;
                        } else {
                            voice.env_counter += 1;
                            voice.env_vol =
                                target * (f32::from(voice.env_counter) / f32::from(inst.a_frames));
                        }
                    }
                    2 => {
                        let start = f32::from(inst.a_vol) / 64.0;
                        let target = f32::from(inst.d_vol) / 64.0;
                        if inst.d_frames == 0 || voice.env_counter >= u16::from(inst.d_frames) {
                            voice.env_vol = target;
                            voice.env_stage = 3;
                            voice.env_counter = 0;
                        } else {
                            voice.env_counter += 1;
                            let t = f32::from(voice.env_counter) / f32::from(inst.d_frames);
                            voice.env_vol = start + (target - start) * t;
                        }
                    }
                    3 => {
                        if inst.s_frames == 0 || voice.env_counter >= u16::from(inst.s_frames) {
                            voice.env_stage = 4;
                            voice.env_counter = 0;
                        } else {
                            voice.env_counter += 1;
                            if voice.env_counter >= u16::from(inst.s_frames) {
                                voice.env_stage = 4;
                                voice.env_counter = 0;
                            }
                        }
                    }
                    4 => {
                        let start = f32::from(inst.d_vol) / 64.0;
                        let target = f32::from(inst.r_vol) / 64.0;
                        if inst.r_frames == 0 || voice.env_counter >= u16::from(inst.r_frames) {
                            voice.env_vol = target;
                        } else {
                            voice.env_counter += 1;
                            let t = f32::from(voice.env_counter) / f32::from(inst.r_frames);
                            voice.env_vol = start + (target - start) * t;
                        }
                    }
                    _ => {}
                }

                // PList step
                if !inst.plist.is_empty() {
                    if voice.plist_wait == 0 {
                        let entry = inst.plist[voice.plist_pos % inst.plist.len()];
                        if entry.waveform > 0 {
                            voice.waveform = entry.waveform;
                        }
                        if entry.note > 0 {
                            let n = if entry.fixed {
                                entry.note
                            } else {
                                (voice.note.saturating_add(entry.note)).min(60)
                            };
                            voice.period_hz = note_to_hz(n);
                        }
                        voice.plist_pos = (voice.plist_pos + 1) % inst.plist.len();
                        voice.plist_wait = inst.plist_speed.saturating_sub(1);
                    } else {
                        voice.plist_wait -= 1;
                    }
                }

                // Square PWM sweep
                if inst.square_speed > 0 {
                    if voice.square_wait == 0 {
                        voice.square_pos =
                            (voice.square_pos + voice.square_dir * 0.03).clamp(0.1, 0.9);
                        if voice.square_pos <= 0.1 || voice.square_pos >= 0.9 {
                            voice.square_dir = -voice.square_dir;
                        }
                        voice.square_wait = inst.square_speed.saturating_sub(1);
                    } else {
                        voice.square_wait -= 1;
                    }
                }
                if inst.vibrato_depth > 0 {
                    if voice.vib_wait > 0 {
                        voice.vib_wait -= 1;
                    } else {
                        voice.vib_phase =
                            (voice.vib_phase + f32::from(inst.vibrato_speed) * 0.02).fract();
                    }
                }
            }
        }

        self.tick_in_row += 1;
        if self.tick_in_row >= self.tempo {
            self.tick_in_row = 0;
            self.row_idx += 1;
            if self.row_idx >= self.track_len {
                self.row_idx = 0;
                self.pos_idx += 1;
                if self.pos_idx >= self.positions.len() {
                    self.pos_idx = self.restart_pos;
                }
            }
        }
    }
}

impl ChipBackend for HvlChipBackend {
    fn backend_id(&self) -> ChipBackendId {
        ChipBackendId::HivelyTracker
    }

    fn metadata(&self) -> &ChipMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        let n = CHUNK_FRAMES;
        let sr = self.sample_rate.max(1) as f32;
        let norm = 1.0 / (self.channels.max(1) as f32).sqrt();
        let mut voice_scratch = vec![[0.0f32; CHUNK_FRAMES]; self.channels];

        let mut offset = 0usize;
        while offset < n {
            let chunk = (n - offset).min(CHUNK_FRAMES);
            for i in 0..chunk {
                if self.sample_in_tick == 0 {
                    self.tick();
                }
                let mut mix_l = 0.0f32;
                let mut mix_r = 0.0f32;
                for (ch, voice) in self.voices.iter_mut().enumerate() {
                    let s = if voice.muted || voice.period_hz < 15.0 {
                        0.0
                    } else {
                        let step = (voice.period_hz / sr).clamp(0.0, 0.49);
                        let p = voice.phase;
                        voice.phase = (p + step).fract();
                        let osc = match voice.waveform {
                            1 => 1.0 - 4.0 * (p - 0.5).abs(), // Triangle
                            2 => 2.0 * p - 1.0,               // Sawtooth
                            3 => {
                                if p < voice.square_pos {
                                    0.85
                                } else {
                                    -0.85
                                }
                            } // Square PWM
                            _ => {
                                let bit = (voice.lfsr ^ (voice.lfsr >> 2) ^ (voice.lfsr >> 3)) & 1;
                                voice.lfsr = (voice.lfsr >> 1) | (bit << 15);
                                if (voice.lfsr & 1) != 0 { 0.7 } else { -0.7 }
                            }
                        };
                        osc * voice.vol * voice.env_vol
                    };
                    voice_scratch[ch][i] = s.clamp(-1.0, 1.0);
                    mix_l += s * (1.0 - voice.pan) * norm;
                    mix_r += s * voice.pan * norm;
                }
                left[offset + i] = mix_l.clamp(-1.0, 1.0);
                right[offset + i] = mix_r.clamp(-1.0, 1.0);
                self.sample_in_tick += 1;
                if self.sample_in_tick >= self.samples_per_tick {
                    self.sample_in_tick = 0;
                }
                self.rendered_samples = self.rendered_samples.saturating_add(1);
            }
            for (ch, scope) in self.scopes.iter_mut().enumerate() {
                push_scope_ring(scope, &voice_scratch[ch][..chunk]);
            }
            offset += chunk;
        }
        n
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, ChipBackendError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(ChipBackendError::InvalidSeek);
        }
        let start_pos = self
            .subsongs
            .get(self.current_subsong)
            .copied()
            .unwrap_or(0);
        self.pos_idx = start_pos;
        self.row_idx = 0;
        self.tick_in_row = 0;
        self.sample_in_tick = 0;
        self.tempo = 6;
        self.rendered_samples = 0;
        for v in &mut self.voices {
            let pan = v.pan;
            let muted = v.muted;
            *v = HvlVoice {
                pan,
                muted,
                ..HvlVoice::default()
            };
        }
        let target_ticks = (seconds * (50 * self.speed_mult) as f64).round() as usize;
        for _ in 0..target_ticks {
            self.tick();
        }
        self.rendered_samples = (seconds * f64::from(self.sample_rate)).round() as u64;
        Ok(self.position_seconds())
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, ChipBackendError> {
        if index >= self.subsongs.len() {
            return Err(ChipBackendError::InvalidSubsong(index));
        }
        self.current_subsong = index;
        self.seek(0.0)
    }

    fn position_seconds(&self) -> f64 {
        self.rendered_samples as f64 / f64::from(self.sample_rate.max(1))
    }

    fn duration_seconds(&self) -> Option<f64> {
        Some(self.total_duration_secs)
    }

    fn set_voice_mute(&mut self, voice: usize, muted: bool) {
        if let Some(v) = self.voices.get_mut(voice) {
            v.muted = muted;
        }
    }

    fn telemetry(&self) -> ChipTelemetry {
        let mut voices = [ChipVoiceTelemetry::default(); MAX_CHIP_VOICES];
        for (ch, (v, slot)) in self.voices.iter().zip(voices.iter_mut()).enumerate() {
            slot.set_name(&format!("HVL Ch {}", ch + 1));
            slot.freq_hz = v.period_hz;
            slot.midi_note = if v.period_hz > 15.0 {
                hz_to_midi_note(v.period_hz)
            } else {
                0
            };
            let amp = (v.vol * v.env_vol).clamp(0.0, 1.0);
            slot.volume = (amp * 15.0).round() as u8;
            slot.gate = amp > 0.01 && v.period_hz > 15.0 && !v.muted;
            slot.muted = v.muted;
            let (wf, variant) = match v.waveform {
                1 => ("Triangle", ChipVoiceVariant::Triangle),
                2 => ("Sawtooth", ChipVoiceVariant::Sawtooth),
                3 => ("Pulse", ChipVoiceVariant::Pulse { sweep: false }),
                _ => ("Noise", ChipVoiceVariant::Noise),
            };
            slot.set_waveform(wf);
            slot.variant = variant;
        }
        let fmt_label = if self.is_hvl { "HVL" } else { "AHX" };
        ChipTelemetry {
            chip_name: format!(
                "{} ({} | {})",
                self.metadata.chip_name, fmt_label, self.title
            ),
            clock_label: "3.55 MHz".to_owned(),
            filter_summary: format!("{}x {}ch", self.speed_mult, self.channels),
            voice_count: self.channels,
            subsong: self.current_subsong,
            subsong_count: self.subsongs.len(),
            voices,
            fm_details: Vec::new(),
            system: ChipSystemTelemetry::Hvl {
                speed_mult: self.speed_mult as u8,
            },
        }
    }

    fn copy_voice_scopes(&self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let count = out.len().min(self.channels);
        out[..count].copy_from_slice(&self.scopes[..count]);
        count
    }
}
