use std::collections::VecDeque;

use ym2149_common::{
    ChannelStates, ChiptunePlayer, ChiptunePlayerBase, MetadataFields, PlaybackState, Ym2149Backend,
};
use ym2149_sndh_replayer::{SndhPlayer, SndhSnapshot, load_sndh};
use ym2149_ym_replayer::{YmPlayer, load_song_with_rate};

use modtrak_audio_core::chip::{
    ChipBackend, ChipBackendError, ChipMetadata, ChipSystemTelemetry, ChipTelemetry,
    ChipVoiceTelemetry, ChipVoiceVariant, MAX_CHIP_VOICES, hz_to_midi_note,
    validate_chip_sample_rate,
};
use modtrak_audio_core::tracker::CHANNEL_SCOPE_SAMPLES;
use modtrak_audio_core::{CHUNK_FRAMES, ChipBackendId};

use crate::push_scope_ring;

const YM_CHANNEL_NAMES: [&str; 3] = ["YM Ch A", "YM Ch B", "YM Ch C"];

fn update_ym_voice_scopes(
    regs: &[u8; 16],
    sample_rate: u32,
    muted: &[bool; 3],
    phases: &mut [f32; 3],
    scopes: &mut [[f32; CHANNEL_SCOPE_SAMPLES]; 3],
    lfsr: &mut u32,
) {
    let states = ChannelStates::from_registers(regs);
    let sr = sample_rate.max(1) as f32;
    let mut scratch = [0.0f32; CHUNK_FRAMES];

    for ch in 0..3 {
        if muted[ch] {
            scratch.fill(0.0);
            push_scope_ring(&mut scopes[ch], &scratch);
            continue;
        }
        let st = &states.channels[ch];
        let amp = if st.envelope_enabled {
            0.75
        } else {
            st.amplitude_normalized.clamp(0.0, 1.0)
        };
        let freq = st.frequency_hz.unwrap_or(0.0);
        let step = (freq / sr).clamp(0.0, 0.49);
        for slot in &mut scratch {
            let p = phases[ch];
            phases[ch] = (p + step).fract();
            let tone = if st.tone_enabled && freq > 10.0 {
                if p < 0.5 { 0.8 } else { -0.8 }
            } else {
                0.0
            };
            let noise = if st.noise_enabled {
                let bit = (*lfsr ^ (*lfsr >> 3)) & 1;
                *lfsr = (*lfsr >> 1) | (bit << 16);
                if (*lfsr & 1) != 0 { 0.4 } else { -0.4 }
            } else {
                0.0
            };
            *slot = ((tone + noise) * amp).clamp(-1.0, 1.0);
        }
        push_scope_ring(&mut scopes[ch], &scratch);
    }
}

fn build_ym_telemetry(
    chip_name: String,
    clock_label: String,
    regs: &[u8; 16],
    muted: &[bool; 3],
    subsong: usize,
    subsong_count: usize,
) -> ChipTelemetry {
    let states = ChannelStates::from_registers(regs);
    let mut voices = [ChipVoiceTelemetry::default(); MAX_CHIP_VOICES];
    for (idx, slot) in voices.iter_mut().take(3).enumerate() {
        let ch = &states.channels[idx];
        slot.set_name(YM_CHANNEL_NAMES[idx]);
        let wf = match (ch.tone_enabled, ch.noise_enabled, ch.envelope_enabled) {
            (true, true, _) => "Tone+Noise",
            (true, false, true) => "Tone+Env",
            (true, false, false) => "Square",
            (false, true, _) => "Noise",
            (false, false, true) => "Env",
            (false, false, false) => "---",
        };
        slot.set_waveform(wf);
        let freq_hz = ch.frequency_hz.unwrap_or(0.0);
        slot.freq_hz = freq_hz;
        slot.midi_note = if ch.tone_enabled && freq_hz > 10.0 {
            ch.midi_note.unwrap_or_else(|| hz_to_midi_note(freq_hz))
        } else {
            0
        };
        slot.muted = muted[idx];
        slot.volume = if slot.muted { 0 } else { ch.amplitude };
        slot.gate = !slot.muted
            && (ch.tone_enabled || ch.noise_enabled || ch.envelope_enabled)
            && ch.amplitude > 0;
        slot.variant = if ch.noise_enabled && !ch.tone_enabled {
            ChipVoiceVariant::Noise
        } else if ch.tone_enabled {
            ChipVoiceVariant::Pulse { sweep: false }
        } else {
            ChipVoiceVariant::Generic
        };
    }

    ChipTelemetry {
        chip_name,
        clock_label,
        filter_summary: format!(
            "Env {} Noise ${:02X}",
            states.envelope.shape_name, states.noise.period
        ),
        subsong,
        subsong_count,
        voice_count: 3,
        voices,
        fm_details: Vec::new(),
        system: ChipSystemTelemetry::Ym2149 {
            noise_period: states.noise.period,
        },
    }
}

