use modtrak_audio_core::chip::{
    ChipBackend, ChipBackendError, ChipMetadata, ChipSystemTelemetry, ChipTelemetry,
    ChipVoiceTelemetry, ChipVoiceVariant, MAX_CHIP_VOICES, NesExpansion, hz_to_midi_note,
    validate_chip_sample_rate,
};
use modtrak_audio_core::tracker::CHANNEL_SCOPE_SAMPLES;
use modtrak_audio_core::{CHUNK_FRAMES, ChipBackendId};
use oxideav_nsf::header::NsfRegion;
use oxideav_nsf::{NsfHeader, NsfPlayer, parse_nsf};

use crate::push_scope_ring;

pub fn is_nsf_bytes(bytes: &[u8]) -> bool {
    (bytes.len() >= 5 && &bytes[0..5] == b"NESM\x1A")
        || (bytes.len() >= 4 && &bytes[0..4] == b"NSFE")
}

fn map_expansion(exp: oxideav_nsf::ExpansionChips) -> Option<NesExpansion> {
    if exp.vrc6() {
        Some(NesExpansion::Vrc6)
    } else if exp.vrc7() {
        Some(NesExpansion::Vrc7)
    } else if exp.fds() {
        Some(NesExpansion::Fds)
    } else if exp.mmc5() {
        Some(NesExpansion::Mmc5)
    } else if exp.n163() {
        Some(NesExpansion::Namco163)
    } else if exp.s5b() {
        Some(NesExpansion::Sunsoft5B)
    } else {
        None
    }
}

pub struct NesChipBackend {
    player: Box<NsfPlayer>,
    header: NsfHeader,
    metadata: ChipMetadata,
    sample_rate: u32,
    subsong: usize,
    expansion: Option<NesExpansion>,
    mute_mask: u8,
    voice_scopes: Box<[[f32; CHANNEL_SCOPE_SAMPLES]; 8]>,
    rendered_frames: u64,
}

impl NesChipBackend {
    fn discrete_voice_count(expansion: Option<NesExpansion>) -> usize {
        match expansion {
            Some(NesExpansion::Vrc6 | NesExpansion::Sunsoft5B) => 8,
            Some(_) => 6,
            None => 5,
        }
    }

    pub fn from_bytes(bytes: &[u8], sample_rate: u32) -> Result<Self, ChipBackendError> {
        validate_chip_sample_rate(sample_rate)?;
        if !is_nsf_bytes(bytes) {
            return Err(ChipBackendError::InvalidFile);
        }
        let header = parse_nsf(bytes).map_err(|_| ChipBackendError::InvalidFile)?;
        let mut player = Box::new(NsfPlayer::new(header.clone(), sample_rate));
        let default_subsong = usize::from(header.starting_song.saturating_sub(1))
            .min(usize::from(header.total_songs.max(1)).saturating_sub(1));
        player.start_song((default_subsong + 1) as u8);

        let song_count = usize::from(header.total_songs.max(1));
        let mut subsongs = Vec::with_capacity(song_count);
        let mut subsong_durations = Vec::with_capacity(song_count);
        for idx in 0..song_count {
            let label = header
                .track_labels
                .get(idx)
                .filter(|s| !s.trim().is_empty())
                .cloned()
                .unwrap_or_else(|| format!("Track {}", idx + 1));
            subsongs.push(label);
            let dur = player
                .track_duration_ms((idx + 1) as u8)
                .filter(|&ms| ms > 0)
                .map(|ms| ms as f64 / 1000.0);
            subsong_durations.push(dur);
        }
        let default_dur = subsong_durations
            .get(default_subsong)
            .copied()
            .flatten()
            .or(Some(120.0));

        let expansion = map_expansion(header.expansion);
        let voice_count = Self::discrete_voice_count(expansion);
        let chip_name = if let Some(exp) = expansion {
            format!("NES 2A03 + {}", exp.label())
        } else {
            "NES 2A03 APU".to_owned()
        };
        let format = if header.is_nsfe {
            "NSFe".to_owned()
        } else if header.version >= 2 {
            "NSF2".to_owned()
        } else {
            "NSF".to_owned()
        };

        let metadata = ChipMetadata {
            title: header.song_name.clone(),
            author: header.artist.clone(),
            title_jp: None,
            author_jp: None,
            copyright: header.copyright.clone(),
            format,
            chip_name,
            subsongs,
            subsong_durations,
            default_subsong,
            duration_seconds: default_dur,
            voice_count,
        };

        Ok(Self {
            player,
            header,
            metadata,
            sample_rate,
            subsong: default_subsong,
            expansion,
            mute_mask: 0,
            voice_scopes: Box::new([[0.0; CHANNEL_SCOPE_SAMPLES]; 8]),
            rendered_frames: 0,
        })
    }

