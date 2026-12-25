use std::{sync::atomic::Ordering, time::Instant};

use ringbuf::{
    HeapCons, HeapProd,
    traits::{Consumer, Observer, Producer},
};

use super::{OutputControl, simd as output_simd};
use crate::{DrainAck, Generation, PcmBlock, PcmChunk};
use modtrak_audio_core::simd::{pcm_to_i16, pcm_to_u16, sanitize_sample};

pub const TAP_BLOCK_FRAMES: usize = 64;

#[derive(Debug, Clone, Copy)]
pub struct TapFrame {
    pub device_frame: u64,
    pub generation: Generation,
    pub left: f32,
    pub right: f32,
}

#[derive(Debug, Clone, Copy)]
pub struct TapBlock {
    pub first_frame: u64,
    pub generation: Generation,
    pub len: u16,
    pub samples: [[f32; 2]; TAP_BLOCK_FRAMES],
}

impl TapBlock {
    const fn empty() -> Self {
        Self {
            first_frame: 0,
            generation: Generation(0),
            len: 0,
            samples: [[0.0; 2]; TAP_BLOCK_FRAMES],
        }
    }
}

pub trait OutputSample: Copy {
    fn from_pcm(sample: f32) -> Self;
    fn write_stereo_batch(src: &[[f32; 2]], dst: &mut [Self]);
}


impl OutputSample for f32 {
    fn from_pcm(sample: f32) -> Self {
        sample
    }
    fn write_stereo_batch(src: &[[f32; 2]], dst: &mut [Self]) {
        assert_eq!(
            src.len() * 2,
            dst.len(),
            "write_stereo_batch f32 length mismatch"
        );
        for (out_pair, &[l, r]) in dst.as_chunks_mut::<2>().0.iter_mut().zip(src) {
            out_pair[0] = l;
            out_pair[1] = r;
        }
    }
}
impl OutputSample for i16 {
    fn from_pcm(sample: f32) -> Self {
        pcm_to_i16(sample)
    }
    fn write_stereo_batch(src: &[[f32; 2]], dst: &mut [Self]) {
        output_simd::write_stereo_i16(src, dst);
    }
}
impl OutputSample for u16 {
    fn from_pcm(sample: f32) -> Self {
        pcm_to_u16(sample)
    }
    fn write_stereo_batch(src: &[[f32; 2]], dst: &mut [Self]) {
        output_simd::write_stereo_u16(src, dst);
    }
}

pub struct Callback {
    pcm: HeapCons<PcmChunk>,
    tap: HeapProd<TapBlock>,
    tap_block: TapBlock,
    tap_block_limit: usize,
    acks: HeapProd<DrainAck>,
    audition: HeapCons<[f32; 2]>,
    control: OutputControl,
    generation: Generation,
    consumed: u64,
    total_consumed: u64,
    device_frame: u64,
    underruns: u64,
    stale_items: u64,
    invalid_samples: u64,
    tap_drops: u64,
    end_mismatches: u64,
    audible_seq: u64,
    max_callback_us: u64,
    level: f32,
    smoothed_gain: f32,
    gain_step: f32,
    last: (f32, f32),
    held: (f32, f32),
    cleanup: u32,
    ramp_frames: u32,
    channels: usize,
    capacity: usize,
    pending: Option<DrainAck>,
    current_block: Option<(PcmBlock, usize)>,
    queued: Option<PcmChunk>,
    ended: bool,
    #[cfg(feature = "rt-priority")]
    rate: u32,
    #[cfg(feature = "rt-priority")]
    promoted_rt: bool,
}

pub(super) struct CallbackInit {
    pub(super) pcm: HeapCons<PcmChunk>,
    pub(super) tap: HeapProd<TapBlock>,
    pub(super) acks: HeapProd<DrainAck>,
    pub(super) audition: HeapCons<[f32; 2]>,
    pub(super) control: OutputControl,
    pub(super) rate: u32,
    pub(super) channels: usize,
    pub(super) capacity: usize,
    pub(super) tap_block_limit: usize,
    pub(super) allow_rt_promotion: bool,
}

impl Callback {