pub struct YmChipBackend {
    player: YmPlayer,
    metadata: ChipMetadata,
    sample_rate: u32,
    muted: [bool; 3],
    phases: [f32; 3],
    scopes: [[f32; CHANNEL_SCOPE_SAMPLES]; 3],
    lfsr: u32,
    scratch: [f32; CHUNK_FRAMES],
}

impl YmChipBackend {
    pub fn from_bytes(bytes: &[u8], sample_rate: u32) -> Result<Self, ChipBackendError> {
        validate_chip_sample_rate(sample_rate)?;
        let (mut player, summary) = load_song_with_rate(bytes, sample_rate)
            .map_err(|e| ChipBackendError::Decode(e.to_string()))?;
        player.play();
        let meta = player.info();
        let duration = f64::from(player.duration_seconds());
        let metadata = ChipMetadata {
            title: meta.map(|m| m.song_name.clone()).unwrap_or_default(),
            author: meta.map(|m| m.author.clone()).unwrap_or_default(),
            title_jp: None,
            author_jp: None,
            copyright: meta.map(|m| m.comment.clone()).unwrap_or_default(),
            format: format!("{:?}", summary.format),
            chip_name: "YM2149 PSG".to_string(),
            subsongs: vec!["Main".to_string()],
            subsong_durations: vec![(duration > 0.0).then_some(duration)],
            default_subsong: 0,
            duration_seconds: (duration > 0.0).then_some(duration),
            voice_count: 3,
        };
        Ok(Self {
            player,
            metadata,
            sample_rate,
            muted: [false; 3],
            phases: [0.0; 3],
            scopes: [[0.0; CHANNEL_SCOPE_SAMPLES]; 3],
            lfsr: 0x1ffff,
            scratch: [0.0; CHUNK_FRAMES],
        })
    }
}

impl ChipBackend for YmChipBackend {
    fn backend_id(&self) -> ChipBackendId {
        ChipBackendId::Ym2149
    }

    fn metadata(&self) -> &ChipMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        if self.player.state() != PlaybackState::Playing {
            left.fill(0.0);
            right.fill(0.0);
            return 0;
        }
        self.player.generate_samples_into(&mut self.scratch);
        for i in 0..CHUNK_FRAMES {
            let s = self.scratch[i].clamp(-1.0, 1.0);
            left[i] = s;
            right[i] = s;
        }
        let regs = self.player.get_chip().dump_registers();
        update_ym_voice_scopes(
            &regs,
            self.sample_rate,
            &self.muted,
            &mut self.phases,
            &mut self.scopes,
            &mut self.lfsr,
        );
        CHUNK_FRAMES
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, ChipBackendError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(ChipBackendError::InvalidSeek);
        }
        let dur = f64::from(self.player.duration_seconds()).max(0.001);
        let norm = (seconds / dur).clamp(0.0, 1.0) as f32;
        if !self.player.seek(norm) {
            return Err(ChipBackendError::InvalidSeek);
        }
        Ok(self.position_seconds())
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, ChipBackendError> {
        if index != 0 {
            return Err(ChipBackendError::InvalidSubsong(index));
        }
        let _ = self.player.seek(0.0);
        self.player.play();
        Ok(0.0)
    }

    fn position_seconds(&self) -> f64 {
        f64::from(self.player.elapsed_seconds())
    }

    fn duration_seconds(&self) -> Option<f64> {
        self.metadata.duration_seconds
    }

    fn set_voice_mute(&mut self, voice: usize, muted: bool) {
        if voice < 3 {
            self.muted[voice] = muted;
            self.player.set_channel_mute(voice, muted);
        }
    }

    fn telemetry(&self) -> ChipTelemetry {
        let regs = self.player.get_chip().dump_registers();
        build_ym_telemetry(
            "YM2149 PSG".to_string(),
            "Atari ST 2 MHz".to_string(),
            &regs,
            &self.muted,
            0,
            1,
        )
    }

    fn copy_voice_scopes(&self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let count = out.len().min(3);
        for (dst, src) in out.iter_mut().take(count).zip(&self.scopes) {
            dst.copy_from_slice(src);
        }
        count
    }
}

