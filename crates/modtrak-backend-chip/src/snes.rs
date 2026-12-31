use modtrak_audio_core::chip::{
    ChipBackend, ChipBackendError, ChipMetadata, ChipSystemTelemetry, ChipTelemetry,
    ChipVoiceTelemetry, ChipVoiceVariant, MAX_CHIP_VOICES, hz_to_midi_note,
    validate_chip_sample_rate,
};
use modtrak_audio_core::tracker::CHANNEL_SCOPE_SAMPLES;
use modtrak_audio_core::{CHUNK_FRAMES, ChipBackendId};
use snes_apu::apu::Apu;
use snes_apu::dsp::voice::VOICE_BUFFER_LEN;
use spc::spc::{Emulator, IPL_ROM_LEN, Id666Tag, RAM_LEN, REG_LEN, Spc};

use crate::push_scope_ring;

const SPC_NATIVE_RATE: u32 = 32_000;
const SPC_HEADER_MAGIC: &[u8; 33] = b"SNES-SPC700 Sound File Data v0.30";

struct SendApu(Box<Apu>);

// SAFETY: `snes_apu::Apu` owns its heap `Smp` and `Dsp` without thread-local or shared global state;
// it is accessed exclusively via `&mut self` on the audio worker thread.
unsafe impl Send for SendApu {}

fn parse_ascii_field(slice: &[u8]) -> String {
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).trim().to_owned()
}