    pub(super) fn new(init: CallbackInit) -> Self {
        let CallbackInit {
            pcm,
            tap,
            acks,
            audition,
            control,
            rate,
            channels,
            capacity,
            tap_block_limit,
            allow_rt_promotion,
        } = init;
        let ramp_frames = (rate / 100).max(1);
        let initial_gen = Generation(control.shared.ctrl.generation.load(Ordering::Acquire));
        let initial_gain = control.gain();
        #[cfg(not(feature = "rt-priority"))]
        let _ = (rate, allow_rt_promotion);
        Self {
            pcm,
            tap,
            tap_block: TapBlock::empty(),
            tap_block_limit: tap_block_limit.clamp(1, TAP_BLOCK_FRAMES),
            acks,
            audition,
            generation: initial_gen,
            control,
            consumed: 0,
            total_consumed: 0,
            device_frame: 0,
            underruns: 0,
            stale_items: 0,
            invalid_samples: 0,
            tap_drops: 0,
            end_mismatches: 0,
            audible_seq: 0,
            max_callback_us: 0,
            level: 0.0,
            smoothed_gain: initial_gain,
            gain_step: 1.0 / ramp_frames as f32,
            last: (0.0, 0.0),
            held: (0.0, 0.0),
            cleanup: 0,
            ramp_frames,
            channels,
            capacity,
            pending: None,
            current_block: None,
            queued: None,
            ended: false,
            #[cfg(feature = "rt-priority")]
            rate,
            #[cfg(feature = "rt-priority")]
            promoted_rt: !allow_rt_promotion,
        }
    }

    pub fn write<T: OutputSample>(&mut self, data: &mut [T]) {
        #[cfg(feature = "rt-priority")]
        if !self.promoted_rt && self.control.callback_active() {
            self.promoted_rt = true;
            promote_audio_thread(self.rate);
        }

        let started = Instant::now();
        let channels = self.channels;
        let target_gain = self.control.gain();
        let mut budget = self.capacity;
        let total_frames = data.len() / channels;
        let mut frame_index = 0usize;

        let hook_active = false;

        if !hook_active
            && channels == 2
            && self.audition.is_empty()
            && (self.smoothed_gain - target_gain).abs() <= 1e-6
        {
            self.smoothed_gain = target_gain;
            frame_index = self.write_stereo_fast_path(data, total_frames, target_gain);
        }

        if frame_index < total_frames {
            let mut generation =
                Generation(self.control.shared.ctrl.generation.load(Ordering::Acquire));
            let mut running = self.control.shared.ctrl.running.load(Ordering::Acquire)
                && self.control.shared.ctrl.fault.load(Ordering::Relaxed) == 0;
            if !hook_active && generation != self.generation {
                self.switch_generation(generation);
            }
            for frame in data[frame_index * channels..].chunks_exact_mut(channels) {
                if hook_active {
                    generation =
                        Generation(self.control.shared.ctrl.generation.load(Ordering::Acquire));
                    running = self.control.shared.ctrl.running.load(Ordering::Acquire)
                        && self.control.shared.ctrl.fault.load(Ordering::Relaxed) == 0;
                    if generation != self.generation {
                        self.switch_generation(generation);
                    }
                }
                self.retry_ack();
                let gain = self.step_gain(target_gain);
                let (left, right) = self.next_stereo_sample(running, gain, &mut budget);
                self.last = (left, right);
                frame[0] = T::from_pcm(if channels == 1 {
                    (left + right) * 0.5
                } else {
                    left
                });
                if channels > 1 {
                    frame[1] = T::from_pcm(right);
                }
                for channel in frame.iter_mut().skip(2) {
                    *channel = T::from_pcm(0.0);
                }
                self.push_tap(generation, left, right);
            }
        }

        self.flush_tap_block();
        let elapsed_us = started.elapsed().as_micros() as u64;
        self.flush_stats(elapsed_us);
    }

    #[inline]
    fn step_gain(&mut self, target_gain: f32) -> f32 {
        let diff = target_gain - self.smoothed_gain;
        if diff.abs() <= self.gain_step {
            self.smoothed_gain = target_gain;
        } else {
            self.smoothed_gain += diff.signum() * self.gain_step;
        }
        self.smoothed_gain
    }