const SNDH_KEYFRAME_INTERVAL_SECS: u32 = 15;
const MAX_SNDH_KEYFRAMES: usize = 8;

pub struct SndhChipBackend {
    player: SndhPlayer,
    metadata: ChipMetadata,
    sample_rate: u32,
    subsong: usize,
    subsong_count: usize,
    muted: [bool; 3],
    phases: [f32; 3],
    scopes: [[f32; CHANNEL_SCOPE_SAMPLES]; 3],
    lfsr: u32,
    scratch: [f32; CHUNK_FRAMES],
    keyframes: VecDeque<SndhSnapshot>,
    next_keyframe_frame: u32,
}

impl SndhChipBackend {
    pub fn from_bytes(bytes: &[u8], sample_rate: u32) -> Result<Self, ChipBackendError> {
        validate_chip_sample_rate(sample_rate)?;
        let mut player =
            load_sndh(bytes, sample_rate).map_err(|e| ChipBackendError::Decode(e.to_string()))?;
        let count = player.subsong_count().max(1);
        let default_1based = player.default_subsong().clamp(1, count);
        player
            .init_subsong(default_1based)
            .map_err(|e| ChipBackendError::Decode(e.to_string()))?;
        player.play();

        let meta = player.metadata().clone();
        let mut subsongs = Vec::with_capacity(count);
        let mut subsong_durations = Vec::with_capacity(count);
        for idx in 1..=count {
            let secs = player
                .get_subsong_info(idx)
                .filter(|s| s.player_tick_count > 0 && s.player_tick_rate > 0)
                .map(|s| f64::from(s.player_tick_count) / f64::from(s.player_tick_rate));
            let dur_label = secs
                .map(|sec| format!(" ({}s)", sec.round().max(1.0) as u64))
                .unwrap_or_default();
            subsongs.push(format!("Subsong {idx}{dur_label}"));
            subsong_durations.push(secs);
        }
        let duration = f64::from(player.duration_seconds());
        let chip_name = if player.uses_ste_features() {
            "Atari STE YM2149 + DMA".to_string()
        } else {
            "Atari ST YM2149 (SNDH)".to_string()
        };
        let metadata = ChipMetadata {
            title: meta.title().to_string(),
            author: meta.author().to_string(),
            title_jp: None,
            author_jp: None,
            copyright: meta.comments().to_string(),
            format: format!("SNDH ({} Hz)", player.player_rate()),
            chip_name,
            subsongs,
            subsong_durations,
            default_subsong: default_1based - 1,
            duration_seconds: (duration > 0.0).then_some(duration),
            voice_count: 3,
        };

        let keyframe_interval = SNDH_KEYFRAME_INTERVAL_SECS * player.player_rate().max(1);
        Ok(Self {
            player,
            metadata,
            sample_rate,
            subsong: default_1based - 1,
            subsong_count: count,
            muted: [false; 3],
            phases: [0.0; 3],
            scopes: [[0.0; CHANNEL_SCOPE_SAMPLES]; 3],
            lfsr: 0x1ffff,
            scratch: [0.0; CHUNK_FRAMES],
            keyframes: VecDeque::with_capacity(MAX_SNDH_KEYFRAMES),
            next_keyframe_frame: keyframe_interval,
        })
    }

    fn keyframe_interval_frames(&self) -> u32 {
        SNDH_KEYFRAME_INTERVAL_SECS * self.player.player_rate().max(1)
    }

    fn capture_keyframe(&mut self) {
        let Some(snap) = self.player.snapshot() else {
            return;
        };
        if self.keyframes.len() >= MAX_SNDH_KEYFRAMES {
            self.keyframes.pop_front();
        }
        let interval = self.keyframe_interval_frames();
        self.next_keyframe_frame = snap.frame().saturating_add(interval);
        self.keyframes.push_back(snap);
    }
}