fn parse_spc_slice(bytes: &[u8]) -> Result<(Box<Spc>, Option<f64>, f64), ChipBackendError> {
    if bytes.len() < 0x10200 || bytes.get(0..33) != Some(SPC_HEADER_MAGIC.as_slice()) {
        return Err(ChipBackendError::InvalidFile);
    }
    let has_id666 = bytes[0x23] == 0x1A;
    let version_minor = bytes[0x24];
    let pc = u16::from_le_bytes([bytes[0x25], bytes[0x26]]);
    let a = bytes[0x27];
    let x = bytes[0x28];
    let y = bytes[0x29];
    let psw = bytes[0x2A];
    let sp = bytes[0x2B];

    let mut id666 = None;
    let mut play_secs: Option<f64> = None;
    let mut fade_secs = 3.0_f64;

    if has_id666 {
        let song_title = parse_ascii_field(&bytes[0x2E..0x4E]);
        let game_title = parse_ascii_field(&bytes[0x4E..0x6E]);
        let dumper_name = parse_ascii_field(&bytes[0x6E..0x7E]);
        let comments = parse_ascii_field(&bytes[0x7E..0x9E]);
        let date_dumped = parse_ascii_field(&bytes[0x9E..0xA9]);

        let text_len = bytes[0xA9..0xAC]
            .iter()
            .all(|&b| b == 0 || b.is_ascii_digit());
        let (secs_val, fade_ms, artist_name) = if text_len {
            let s = parse_ascii_field(&bytes[0xA9..0xAC])
                .parse::<i32>()
                .unwrap_or(0);
            let f = parse_ascii_field(&bytes[0xAC..0xB1])
                .parse::<i32>()
                .unwrap_or(3000);
            let art = parse_ascii_field(&bytes[0xB1..0xD1]);
            (s, f, art)
        } else {
            let s = u32::from_le_bytes([bytes[0xA9], bytes[0xAA], bytes[0xAB], 0]) as i32;
            let f = u32::from_le_bytes([bytes[0xAC], bytes[0xAD], bytes[0xAE], bytes[0xAF]]) as i32;
            let art = parse_ascii_field(&bytes[0xB0..0xD0]);
            (s, f, art)
        };
        if secs_val > 0 {
            play_secs = Some(f64::from(secs_val));
        }
        if fade_ms >= 0 {
            fade_secs = (f64::from(fade_ms) / 1000.0).min(30.0);
        }

        id666 = Some(Id666Tag {
            song_title,
            game_title,
            dumper_name,
            comments,
            date_dumped,
            seconds_to_play_before_fading_out: secs_val,
            fade_out_length: fade_ms,
            artist_name,
            default_channel_disables: 0,
            dumping_emulator: Emulator::Unknown,
        });
    }

    // Parse optional trailing xid6 chunks (`"xid6"` at offset >= 0x10200).
    if bytes.get(0x10200..0x10204) == Some(b"xid6") && bytes.len() >= 0x10208 {
        let total_size = u32::from_le_bytes([
            bytes[0x10204],
            bytes[0x10205],
            bytes[0x10206],
            bytes[0x10207],
        ]);
        let end = 0x10208usize
            .saturating_add(usize::try_from(total_size).unwrap_or(0))
            .min(bytes.len());
        let mut cursor = 0x10208usize;
        let tag_ref = id666.get_or_insert(Id666Tag {
            song_title: String::new(),
            game_title: String::new(),
            dumper_name: String::new(),
            comments: String::new(),
            date_dumped: String::new(),
            seconds_to_play_before_fading_out: 0,
            fade_out_length: 3000,
            artist_name: String::new(),
            default_channel_disables: 0,
            dumping_emulator: Emulator::Unknown,
        });
        while cursor + 4 <= end {
            let chunk_id = bytes[cursor];
            let data_type = bytes[cursor + 1];
            let data_or_len = u16::from_le_bytes([bytes[cursor + 2], bytes[cursor + 3]]);
            cursor += 4;
            if data_type == 0 {
                continue;
            }
            let raw_len = usize::from(data_or_len);
            let padded_len = (raw_len + 3) & !3;
            let payload_end = cursor.saturating_add(raw_len).min(end);
            let payload = &bytes[cursor..payload_end];
            match chunk_id {
                0x01 => tag_ref.song_title = parse_ascii_field(payload),
                0x02 => tag_ref.game_title = parse_ascii_field(payload),
                0x03 => tag_ref.artist_name = parse_ascii_field(payload),
                0x04 => tag_ref.dumper_name = parse_ascii_field(payload),
                0x07 => tag_ref.comments = parse_ascii_field(payload),
                0x30..=0x32 if payload.len() >= 4 => {
                    let ticks =
                        u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                    let secs = f64::from(ticks) / 64_000.0;
                    if secs > 0.0 {
                        play_secs = Some(play_secs.unwrap_or(0.0) + secs);
                    }
                }
                0x33 if payload.len() >= 4 => {
                    let ticks =
                        u32::from_le_bytes([payload[0], payload[1], payload[2], payload[3]]);
                    fade_secs = (f64::from(ticks) / 64_000.0).min(30.0);
                }
                _ => {}
            }
            cursor = cursor.saturating_add(padded_len);
        }
    }

    let mut spc = Box::new(Spc {
        version_minor,
        pc,
        a,
        x,
        y,
        psw,
        sp,
        id666_tag: id666,
        ram: [0u8; RAM_LEN],
        regs: [0u8; REG_LEN],
        ipl_rom: [0u8; IPL_ROM_LEN],
    });
    spc.ram.copy_from_slice(&bytes[0x100..0x100 + RAM_LEN]);
    spc.regs.copy_from_slice(&bytes[0x10100..0x10100 + REG_LEN]);
    spc.ipl_rom
        .copy_from_slice(&bytes[0x101C0..0x101C0 + IPL_ROM_LEN]);

    Ok((spc, play_secs, fade_secs))
}

pub fn is_spc_bytes(bytes: &[u8]) -> bool {
    bytes.get(0..33) == Some(SPC_HEADER_MAGIC.as_slice())
}

pub struct SnesChipBackend {
    spc_data: Box<Spc>,
    apu: SendApu,
    metadata: ChipMetadata,
    sample_rate: u32,
    muted: [bool; 8],
    echo_mute: bool,
    live_pitch_hi: [u8; 8],
    live_echo_vol_left: u8,
    live_echo_vol_right: u8,
    live_echo_delay: u8,
    live_echo_feedback: i8,
    live_echo_on_mask: u8,
    live_fir_taps: [i8; 8],
    live_brr_sources: [u8; 8],
    live_brr_start_addrs: [u16; 8],
    live_brr_loop_addrs: [u16; 8],
    voice_scopes: Vec<[f32; CHANNEL_SCOPE_SAMPLES]>,
    prev_l: f32,
    prev_r: f32,
    curr_l: f32,
    curr_r: f32,
    prev_ch: [f32; 8],
    curr_ch: [f32; 8],
    phase: f64,
    primed: bool,
    rendered_frames: u64,
    play_end_frames: u64,
    total_frames: u64,
}