    fn write_stereo_fast_path<T: OutputSample>(
        &mut self,
        data: &mut [T],
        total_frames: usize,
        gain: f32,
    ) -> usize {
        let generation = Generation(self.control.shared.ctrl.generation.load(Ordering::Acquire));
        let running = self.control.shared.ctrl.running.load(Ordering::Acquire)
            && self.control.shared.ctrl.fault.load(Ordering::Relaxed) == 0;
        if generation != self.generation
            || !running
            || self.cleanup > 0
            || self.level < 1.0
            || self.ended
            || self.pending.is_some()
            || self.queued.is_some()
        {
            return 0;
        }

        let mut frame_index = 0usize;
        let mut out = [[0.0_f32; 2]; 64];

        while frame_index < total_frames {
            if self.current_block.is_none() {
                let Some(item) = self.pcm.try_pop() else {
                    break;
                };
                match item {
                    PcmChunk::Block(block) if block.generation == self.generation => {
                        if block.len == 0 {
                            continue;
                        }
                        self.current_block = Some((block, 0));
                    }
                    other => {
                        self.queued = Some(other);
                        break;
                    }
                }
            }

            let Some((block, mut cursor)) = self.current_block else {
                break;
            };
            let available = usize::from(block.len).saturating_sub(cursor);
            if available == 0 {
                self.current_block = None;
                continue;
            }
            let take = (total_frames - frame_index).min(available).min(64);
            let src = &block.samples[cursor..cursor + take];
            let invalid = output_simd::gain_sanitize_stereo(src, gain, &mut out[..take]);
            self.invalid_samples += invalid;

            let dst_slice = &mut data[frame_index * 2..(frame_index + take) * 2];
            T::write_stereo_batch(&out[..take], dst_slice);
            self.push_tap_batch(generation, &out[..take]);

            self.last = (out[take - 1][0], out[take - 1][1]);
            self.consumed = self.consumed.saturating_add(take as u64);
            self.total_consumed = self.total_consumed.saturating_add(take as u64);
            self.publish_audible(
                block
                    .start_song_frame
                    .saturating_add(cursor as u64 + take as u64),
            );

            cursor += take;
            if cursor >= usize::from(block.len) {
                self.current_block = None;
            } else {
                self.current_block = Some((block, cursor));
            }
            frame_index += take;
        }
        frame_index
    }

    fn switch_generation(&mut self, generation: Generation) {
        self.generation = generation;
        self.consumed = 0;
        self.publish_audible(0);
        self.pending = None;
        self.ended = false;
        self.cleanup = self.ramp_frames;
        self.level = 0.0;
        self.held = self.last;
        self.current_block = None;
        self.queued = None;
        for _ in 0..self.capacity {
            match self.pcm.try_pop() {
                Some(PcmChunk::Block(item)) if item.generation == generation => {
                    self.queued = Some(PcmChunk::Block(item));
                    break;
                }
                Some(PcmChunk::End(item)) if item.generation == generation => {
                    self.queued = Some(PcmChunk::End(item));
                    break;
                }
                Some(PcmChunk::Block(_)) | Some(PcmChunk::End(_)) => {
                    self.stale_items += 1;
                }
                None => break,
            }
        }
    }

    fn next_stereo_sample(&mut self, running: bool, gain: f32, budget: &mut usize) -> (f32, f32) {
        if self.cleanup > 0 {
            let scale = self.cleanup as f32 / self.ramp_frames as f32;
            self.cleanup -= 1;
            return (self.held.0 * scale, self.held.1 * scale);
        }
        if running {
            self.level = (self.level + 1.0 / self.ramp_frames as f32).min(1.0);
        } else {
            self.level = (self.level - 1.0 / self.ramp_frames as f32).max(0.0);
        }
        let raw = if running || self.level > 0.0 {
            self.next_frame(budget)
        } else {
            None
        };
        let aud = self.audition.try_pop().unwrap_or([0.0, 0.0]);
        let (base_l, base_r) = match raw {
            Some((left, right)) => (
                self.sanitize(left * gain * self.level),
                self.sanitize(right * gain * self.level),
            ),
            None if running => {
                self.level = 0.0;
                let decay = 1.0 - (1.0 / self.ramp_frames as f32).min(1.0);
                let l = if self.last.0.abs() < 1e-5 {
                    0.0
                } else {
                    self.last.0 * decay
                };
                let r = if self.last.1.abs() < 1e-5 {
                    0.0
                } else {
                    self.last.1 * decay
                };
                (l, r)
            }
            None => (0.0, 0.0),
        };
        (
            self.sanitize(base_l + aud[0] * gain),
            self.sanitize(base_r + aud[1] * gain),
        )
    }

