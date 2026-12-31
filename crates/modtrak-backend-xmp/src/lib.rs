//! Worker-thread-owned libxmp backend.
#![cfg_attr(debug_assertions, deny(warnings))]
#![allow(unsafe_code)]

use std::{
    ffi::{CStr, c_char, c_int, c_long, c_void},
    marker::PhantomData,
    ptr::NonNull,
    rc::Rc,
};

use modtrak_audio_core::{
    AmigaFilterMode, CHUNK_FRAMES, InterpolationMode, LedFilterMode, LinearResampler,
    LoopEndPolicy, TimingMode, TrackerBackendId, apply_stereo_separation,
    deinterleave_i16_to_f32_stereo, format_info,
    tracker::{
        CHANNEL_SCOPE_SAMPLES, LiveMixState, OrderRef, OrderRow, RowTrigger, RowTriggerSummary,
        TrackerBackend, TrackerBackendError, TrackerExtraMetadata, TrackerMetadata,
        TrackerPosition, TrackerRequest, TrackerViewport, validate_tracker_sample_rate,
    },
};

const XMP_MAX_SRATE: u32 = 49_170;

#[repr(C)]
struct ModtrakXmpState {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn modtrak_xmp_create(data: *const c_void, size: c_long, rate: c_int) -> *mut ModtrakXmpState;
    fn modtrak_xmp_destroy(st: *mut ModtrakXmpState);
    fn modtrak_xmp_render_i16(
        st: *mut ModtrakXmpState,
        out_interleaved: *mut i16,
        frames: c_int,
        out_ended: *mut c_int,
    ) -> c_int;
    fn modtrak_xmp_seek_ms(st: *mut ModtrakXmpState, ms: c_int) -> c_int;
    fn modtrak_xmp_select_subsong(st: *mut ModtrakXmpState, index: c_int) -> c_int;
    fn modtrak_xmp_title(st: *const ModtrakXmpState) -> *const c_char;
    fn modtrak_xmp_format(st: *const ModtrakXmpState) -> *const c_char;
    fn modtrak_xmp_num_channels(st: *const ModtrakXmpState) -> c_int;
    fn modtrak_xmp_num_patterns(st: *const ModtrakXmpState) -> c_int;
    fn modtrak_xmp_num_orders(st: *const ModtrakXmpState) -> c_int;
    fn modtrak_xmp_num_samples(st: *const ModtrakXmpState) -> c_int;
    fn modtrak_xmp_num_instruments(st: *const ModtrakXmpState) -> c_int;
    fn modtrak_xmp_num_subsongs(st: *const ModtrakXmpState) -> c_int;
    fn modtrak_xmp_sample_name(st: *const ModtrakXmpState, index: c_int) -> *const c_char;
    fn modtrak_xmp_instrument_name(st: *const ModtrakXmpState, index: c_int) -> *const c_char;
    fn modtrak_xmp_duration_ms(st: *const ModtrakXmpState) -> c_int;
    fn modtrak_xmp_position(
        st: *mut ModtrakXmpState,
        out_time_ms: *mut c_int,
        out_order: *mut c_int,
        out_pattern: *mut c_int,
        out_row: *mut c_int,
        out_speed: *mut c_int,
        out_bpm: *mut c_int,
        out_playing_channels: *mut c_int,
        out_global_volume: *mut c_int,
        out_vu: *mut u8,
        vu_cap: c_int,
    );
    fn modtrak_xmp_order_pattern(st: *const ModtrakXmpState, order: c_int) -> c_int;
    fn modtrak_xmp_pattern_rows(st: *const ModtrakXmpState, pattern: c_int) -> c_int;
    fn modtrak_xmp_format_cell(
        st: *const ModtrakXmpState,
        pattern: c_int,
        row: c_int,
        channel: c_int,
        buf: *mut c_char,
        buf_len: c_int,
    );
    fn modtrak_xmp_set_channel_mute(st: *mut ModtrakXmpState, chn: c_int, mute: c_int);
    fn modtrak_xmp_set_channel_vol(st: *mut ModtrakXmpState, chn: c_int, vol: c_int);
    fn modtrak_xmp_set_channel_pan(st: *mut ModtrakXmpState, chn: c_int, pan: c_int);
    fn modtrak_xmp_set_instrument_mute(st: *mut ModtrakXmpState, idx: c_int, mute: c_int);
    fn modtrak_xmp_set_tempo_factor(st: *mut ModtrakXmpState, factor: f64) -> c_int;
    fn modtrak_xmp_seek_order_row(st: *mut ModtrakXmpState, order: c_int, row: c_int) -> c_int;
    fn modtrak_xmp_set_dsp(
        st: *mut ModtrakXmpState,
        interp: c_int,
        mix_pct: c_int,
        amiga_a500: c_int,
        led_mode: c_int,
        timing_mode: c_int,
        pitch_factor: f64,
        loop_target: c_int,
    );
    fn modtrak_xmp_copy_scopes(st: *mut ModtrakXmpState, out: *mut f32, max_ch: c_int) -> c_int;
    fn modtrak_xmp_telemetry(
        st: *mut ModtrakXmpState,
        out: *mut ModtrakXmpTel,
        max_ch: c_int,
    ) -> c_int;
    fn modtrak_xmp_open_inspect(data: *const c_void, size: c_long) -> *mut ModtrakXmpState;
    fn modtrak_xmp_close_inspect(st: *mut ModtrakXmpState);
    fn modtrak_xmp_comment(st: *const ModtrakXmpState) -> *const c_char;
    fn modtrak_xmp_sample_info(
        st: *const ModtrakXmpState,
        idx: c_int,
        out: *mut ModtrakXmpSampleInfo,
    ) -> c_int;
    fn modtrak_xmp_copy_sample_pcm(
        st: *const ModtrakXmpState,
        idx: c_int,
        out_mono: *mut f32,
        cap_frames: c_int,
    ) -> c_int;
    fn modtrak_xmp_inst_info(
        st: *const ModtrakXmpState,
        idx: c_int,
        out: *mut ModtrakXmpInstInfo,
    ) -> c_int;
    fn modtrak_xmp_row_triggers(
        st: *const ModtrakXmpState,
        order: c_int,
        row: c_int,
        out: *mut ModtrakXmpTrigger,
        cap: c_int,
    ) -> c_int;
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ModtrakXmpTrigger {
    channel: u8,
    midi_pitch: u8,
    inst_id: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ModtrakXmpSampleInfo {
    len_frames: i32,
    loop_start: i32,
    loop_end: i32,
    flags: i32,
    c5_speed: i32,
    def_vol: i32,
    def_pan: i32,
    finetune: i32,
    rel_note: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ModtrakXmpEnv {
    flg: i32,
    npt: i32,
    sus: i32,
    sue: i32,
    lps: i32,
    lpe: i32,
    data: [i16; 64],
}

impl Default for ModtrakXmpEnv {
    fn default() -> Self {
        Self {
            flg: 0,
            npt: 0,
            sus: 0,
            sue: 0,
            lps: 0,
            lpe: 0,
            data: [0; 64],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct ModtrakXmpInstInfo {
    fadeout: i32,
    nna: i32,
    ifc: i32,
    ifr: i32,
    vol_env: ModtrakXmpEnv,
    pan_env: ModtrakXmpEnv,
    pitch_env: ModtrakXmpEnv,
    map_ins: [u8; 120],
    map_xpo: [i8; 120],
}

impl Default for ModtrakXmpInstInfo {
    fn default() -> Self {
        Self {
            fadeout: 0,
            nna: 0,
            ifc: 0,
            ifr: 0,
            vol_env: ModtrakXmpEnv::default(),
            pan_env: ModtrakXmpEnv::default(),
            pitch_env: ModtrakXmpEnv::default(),
            map_ins: [0; 120],
            map_xpo: [0; 120],
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ModtrakXmpTel {
    active: u8,
    note: u8,
    instrument: u16,
    sample: u16,
    volume: u8,
    pan: u8,
    frequency_hz: u32,
    effect_cmd: u8,
    effect_param: u8,
    nna_voices: u8,
}

unsafe fn read_c_str(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: Caller guarantees `ptr` is a valid NUL-terminated string.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .trim_end()
        .to_owned()
}

struct XmpHandle {
    ptr: NonNull<ModtrakXmpState>,
}

impl XmpHandle {
    fn create(bytes: &[u8], rate: i32) -> Result<Self, TrackerBackendError> {
        let size = c_long::try_from(bytes.len()).map_err(|_| TrackerBackendError::InvalidModule)?;
        if bytes.is_empty() {
            return Err(TrackerBackendError::InvalidModule);
        }
        // SAFETY: `bytes` is valid and non-empty for the duration of `modtrak_xmp_create`.
        let raw = unsafe { modtrak_xmp_create(bytes.as_ptr().cast::<c_void>(), size, rate) };
        NonNull::new(raw)
            .map(|ptr| Self { ptr })
            .ok_or(TrackerBackendError::InvalidModule)
    }
}

impl Drop for XmpHandle {
    fn drop(&mut self) {
        // SAFETY: Exclusively owned handle destroyed once.
        unsafe { modtrak_xmp_destroy(self.ptr.as_ptr()) };
    }
}

/// Decode up to `max_frames` stereo frames from in-memory tracker bytes for CLI/test probing.
pub fn probe_memory(
    bytes: &[u8],
    sample_rate: u32,
    max_frames: usize,
) -> Result<usize, TrackerBackendError> {
    let mut backend = XmpBackend::from_bytes(bytes, sample_rate)?;
    let mut total = 0usize;
    let target = max_frames.min(CHUNK_FRAMES * 4);
    let mut left = [0.0_f32; CHUNK_FRAMES];
    let mut right = [0.0_f32; CHUNK_FRAMES];
    while total < target {
        let n = backend.render(&mut left, &mut right);
        if n == 0 {
            break;
        }
        total += n.min(target - total);
    }
    Ok(total)
}

/// Construct, use, and drop on the same playback worker thread.
pub struct XmpBackend {
    handle: XmpHandle,
    metadata: TrackerMetadata,
    output_rate: u32,
    internal_rate: u32,
    ended: bool,
    last_mix: Option<LiveMixState>,
    interleaved: Vec<i16>,
    scratch_l: Vec<f32>,
    scratch_r: Vec<f32>,
    resampler: LinearResampler,
    _owner_thread: PhantomData<Rc<()>>,
}

impl XmpBackend {
    pub fn from_bytes(bytes: &[u8], sample_rate: u32) -> Result<Self, TrackerBackendError> {
        let _validated = validate_tracker_sample_rate(sample_rate)?;
        let internal_rate = if sample_rate > 48_000 && sample_rate.is_multiple_of(44_100) {
            44_100
        } else {
            sample_rate.min(XMP_MAX_SRATE.min(48_000))
        };
        let handle = XmpHandle::create(bytes, internal_rate as i32)?;
        let raw = handle.ptr.as_ptr();
        // SAFETY: `raw` is a valid initialized `ModtrakXmpState`.
        let metadata = unsafe {
            let num_smp = modtrak_xmp_num_samples(raw).max(0);
            let num_ins = modtrak_xmp_num_instruments(raw).max(0);
            let num_sub = modtrak_xmp_num_subsongs(raw).max(0);
            let samples = (0..num_smp)
                .map(|i| read_c_str(modtrak_xmp_sample_name(raw, i)))
                .collect();
            let instruments = (0..num_ins)
                .map(|i| read_c_str(modtrak_xmp_instrument_name(raw, i)))
                .collect();
            let subsongs = (0..num_sub)
                .map(|i| {
                    if i == 0 {
                        String::new()
                    } else {
                        format!("Subsong {}", i + 1)
                    }
                })
                .collect();
            let mut extra = TrackerExtraMetadata::default();
            if let Some(parsed) = format_info::parse_tracker_headers(bytes) {
                format_info::merge_extra(&mut extra, parsed.extra);
            }
            let dur_ms = modtrak_xmp_duration_ms(raw);
            if dur_ms > 0 {
                extra.duration_seconds = Some(f64::from(dur_ms) / 1000.0);
            }
            TrackerMetadata {
                engine: TrackerBackendId::LibXmp,
                title: read_c_str(modtrak_xmp_title(raw)),
                format: read_c_str(modtrak_xmp_format(raw)),
                channels: usize::try_from(modtrak_xmp_num_channels(raw)).unwrap_or(0),
                samples,
                instruments,
                subsongs,
                channel_names: Vec::new(),
                pattern_names: Vec::new(),
                patterns: usize::try_from(modtrak_xmp_num_patterns(raw)).unwrap_or(0),
                orders: usize::try_from(modtrak_xmp_num_orders(raw)).unwrap_or(0),
                extra,
            }
        };
        Ok(Self {
            handle,
            metadata,
            output_rate: sample_rate,
            internal_rate,
            ended: false,
            last_mix: None,
            interleaved: vec![0_i16; CHUNK_FRAMES * 2],
            scratch_l: vec![0.0_f32; CHUNK_FRAMES],
            scratch_r: vec![0.0_f32; CHUNK_FRAMES],
            resampler: LinearResampler::with_capacity(CHUNK_FRAMES * 2),
            _owner_thread: PhantomData,
        })
    }

    fn render_internal(&mut self, frames: usize) -> (usize, bool) {
        if self.ended || frames == 0 {
            return (0, true);
        }
        let needed = frames * 2;
        if self.interleaved.len() < needed {
            self.interleaved.resize(needed, 0);
        }
        let mut ended_flag: c_int = 0;
        // SAFETY: `self.handle.ptr` and `self.interleaved` are valid for `frames * 2` i16s.
        let rendered = unsafe {
            modtrak_xmp_render_i16(
                self.handle.ptr.as_ptr(),
                self.interleaved.as_mut_ptr(),
                frames as c_int,
                &mut ended_flag,
            )
        };
        let count = usize::try_from(rendered).unwrap_or(0).min(frames);
        let ended = count == 0 || ended_flag != 0;
        if ended {
            self.ended = true;
        }
        (count, ended)
    }
}

impl TrackerBackend for XmpBackend {
    fn backend_id(&self) -> TrackerBackendId {
        TrackerBackendId::LibXmp
    }

    fn metadata(&self) -> &TrackerMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        if self.internal_rate == self.output_rate {
            if self.ended {
                return 0;
            }
            let (count, _ended) = self.render_internal(CHUNK_FRAMES);
            deinterleave_i16_to_f32_stereo(
                &self.interleaved[..count * 2],
                &mut left[..count],
                &mut right[..count],
            );
            return count;
        }

        // Upsample linearly when output_rate > 48 kHz (libxmp caps at 49,170 Hz).
        let step = f64::from(self.internal_rate) / f64::from(self.output_rate);
        let mut produced = 0usize;
        while produced < CHUNK_FRAMES {
            produced +=
                self.resampler
                    .resample(&mut left[produced..], &mut right[produced..], step);
            if produced >= CHUNK_FRAMES {
                break;
            }
            let (count, _ended) = self.render_internal(CHUNK_FRAMES);
            if count == 0 {
                break;
            }
            deinterleave_i16_to_f32_stereo(
                &self.interleaved[..count * 2],
                &mut self.scratch_l[..count],
                &mut self.scratch_r[..count],
            );
            self.resampler
                .push_planar(&self.scratch_l[..count], &self.scratch_r[..count]);
            if !self.resampler.has_pair() {
                break;
            }
        }
        if produced > 0 {
            let sep = self
                .last_mix
                .as_ref()
                .map_or(100, |m| m.dsp.stereo_separation);
            if sep > 100 {
                apply_stereo_separation(&mut left[..produced], &mut right[..produced], sep);
            }
        }
        produced
    }

    fn seek(
        &mut self,
        seconds: f64,
        _progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Result<f64, TrackerBackendError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(TrackerBackendError::InvalidSeek);
        }
        let ms = (seconds * 1000.0).round().min(c_int::MAX as f64) as c_int;
        // SAFETY: `self.handle.ptr` is valid.
        let actual_ms = unsafe { modtrak_xmp_seek_ms(self.handle.ptr.as_ptr(), ms) };
        if actual_ms < 0 {
            return Err(TrackerBackendError::InvalidSeek);
        }
        self.ended = false;
        self.resampler.clear();
        Ok(f64::from(actual_ms) / 1000.0)
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, TrackerBackendError> {
        let idx = c_int::try_from(index).map_err(|_| TrackerBackendError::InvalidSubsong(index))?;
        // SAFETY: `self.handle.ptr` is valid.
        let actual_ms = unsafe { modtrak_xmp_select_subsong(self.handle.ptr.as_ptr(), idx) };
        if actual_ms < 0 {
            return Err(TrackerBackendError::InvalidSubsong(index));
        }
        self.ended = false;
        self.resampler.clear();
        Ok(f64::from(actual_ms) / 1000.0)
    }

    fn duration_seconds(&mut self) -> Option<f64> {
        // SAFETY: `self.handle.ptr` is valid.
        let ms = unsafe { modtrak_xmp_duration_ms(self.handle.ptr.as_ptr()) };
        (ms >= 0).then(|| f64::from(ms) / 1000.0)
    }

    fn position(&mut self) -> TrackerPosition {
        let mut time_ms: c_int = 0;
        let mut order: c_int = 0;
        let mut pattern: c_int = 0;
        let mut row: c_int = 0;
        let mut speed: c_int = 0;
        let mut bpm: c_int = 0;
        let mut playing_channels: c_int = 0;
        let mut global_volume: c_int = -1;
        let mut channel_vu = [0_u8; 64];
        let vu_len = self.metadata.channels.min(channel_vu.len());
        // SAFETY: All pointers are valid and `channel_vu` has length 64.
        unsafe {
            modtrak_xmp_position(
                self.handle.ptr.as_ptr(),
                &mut time_ms,
                &mut order,
                &mut pattern,
                &mut row,
                &mut speed,
                &mut bpm,
                &mut playing_channels,
                &mut global_volume,
                channel_vu.as_mut_ptr(),
                vu_len as c_int,
            );
        }
        TrackerPosition {
            seconds: f64::from(time_ms.max(0)) / 1000.0,
            order,
            pattern,
            row,
            speed,
            tempo: bpm,
            playing_channels,
            global_volume: u16::try_from(global_volume).ok(),
            channel_vu,
            channel_vu_left: channel_vu,
            channel_vu_right: channel_vu,
            has_stereo_vu: false,
            channel_vu_len: vu_len as u8,
        }
    }

    fn viewport(&mut self, request: TrackerRequest, generation: u64) -> TrackerViewport {
        let raw = self.handle.ptr.as_ptr();
        let order_count = self.metadata.orders;
        let orders = (request.order_start
            ..request
                .order_start
                .saturating_add(request.order_len)
                .min(order_count))
            .filter_map(|index| {
                let order = c_int::try_from(index).ok()?;
                // SAFETY: `raw` is valid.
                let pattern = unsafe { modtrak_xmp_order_pattern(raw, order) };
                (pattern >= 0).then(|| OrderRef {
                    index,
                    pattern: usize::try_from(pattern).ok(),
                })
            })
            .collect();

        let mut rows = Vec::new();
        let mut selected_row_count = None;
        let resolved_pattern = request
            .raw_pattern
            .and_then(|pat| (pat < self.metadata.patterns).then(|| c_int::try_from(pat).ok()).flatten())
            .or_else(|| {
                c_int::try_from(request.order).ok().and_then(|order| {
                    // SAFETY: `raw` is valid.
                    let pat = unsafe { modtrak_xmp_order_pattern(raw, order) };
                    (pat >= 0).then_some(pat)
                })
            });
        if let Some(pattern) = resolved_pattern
            && pattern >= 0
        {
            // SAFETY: `raw` is valid.
            let row_count =
                usize::try_from(unsafe { modtrak_xmp_pattern_rows(raw, pattern) }).unwrap_or(0);
            selected_row_count = Some(row_count);
            let mut cell_buf = [0 as c_char; 32];
            for row in request.first_row
                ..request
                    .first_row
                    .saturating_add(request.rows)
                    .min(row_count)
            {
                    let Some(row_i32) = c_int::try_from(row).ok() else {
                        continue;
                    };
                    let mut cells = Vec::new();
                    for channel in request.first_channel
                        ..request
                            .first_channel
                            .saturating_add(request.channels)
                            .min(self.metadata.channels)
                    {
                        let Some(ch_i32) = c_int::try_from(channel).ok() else {
                            break;
                        };
                        // SAFETY: `raw` and `cell_buf` are valid.
                        unsafe {
                            modtrak_xmp_format_cell(
                                raw,
                                pattern,
                                row_i32,
                                ch_i32,
                                cell_buf.as_mut_ptr(),
                                cell_buf.len() as c_int,
                            );
                        }
                        // SAFETY: `modtrak_xmp_format_cell` always NUL-terminates `cell_buf`.
                        cells.push(unsafe { read_c_str(cell_buf.as_ptr()) });
                    }
                    let globals = if request.globals {
                        let mut all = Vec::with_capacity(self.metadata.channels);
                        for channel in 0..self.metadata.channels {
                            let Some(ch_i32) = c_int::try_from(channel).ok() else {
                                break;
                            };
                            // SAFETY: `raw` and `cell_buf` are valid.
                            unsafe {
                                modtrak_xmp_format_cell(
                                    raw,
                                    pattern,
                                    row_i32,
                                    ch_i32,
                                    cell_buf.as_mut_ptr(),
                                    cell_buf.len() as c_int,
                                );
                            }
                            // SAFETY: `modtrak_xmp_format_cell` always NUL-terminates `cell_buf`.
                            all.push(unsafe { read_c_str(cell_buf.as_ptr()) });
                        }
                        modtrak_audio_core::effects::row_globals(
                            all.iter().map(String::as_str),
                            &self.metadata.extra.format_short,
                        )
                    } else {
                        String::new()
                    };
                    rows.push(OrderRow {
                        order: request.order,
                        row,
                        cells,
                        globals,
                    });
                }
            }
        TrackerViewport {
            generation,
            request,
            orders,
            order_count,
            row_count: selected_row_count,
            rows,
            audible: None,
        }
    }

    fn apply_live_mix(&mut self, mix: &LiveMixState) {
        if self
            .last_mix
            .as_ref()
            .is_some_and(|prev| prev.revision == mix.revision)
        {
            return;
        }
        let raw = self.handle.ptr.as_ptr();
        let prev = self.last_mix.as_ref();
        let ch_count = self.metadata.channels.min(mix.channels.len());
        for ch in 0..ch_count {
            let muted = mix.is_channel_muted(ch);
            let prev_muted = prev.is_some_and(|p| p.is_channel_muted(ch));
            if prev.is_none() || muted != prev_muted {
                // SAFETY: `raw` is exclusively owned and valid.
                unsafe { modtrak_xmp_set_channel_mute(raw, ch as c_int, c_int::from(muted)) };
            }
            let vol = (mix.channels[ch].volume.clamp(0.0, 1.0) * 100.0).round() as c_int;
            let prev_vol = prev.map_or(100, |p| {
                (p.channels[ch].volume.clamp(0.0, 1.0) * 100.0).round() as c_int
            });
            if prev.is_none() || vol != prev_vol {
                // SAFETY: `raw` is exclusively owned and valid.
                unsafe { modtrak_xmp_set_channel_vol(raw, ch as c_int, vol) };
            }
            let pan = mix.channels[ch].pan.map_or(-1, |p| {
                ((p.clamp(-1.0, 1.0) * 0.5 + 0.5) * 255.0).round() as c_int
            });
            let prev_pan = prev.map_or(-1, |p| {
                p.channels[ch].pan.map_or(-1, |pv| {
                    ((pv.clamp(-1.0, 1.0) * 0.5 + 0.5) * 255.0).round() as c_int
                })
            });
            if prev.is_none() || pan != prev_pan {
                // SAFETY: `raw` is exclusively owned and valid.
                unsafe { modtrak_xmp_set_channel_pan(raw, ch as c_int, pan) };
            }
        }
        let inst_count = if !self.metadata.instruments.is_empty() {
            self.metadata.instruments.len()
        } else {
            self.metadata.samples.len()
        };
        for idx in 0..inst_count {
            let muted = mix.muted_instruments.get(idx).copied().unwrap_or(false);
            let prev_muted = prev
                .and_then(|p| p.muted_instruments.get(idx).copied())
                .unwrap_or(false);
            if muted != prev_muted {
                // SAFETY: `raw` is exclusively owned and valid.
                unsafe { modtrak_xmp_set_instrument_mute(raw, idx as c_int, c_int::from(muted)) };
            }
        }
        let prev_tempo = prev.map_or(1.0, |p| p.tempo_factor);
        if (mix.tempo_factor - prev_tempo).abs() > 1e-4 {
            // SAFETY: `raw` is valid.
            unsafe { modtrak_xmp_set_tempo_factor(raw, mix.tempo_factor.clamp(0.25, 4.0)) };
        }
        let dsp = &mix.dsp;
        let dsp_changed =
            prev.is_none_or(|p| p.dsp != *dsp || (p.pitch_factor - mix.pitch_factor).abs() > 1e-4);
        if dsp_changed {
            let interp = match dsp.interpolation {
                InterpolationMode::None => 0,
                InterpolationMode::Linear => 1,
                InterpolationMode::Auto | InterpolationMode::Cubic | InterpolationMode::Sinc8 => 2,
            };
            let mix_pct = c_int::from(dsp.stereo_separation.min(100));
            let amiga_a500 = match dsp.amiga_filter {
                AmigaFilterMode::Auto => -1,
                AmigaFilterMode::A500 => 1,
                AmigaFilterMode::Off | AmigaFilterMode::A1200 | AmigaFilterMode::Unfiltered => 0,
            };
            let led_mode = match dsp.led_filter {
                LedFilterMode::Auto => 0,
                LedFilterMode::On => 1,
                LedFilterMode::Off => 2,
            };
            let timing_mode = match dsp.timing {
                TimingMode::Auto => 0,
                TimingMode::PalCia => 1,
                TimingMode::PalVblank => 2,
                TimingMode::NtscCia => 3,
                TimingMode::NtscVblank => 4,
            };
            let loop_target = match dsp.loop_policy {
                LoopEndPolicy::Stop => 1,
                LoopEndPolicy::LoopOnceFade => i32::from(dsp.loop_count.clamp(1, 10)) + 1,
                LoopEndPolicy::LoopForever => 0,
            };
            // SAFETY: `raw` is valid.
            unsafe {
                modtrak_xmp_set_dsp(
                    raw,
                    interp,
                    mix_pct,
                    amiga_a500,
                    led_mode,
                    timing_mode,
                    mix.pitch_factor.clamp(0.25, 4.0),
                    loop_target,
                );
            }
        }
        self.last_mix = Some(mix.clone());
    }

    fn set_repeat_count(&mut self, count: i32) -> Result<(), TrackerBackendError> {
        let mut mix = self.last_mix.clone().unwrap_or_default();
        mix.dsp.loop_policy = if count < 0 {
            LoopEndPolicy::LoopForever
        } else if count == 0 {
            LoopEndPolicy::Stop
        } else {
            LoopEndPolicy::LoopOnceFade
        };
        mix.revision = mix.revision.wrapping_add(1);
        self.apply_live_mix(&mix);
        Ok(())
    }

    fn row_triggers(&mut self, order: usize, row: usize) -> RowTriggerSummary {
        let mut summary = RowTriggerSummary::default();
        let (Ok(o), Ok(r)) = (c_int::try_from(order), c_int::try_from(row)) else {
            return summary;
        };
        let mut raw = [ModtrakXmpTrigger::default(); 16];
        // SAFETY: `self.handle` is valid and `raw` has capacity 16.
        let n = unsafe {
            modtrak_xmp_row_triggers(
                self.handle.ptr.as_ptr(),
                o,
                r,
                raw.as_mut_ptr(),
                raw.len() as c_int,
            )
        };
        let count = usize::try_from(n).unwrap_or(0).min(summary.items.len());
        for (item, raw_item) in summary.items.iter_mut().zip(&raw).take(count) {
            *item = RowTrigger {
                channel: raw_item.channel,
                midi_pitch: raw_item.midi_pitch,
                inst_id: raw_item.inst_id,
            };
        }
        summary.count = count as u8;
        summary
    }

    fn seek_order_row(&mut self, order: usize, row: usize) -> Result<f64, TrackerBackendError> {
        let o = c_int::try_from(order).map_err(|_| TrackerBackendError::InvalidSeek)?;
        let r = c_int::try_from(row).map_err(|_| TrackerBackendError::InvalidSeek)?;
        // SAFETY: `self.handle` is valid.
        let ms = unsafe { modtrak_xmp_seek_order_row(self.handle.ptr.as_ptr(), o, r) };
        if ms < 0 {
            return Err(TrackerBackendError::InvalidSeek);
        }
        self.ended = false;
        self.resampler.clear();
        Ok(f64::from(ms) / 1000.0)
    }

    fn copy_channel_scopes(&mut self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let cap = c_int::try_from(out.len()).unwrap_or(0);
        if cap <= 0 {
            return 0;
        }
        // SAFETY: `out` is contiguous `[f32; CHANNEL_SCOPE_SAMPLES]` slices of length `cap`.
        let n = unsafe {
            modtrak_xmp_copy_scopes(
                self.handle.ptr.as_ptr(),
                out.as_mut_ptr().cast::<f32>(),
                cap,
            )
        };
        usize::try_from(n).unwrap_or(0)
    }

    fn channel_telemetry(
        &mut self,
        out: &mut [modtrak_audio_core::tracker::ChannelTelemetry],
    ) -> usize {
        let cap = out.len().min(64);
        if cap == 0 {
            return 0;
        }
        let mut raw = [ModtrakXmpTel::default(); 64];
        // SAFETY: `raw` has 64 elements >= `cap`.
        let n = unsafe {
            modtrak_xmp_telemetry(self.handle.ptr.as_ptr(), raw.as_mut_ptr(), cap as c_int)
        };
        let count = usize::try_from(n).unwrap_or(0).min(cap);
        for i in 0..count {
            let r = raw[i];
            out[i] = modtrak_audio_core::tracker::ChannelTelemetry {
                active: r.active != 0,
                note: (r.note > 0).then_some(r.note),
                instrument: Some(r.instrument),
                sample: Some(r.sample),
                volume: r.volume,
                pan: r.pan,
                frequency_hz: (r.frequency_hz > 0).then_some(r.frequency_hz),
                effect_cmd: r.effect_cmd,
                effect_param: r.effect_param,
                nna_voices: r.nna_voices,
            };
        }
        count
    }
}

fn convert_env(raw: &ModtrakXmpEnv) -> Option<modtrak_audio_core::assets::Envelope> {
    let enabled = (raw.flg & 1) != 0;
    let npt = usize::try_from(raw.npt).unwrap_or(0).min(32);
    if !enabled && npt == 0 {
        return None;
    }
    let mut points = Vec::with_capacity(npt);
    for i in 0..npt {
        points.push(modtrak_audio_core::assets::EnvelopePoint {
            tick: raw.data[i * 2].max(0) as u16,
            value: raw.data[i * 2 + 1],
        });
    }
    let sustain = ((raw.flg & 2) != 0).then(|| {
        let s = usize::try_from(raw.sus).unwrap_or(0);
        let e = usize::try_from(raw.sue).unwrap_or(s);
        (s, e)
    });
    let loop_range = ((raw.flg & 4) != 0).then(|| {
        let s = usize::try_from(raw.lps).unwrap_or(0);
        let e = usize::try_from(raw.lpe).unwrap_or(s);
        (s, e)
    });
    Some(modtrak_audio_core::assets::Envelope {
        enabled,
        sustain,
        loop_range,
        carry: (raw.flg & 32) != 0,
        is_filter: (raw.flg & 8) != 0,
        points,
    })
}

/// Extract decoded PCM samples, envelopes, keymaps, and song message from module bytes.
pub fn extract_assets_from_bytes(bytes: &[u8]) -> Option<modtrak_audio_core::assets::ModuleAssets> {
    use modtrak_audio_core::assets::{InstrumentAsset, LoopMode, ModuleAssets, SampleAsset};
    if bytes.is_empty() {
        return None;
    }
    let size = c_long::try_from(bytes.len()).ok()?;
    // SAFETY: `bytes` is valid and non-empty during `modtrak_xmp_open_inspect`.
    let raw = unsafe { modtrak_xmp_open_inspect(bytes.as_ptr().cast::<c_void>(), size) };
    let ptr = NonNull::new(raw)?;

    let result = unsafe {
        let st = ptr.as_ptr();
        let title = read_c_str(modtrak_xmp_title(st));
        let song_message = read_c_str(modtrak_xmp_comment(st)).replace('\r', "\n");
        let num_smp = modtrak_xmp_num_samples(st).max(0);
        let num_ins = modtrak_xmp_num_instruments(st).max(0);

        let mut samples = Vec::with_capacity(num_smp as usize);
        let mut name_lines = Vec::new();
        for i in 0..num_smp {
            let name = read_c_str(modtrak_xmp_sample_name(st, i));
            if !name.trim().is_empty() {
                name_lines.push(format!("{:02}: {}", i + 1, name));
            }
            let mut info = ModtrakXmpSampleInfo::default();
            let ok = modtrak_xmp_sample_info(st, i, &mut info) == 0;
            let len = if ok {
                info.len_frames.clamp(0, 4_000_000) as usize
            } else {
                0
            };
            let mut pcm = vec![0.0_f32; len];
            if len > 0 {
                let copied = modtrak_xmp_copy_sample_pcm(st, i, pcm.as_mut_ptr(), len as c_int);
                pcm.truncate(copied.max(0) as usize);
            }
            let loop_mode = if (info.flags & (1 << 2)) != 0 {
                LoopMode::PingPong
            } else if (info.flags & (1 << 1)) != 0 {
                LoopMode::Forward
            } else {
                LoopMode::None
            };
            samples.push(SampleAsset {
                index: i as usize,
                name,
                pcm_mono: pcm,
                orig_bits: if (info.flags & 1) != 0 { 16 } else { 8 },
                c5_speed: info.c5_speed.max(4000) as u32,
                finetune: info.finetune.clamp(-128, 127) as i8,
                relative_note: info.rel_note.clamp(-128, 127) as i8,
                default_vol: info.def_vol.clamp(0, 64) as u8,
                default_pan: (info.def_pan >= 0).then(|| info.def_pan.clamp(0, 255) as u8),
                loop_mode,
                loop_start: info.loop_start.max(0) as usize,
                loop_end: info.loop_end.max(0) as usize,
                sustain_mode: if (info.flags & (1 << 6)) != 0 {
                    LoopMode::PingPong
                } else if (info.flags & (1 << 5)) != 0 {
                    LoopMode::Forward
                } else {
                    LoopMode::None
                },
                sustain_start: 0,
                sustain_end: 0,
            });
        }

        let mut instruments = Vec::with_capacity(num_ins as usize);
        for i in 0..num_ins {
            let name = read_c_str(modtrak_xmp_instrument_name(st, i));
            let mut info = ModtrakXmpInstInfo::default();
            let ok = modtrak_xmp_inst_info(st, i, &mut info) == 0;
            let keymap = if ok {
                (0..120)
                    .map(|k| (info.map_ins[k], info.map_xpo[k]))
                    .collect()
            } else {
                Vec::new()
            };
            instruments.push(InstrumentAsset {
                index: i as usize,
                name,
                fadeout: if ok { info.fadeout.max(0) as u16 } else { 0 },
                nna: ok.then(|| info.nna.clamp(0, 3) as u8),
                filter_cutoff: (ok && info.ifc > 0).then(|| info.ifc.clamp(0, 127) as u8),
                filter_q: (ok && info.ifr > 0).then(|| info.ifr.clamp(0, 127) as u8),
                vol_env: ok.then(|| convert_env(&info.vol_env)).flatten(),
                pan_env: ok.then(|| convert_env(&info.pan_env)).flatten(),
                pitch_env: ok.then(|| convert_env(&info.pitch_env)).flatten(),
                keymap,
            });
        }

        ModuleAssets {
            title,
            samples,
            instruments,
            song_message,
            sample_name_message: name_lines.join("\n"),
        }
    };

    // SAFETY: `ptr` came from `modtrak_xmp_open_inspect` and is freed once.
    unsafe { modtrak_xmp_close_inspect(ptr.as_ptr()) };
    Some(result)
}

unsafe extern "C" {
    fn modtrak_xmp_depack(
        data: *const u8,
        len: usize,
        filename: *const c_char,
        max_out: usize,
        out_data: *mut *mut u8,
        out_len: *mut usize,
    ) -> c_int;
    fn modtrak_xmp_free_bytes(ptr: *mut u8);
}

pub fn depack_in_memory(bytes: &[u8], filename: Option<&str>, max_out: usize) -> Option<Vec<u8>> {
    if bytes.is_empty() || max_out == 0 {
        return None;
    }
    let cname = filename.and_then(|s| std::ffi::CString::new(s).ok());
    let name_ptr = cname.as_ref().map_or(std::ptr::null(), |c| c.as_ptr());
    let mut out_ptr: *mut u8 = std::ptr::null_mut();
    let mut out_len: usize = 0;
    // SAFETY: `bytes` is valid for `bytes.len()`; `out_ptr` / `out_len` are valid out-params.
    let rc = unsafe {
        modtrak_xmp_depack(
            bytes.as_ptr(),
            bytes.len(),
            name_ptr,
            max_out,
            &mut out_ptr,
            &mut out_len,
        )
    };
    if rc != 0 || out_ptr.is_null() || out_len == 0 || out_len > max_out {
        if !out_ptr.is_null() {
            // SAFETY: `out_ptr` was allocated by `modtrak_xmp_depack`.
            unsafe { modtrak_xmp_free_bytes(out_ptr) };
        }
        return None;
    }
    // SAFETY: `out_ptr` holds `out_len` initialized bytes allocated by `modtrak_xmp_depack`.
    let out = unsafe { std::slice::from_raw_parts(out_ptr, out_len) }.to_vec();
    // SAFETY: `out_ptr` is freed once after copying.
    unsafe { modtrak_xmp_free_bytes(out_ptr) };
    Some(out)
}