impl SnesChipBackend {
    pub fn from_bytes(bytes: &[u8], sample_rate: u32) -> Result<Self, ChipBackendError> {
        validate_chip_sample_rate(sample_rate)?;
        let (spc_data, play_secs, fade_secs) = parse_spc_slice(bytes)?;
        let mut apu = SendApu(Apu::new());
        apu.0.set_state(&spc_data);

        let tag = spc_data.id666_tag.as_ref();
        let title = tag
            .map(
                |t| match (t.song_title.is_empty(), t.game_title.is_empty()) {
                    (false, false) => format!("{} ({})", t.song_title, t.game_title),
                    (false, true) => t.song_title.clone(),
                    (true, false) => t.game_title.clone(),
                    (true, true) => String::new(),
                },
            )
            .unwrap_or_default();
        let author = tag.map(|t| t.artist_name.clone()).unwrap_or_default();
        let copyright = tag
            .map(|t| {
                [t.date_dumped.as_str(), t.comments.as_str()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" | ")
            })
            .unwrap_or_default();

        let body_secs = play_secs.unwrap_or(120.0).max(5.0);
        let dur = body_secs + fade_secs;
        let play_end_frames = (body_secs * f64::from(sample_rate)).round() as u64;
        let total_frames = (dur * f64::from(sample_rate)).round() as u64;

        let metadata = ChipMetadata {
            title,
            author,
            title_jp: None,
            author_jp: None,
            copyright,
            format: format!("SPC v0.{}", spc_data.version_minor),
            chip_name: "SNES S-SMP / S-DSP".to_owned(),
            subsongs: vec!["Main".to_owned()],
            subsong_durations: vec![Some(dur)],
            default_subsong: 0,
            duration_seconds: Some(dur),
            voice_count: 8,
        };

        let live_pitch_hi =
            std::array::from_fn(|i| spc_data.regs.get(i * 16 + 3).copied().unwrap_or(0));
        let live_echo_vol_left = spc_data.regs.get(0x2C).copied().unwrap_or(0);
        let live_echo_vol_right = spc_data.regs.get(0x3C).copied().unwrap_or(0);
        let live_echo_delay = spc_data.regs.get(0x7D).copied().unwrap_or(0) & 0x0F;
        let live_echo_feedback = spc_data.regs.get(0x0D).copied().unwrap_or(0) as i8;
        let live_echo_on_mask = spc_data.regs.get(0x4D).copied().unwrap_or(0);
        let live_fir_taps =
            std::array::from_fn(|t| spc_data.regs.get((t << 4) | 0x0F).copied().unwrap_or(0) as i8);
        let live_brr_sources =
            std::array::from_fn(|i| spc_data.regs.get(i * 16 + 4).copied().unwrap_or(0));
        let (live_brr_start_addrs, live_brr_loop_addrs) = if let Some(dsp) = apu.0.dsp.as_ref() {
            (
                std::array::from_fn(|i| {
                    dsp.read_source_dir_start_address(i32::from(live_brr_sources[i])) as u16
                }),
                std::array::from_fn(|i| {
                    dsp.read_source_dir_loop_address(i32::from(live_brr_sources[i])) as u16
                }),
            )
        } else {
            ([0; 8], [0; 8])
        };

        Ok(Self {
            spc_data,
            apu,
            metadata,
            sample_rate,
            muted: [false; 8],
            echo_mute: false,
            live_pitch_hi,
            live_echo_vol_left,
            live_echo_vol_right,
            live_echo_delay,
            live_echo_feedback,
            live_echo_on_mask,
            live_fir_taps,
            live_brr_sources,
            live_brr_start_addrs,
            live_brr_loop_addrs,
            voice_scopes: vec![[0.0; CHANNEL_SCOPE_SAMPLES]; 8],
            prev_l: 0.0,
            prev_r: 0.0,
            curr_l: 0.0,
            curr_r: 0.0,
            prev_ch: [0.0; 8],
            curr_ch: [0.0; 8],
            phase: 0.0,
            primed: false,
            rendered_frames: 0,
            play_end_frames,
            total_frames,
        })
    }

    fn apply_voice_mutes(&mut self) {
        if let Some(dsp) = self.apu.0.dsp.as_mut() {
            for (i, voice) in dsp.voices.iter_mut().take(8).enumerate() {
                voice.is_muted = self.muted[i];
            }
        }
    }