    fn flush_tap_block(&mut self) {
        if self.tap_block.len == 0 {
            return;
        }
        let block = self.tap_block;
        self.tap_block.len = 0;
        if self.tap.try_push(block).is_err() {
            self.tap_drops += u64::from(block.len);
        }
    }

    fn push_tap(&mut self, generation: Generation, left: f32, right: f32) {
        if self.tap_block.len > 0
            && (self.tap_block.generation != generation
                || usize::from(self.tap_block.len) >= self.tap_block_limit)
        {
            self.flush_tap_block();
        }
        let idx = usize::from(self.tap_block.len);
        if idx == 0 {
            self.tap_block.first_frame = self.device_frame;
            self.tap_block.generation = generation;
        }
        self.tap_block.samples[idx] = [left, right];
        self.tap_block.len += 1;
        if usize::from(self.tap_block.len) >= self.tap_block_limit {
            self.flush_tap_block();
        }
        self.device_frame = self.device_frame.wrapping_add(1);
    }

    fn push_tap_batch(&mut self, generation: Generation, mut samples: &[[f32; 2]]) {
        while !samples.is_empty() {
            if self.tap_block.len > 0
                && (self.tap_block.generation != generation
                    || usize::from(self.tap_block.len) >= self.tap_block_limit)
            {
                self.flush_tap_block();
            }
            let idx = usize::from(self.tap_block.len);
            if idx == 0 {
                self.tap_block.first_frame = self.device_frame;
                self.tap_block.generation = generation;
            }
            let room = self.tap_block_limit - idx;
            let take = samples.len().min(room);
            self.tap_block.samples[idx..idx + take].copy_from_slice(&samples[..take]);
            self.tap_block.len += take as u16;
            self.device_frame = self.device_frame.wrapping_add(take as u64);
            samples = &samples[take..];
            if usize::from(self.tap_block.len) >= self.tap_block_limit {
                self.flush_tap_block();
            }
        }
    }

    fn sanitize(&mut self, value: f32) -> f32 {
        if value.is_finite() {
            sanitize_sample(value)
        } else {
            self.invalid_samples += 1;
            0.0
        }
    }

    #[inline]
    fn publish_audible(&mut self, frame: u64) {
        let a = &self.control.shared.audible;
        self.audible_seq = self.audible_seq.wrapping_add(1);
        a.version.store(self.audible_seq, Ordering::Relaxed);
        std::sync::atomic::fence(Ordering::Release);
        a.generation.store(self.generation.0, Ordering::Relaxed);
        a.frame.store(frame, Ordering::Relaxed);
        self.audible_seq = self.audible_seq.wrapping_add(1);
        a.version.store(self.audible_seq, Ordering::Release);
    }

    fn flush_stats(&mut self, last_us: u64) {
        self.max_callback_us = self.max_callback_us.max(last_us);
        let s = &self.control.shared.stats;
        s.device_frames.store(self.device_frame, Ordering::Relaxed);
        s.consumed_frames
            .store(self.total_consumed, Ordering::Relaxed);
        s.underruns.store(self.underruns, Ordering::Relaxed);
        s.stale_items.store(self.stale_items, Ordering::Relaxed);
        s.invalid_samples
            .store(self.invalid_samples, Ordering::Relaxed);
        s.tap_drops.store(self.tap_drops, Ordering::Relaxed);
        s.end_mismatches
            .store(self.end_mismatches, Ordering::Relaxed);
        s.callback_last_us.store(last_us, Ordering::Relaxed);
        s.callback_max_us
            .store(self.max_callback_us, Ordering::Relaxed);
    }

    fn retry_ack(&mut self) {
        if let Some(ack) = self.pending
            && self.acks.try_push(ack).is_ok()
        {
            self.pending = None;
        }
    }

