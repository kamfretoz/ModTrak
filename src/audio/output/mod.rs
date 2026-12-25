//! Bounded CPAL output. The playback worker owns `pcm`; the UI owns `tap` and `acks`.
mod callback;
pub mod simd;

use std::sync::{
    Arc, OnceLock,
    atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering},
};
use std::time::Duration;

use cpal::{
    BufferSize, SampleFormat, StreamConfig, SupportedBufferSize, SupportedStreamConfig,
    SupportedStreamConfigRange,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use ringbuf::{HeapCons, HeapProd, HeapRb, traits::Split};
use thiserror::Error;

use crate::{DrainAck, Generation, PCM_BLOCK_FRAMES, PcmChunk, concurrency::CachePadded};
use callback::Callback;
pub use callback::{TAP_BLOCK_FRAMES, TapBlock, TapFrame};

#[derive(Debug, Error)]
pub enum OutputError {
    #[error("no default output device on the selected audio host")]
    NoDevice,
    #[error("output device '{0}' not found")]
    DeviceNotFound(String),
    #[error("output device cannot report supported configurations: {0}")]
    Configs(#[source] cpal::Error),
    #[error("output device has no f32/i16/u16 mono-or-greater configuration at 16–192 kHz")]
    Unsupported,
    #[error("could not build output stream: {0}")]
    Build(#[source] cpal::Error),
    #[error("could not start output stream: {0}")]
    Start(#[source] cpal::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub sample_format: SampleFormat,
}

#[derive(Debug, Clone)]
pub struct OutputDeviceInfo {
    pub name: String,
    pub is_default: bool,
    pub default_format: Option<OutputFormat>,
}

/// Reuse one `cpal::Host` per process so backends like `pulseaudio-0.3.2`
/// (whose `ReactorHandle` has no `Drop` shutdown) don't leak an `epoll_wait`
/// thread on every device list or open.
fn default_host() -> &'static cpal::Host {
    static HOST: OnceLock<cpal::Host> = OnceLock::new();
    HOST.get_or_init(cpal::default_host)
}

pub fn list_output_devices() -> Result<Vec<OutputDeviceInfo>, OutputError> {
    let host = default_host();
    let default_name = host
        .default_output_device()
        .and_then(|dev| dev.description().ok().map(|d| d.name().to_owned()));
    let devices = host.output_devices().map_err(OutputError::Configs)?;
    let mut out = Vec::new();
    for device in devices {
        let name = device
            .description()
            .map(|d| d.name().to_owned())
            .unwrap_or_else(|_| "<unknown device>".to_owned());
        let is_default = default_name.as_deref() == Some(name.as_str());
        let default_format = choose_config(&device).ok().map(|cfg| OutputFormat {
            sample_rate: cfg.sample_rate(),
            channels: cfg.channels(),
            sample_format: cfg.sample_format(),
        });
        out.push(OutputDeviceInfo {
            name,
            is_default,
            default_format,
        });
    }
    Ok(out)
}

#[derive(Default)]
struct ControlLine {
    generation: AtomicU64,
    running: AtomicBool,
    gain: AtomicU32,
    fault: AtomicU8,
    device_changed: AtomicBool,
}

#[derive(Default)]
struct AudibleLine {
    version: AtomicU64,
    generation: AtomicU64,
    frame: AtomicU64,
}

#[derive(Default)]
struct StatsLine {
    device_frames: AtomicU64,
    consumed_frames: AtomicU64,
    underruns: AtomicU64,
    stale_items: AtomicU64,
    invalid_samples: AtomicU64,
    tap_drops: AtomicU64,
    end_mismatches: AtomicU64,
    callback_last_us: AtomicU64,
    callback_max_us: AtomicU64,
}

#[derive(Default)]
struct LifecycleLine {
    callback_active: AtomicBool,
    xruns: AtomicU64,
}

#[derive(Default)]
struct SharedControl {
    ctrl: CachePadded<ControlLine>,
    audible: CachePadded<AudibleLine>,
    stats: CachePadded<StatsLine>,
    lifecycle: CachePadded<LifecycleLine>,
}

#[derive(Debug, Clone, Copy)]
pub struct OutputStats {
    pub device_frames: u64,
    pub consumed_frames: u64,
    pub underruns: u64,
    pub stale_items: u64,
    pub invalid_samples: u64,
    pub tap_drops: u64,
    pub end_mismatches: u64,
    pub xruns: u64,
    pub callback_last_us: u64,
    pub callback_max_us: u64,
    pub fault: Option<cpal::ErrorKind>,
}

/// Cloneable latest-value controls; only the transport owner should publish generations.
#[derive(Clone)]
pub struct OutputControl {
    shared: Arc<SharedControl>,
}

impl OutputControl {
    pub(crate) fn new(generation: Generation, initial_gain: f32, callback_active: bool) -> Self {
        let gain_bits = if initial_gain.is_finite() {
            initial_gain.clamp(0.0, 1.0)
        } else {
            0.0
        }
        .to_bits();
        Self {
            shared: Arc::new(SharedControl {
                ctrl: CachePadded::new(ControlLine {
                    generation: AtomicU64::new(generation.0),
                    running: AtomicBool::new(false),
                    gain: AtomicU32::new(gain_bits),
                    fault: AtomicU8::new(0),
                    device_changed: AtomicBool::new(false),
                }),
                audible: CachePadded::new(AudibleLine::default()),
                stats: CachePadded::new(StatsLine::default()),
                lifecycle: CachePadded::new(LifecycleLine {
                    callback_active: AtomicBool::new(callback_active),
                    xruns: AtomicU64::new(0),
                }),
            }),
        }
    }

    pub fn set_generation(&self, generation: Generation) {
        self.shared
            .ctrl
            .generation
            .store(generation.0, Ordering::Release);
    }

    pub fn set_running(&self, running: bool) {
        self.shared.ctrl.running.store(running, Ordering::Release);
    }

    pub fn set_gain(&self, gain: f32) {
        self.shared.ctrl.gain.store(
            if gain.is_finite() {
                gain.clamp(0.0, 1.0)
            } else {
                0.0
            }
            .to_bits(),
            Ordering::Relaxed,
        );
    }

    pub fn gain(&self) -> f32 {
        f32::from_bits(self.shared.ctrl.gain.load(Ordering::Relaxed))
    }

    pub fn take_device_changed(&self) -> bool {
        self.shared
            .ctrl
            .device_changed
            .swap(false, Ordering::AcqRel)
    }

    /// Consistent generation and next audible song frame; None until callback observes generation.
    pub fn audible_frame(&self, generation: Generation) -> Option<u64> {
        let a = &self.shared.audible;
        for attempt in 0..1024_u32 {
            let before = a.version.load(Ordering::Acquire);
            if before & 1 != 0 {
                if attempt < 64 {
                    std::hint::spin_loop();
                } else {
                    std::thread::yield_now();
                }
                continue;
            }
            let seen = a.generation.load(Ordering::Relaxed);
            let frame = a.frame.load(Ordering::Relaxed);
            std::sync::atomic::fence(Ordering::Acquire);
            if before == a.version.load(Ordering::Relaxed) {
                return (seen == generation.0).then_some(frame);
            }
        }
        None
    }

    pub fn callback_active(&self) -> bool {
        self.shared
            .lifecycle
            .callback_active
            .load(Ordering::Acquire)
    }

    pub fn stats(&self) -> OutputStats {
        let s = &self.shared.stats;
        OutputStats {
            device_frames: s.device_frames.load(Ordering::Relaxed),
            consumed_frames: s.consumed_frames.load(Ordering::Relaxed),
            underruns: s.underruns.load(Ordering::Relaxed),
            stale_items: s.stale_items.load(Ordering::Relaxed),
            invalid_samples: s.invalid_samples.load(Ordering::Relaxed),
            tap_drops: s.tap_drops.load(Ordering::Relaxed),
            end_mismatches: s.end_mismatches.load(Ordering::Relaxed),
            xruns: self.shared.lifecycle.xruns.load(Ordering::Relaxed),
            callback_last_us: s.callback_last_us.load(Ordering::Relaxed),
            callback_max_us: s.callback_max_us.load(Ordering::Relaxed),
            fault: decode_fault(self.shared.ctrl.fault.load(Ordering::Relaxed)),
        }
    }
}

pub struct Output {
    stream: cpal::Stream,
    pub format: OutputFormat,
    pub device_name: Option<String>,
    pub pcm: HeapProd<PcmChunk>,
    pub tap: HeapCons<TapBlock>,
    pub acks: HeapCons<DrainAck>,
    pub audition: HeapProd<[f32; 2]>,
    pub control: OutputControl,
}

/// UI-owned stream lifetime after the PCM producer moves to the playback worker.
pub struct OutputStream {
    stream: cpal::Stream,
    pub format: OutputFormat,
    pub device_name: Option<String>,
    pub control: OutputControl,
}

impl OutputStream {
    pub fn stop(self) {
        self.control.set_running(false);
        drop(self.stream);
    }
}

pub type SplitOutput = (
    OutputStream,
    HeapProd<PcmChunk>,
    HeapCons<TapBlock>,
    HeapCons<DrainAck>,
    HeapProd<[f32; 2]>,
);

impl Output {
    /// Opens the default device; the returned producer never waits when the queue is full.
    pub fn open_with_buffer(
        generation: Generation,
        preferred_frames: Option<u32>,
    ) -> Result<Self, OutputError> {
        Self::open_device(generation, preferred_frames, None)
    }

    /// Opens a named output device (or the default device when `device_name` is `None`).
    pub fn open_device(
        generation: Generation,
        preferred_frames: Option<u32>,
        device_name: Option<&str>,
    ) -> Result<Self, OutputError> {
        let host = default_host();
        let device = if let Some(target) = device_name {
            let mut found = None;
            for dev in host.output_devices().map_err(OutputError::Configs)? {
                let matches = dev
                    .description()
                    .ok()
                    .is_some_and(|desc| desc.name() == target);
                if matches {
                    found = Some(dev);
                    break;
                }
            }
            found.ok_or_else(|| OutputError::DeviceNotFound(target.to_owned()))?
        } else {
            host.default_output_device().ok_or(OutputError::NoDevice)?
        };
        let chosen = choose_config(&device)?;
        let config = stream_config(&chosen, preferred_frames);
        let format = OutputFormat {
            sample_rate: config.sample_rate,
            channels: config.channels,
            sample_format: chosen.sample_format(),
        };
        let audition_frame_capacity = usize::try_from(format.sample_rate.div_ceil(2) + 1)
            .map_err(|_| OutputError::Unsupported)?;
        let pcm_frame_capacity = usize::try_from(
            format
                .sample_rate
                .saturating_add(format.sample_rate / 2)
                .saturating_add(1),
        )
        .map_err(|_| OutputError::Unsupported)?;
        let block_capacity = pcm_frame_capacity.div_ceil(PCM_BLOCK_FRAMES) + 2;
        let tap_capacity = usize::try_from(
            format
                .sample_rate
                .div_ceil(2)
                .div_ceil(TAP_BLOCK_FRAMES as u32)
                + 2,
        )
        .map_err(|_| OutputError::Unsupported)?;
        let (pcm, pcm_rx) = HeapRb::<PcmChunk>::new(block_capacity).split();
        let (tap_tx, tap) = HeapRb::<TapBlock>::new(tap_capacity).split();
        let (ack_tx, acks) = HeapRb::<DrainAck>::new(8).split();
        let (audition, audition_rx) = HeapRb::<[f32; 2]>::new(audition_frame_capacity).split();
        let control = OutputControl::new(generation, 0.7, true);
        let callback = Callback::new(callback::CallbackInit {
            pcm: pcm_rx,
            tap: tap_tx,
            acks: ack_tx,
            audition: audition_rx,
            control: control.clone(),
            rate: format.sample_rate,
            channels: usize::from(format.channels),
            capacity: block_capacity,
            tap_block_limit: TAP_BLOCK_FRAMES,
            // On Linux, only ALSA runs our callback on a dedicated stream
            // thread. PipeWire/JACK manage RT scheduling themselves, and
            // pulseaudio-0.3.2 shares its Reactor thread with try_recv(),
            // which can spin in sched_yield() under SCHED_RR and trip
            // RLIMIT_RTTIME (SIGXCPU).
            allow_rt_promotion: !cfg!(target_os = "linux") || host.id().name() == "ALSA",
        });
        let shared = Arc::clone(&control.shared);
        let on_error = move |error: cpal::Error| match error.kind() {
            cpal::ErrorKind::Xrun => {
                shared.lifecycle.xruns.fetch_add(1, Ordering::Relaxed);
            }
            cpal::ErrorKind::DeviceChanged => {
                shared.ctrl.device_changed.store(true, Ordering::Release);
            }
            cpal::ErrorKind::RealtimeDenied => {}
            kind => {
                shared
                    .ctrl
                    .fault
                    .store(encode_fault(kind), Ordering::Relaxed);
                shared.ctrl.running.store(false, Ordering::Release);
            }
        };
        let stream = match chosen.sample_format() {
            SampleFormat::F32 => build_stream::<f32>(&device, config, callback, on_error),
            SampleFormat::I16 => build_stream::<i16>(&device, config, callback, on_error),
            SampleFormat::U16 => build_stream::<u16>(&device, config, callback, on_error),
            _ => return Err(OutputError::Unsupported),
        }
        .map_err(OutputError::Build)?;
        stream.play().map_err(OutputError::Start)?;
        Ok(Self {
            stream,
            format,
            device_name: device_name.map(str::to_owned),
            pcm,
            tap,
            acks,
            audition,
            control,
        })
    }

    pub fn split(self) -> SplitOutput {
        let Self {
            stream,
            format,
            device_name,
            pcm,
            tap,
            acks,
            audition,
            control,
        } = self;
        (
            OutputStream {
                stream,
                format,
                device_name,
                control,
            },
            pcm,
            tap,
            acks,
            audition,
        )
    }
}

fn encode_fault(kind: cpal::ErrorKind) -> u8 {
    match kind {
        cpal::ErrorKind::DeviceBusy => 1,
        cpal::ErrorKind::DeviceNotAvailable => 2,
        cpal::ErrorKind::HostUnavailable => 3,
        cpal::ErrorKind::PermissionDenied => 4,
        cpal::ErrorKind::StreamInvalidated => 5,
        cpal::ErrorKind::UnsupportedConfig => 6,
        cpal::ErrorKind::UnsupportedOperation => 7,
        cpal::ErrorKind::BackendError => 8,
        cpal::ErrorKind::InvalidInput => 9,
        cpal::ErrorKind::ResourceExhausted => 10,
        _ => 11,
    }
}

fn decode_fault(code: u8) -> Option<cpal::ErrorKind> {
    match code {
        0 => None,
        1 => Some(cpal::ErrorKind::DeviceBusy),
        2 => Some(cpal::ErrorKind::DeviceNotAvailable),
        3 => Some(cpal::ErrorKind::HostUnavailable),
        4 => Some(cpal::ErrorKind::PermissionDenied),
        5 => Some(cpal::ErrorKind::StreamInvalidated),
        6 => Some(cpal::ErrorKind::UnsupportedConfig),
        7 => Some(cpal::ErrorKind::UnsupportedOperation),
        8 => Some(cpal::ErrorKind::BackendError),
        9 => Some(cpal::ErrorKind::InvalidInput),
        10 => Some(cpal::ErrorKind::ResourceExhausted),
        _ => Some(cpal::ErrorKind::Other),
    }
}

fn build_stream<T: callback::OutputSample + cpal::SizedSample>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    mut callback: Callback,
    on_error: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<cpal::Stream, cpal::Error> {
    device.build_output_stream::<T, _, _>(
        config,
        move |data, _| callback.write(data),
        on_error,
        Some(Duration::from_secs(2)),
    )
}

fn choose_config(device: &cpal::Device) -> Result<SupportedStreamConfig, OutputError> {
    let configs: Vec<_> = device
        .supported_output_configs()
        .map_err(OutputError::Configs)?
        .collect();
    select_config(&configs, || {
        device.default_output_config().map_err(OutputError::Configs)
    })
}

const PREFERRED_BUFFER_FRAMES: u32 = 1024;

fn stream_config(chosen: &SupportedStreamConfig, preferred_frames: Option<u32>) -> StreamConfig {
    let mut config = chosen.config();
    if let SupportedBufferSize::Range { min, max } = *chosen.buffer_size() {
        let target = preferred_frames.unwrap_or(PREFERRED_BUFFER_FRAMES);
        config.buffer_size = BufferSize::Fixed(target.clamp(min, max));
    }
    config
}

pub fn select_config(
    configs: &[SupportedStreamConfigRange],
    device_default: impl FnOnce() -> Result<SupportedStreamConfig, OutputError>,
) -> Result<SupportedStreamConfig, OutputError> {
    for rate in [48_000, 44_100] {
        if let Some(config) = configs.iter().find(|c| {
            c.channels() == 2 && c.sample_format() == SampleFormat::F32 && c.contains_rate(rate)
        }) {
            return config
                .try_with_sample_rate(rate)
                .ok_or(OutputError::Unsupported);
        }
    }
    let default = device_default()?;
    let rate = default.sample_rate();
    if !(16_000..=192_000).contains(&rate)
        || default.channels() == 0
        || !matches!(
            default.sample_format(),
            SampleFormat::F32 | SampleFormat::I16 | SampleFormat::U16
        )
    {
        return Err(OutputError::Unsupported);
    }
    Ok(default)
}