    fn step_native_frame(&mut self) -> (f32, f32, [f32; 8]) {
        let mut l = [0i16; 1];
        let mut r = [0i16; 1];
        self.apu.0.render(&mut l, &mut r, 1);
        let mut ch = [0.0f32; 8];
        if let Some(dsp) = self.apu.0.dsp.as_mut() {
            if self.echo_mute {
                dsp.set_register(0x2C, 0);
                dsp.set_register(0x3C, 0);
            }
            for (idx, hi) in self.live_pitch_hi.iter_mut().enumerate() {
                *hi = dsp.get_register((idx as u8) * 16 + 3);
            }
            self.live_echo_vol_left = dsp.get_register(0x2C);
            self.live_echo_vol_right = dsp.get_register(0x3C);
            self.live_echo_delay = dsp.get_register(0x7D) & 0x0F;
            self.live_echo_feedback = dsp.get_register(0x0D) as i8;
            self.live_echo_on_mask = dsp.get_register(0x4D);
            for (t, tap) in self.live_fir_taps.iter_mut().enumerate() {
                *tap = dsp.get_register(((t as u8) << 4) | 0x0F) as i8;
            }
            for i in 0..8usize {
                let srcn = dsp.get_register((i as u8) * 16 + 4);
                self.live_brr_sources[i] = srcn;
                self.live_brr_start_addrs[i] =
                    dsp.read_source_dir_start_address(i32::from(srcn)) as u16;
                self.live_brr_loop_addrs[i] =
                    dsp.read_source_dir_loop_address(i32::from(srcn)) as u16;
            }
            for (v_idx, voice) in dsp.voices.iter().take(8).enumerate() {
                if !self.muted[v_idx] {
                    let pos = usize::try_from(
                        (voice.output_buffer.pos + VOICE_BUFFER_LEN as i32 - 1)
                            % (VOICE_BUFFER_LEN as i32),
                    )
                    .unwrap_or(0);
                    let out = voice.output_buffer.buffer[pos];
                    let mono = (out.left_out + out.right_out) as f32 / 65_536.0;
                    ch[v_idx] = mono.clamp(-1.0, 1.0);
                }
            }
        }
        (f32::from(l[0]) / 32_768.0, f32::from(r[0]) / 32_768.0, ch)
    }

    fn reset_machine(&mut self) {
        self.apu.0.set_state(&self.spc_data);
        self.apply_voice_mutes();
        self.live_pitch_hi =
            std::array::from_fn(|i| self.spc_data.regs.get(i * 16 + 3).copied().unwrap_or(0));
        self.live_echo_vol_left = self.spc_data.regs.get(0x2C).copied().unwrap_or(0);
        self.live_echo_vol_right = self.spc_data.regs.get(0x3C).copied().unwrap_or(0);
        self.live_echo_delay = self.spc_data.regs.get(0x7D).copied().unwrap_or(0) & 0x0F;
        self.live_echo_feedback = self.spc_data.regs.get(0x0D).copied().unwrap_or(0) as i8;
        self.live_echo_on_mask = self.spc_data.regs.get(0x4D).copied().unwrap_or(0);
        self.live_fir_taps = std::array::from_fn(|t| {
            self.spc_data
                .regs
                .get((t << 4) | 0x0F)
                .copied()
                .unwrap_or(0) as i8
        });
        self.live_brr_sources =
            std::array::from_fn(|i| self.spc_data.regs.get(i * 16 + 4).copied().unwrap_or(0));
        if let Some(dsp) = self.apu.0.dsp.as_ref() {
            for i in 0..8 {
                let srcn = i32::from(self.live_brr_sources[i]);
                self.live_brr_start_addrs[i] = dsp.read_source_dir_start_address(srcn) as u16;
                self.live_brr_loop_addrs[i] = dsp.read_source_dir_loop_address(srcn) as u16;
            }
        }
        self.prev_l = 0.0;
        self.prev_r = 0.0;
        self.curr_l = 0.0;
        self.curr_r = 0.0;
        self.prev_ch = [0.0; 8];
        self.curr_ch = [0.0; 8];
        self.phase = 0.0;
        self.primed = false;
        self.rendered_frames = 0;
        for scope in &mut self.voice_scopes {
            scope.fill(0.0);
        }
    }
}