    fn next_frame(&mut self, budget: &mut usize) -> Option<(f32, f32)> {
        if self.ended || self.pending.is_some() {
            return None;
        }
        if let Some((block, mut cursor)) = self.current_block {
            if block.generation == self.generation && cursor < usize::from(block.len) {
                let sample = block.samples[cursor];
                let song_frame = block.start_song_frame.saturating_add(cursor as u64);
                cursor += 1;
                self.current_block = (cursor < usize::from(block.len)).then_some((block, cursor));
                self.consumed = self.consumed.saturating_add(1);
                self.total_consumed = self.total_consumed.saturating_add(1);
                self.publish_audible(song_frame.saturating_add(1));
                return Some((sample[0], sample[1]));
            }
            self.current_block = None;
        }
        while *budget > 0 {
            let Some(item) = self.queued.take().or_else(|| self.pcm.try_pop()) else {
                self.underruns += 1;
                return None;
            };
            match item {
                PcmChunk::Block(block) if block.generation == self.generation => {
                    if block.len == 0 {
                        continue;
                    }
                    let sample = block.samples[0];
                    let song_frame = block.start_song_frame;
                    if block.len > 1 {
                        self.current_block = Some((block, 1));
                    }
                    self.consumed = self.consumed.saturating_add(1);
                    self.total_consumed = self.total_consumed.saturating_add(1);
                    self.publish_audible(song_frame.saturating_add(1));
                    return Some((sample[0], sample[1]));
                }
                PcmChunk::End(end) if end.generation == self.generation => {
                    self.ended = true;
                    if self.consumed == end.total_frames {
                        self.pending = Some(DrainAck {
                            generation: end.generation,
                            end_sequence: end.end_sequence,
                            consumed_frames: self.consumed,
                        });
                        self.retry_ack();
                    } else {
                        self.end_mismatches += 1;
                    }
                    return None;
                }
                PcmChunk::Block(_) | PcmChunk::End(_) => {
                    *budget -= 1;
                    self.stale_items += 1;
                }
            }
        }
        None
    }
}

impl Drop for Callback {
    fn drop(&mut self) {
        self.control
            .shared
            .lifecycle
            .callback_active
            .store(false, Ordering::Release);
    }
}

#[cfg(feature = "rt-priority")]
fn promote_audio_thread(rate: u32) {
    #[cfg(target_os = "linux")]
    {
        if promote_via_rtkit(rate).is_ok() {
            return;
        }
    }
    let _ = audio_thread_priority::promote_current_thread_to_real_time(0, rate);
}

#[cfg(all(feature = "rt-priority", target_os = "linux"))]
fn promote_via_rtkit(rate: u32) -> Result<(), Box<dyn std::error::Error>> {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    use zbus::OwnedVariant;

    const RTKIT_DEST: &str = "org.freedesktop.RealtimeKit1";
    const RTKIT_PATH: &str = "/org/freedesktop/RealtimeKit1";
    const RTKIT_IFACE: &str = "org.freedesktop.RealtimeKit1";
    const RT_PRIO_DEFAULT: u32 = 10;

    if rate == 0 {
        return Err("invalid sample rate".into());
    }

    let tid = rustix::thread::gettid().as_raw_nonzero().get() as u64;
    let budget_us = 50_000u64; // 50ms slice, matching audio_thread_priority

    futures_lite::future::block_on(async {
        let conn = zbus::Connection::system().await?;

        let reply = conn
            .call_method(
                Some(RTKIT_DEST),
                RTKIT_PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &(RTKIT_IFACE, "RTTimeUSecMax"),
            )
            .await?;
        let raw_max: OwnedVariant = reply.body().deserialize()?;
        let max_rttime: i64 = raw_max
            .downcast_ref::<i64>()
            .or_else(|_| raw_max.downcast_ref::<i32>().map(i64::from))?;
        if max_rttime <= 0 {
            return Err("invalid RTTimeUSecMax".into());
        }
        let max_rttime = max_rttime as u64;
        let prev = getrlimit(Resource::Rttime);
        let requested = budget_us.min(max_rttime);

        setrlimit(
            Resource::Rttime,
            Rlimit {
                current: Some(requested),
                maximum: Some(max_rttime),
            },
        )?;

        let result = conn
            .call_method(
                Some(RTKIT_DEST),
                RTKIT_PATH,
                Some(RTKIT_IFACE),
                "MakeThreadRealtime",
                &(tid, RT_PRIO_DEFAULT),
            )
            .await;

        if result.is_err() {
            let _ = setrlimit(Resource::Rttime, prev);
        }
        result?;
        Ok(())
    })
}