    fn reset_subsong(&mut self, index: usize) {
        self.subsong = index;
        *self.player = NsfPlayer::new(self.header.clone(), self.sample_rate);
        self.player.start_song((index + 1) as u8);
        self.player.bus.apu.mute_mask = self.mute_mask;
        self.rendered_frames = 0;
        for s in self.voice_scopes.iter_mut() {
            s.fill(0.0);
        }
        if let Some(dur) = self
            .metadata
            .subsong_durations
            .get(index)
            .copied()
            .flatten()
            .or(Some(120.0))
        {
            self.metadata.duration_seconds = Some(dur);
        }
    }
}

impl ChipBackend for NesChipBackend {
    fn backend_id(&self) -> ChipBackendId {
        ChipBackendId::Nsf
    }

    fn metadata(&self) -> &ChipMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        let want = CHUNK_FRAMES;
        let mut temp_scopes = [[0.0f32; CHUNK_FRAMES]; 8];
        let mut rendered = 0usize;
        let max_frames = self
            .metadata
            .duration_seconds
            .map(|d| (d * f64::from(self.sample_rate)).round() as u64);

        for i in 0..want {
            if max_frames.is_some_and(|cap| self.rendered_frames + rendered as u64 >= cap) {
                break;
            }
            let Some((pcm, ch_out)) = self.player.step_sample_f32_with_scopes() else {
                break;
            };
            left[i] = pcm;
            right[i] = pcm;
            for ch in 0..5 {
                temp_scopes[ch][i] = ch_out[ch];
            }
            if let Some(exp_ch) = self.player.bus.apu.expansion_channel_outputs() {
                temp_scopes[5][i] = exp_ch[0];
                temp_scopes[6][i] = exp_ch[1];
                temp_scopes[7][i] = exp_ch[2];
            } else {
                temp_scopes[5][i] = ch_out[5];
            }
            rendered += 1;
        }
        if rendered < CHUNK_FRAMES {
            left[rendered..].fill(0.0);
            right[rendered..].fill(0.0);
        }
        for (ch, dst) in self.voice_scopes.iter_mut().enumerate() {
            push_scope_ring(dst, &temp_scopes[ch][..rendered]);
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
        self.reset_subsong(self.subsong);
        for _ in 0..target_frames {
            if self.player.step_sample_f32_with_scopes().is_none() {
                break;
            }
        }
        self.rendered_frames = target_frames;
        Ok(self.position_seconds())
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, ChipBackendError> {
        if index >= self.metadata.subsongs.len() {
            return Err(ChipBackendError::InvalidSubsong(index));
        }
        self.reset_subsong(index);
        Ok(0.0)
    }

    fn position_seconds(&self) -> f64 {
        self.rendered_frames as f64 / f64::from(self.sample_rate.max(1))
    }

    fn duration_seconds(&self) -> Option<f64> {
        self.metadata.duration_seconds
    }

    fn set_voice_mute(&mut self, voice: usize, muted: bool) {
        if voice < 8 {
            if muted {
                self.mute_mask |= 1_u8 << voice;
            } else {
                self.mute_mask &= !(1_u8 << voice);
            }
            self.player.bus.apu.mute_mask = self.mute_mask;
        }
    }

    fn telemetry(&self) -> ChipTelemetry {
        let mut voices = [ChipVoiceTelemetry::default(); MAX_CHIP_VOICES];
        let info = self.player.bus.apu.channel_telemetry();
        let scopes = self.player.bus.apu.channel_outputs();

        const NAMES: [&str; 5] = ["2A03 SQ1", "2A03 SQ2", "2A03 TRI", "2A03 NSE", "2A03 DMC"];
        for idx in 0..5usize {
            let slot = &mut voices[idx];
            let ch = info[idx];
            slot.set_name(NAMES[idx]);
            slot.muted = (self.mute_mask & (1_u8 << idx)) != 0;
            slot.freq_hz = ch.freq_hz;
            slot.midi_note = if matches!(idx, 0..=2) {
                hz_to_midi_note(ch.freq_hz)
            } else {
                0
            };
            slot.volume = if slot.muted { 0 } else { ch.volume.min(15) };
            slot.gate = !slot.muted && ch.active && slot.volume > 0;
            match idx {
                0 | 1 => {
                    let duty_label = match ch.duty & 0x03 {
                        0 => "12.5%",
                        1 => "25%",
                        2 => "50%",
                        _ => "75%",
                    };
                    slot.set_waveform(duty_label);
                    slot.variant = ChipVoiceVariant::Pulse { sweep: ch.sweep };
                }
                2 => {
                    slot.set_waveform("Triangle");
                    slot.variant = ChipVoiceVariant::Triangle;
                }
                3 => {
                    slot.set_waveform(if ch.mode_flag { "Short" } else { "Long" });
                    slot.variant = ChipVoiceVariant::Noise;
                }
                _ => {
                    slot.set_waveform(if ch.mode_flag { "DMC Loop" } else { "7b DPCM" });
                    slot.variant = ChipVoiceVariant::Dpcm;
                }
            }
        }

        let voice_count = Self::discrete_voice_count(self.expansion);
        let cpu_hz = self.player.bus.apu.cpu_hz() as f32;
        if let Some(exp) = self.expansion {
            match exp {
                NesExpansion::Vrc6 => {
                    let vrc6 = &self.player.bus.apu.expansion.vrc6;
                    for p_idx in 0..2usize {
                        let p = &vrc6.pulse[p_idx];
                        let slot = &mut voices[5 + p_idx];
                        slot.set_name(if p_idx == 0 { "VRC6 P1" } else { "VRC6 P2" });
                        slot.muted = (self.mute_mask & (1_u8 << (5 + p_idx))) != 0;
                        let duty_pct = ((usize::from(p.duty) + 1) * 100) / 16;
                        slot.set_waveform(if p.mode_digital {
                            "PCM"
                        } else {
                            match duty_pct {
                                0..=12 => "6-12%",
                                13..=25 => "18-25%",
                                26..=37 => "31-37%",
                                _ => "44-50%",
                            }
                        });
                        slot.freq_hz = if p.timer_period > 0 {
                            cpu_hz / (16.0 * (f32::from(p.timer_period) + 1.0))
                        } else {
                            0.0
                        };
                        slot.midi_note = hz_to_midi_note(slot.freq_hz);
                        slot.volume = if slot.muted || !p.enabled {
                            0
                        } else {
                            p.volume.min(15)
                        };
                        slot.gate = !slot.muted && p.enabled && slot.volume > 0;
                        slot.variant = ChipVoiceVariant::Pulse { sweep: false };
                    }
                    let saw = &vrc6.saw;
                    let slot = &mut voices[7];
                    slot.set_name("VRC6 SAW");
                    slot.set_waveform("Saw");
                    slot.muted = (self.mute_mask & (1_u8 << 7)) != 0;
                    slot.freq_hz = if saw.timer_period > 0 {
                        cpu_hz / (14.0 * (f32::from(saw.timer_period) + 1.0))
                    } else {
                        0.0
                    };
                    slot.midi_note = hz_to_midi_note(slot.freq_hz);
                    slot.volume = if slot.muted || !saw.enabled {
                        0
                    } else {
                        (saw.rate >> 2).min(15)
                    };
                    slot.gate = !slot.muted && saw.enabled && saw.rate > 0;
                    slot.variant = ChipVoiceVariant::Triangle;
                }
                NesExpansion::Sunsoft5B => {
                    let s5b = &self.player.bus.apu.expansion.s5b;
                    let r7 = s5b.regs[7];
                    const S5B_NAMES: [&str; 3] = ["5B A", "5B B", "5B C"];
                    for i in 0..3usize {
                        let slot = &mut voices[5 + i];
                        let ch = &s5b.channels[i];
                        let tone_on = (r7 & (1 << i)) == 0;
                        let noise_on = (r7 & (1 << (i + 3))) == 0;
                        let vol_reg = s5b.regs[8 + i];
                        let env_on = (vol_reg & 0x10) != 0;
                        slot.set_name(S5B_NAMES[i]);
                        slot.set_waveform(match (tone_on, noise_on, env_on) {
                            (_, _, true) => "Env",
                            (true, true, false) => "T+N",
                            (true, false, false) => "Sq",
                            (false, true, false) => "Nse",
                            (false, false, false) => "DC",
                        });
                        slot.muted = (self.mute_mask & (1_u8 << (5 + i))) != 0;
                        slot.freq_hz = if ch.timer_period > 0 {
                            cpu_hz / (32.0 * f32::from(ch.timer_period))
                        } else {
                            0.0
                        };
                        slot.midi_note = if tone_on {
                            hz_to_midi_note(slot.freq_hz)
                        } else {
                            0
                        };
                        slot.volume = if slot.muted {
                            0
                        } else if env_on {
                            12
                        } else {
                            (vol_reg & 0x0F).min(15)
                        };
                        slot.gate = !slot.muted && slot.volume > 0 && (tone_on || noise_on);
                        slot.variant = if noise_on && !tone_on {
                            ChipVoiceVariant::Noise
                        } else {
                            ChipVoiceVariant::Pulse { sweep: false }
                        };
                    }
                }
                _ => {
                    let slot = &mut voices[5];
                    slot.set_name(exp.label());
                    slot.set_waveform("ExpAudio");
                    slot.muted = (self.mute_mask & (1_u8 << 5)) != 0;
                    let amp = scopes[5].abs();
                    slot.volume = if slot.muted {
                        0
                    } else {
                        ((amp * 24.0).round() as u8).clamp(u8::from(amp > 0.002), 15)
                    };
                    slot.gate = !slot.muted && amp > 0.002;
                    slot.variant = ChipVoiceVariant::Generic;
                }
            }
        }

        let clock_label = match self.header.region {
            NsfRegion::Pal => "2A07 PAL 1.66 MHz",
            NsfRegion::Dendy => "Dendy 1.77 MHz",
            _ => "2A03 NTSC 1.79 MHz",
        };
        let filter_summary = match self.expansion {
            Some(exp) => format!(
                "{} | +{} | HP90/440 LP14k",
                self.metadata.format,
                exp.label()
            ),
            None => format!("{} | HP90/440 LP14k", self.metadata.format),
        };

        ChipTelemetry {
            chip_name: self.metadata.chip_name.clone(),
            clock_label: clock_label.to_owned(),
            filter_summary,
            subsong: self.subsong,
            subsong_count: self.metadata.subsongs.len(),
            voice_count,
            voices,
            fm_details: Vec::new(),
            system: ChipSystemTelemetry::Nes {
                expansion: self.expansion,
                discrete_voices: voice_count as u8,
            },
        }
    }

    fn copy_voice_scopes(&self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let count = out
            .len()
            .min(Self::discrete_voice_count(self.expansion))
            .min(self.voice_scopes.len());
        for (dst, src) in out.iter_mut().take(count).zip(self.voice_scopes.iter()) {
            dst.copy_from_slice(src);
        }
        count
    }
}