impl ChipBackend for SnesChipBackend {
    fn backend_id(&self) -> ChipBackendId {
        ChipBackendId::Spc
    }

    fn metadata(&self) -> &ChipMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        if self.rendered_frames >= self.total_frames {
            left.fill(0.0);
            right.fill(0.0);
            return 0;
        }
        let rem = self.total_frames.saturating_sub(self.rendered_frames);
        let want = CHUNK_FRAMES.min(usize::try_from(rem).unwrap_or(CHUNK_FRAMES));
        let step = f64::from(SPC_NATIVE_RATE) / f64::from(self.sample_rate.max(1));
        let mut scope_scratch = [[0.0f32; CHUNK_FRAMES]; 8];
        let fade_span = self
            .total_frames
            .saturating_sub(self.play_end_frames)
            .max(1);

        if !self.primed {
            let (l0, r0, ch0) = self.step_native_frame();
            let (l1, r1, ch1) = self.step_native_frame();
            self.prev_l = l0;
            self.prev_r = r0;
            self.curr_l = l1;
            self.curr_r = r1;
            self.prev_ch = ch0;
            self.curr_ch = ch1;
            self.phase = 0.0;
            self.primed = true;
        }

        for i in 0..want {
            let t = self.phase as f32;
            let frame_idx = self.rendered_frames.saturating_add(i as u64);
            let fade = if frame_idx >= self.play_end_frames {
                let rem_fade = self.total_frames.saturating_sub(frame_idx);
                (rem_fade as f32 / fade_span as f32).clamp(0.0, 1.0)
            } else {
                1.0
            };

            let sl = (self.prev_l + (self.curr_l - self.prev_l) * t) * fade;
            let sr = (self.prev_r + (self.curr_r - self.prev_r) * t) * fade;
            left[i] = sl.clamp(-1.0, 1.0);
            right[i] = sr.clamp(-1.0, 1.0);
            for (v, ch_scope) in scope_scratch.iter_mut().enumerate() {
                ch_scope[i] = (self.prev_ch[v] + (self.curr_ch[v] - self.prev_ch[v]) * t) * fade;
            }

            self.phase += step;
            while self.phase >= 1.0 {
                self.prev_l = self.curr_l;
                self.prev_r = self.curr_r;
                self.prev_ch = self.curr_ch;
                let (nl, nr, nch) = self.step_native_frame();
                self.curr_l = nl;
                self.curr_r = nr;
                self.curr_ch = nch;
                self.phase -= 1.0;
            }
        }