impl ChipBackend for SndhChipBackend {
    fn backend_id(&self) -> ChipBackendId {
        ChipBackendId::Sndh
    }

    fn metadata(&self) -> &ChipMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        if self.player.state() != PlaybackState::Playing {
            left.fill(0.0);
            right.fill(0.0);
            return 0;
        }
        self.player.generate_samples_into(&mut self.scratch);
        for i in 0..CHUNK_FRAMES {
            let s = self.scratch[i].clamp(-1.0, 1.0);
            left[i] = s;
            right[i] = s;
        }
        let regs = self.player.ym2149().dump_registers();
        update_ym_voice_scopes(
            &regs,
            self.sample_rate,
            &self.muted,
            &mut self.phases,
            &mut self.scopes,
            &mut self.lfsr,
        );
        if self.player.current_frame() >= self.next_keyframe_frame {
            self.capture_keyframe();
        }
        CHUNK_FRAMES
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, ChipBackendError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(ChipBackendError::InvalidSeek);
        }
        let dur = f64::from(self.player.duration_seconds()).max(180.0);
        let rate = f64::from(self.player.player_rate().max(1));
        let target_frame = (seconds.min(dur) * rate).round() as u32;
        let current_frame = self.player.current_frame();

        if target_frame < current_frame {
            if let Some(kf) = self
                .keyframes
                .iter()
                .rfind(|kf| kf.frame() <= target_frame)
                .cloned()
            {
                self.player
                    .seek_to_frame_with_snapshot(&kf, target_frame)
                    .map_err(|e| ChipBackendError::Decode(e.to_string()))?;
                self.keyframes.retain(|entry| entry.frame() <= kf.frame());
                self.next_keyframe_frame =
                    kf.frame().saturating_add(self.keyframe_interval_frames());
            } else {
                let norm = (seconds / dur).clamp(0.0, 1.0) as f32;
                if !self.player.seek(norm) {
                    let _ = self.player.seek_to_frame(target_frame);
                }
                self.keyframes.clear();
                self.next_keyframe_frame = self.keyframe_interval_frames();
            }
        } else {
            let norm = (seconds / dur).clamp(0.0, 1.0) as f32;
            if !self.player.seek(norm) {
                let _ = self.player.seek_to_frame(target_frame);
            }
        }
        if self.player.current_frame() >= self.next_keyframe_frame {
            self.capture_keyframe();
        }
        Ok(self.position_seconds())
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, ChipBackendError> {
        if index >= self.subsong_count {
            return Err(ChipBackendError::InvalidSubsong(index));
        }
        self.player
            .init_subsong(index + 1)
            .map_err(|e| ChipBackendError::Decode(e.to_string()))?;
        for (ch, muted) in self.muted.iter().enumerate() {
            self.player.set_channel_mute(ch, *muted);
        }
        self.player.play();
        self.subsong = index;
        self.keyframes.clear();
        self.next_keyframe_frame = self.keyframe_interval_frames();
        let dur = f64::from(self.player.duration_seconds());
        self.metadata.duration_seconds = (dur > 0.0).then_some(dur);
        Ok(0.0)
    }

    fn position_seconds(&self) -> f64 {
        f64::from(self.player.elapsed_seconds())
    }

    fn duration_seconds(&self) -> Option<f64> {
        self.metadata.duration_seconds
    }

    fn set_voice_mute(&mut self, voice: usize, muted: bool) {
        if voice < 3 {
            self.muted[voice] = muted;
            self.player.set_channel_mute(voice, muted);
        }
    }

    fn telemetry(&self) -> ChipTelemetry {
        let regs = self.player.ym2149().dump_registers();
        build_ym_telemetry(
            self.metadata.chip_name.clone(),
            format!("M68K + YM2149 ({} Hz)", self.player.player_rate()),
            &regs,
            &self.muted,
            self.subsong,
            self.subsong_count,
        )
    }

    fn copy_voice_scopes(&self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let count = out.len().min(3);
        for (dst, src) in out.iter_mut().take(count).zip(&self.scopes) {
            dst.copy_from_slice(src);
        }
        count
    }
}