        if want < CHUNK_FRAMES {
            left[want..].fill(0.0);
            right[want..].fill(0.0);
        }
        for (dst, src) in self.voice_scopes.iter_mut().zip(&scope_scratch) {
            push_scope_ring(dst, &src[..want]);
        }
        self.rendered_frames = self.rendered_frames.saturating_add(want as u64);
        want
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, ChipBackendError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(ChipBackendError::InvalidSeek);
        }
        let clamped = self
            .duration_seconds()
            .map_or(seconds, |dur| seconds.min(dur.max(0.0)));
        let target_frames = (clamped * f64::from(self.sample_rate)).round() as u64;
        if target_frames < self.rendered_frames {
            self.reset_machine();
        }
        let remaining_out = target_frames.saturating_sub(self.rendered_frames);
        let native_samples = ((remaining_out as f64) * f64::from(SPC_NATIVE_RATE)
            / f64::from(self.sample_rate.max(1)))
        .round() as usize;
        let mut left_skip = vec![0i16; 256];
        let mut right_skip = vec![0i16; 256];
        let mut done = 0usize;
        while done < native_samples {
            let n = (native_samples - done).min(256);
            self.apu
                .0
                .render(&mut left_skip[..n], &mut right_skip[..n], n as i32);
            done += n;
        }
        self.rendered_frames = target_frames;
        self.primed = false;
        Ok(self.position_seconds())
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, ChipBackendError> {
        if index != 0 {
            return Err(ChipBackendError::InvalidSubsong(index));
        }
        self.reset_machine();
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
            self.muted[voice] = muted;
            self.apply_voice_mutes();
        }
    }

    fn telemetry(&self) -> ChipTelemetry {
        let mut voices = [ChipVoiceTelemetry::default(); MAX_CHIP_VOICES];
        let Some(dsp) = self.apu.0.dsp.as_ref() else {
            return ChipTelemetry::default();
        };

        let mut spread_sum = 0i32;
        let mut active_pan_count = 0i32;
        for (idx, slot) in voices.iter_mut().take(8).enumerate() {
            let v = &dsp.voices[idx];
            slot.set_name(&format!("BRR{} S{:02X}", idx + 1, v.source));
            slot.set_waveform(if v.noise_on {
                "Noise"
            } else if v.pitch_mod {
                "PMod"
            } else {
                "BRR"
            });
            let pitch_hi = self.live_pitch_hi[idx];
            let pitch = u16::from(v.pitch_low) | (u16::from(pitch_hi & 0x3F) << 8);
            // Reference 32kHz rate * normalized pitch; ~261.63Hz at 0x1000 assumes 64-sample base period.
            let freq_hz = f32::from(pitch) * (32_000.0 / 4096.0) / 16.0;
            slot.freq_hz = freq_hz;
            slot.midi_note = hz_to_midi_note(freq_hz);
            slot.muted = self.muted[idx];
            let vl_abs = i16::from(v.vol_left as i8).abs();
            let vr_abs = i16::from(v.vol_right as i8).abs();
            let left = ((vl_abs * 15) / 127).clamp(0, 15) as u8;
            let right = ((vr_abs * 15) / 127).clamp(0, 15) as u8;
            let peak = self.voice_scopes[idx]
                .iter()
                .fold(0.0_f32, |m, &s| m.max(s.abs()));
            slot.gate = (left > 0 || right > 0) && peak > 0.002;
            slot.volume = if slot.muted {
                0
            } else {
                ((peak * 28.0).round() as u8).clamp(u8::from(slot.gate), 15)
            };
            slot.variant = ChipVoiceVariant::Pcm { left, right };
            if slot.gate {
                spread_sum += (i32::from(vl_abs) - i32::from(vr_abs)).abs();
                active_pan_count += 1;
            }
        }

        let echo_enabled = self.live_echo_vol_left != 0 || self.live_echo_vol_right != 0;
        let stereo_spread = if active_pan_count > 0 {
            ((spread_sum * 100) / (active_pan_count * 127)).clamp(0, 100) as u8
        } else {
            0
        };

        ChipTelemetry {
            chip_name: self.metadata.chip_name.clone(),
            clock_label: "S-SMP 1.024 MHz | 32 kHz".to_owned(),
            filter_summary: format!("Gaussian BRR | Echo Delay {}", self.live_echo_delay),
            subsong: 0,
            subsong_count: 1,
            voice_count: 8,
            voices,
            fm_details: Vec::new(),
            system: ChipSystemTelemetry::Snes {
                echo_enabled,
                stereo_spread,
                echo_delay: self.live_echo_delay,
                echo_feedback: self.live_echo_feedback,
                echo_on_mask: self.live_echo_on_mask,
                fir_taps: self.live_fir_taps,
                brr_sources: self.live_brr_sources,
                brr_start_addrs: self.live_brr_start_addrs,
                brr_loop_addrs: self.live_brr_loop_addrs,
            },
        }
    }

    fn copy_voice_scopes(&self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let count = out.len().min(8);
        for (dst, src) in out.iter_mut().take(count).zip(&self.voice_scopes) {
            dst.copy_from_slice(src);
        }
        count
    }

    fn apply_chip_dsp(&mut self, config: &modtrak_audio_core::ChipDspConfig) {
        self.echo_mute = config.snes_echo_mute;
    }
}

type DecodedBrr = (Vec<f32>, Option<(usize, usize)>);

/// Decode a single SNES BRR sample starting at `start_addr` from 64 KiB SPC RAM.
/// Returns `(pcm_mono, loop_range)` where `loop_range` is `Some((loop_start, loop_end))`
/// when the sample terminates with the BRR loop flag set and `loop_addr` aligns to a
/// decoded block boundary.
fn decode_brr_sample(ram: &[u8], start_addr: usize, loop_addr: usize) -> Option<DecodedBrr> {
    const MAX_BRR_BLOCKS: usize = 4096;
    if ram.len() < RAM_LEN || start_addr + 9 > RAM_LEN {
        return None;
    }

    let mut pcm = Vec::new();
    let mut addr = start_addr;
    let mut old: i32 = 0;
    let mut older: i32 = 0;
    let mut loop_start: Option<usize> = None;
    let mut ended = false;
    let mut looped = false;

    for _ in 0..MAX_BRR_BLOCKS {
        if addr + 9 > RAM_LEN {
            break;
        }
        if addr == loop_addr && loop_start.is_none() {
            loop_start = Some(pcm.len());
        }
        let header = ram[addr];
        let shift = (header >> 4) & 0x0F;
        let filter = (header >> 2) & 0x03;
        let loop_flag = (header & 0x02) != 0;
        let end_flag = (header & 0x01) != 0;

        for byte_i in 0..8 {
            let b = ram[addr + 1 + byte_i];
            for hi in [true, false] {
                let raw_nibble = if hi { (b >> 4) & 0x0F } else { b & 0x0F };
                let nibble = if raw_nibble >= 8 {
                    i32::from(raw_nibble) - 16
                } else {
                    i32::from(raw_nibble)
                };
                let mut sample = if shift <= 12 {
                    (nibble << shift) >> 1
                } else if nibble < 0 {
                    -2048
                } else {
                    0
                };
                match filter {
                    1 => {
                        sample += old + ((-old) >> 4);
                    }
                    2 => {
                        sample += (old << 1) + ((-old - (old << 1)) >> 5) - older + (older >> 4);
                    }
                    3 => {
                        sample += (old << 1) + ((-(old + (old << 2) + (old << 3))) >> 6) - older
                            + ((older + (older << 1)) >> 4);
                    }
                    _ => {}
                }
                let clamped = sample.clamp(-32_768, 32_767);
                older = old;
                old = clamped;
                pcm.push(clamped as f32 / 32_768.0);
            }
        }

        addr += 9;
        if end_flag {
            ended = true;
            looped = loop_flag;
            break;
        }
    }

    if !ended || pcm.is_empty() {
        return None;
    }
    let has_signal = pcm.iter().any(|&s| s.abs() > 1e-4);
    if !has_signal {
        return None;
    }
    let loop_range = if looped {
        loop_start
            .filter(|&ls| ls < pcm.len())
            .map(|ls| (ls, pcm.len()))
    } else {
        None
    };
    Some((pcm, loop_range))
}

/// Extract BRR samples referenced by the DSP source directory (`$5D`) in an `.spc` image.
pub fn extract_spc_brr_samples(
    bytes: &[u8],
) -> Result<Vec<modtrak_audio_core::assets::SampleAsset>, ChipBackendError> {
    use modtrak_audio_core::assets::{LoopMode, SampleAsset};

    if bytes.len() < 0x10180 || !is_spc_bytes(bytes) {
        return Err(ChipBackendError::InvalidFile);
    }
    let ram = &bytes[0x100..0x10100];
    let dsp = &bytes[0x10100..0x10180];
    let dir_base = usize::from(dsp[0x5D]) << 8;

    let mut seen_starts = std::collections::BTreeSet::new();
    let mut assets = Vec::new();
    for idx in 0..64usize {
        let entry = dir_base.saturating_add(idx * 4);
        if entry + 4 > RAM_LEN {
            break;
        }
        let start_addr = usize::from(u16::from_le_bytes([ram[entry], ram[entry + 1]]));
        let loop_addr = usize::from(u16::from_le_bytes([ram[entry + 2], ram[entry + 3]]));
        if start_addr < 0x0200 || !seen_starts.insert(start_addr) {
            continue;
        }
        let Some((pcm_mono, loop_range)) = decode_brr_sample(ram, start_addr, loop_addr) else {
            continue;
        };
        let (loop_mode, loop_start, loop_end) = match loop_range {
            Some((ls, le)) => (LoopMode::Forward, ls, le),
            None => (LoopMode::None, 0, 0),
        };
        assets.push(SampleAsset {
            index: idx,
            name: format!("BRR_{idx:02X}_{start_addr:04X}"),
            pcm_mono,
            orig_bits: 16,
            c5_speed: SPC_NATIVE_RATE,
            finetune: 0,
            relative_note: 0,
            default_vol: 64,
            default_pan: None,
            loop_mode,
            loop_start,
            loop_end,
            sustain_mode: LoopMode::None,
            sustain_start: 0,
            sustain_end: 0,
        });
    }
    Ok(assets)
}
