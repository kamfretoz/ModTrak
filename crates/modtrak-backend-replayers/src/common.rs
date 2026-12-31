use std::{
    collections::VecDeque,
    ffi::{CStr, c_char, c_void},
    ptr::NonNull,
    sync::MutexGuard,
};

use modtrak_audio_core::{
    CHUNK_FRAMES, LinearResampler, TrackerBackendId, TrackerDspConfig, apply_stereo_separation,
    assets::LoopMode,
    format_info, sanitize_stereo_pcm,
    tracker::{
        CHANNEL_SCOPE_SAMPLES, ChannelTelemetry, LiveMixState, MAX_TRACKER_CHANNELS, OrderRef,
        OrderRow, RowTrigger, RowTriggerSummary, TrackerBackend, TrackerBackendError,
        TrackerExtraMetadata, TrackerMetadata, TrackerPosition, TrackerRequest, TrackerViewport,
        validate_tracker_sample_rate,
    },
};

const MAX_AUDITION_VOICES: usize = 8;
const MAX_AUDITION_SAMPLE_FRAMES: usize = 4_000_000;
const MAX_DISCOVERED_SUBSONGS: usize = 64;

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct ModtrakAuthMeta {
    pub title: [c_char; 128],
    pub format: [c_char; 128],
    pub channels: u32,
    pub samples: u32,
    pub instruments: u32,
    pub patterns: u32,
    pub orders: u32,
}

impl Default for ModtrakAuthMeta {
    fn default() -> Self {
        Self {
            title: [0; 128],
            format: [0; 128],
            channels: 0,
            samples: 0,
            instruments: 0,
            patterns: 0,
            orders: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct ModtrakAuthPos {
    pub order: i32,
    pub pattern: i32,
    pub row: i32,
    pub speed: i32,
    pub tempo: i32,
    pub playing_channels: i32,
    pub global_volume: i32,
    pub channel_vu: [u8; 64],
    pub channel_vu_len: u8,
    pub ended: u8,
}

impl Default for ModtrakAuthPos {
    fn default() -> Self {
        Self {
            order: 0,
            pattern: 0,
            row: 0,
            speed: 0,
            tempo: 0,
            playing_channels: 0,
            global_volume: -1,
            channel_vu: [0; 64],
            channel_vu_len: 0,
            ended: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct ModtrakAuthCell {
    pub note: u16,
    pub sample: u8,
    pub vol_cmd: u8,
    pub vol_param: u8,
    pub eff_char: u8,
    pub eff_param: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct ModtrakAuthSampleInfo {
    pub data: *const c_void,
    pub length: u32,
    pub loop_start: u32,
    pub loop_end: u32,
    pub c5_speed: u32,
    pub relative_note: i8,
    pub finetune: i8,
    pub format: u8,
    pub loop_mode: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct ModtrakAuthChannelTelemetry {
    pub active: u8,
    pub has_note: u8,
    pub note: u8,
    pub volume: u8,
    pub pan: u8,
    pub effect_cmd: u8,
    pub effect_param: u8,
    pub nna_voices: u8,
    pub instrument: u16,
    pub sample: u16,
}

impl Default for ModtrakAuthSampleInfo {
    fn default() -> Self {
        Self {
            data: std::ptr::null(),
            length: 0,
            loop_start: 0,
            loop_end: 0,
            c5_speed: 8_363,
            relative_note: 0,
            finetune: 0,
            format: 0,
            loop_mode: 0,
        }
    }
}

pub(crate) trait EngineFfi {
    type State;

    const BACKEND_ID: TrackerBackendId;
    const ENGINE_LABEL: &'static str;

    fn native_sample_rate(requested: u32) -> u32;
    fn try_lock() -> Option<MutexGuard<'static, ()>>;

    unsafe fn open(data: *const u8, len: usize, sample_rate: u32) -> *mut Self::State;
    unsafe fn close(st: *mut Self::State);
    unsafe fn render(
        st: *mut Self::State,
        out_l: *mut f32,
        out_r: *mut f32,
        frames: usize,
        out_ended: *mut u8,
    ) -> usize;
    unsafe fn meta(st: *const Self::State, out_meta: *mut ModtrakAuthMeta);
    unsafe fn pos(st: *const Self::State, out_pos: *mut ModtrakAuthPos);
    unsafe fn order_pattern(st: *const Self::State, order: i32) -> i32;
    unsafe fn pattern_rows(st: *const Self::State, pattern: i32) -> i32;
    unsafe fn cell(
        st: *const Self::State,
        pattern: i32,
        row: i32,
        channel: i32,
        out_cell: *mut ModtrakAuthCell,
    );
    unsafe fn set_channel_mix(
        _st: *mut Self::State,
        _channel: i32,
        _mute: i32,
        _vol: f32,
        _pan: f32,
    ) {
    }
    unsafe fn set_instrument_mute(_st: *mut Self::State, _idx: i32, _mute: i32) {}
    unsafe fn set_dsp(
        _st: *mut Self::State,
        _dsp: &TrackerDspConfig,
        _tempo_factor: f64,
        _pitch_factor: f64,
    ) {
    }
    unsafe fn seek_order_row(_st: *mut Self::State, _order: i32, _row: i32) -> i32 {
        -1
    }
    unsafe fn copy_scopes(_st: *mut Self::State, _out: *mut f32, _max_ch: i32) -> i32 {
        0
    }
    unsafe fn sample_info(
        _st: *const Self::State,
        _instrument: i32,
        _note: i32,
        _out: *mut ModtrakAuthSampleInfo,
    ) -> i32 {
        0
    }
    unsafe fn channel_telemetry(
        _st: *const Self::State,
        _out: *mut ModtrakAuthChannelTelemetry,
        _max_ch: i32,
    ) -> i32 {
        0
    }
}

fn read_c_char_buf(buf: &[c_char; 128]) -> String {
    let bytes: &[u8] =
        // SAFETY: `c_char` and `u8` have the same size and alignment; inspecting for NUL.
        unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), buf.len()) };
    if let Some(nul) = bytes.iter().position(|&b| b == 0) {
        String::from_utf8_lossy(&bytes[..nul]).trim_end().to_owned()
    } else {
        // SAFETY: Fallback bounded NUL search if truncated, guaranteed non-null slice above.
        let _ = CStr::from_bytes_until_nul;
        String::from_utf8_lossy(bytes).trim_end().to_owned()
    }
}

fn format_note(note: u16) -> String {
    const NAMES: [&str; 12] = [
        "C-", "C#", "D-", "D#", "E-", "F-", "F#", "G-", "G#", "A-", "A#", "B-",
    ];
    match note {
        0 => "...".to_owned(),
        1..=120 => {
            let n = usize::from(note - 1);
            let oct = (n / 12).min(9);
            let semi = n % 12;
            format!("{}{}", NAMES[semi], oct)
        }
        121 => "===".to_owned(),
        122 => "^^^".to_owned(),
        123 => "~~~".to_owned(),
        _ => "???".to_owned(),
    }
}

fn format_cell(cell: ModtrakAuthCell) -> String {
    let note = format_note(cell.note);
    let ins = if cell.sample > 0 {
        format!("{:02X}", cell.sample)
    } else {
        "..".to_owned()
    };
    let vol = match cell.vol_cmd {
        0 => "...".to_owned(),
        c if c.is_ascii_graphic() => format!("{}{:02X}", char::from(c), cell.vol_param),
        _ => "...".to_owned(),
    };
    let fx = if cell.eff_char != 0 {
        let ch = if cell.eff_char.is_ascii_graphic() {
            char::from(cell.eff_char)
        } else {
            '?'
        };
        format!("{ch}{:02X}", cell.eff_param)
    } else {
        "...".to_owned()
    };
    format!("{note} {ins} {vol} {fx}")
}

fn is_break_effect(backend: TrackerBackendId, eff_char: u8) -> bool {
    match backend {
        TrackerBackendId::ProTracker2 | TrackerBackendId::FastTracker2 => eff_char == b'D',
        TrackerBackendId::ScreamTracker3 | TrackerBackendId::ImpulseTracker2 => eff_char == b'C',
        TrackerBackendId::OpenMpt | TrackerBackendId::LibXmp => false,
    }
}

fn bcd_to_row(param: u8) -> usize {
    let tens = usize::from(param >> 4);
    let ones = usize::from(param & 0x0F);
    tens.saturating_mul(10).saturating_add(ones)
}

fn next_valid_order(valid_pats: &[Option<i32>], start: usize) -> Option<usize> {
    (start..valid_pats.len()).find(|&idx| valid_pats[idx].is_some())
}

fn discover_subsong_orders<E: EngineFfi>(
    ptr: NonNull<E::State>,
    order_count: usize,
    channel_count: usize,
) -> Vec<usize> {
    let ord_len = order_count.min(256);
    if ord_len == 0 {
        return vec![0];
    }
    let ch_count = channel_count.min(MAX_TRACKER_CHANNELS);
    let mut valid_pats: Vec<Option<i32>> = Vec::with_capacity(ord_len);
    let mut row_counts: Vec<usize> = Vec::with_capacity(ord_len);
    for o in 0..ord_len {
        let ok_ord = i32::try_from(o).ok().and_then(|oi| {
            // SAFETY: `ptr` is valid while `&mut self` or probe owns `_lock_guard`.
            let pat = unsafe { E::order_pattern(ptr.as_ptr(), oi) };
            if pat < 0 {
                return None;
            }
            // SAFETY: `ptr` is valid.
            let rows = unsafe { E::pattern_rows(ptr.as_ptr(), pat) };
            (rows > 0).then_some((pat, rows as usize))
        });
        if let Some((pat, rows)) = ok_ord {
            valid_pats.push(Some(pat));
            row_counts.push(rows);
        } else {
            valid_pats.push(None);
            row_counts.push(0);
        }
    }

    let Some(first_valid) = next_valid_order(&valid_pats, 0) else {
        return vec![0];
    };

    let mut edges: Vec<Vec<usize>> = vec![Vec::new(); ord_len];
    for o in 0..ord_len {
        let Some(pat) = valid_pats[o] else {
            continue;
        };
        let rows = row_counts[o];
        let mut flow_stopped = false;
        for r in 0..rows {
            let mut jump_target: Option<usize> = None;
            let mut has_break = false;
            for c in 0..ch_count {
                let mut cell = ModtrakAuthCell::default();
                // SAFETY: `ptr` is valid and `cell` is stack-allocated.
                unsafe { E::cell(ptr.as_ptr(), pat, r as i32, c as i32, &mut cell) };
                if cell.eff_char == b'B' {
                    jump_target = Some(usize::from(cell.eff_param));
                } else if is_break_effect(E::BACKEND_ID, cell.eff_char) {
                    has_break = true;
                }
            }
            if let Some(target) = jump_target {
                if target < ord_len && valid_pats[target].is_some() {
                    edges[o].push(target);
                }
                flow_stopped = true;
                break;
            }
            if has_break {
                if let Some(next_o) = next_valid_order(&valid_pats, o + 1) {
                    edges[o].push(next_o);
                }
                flow_stopped = true;
                break;
            }
        }
        if !flow_stopped && let Some(next_o) = next_valid_order(&valid_pats, o + 1) {
            edges[o].push(next_o);
        }
    }

    let mut visited = vec![false; ord_len];
    let mut starts = Vec::new();
    let mut queue = VecDeque::new();

    let mut mark_component = |start: usize, visited: &mut [bool]| {
        visited[start] = true;
        queue.push_back(start);
        while let Some(cur) = queue.pop_front() {
            for &nxt in &edges[cur] {
                if !visited[nxt] {
                    visited[nxt] = true;
                    queue.push_back(nxt);
                }
            }
        }
    };

    starts.push(first_valid);
    mark_component(first_valid, &mut visited);
    for o in 0..ord_len {
        if starts.len() >= MAX_DISCOVERED_SUBSONGS {
            break;
        }
        if valid_pats[o].is_some() && !visited[o] {
            starts.push(o);
            mark_component(o, &mut visited);
        }
    }
    starts
}

fn build_order_times<E: EngineFfi>(
    ptr: NonNull<E::State>,
    order_count: usize,
    channel_count: usize,
    start_order: usize,
) -> Vec<Option<f64>> {
    let ord_len = order_count.min(256);
    let mut times = vec![None; ord_len];
    if ord_len == 0 || start_order >= ord_len {
        return times;
    }

    let ch_count = channel_count.min(MAX_TRACKER_CHANNELS);
    let mut valid_pats: Vec<Option<(i32, usize)>> = Vec::with_capacity(ord_len);
    for o in 0..ord_len {
        let entry = i32::try_from(o).ok().and_then(|oi| {
            // SAFETY: `ptr` is valid.
            let pat = unsafe { E::order_pattern(ptr.as_ptr(), oi) };
            if pat < 0 {
                return None;
            }
            // SAFETY: `ptr` is valid.
            let rows = unsafe { E::pattern_rows(ptr.as_ptr(), pat) };
            (rows > 0).then_some((pat, rows as usize))
        });
        valid_pats.push(entry);
    }

    let mut raw_pos = ModtrakAuthPos::default();
    // SAFETY: `ptr` is valid and `raw_pos` is initialized.
    unsafe { E::pos(ptr.as_ptr(), &mut raw_pos) };
    let mut speed = u32::try_from(raw_pos.speed)
        .ok()
        .filter(|&v| v > 0)
        .unwrap_or(6);
    let mut bpm = u32::try_from(raw_pos.tempo)
        .ok()
        .filter(|&v| v >= 32)
        .unwrap_or(125);

    let mut elapsed = 0.0_f64;
    let mut visited = vec![false; ord_len];
    let mut cur_order = start_order;
    let mut entry_row = 0usize;
    let mut steps = 0usize;

    while cur_order < ord_len && steps < ord_len * 2 {
        steps += 1;
        let Some((pat, row_count)) = valid_pats[cur_order] else {
            break;
        };
        if visited[cur_order] {
            break;
        }
        visited[cur_order] = true;
        if entry_row == 0 {
            times[cur_order] = Some(elapsed);
        }

        let mut next_target: Option<(usize, usize)> = None;
        for r in entry_row.min(row_count)..row_count {
            let mut jump_ord: Option<usize> = None;
            let mut break_row: Option<usize> = None;
            for c in 0..ch_count {
                let mut cell = ModtrakAuthCell::default();
                // SAFETY: `ptr` is valid and `cell` is stack-allocated.
                unsafe { E::cell(ptr.as_ptr(), pat, r as i32, c as i32, &mut cell) };
                match E::BACKEND_ID {
                    TrackerBackendId::ProTracker2 | TrackerBackendId::FastTracker2 => {
                        if cell.eff_char == b'F' && cell.eff_param > 0 {
                            if cell.eff_param < 32 {
                                speed = u32::from(cell.eff_param);
                            } else {
                                bpm = u32::from(cell.eff_param);
                            }
                        }
                    }
                    TrackerBackendId::ScreamTracker3 | TrackerBackendId::ImpulseTracker2 => {
                        if cell.eff_char == b'A' && cell.eff_param > 0 {
                            speed = u32::from(cell.eff_param);
                        } else if cell.eff_char == b'T' && cell.eff_param >= 32 {
                            bpm = u32::from(cell.eff_param);
                        }
                    }
                    TrackerBackendId::OpenMpt | TrackerBackendId::LibXmp => {}
                }
                if cell.eff_char == b'B' {
                    jump_ord = Some(usize::from(cell.eff_param));
                } else if is_break_effect(E::BACKEND_ID, cell.eff_char) {
                    break_row = Some(bcd_to_row(cell.eff_param));
                }
            }

            elapsed += (f64::from(speed) * 2.5) / f64::from(bpm.max(32));

            if let Some(j_ord) = jump_ord {
                next_target = Some((j_ord, break_row.unwrap_or(0)));
                break;
            }
            if let Some(b_row) = break_row {
                if let Some(nxt) = next_valid_order(
                    &valid_pats
                        .iter()
                        .map(|v| v.map(|(p, _)| p))
                        .collect::<Vec<_>>(),
                    cur_order + 1,
                ) {
                    next_target = Some((nxt, b_row));
                } else {
                    next_target = Some((ord_len, 0));
                }
                break;
            }
        }

        match next_target {
            Some((nxt_ord, nxt_row)) => {
                cur_order = nxt_ord;
                entry_row = nxt_row;
            }
            None => {
                if let Some(nxt) = (cur_order + 1..ord_len).find(|&idx| valid_pats[idx].is_some()) {
                    cur_order = nxt;
                    entry_row = 0;
                } else {
                    break;
                }
            }
        }
    }

    times
}

fn read_metadata<E: EngineFfi>(
    ptr: NonNull<E::State>,
    bytes: &[u8],
) -> (TrackerMetadata, Vec<usize>) {
    let mut raw = ModtrakAuthMeta::default();
    // SAFETY: `ptr` is valid for reads and `raw` is exclusively owned.
    unsafe { E::meta(ptr.as_ptr(), &mut raw) };
    let channels = usize::try_from(raw.channels).unwrap_or(0);
    let orders = usize::try_from(raw.orders).unwrap_or(0);
    let mut samples = vec![String::new(); usize::try_from(raw.samples).unwrap_or(0)];
    let mut instruments = vec![String::new(); usize::try_from(raw.instruments).unwrap_or(0)];
    let mut extra = TrackerExtraMetadata::default();
    if let Some(parsed) = format_info::parse_tracker_headers(bytes) {
        if samples.len() == parsed.samples.len() && parsed.samples.iter().any(|s| !s.is_empty()) {
            samples = parsed.samples;
        }
        if instruments.len() == parsed.instruments.len()
            && parsed.instruments.iter().any(|s| !s.is_empty())
        {
            instruments = parsed.instruments;
        }
        format_info::merge_extra(&mut extra, parsed.extra);
    }
    let subsong_orders = discover_subsong_orders::<E>(ptr, orders, channels);
    let subsongs = if subsong_orders.len() <= 1 {
        vec!["Default".to_owned()]
    } else {
        subsong_orders
            .iter()
            .enumerate()
            .map(|(i, ord)| format!("Subsong {} (Ord {:02})", i + 1, ord))
            .collect()
    };
    let meta = TrackerMetadata {
        engine: E::BACKEND_ID,
        title: read_c_char_buf(&raw.title),
        format: read_c_char_buf(&raw.format),
        channels,
        samples,
        instruments,
        subsongs,
        channel_names: Vec::new(),
        pattern_names: Vec::new(),
        patterns: usize::try_from(raw.patterns).unwrap_or(0),
        orders,
        extra,
    };
    (meta, subsong_orders)
}

pub(crate) fn probe_engine_memory<E: EngineFfi>(
    bytes: &[u8],
    sample_rate: u32,
) -> Result<TrackerMetadata, TrackerBackendError> {
    if bytes.is_empty() {
        return Err(TrackerBackendError::InvalidModule);
    }
    let _ = validate_tracker_sample_rate(sample_rate)?;
    let native_rate = E::native_sample_rate(sample_rate);
    let _guard = E::try_lock().ok_or(TrackerBackendError::Busy(E::ENGINE_LABEL))?;
    // SAFETY: `bytes` is valid and non-empty while `E::open` executes.
    let raw_ptr = unsafe { E::open(bytes.as_ptr(), bytes.len(), native_rate) };
    let ptr = NonNull::new(raw_ptr).ok_or(TrackerBackendError::InvalidModule)?;
    let (meta, _) = read_metadata::<E>(ptr, bytes);
    // SAFETY: `ptr` was returned by `E::open` and we close it once under `_guard`.
    unsafe { E::close(ptr.as_ptr()) };
    Ok(meta)
}

struct AuditionVoice {
    voice_id: i32,
    pcm_mono: Vec<f32>,
    loop_mode: LoopMode,
    loop_start: usize,
    loop_end: usize,
    pos: f64,
    step: f64,
    volume: f32,
    remaining_frames: usize,
    reverse: bool,
}

pub(crate) struct ReplayerDecoder<E: EngineFfi> {
    ptr: Option<NonNull<E::State>>,
    metadata: TrackerMetadata,
    source_bytes: Vec<u8>,
    subsong_orders: Vec<usize>,
    current_subsong: usize,
    order_times: Vec<Option<f64>>,
    audition_voices: [Option<AuditionVoice>; MAX_AUDITION_VOICES],
    next_voice_id: i32,
    sample_rate: u32,
    native_rate: u32,
    ended: bool,
    played_frames: u64,
    last_mix: Option<LiveMixState>,
    scratch_l: Vec<f32>,
    scratch_r: Vec<f32>,
    resampler: LinearResampler,
    // Kept last so `Drop::drop` runs `E::close()` before releasing the mutex guard.
    _lock_guard: MutexGuard<'static, ()>,
}

impl<E: EngineFfi> Drop for ReplayerDecoder<E> {
    fn drop(&mut self) {
        if let Some(ptr) = self.ptr.take() {
            // SAFETY: `ptr` is exclusively owned by this decoder while `_lock_guard` is held.
            unsafe { E::close(ptr.as_ptr()) };
        }
    }
}

impl<E: EngineFfi> ReplayerDecoder<E> {
    pub(crate) fn open_memory(bytes: &[u8], sample_rate: u32) -> Result<Self, TrackerBackendError> {
        if bytes.is_empty() {
            return Err(TrackerBackendError::InvalidModule);
        }
        let _ = validate_tracker_sample_rate(sample_rate)?;
        let native_rate = E::native_sample_rate(sample_rate);
        let lock_guard = E::try_lock().ok_or(TrackerBackendError::Busy(E::ENGINE_LABEL))?;
        // SAFETY: `bytes` is valid and non-empty during `E::open`.
        let raw_ptr = unsafe { E::open(bytes.as_ptr(), bytes.len(), native_rate) };
        let ptr = NonNull::new(raw_ptr).ok_or(TrackerBackendError::InvalidModule)?;
        let (metadata, subsong_orders) = read_metadata::<E>(ptr, bytes);
        let order_times = build_order_times::<E>(ptr, metadata.orders, metadata.channels, 0);
        Ok(Self {
            ptr: Some(ptr),
            metadata,
            source_bytes: bytes.to_vec(),
            subsong_orders,
            current_subsong: 0,
            order_times,
            audition_voices: std::array::from_fn(|_| None),
            next_voice_id: 1,
            sample_rate,
            native_rate,
            ended: false,
            played_frames: 0,
            last_mix: None,
            scratch_l: vec![0.0; CHUNK_FRAMES],
            scratch_r: vec![0.0; CHUNK_FRAMES],
            resampler: LinearResampler::with_capacity(CHUNK_FRAMES * 2),
            _lock_guard: lock_guard,
        })
    }

    fn has_active_audition(&self) -> bool {
        self.audition_voices.iter().any(Option::is_some)
    }

    fn mix_audition_voices(&mut self, left: &mut [f32], right: &mut [f32], frames: usize) {
        let fade_frames = (self.sample_rate as usize / 25).max(1);
        for slot in &mut self.audition_voices {
            let Some(mut voice) = slot.take() else {
                continue;
            };
            if voice.pcm_mono.is_empty() {
                continue;
            }
            let len = voice.pcm_mono.len();
            let has_loop = voice.loop_mode != LoopMode::None
                && voice.loop_end > voice.loop_start
                && voice.loop_end <= len;
            let mut finished = false;
            for i in 0..frames {
                if voice.remaining_frames == 0 {
                    finished = true;
                    break;
                }
                if has_loop {
                    let ls = voice.loop_start as f64;
                    let le = voice.loop_end as f64;
                    let span = (le - ls).max(1.0);
                    if voice.loop_mode == LoopMode::PingPong {
                        if !voice.reverse && voice.pos >= le {
                            voice.pos = le - (voice.pos - le).min(span);
                            voice.reverse = true;
                        } else if voice.reverse && voice.pos <= ls {
                            voice.pos = ls + (ls - voice.pos).min(span);
                            voice.reverse = false;
                        }
                    } else if voice.pos >= le {
                        voice.pos = ls + ((voice.pos - ls) % span);
                    }
                } else if voice.pos >= (len - 1) as f64 {
                    finished = true;
                    break;
                }

                let i0 = (voice.pos.floor() as usize).min(len - 1);
                let i1 = (i0 + 1).min(len - 1);
                let frac = (voice.pos - i0 as f64) as f32;
                let s = voice.pcm_mono[i0] + (voice.pcm_mono[i1] - voice.pcm_mono[i0]) * frac;
                let env = if voice.remaining_frames <= fade_frames {
                    voice.remaining_frames as f32 / fade_frames as f32
                } else {
                    1.0
                };
                let mono = s * voice.volume * env;
                left[i] += mono;
                right[i] += mono;

                if voice.reverse {
                    voice.pos = (voice.pos - voice.step).max(0.0);
                } else {
                    voice.pos += voice.step;
                }
                voice.remaining_frames -= 1;
            }
            if !finished && voice.remaining_frames > 0 {
                *slot = Some(voice);
            }
        }
    }

    fn render_internal(&mut self, frames: usize) -> usize {
        let Some(ptr) = self.ptr else {
            self.ended = true;
            return 0;
        };
        if self.ended || frames == 0 {
            return 0;
        }
        if self.scratch_l.len() < frames {
            self.scratch_l.resize(frames, 0.0);
            self.scratch_r.resize(frames, 0.0);
        }
        let mut ended_flag: u8 = 0;
        // SAFETY: `ptr` and output slices have length >= `frames`.
        let n = unsafe {
            E::render(
                ptr.as_ptr(),
                self.scratch_l.as_mut_ptr(),
                self.scratch_r.as_mut_ptr(),
                frames,
                &mut ended_flag,
            )
        };
        if ended_flag != 0 || n == 0 {
            self.ended = true;
        }
        n
    }

    fn reopen(&mut self) -> Result<(), TrackerBackendError> {
        if let Some(old) = self.ptr.take() {
            // SAFETY: Closing prior handle under held `_lock_guard`.
            unsafe { E::close(old.as_ptr()) };
        }
        // SAFETY: `self.source_bytes` is valid and non-empty.
        let raw_ptr = unsafe {
            E::open(
                self.source_bytes.as_ptr(),
                self.source_bytes.len(),
                self.native_rate,
            )
        };
        let ptr = NonNull::new(raw_ptr).ok_or(TrackerBackendError::InvalidModule)?;
        self.ptr = Some(ptr);
        self.ended = false;
        self.played_frames = 0;
        self.resampler.clear();
        if let Some(mix) = self.last_mix.take() {
            TrackerBackend::apply_live_mix(self, &mix);
        }
        Ok(())
    }
}

impl<E: EngineFfi> TrackerBackend for ReplayerDecoder<E> {
    fn backend_id(&self) -> TrackerBackendId {
        E::BACKEND_ID
    }

    fn metadata(&self) -> &TrackerMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        if self.native_rate == self.sample_rate {
            let Some(ptr) = self.ptr else {
                self.ended = true;
                return 0;
            };
            let n = if self.ended {
                if !self.has_active_audition() {
                    return 0;
                }
                left.fill(0.0);
                right.fill(0.0);
                CHUNK_FRAMES
            } else {
                let mut ended_flag: u8 = 0;
                // SAFETY: `left` and `right` have length `CHUNK_FRAMES`.
                let n = unsafe {
                    E::render(
                        ptr.as_ptr(),
                        left.as_mut_ptr(),
                        right.as_mut_ptr(),
                        CHUNK_FRAMES,
                        &mut ended_flag,
                    )
                };
                if ended_flag != 0 || n == 0 {
                    self.ended = true;
                }
                if n == 0 && self.has_active_audition() {
                    left.fill(0.0);
                    right.fill(0.0);
                    CHUNK_FRAMES
                } else {
                    n
                }
            };
            if E::BACKEND_ID != TrackerBackendId::ProTracker2 {
                let sep = self
                    .last_mix
                    .as_ref()
                    .map_or(100, |m| m.dsp.stereo_separation);
                apply_stereo_separation(&mut left[..n], &mut right[..n], sep);
            }
            if n > 0 && self.has_active_audition() {
                self.mix_audition_voices(left, right, n);
            }
            sanitize_stereo_pcm(&mut left[..n], &mut right[..n]);
            self.played_frames = self.played_frames.saturating_add(n as u64);
            return n;
        }

        let step = f64::from(self.native_rate) / f64::from(self.sample_rate);
        let mut produced = 0usize;
        while produced < CHUNK_FRAMES {
            produced +=
                self.resampler
                    .resample(&mut left[produced..], &mut right[produced..], step);
            if produced >= CHUNK_FRAMES {
                break;
            }
            let count = self.render_internal(CHUNK_FRAMES);
            if count == 0 {
                break;
            }
            self.resampler
                .push_planar(&self.scratch_l[..count], &self.scratch_r[..count]);
            if !self.resampler.has_pair() {
                break;
            }
        }
        if produced == 0 && self.has_active_audition() {
            left.fill(0.0);
            right.fill(0.0);
            produced = CHUNK_FRAMES;
        }
        if produced > 0 && self.has_active_audition() {
            self.mix_audition_voices(left, right, produced);
        }
        sanitize_stereo_pcm(&mut left[..produced], &mut right[..produced]);
        self.played_frames = self.played_frames.saturating_add(produced as u64);
        produced
    }

    fn seek(
        &mut self,
        seconds: f64,
        progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Result<f64, TrackerBackendError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(TrackerBackendError::InvalidSeek);
        }
        self.reopen()?;
        let start_order = self
            .subsong_orders
            .get(self.current_subsong)
            .copied()
            .unwrap_or(0);
        let target_frames = (seconds * f64::from(self.sample_rate)).round().max(0.0) as u64;
        if target_frames == 0 {
            if start_order > 0
                && let Some(ptr) = self.ptr
                && let Ok(o_i32) = i32::try_from(start_order)
            {
                // SAFETY: `ptr` is valid under held `_lock_guard`.
                let _ = unsafe { E::seek_order_row(ptr.as_ptr(), o_i32, 0) };
                self.ended = false;
                self.resampler.clear();
                self.played_frames = 0;
            }
            let _ = progress(0, 0);
            return Ok(0.0);
        }

        // Jump straight to the latest order whose precomputed timestamp precedes `seconds`
        // (and within the active subsong), avoiding linear PCM rendering from t = 0.
        let mut jump_order = None;
        let mut jump_time = 0.0_f64;
        for (ord, slot) in self.order_times.iter().enumerate() {
            if let Some(t) = *slot
                && t.is_finite()
                && t <= seconds
                && (ord > start_order || (start_order > 0 && ord == start_order))
                && t >= jump_time
            {
                jump_order = Some(ord);
                jump_time = t;
            }
        }
        if let Some(ord) = jump_order
            && let Some(ptr) = self.ptr
            && let Ok(o_i32) = i32::try_from(ord)
            && unsafe { E::seek_order_row(ptr.as_ptr(), o_i32, 0) } >= 0
        {
            self.ended = false;
            self.resampler.clear();
            self.played_frames = (jump_time * f64::from(self.sample_rate)).round().max(0.0) as u64;
        }

        let mut tmp_l = [0.0_f32; CHUNK_FRAMES];
        let mut tmp_r = [0.0_f32; CHUNK_FRAMES];
        let mut skipped = self.played_frames.min(target_frames);
        while self.played_frames < target_frames {
            if !progress(skipped, target_frames) {
                return Err(TrackerBackendError::SeekCancelled);
            }
            let rendered = self.render(&mut tmp_l, &mut tmp_r);
            if rendered == 0 {
                break;
            }
            skipped = self.played_frames.min(target_frames);
        }
        let _ = progress(skipped.min(target_frames), target_frames);
        Ok(self.played_frames as f64 / f64::from(self.sample_rate))
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, TrackerBackendError> {
        let Some(&start_order) = self.subsong_orders.get(index) else {
            return Err(TrackerBackendError::InvalidSubsong(index));
        };
        self.current_subsong = index;
        self.reopen()?;
        if let Some(ptr) = self.ptr {
            self.order_times = build_order_times::<E>(
                ptr,
                self.metadata.orders,
                self.metadata.channels,
                start_order,
            );
            if start_order > 0
                && let Ok(o_i32) = i32::try_from(start_order)
            {
                // SAFETY: `ptr` is exclusively owned under `_lock_guard`.
                let rc = unsafe { E::seek_order_row(ptr.as_ptr(), o_i32, 0) };
                if rc < 0 {
                    return Err(TrackerBackendError::InvalidSubsong(index));
                }
            }
        }
        self.ended = false;
        self.played_frames = 0;
        self.resampler.clear();
        Ok(0.0)
    }

    fn duration_seconds(&mut self) -> Option<f64> {
        self.metadata.extra.duration_seconds
    }

    fn position(&mut self) -> TrackerPosition {
        let mut raw = ModtrakAuthPos::default();
        if let Some(ptr) = self.ptr {
            // SAFETY: `ptr` is valid and `raw` is initialized.
            unsafe { E::pos(ptr.as_ptr(), &mut raw) };
        }
        TrackerPosition {
            seconds: self.played_frames as f64 / f64::from(self.sample_rate),
            order: raw.order,
            pattern: raw.pattern,
            row: raw.row,
            speed: raw.speed,
            tempo: raw.tempo,
            playing_channels: raw.playing_channels,
            global_volume: u16::try_from(raw.global_volume).ok(),
            channel_vu: raw.channel_vu,
            channel_vu_left: raw.channel_vu,
            channel_vu_right: raw.channel_vu,
            has_stereo_vu: false,
            channel_vu_len: raw.channel_vu_len.min(64),
        }
    }

    fn viewport(&mut self, request: TrackerRequest, generation: u64) -> TrackerViewport {
        let order_count = self.metadata.orders;
        let Some(ptr) = self.ptr else {
            return TrackerViewport {
                generation,
                request,
                orders: Vec::new(),
                order_count,
                row_count: None,
                rows: Vec::new(),
                audible: None,
            };
        };

        let orders = (request.order_start
            ..request
                .order_start
                .saturating_add(request.order_len)
                .min(order_count))
            .filter_map(|index| {
                let order_i32 = i32::try_from(index).ok()?;
                // SAFETY: `ptr` is valid while `&mut self` holds `_lock_guard`.
                let pat = unsafe { E::order_pattern(ptr.as_ptr(), order_i32) };
                Some(OrderRef {
                    index,
                    pattern: usize::try_from(pat).ok(),
                })
            })
            .collect();

        let mut rows = Vec::new();
        let mut selected_row_count = None;
        let resolved_pattern = request
            .raw_pattern
            .and_then(|pat| (pat < self.metadata.patterns).then(|| i32::try_from(pat).ok()).flatten())
            .or_else(|| {
                i32::try_from(request.order).ok().and_then(|order_i32| {
                    // SAFETY: `ptr` is valid.
                    let pat = unsafe { E::order_pattern(ptr.as_ptr(), order_i32) };
                    (pat >= 0).then_some(pat)
                })
            });
        if let Some(pattern) = resolved_pattern
            && pattern >= 0
        {
            // SAFETY: `ptr` is valid.
            let row_count =
                usize::try_from(unsafe { E::pattern_rows(ptr.as_ptr(), pattern) }).unwrap_or(0);
            selected_row_count = Some(row_count);
            for row in request.first_row
                ..request
                    .first_row
                    .saturating_add(request.rows)
                    .min(row_count)
            {
                    let Ok(row_i32) = i32::try_from(row) else {
                        continue;
                    };
                    let mut cells = Vec::new();
                    for channel in request.first_channel
                        ..request
                            .first_channel
                            .saturating_add(request.channels)
                            .min(self.metadata.channels)
                    {
                        let Ok(ch_i32) = i32::try_from(channel) else {
                            break;
                        };
                        let mut cell = ModtrakAuthCell::default();
                        // SAFETY: `ptr` is valid and `cell` is stack-allocated.
                        unsafe {
                            E::cell(ptr.as_ptr(), pattern, row_i32, ch_i32, &mut cell);
                        }
                        cells.push(format_cell(cell));
                    }
                    let globals = if request.globals {
                        let mut all = Vec::with_capacity(self.metadata.channels);
                        for channel in 0..self.metadata.channels {
                            let Ok(ch_i32) = i32::try_from(channel) else {
                                break;
                            };
                            let mut cell = ModtrakAuthCell::default();
                            // SAFETY: `ptr` is valid and `cell` is stack-allocated.
                            unsafe {
                                E::cell(ptr.as_ptr(), pattern, row_i32, ch_i32, &mut cell);
                            }
                            all.push(format_cell(cell));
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
        let Some(ptr) = self.ptr else { return };
        let prev = self.last_mix.as_ref();
        let ch_count = self.metadata.channels.min(mix.channels.len());
        for ch in 0..ch_count {
            let muted = mix.is_channel_muted(ch);
            let vol = mix.channels[ch].volume.clamp(0.0, 1.0);
            let pan = mix.channels[ch].pan.map_or(-2.0, |p| p.clamp(-1.0, 1.0));
            let changed = prev.is_none_or(|p| {
                p.is_channel_muted(ch) != muted
                    || (p.channels[ch].volume.clamp(0.0, 1.0) - vol).abs() > 1e-4
                    || p.channels[ch].pan.map_or(-2.0, |pv| pv.clamp(-1.0, 1.0)) != pan
            });
            if changed {
                // SAFETY: `ptr` is exclusively owned under `_lock_guard`.
                unsafe { E::set_channel_mix(ptr.as_ptr(), ch as i32, i32::from(muted), vol, pan) };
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
            if prev.is_none() || muted != prev_muted {
                // SAFETY: `ptr` is exclusively owned under `_lock_guard`.
                unsafe { E::set_instrument_mute(ptr.as_ptr(), idx as i32, i32::from(muted)) };
            }
        }
        let dsp_changed = prev.is_none_or(|p| {
            p.dsp != mix.dsp
                || (p.tempo_factor - mix.tempo_factor).abs() > 1e-4
                || (p.pitch_factor - mix.pitch_factor).abs() > 1e-4
        });
        if dsp_changed {
            // SAFETY: `ptr` is exclusively owned under `_lock_guard`.
            unsafe {
                E::set_dsp(
                    ptr.as_ptr(),
                    &mix.dsp,
                    mix.tempo_factor.clamp(0.25, 4.0),
                    mix.pitch_factor.clamp(0.25, 4.0),
                );
            }
        }
        self.last_mix = Some(mix.clone());
    }

    fn seek_order_row(&mut self, order: usize, row: usize) -> Result<f64, TrackerBackendError> {
        let o = i32::try_from(order).map_err(|_| TrackerBackendError::InvalidSeek)?;
        let r = i32::try_from(row).map_err(|_| TrackerBackendError::InvalidSeek)?;
        let Some(ptr) = self.ptr else {
            return Err(TrackerBackendError::InvalidSeek);
        };
        // SAFETY: `ptr` is exclusively owned under `_lock_guard`.
        let rc = unsafe { E::seek_order_row(ptr.as_ptr(), o, r) };
        if rc < 0 {
            return Err(TrackerBackendError::InvalidSeek);
        }
        self.ended = false;
        self.resampler.clear();
        let secs = self
            .order_times
            .get(order)
            .copied()
            .flatten()
            .filter(|t| t.is_finite() && *t >= 0.0)
            .unwrap_or(0.0);
        self.played_frames = (secs * f64::from(self.sample_rate)).round().max(0.0) as u64;
        Ok(secs)
    }

    fn copy_channel_scopes(&mut self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let Some(ptr) = self.ptr else { return 0 };
        let cap = i32::try_from(out.len()).unwrap_or(0);
        if cap <= 0 {
            return 0;
        }
        // SAFETY: `ptr` is valid under `_lock_guard`, and `out` has `cap` contiguous `[f32; CHANNEL_SCOPE_SAMPLES]` blocks.
        let n = unsafe { E::copy_scopes(ptr.as_ptr(), out.as_mut_ptr().cast::<f32>(), cap) };
        usize::try_from(n).unwrap_or(0)
    }

    fn channel_telemetry(&mut self, out: &mut [ChannelTelemetry]) -> usize {
        let Some(ptr) = self.ptr else { return 0 };
        let cap = out.len().min(MAX_TRACKER_CHANNELS);
        if cap == 0 {
            return 0;
        }
        let mut raw = [ModtrakAuthChannelTelemetry::default(); MAX_TRACKER_CHANNELS];
        // SAFETY: `ptr` is valid under `_lock_guard` and `raw` has at least `cap` slots.
        let n = unsafe { E::channel_telemetry(ptr.as_ptr(), raw.as_mut_ptr(), cap as i32) };
        let count = usize::try_from(n).unwrap_or(0).min(cap);
        for (dst, src) in out[..count].iter_mut().zip(&raw[..count]) {
            *dst = ChannelTelemetry {
                active: src.active != 0,
                note: (src.has_note != 0).then_some(src.note),
                instrument: (src.instrument > 0).then_some(src.instrument),
                sample: (src.sample > 0).then_some(src.sample),
                volume: src.volume.min(64),
                pan: src.pan,
                frequency_hz: None,
                effect_cmd: src.effect_cmd,
                effect_param: src.effect_param,
                nna_voices: src.nna_voices,
            };
        }
        count
    }

    fn audition_note(&mut self, instrument: usize, note: u8, volume: f32) -> Option<i32> {
        let ptr = self.ptr?;
        let inst_i32 = i32::try_from(instrument).ok()?;
        let note_clamped = note.min(119);
        let mut info = ModtrakAuthSampleInfo::default();
        // SAFETY: `ptr` is valid under held `_lock_guard` and `info` is exclusively owned.
        let ok =
            unsafe { E::sample_info(ptr.as_ptr(), inst_i32, i32::from(note_clamped), &mut info) };
        if ok == 0 || info.data.is_null() || info.length == 0 {
            return None;
        }
        let len = (info.length as usize).min(MAX_AUDITION_SAMPLE_FRAMES);
        let pcm_mono = match info.format {
            1 => {
                // SAFETY: C shim guarantees `data` points to at least `info.length` aligned `i16`s while `_lock_guard` is held.
                let slice = unsafe { std::slice::from_raw_parts(info.data.cast::<i16>(), len) };
                slice.iter().map(|&s| f32::from(s) / 32_768.0).collect()
            }
            2 => {
                // SAFETY: C shim guarantees `data` points to at least `info.length` `u8`s while `_lock_guard` is held.
                let slice = unsafe { std::slice::from_raw_parts(info.data.cast::<u8>(), len) };
                slice
                    .iter()
                    .map(|&s| (f32::from(s) - 128.0) / 128.0)
                    .collect()
            }
            _ => {
                // SAFETY: C shim guarantees `data` points to at least `info.length` `i8`s while `_lock_guard` is held.
                let slice = unsafe { std::slice::from_raw_parts(info.data.cast::<i8>(), len) };
                slice.iter().map(|&s| f32::from(s) / 128.0).collect()
            }
        };

        let loop_mode = match info.loop_mode {
            1 => LoopMode::Forward,
            2 => LoopMode::PingPong,
            _ => LoopMode::None,
        };
        let loop_start = (info.loop_start as usize).min(len);
        let loop_end = (info.loop_end as usize).min(len);

        let semitones = f64::from(i32::from(note_clamped) - 60 + i32::from(info.relative_note))
            + f64::from(info.finetune) / 128.0;
        let base_hz = f64::from(info.c5_speed.max(4_000));
        let step = (base_hz * 2.0_f64.powf(semitones / 12.0)) / f64::from(self.sample_rate);
        let remaining_frames = ((self.sample_rate as usize) * 3) / 2;

        let voice_id = self.next_voice_id;
        self.next_voice_id = self.next_voice_id.wrapping_add(1).max(1);
        let voice = AuditionVoice {
            voice_id,
            pcm_mono,
            loop_mode,
            loop_start,
            loop_end,
            pos: 0.0,
            step,
            volume: volume.clamp(0.0, 1.0),
            remaining_frames: remaining_frames.max(1),
            reverse: false,
        };
        if let Some(empty) = self.audition_voices.iter_mut().find(|s| s.is_none()) {
            *empty = Some(voice);
        } else if let Some(oldest) = self
            .audition_voices
            .iter_mut()
            .min_by_key(|s| s.as_ref().map_or(0, |v| v.remaining_frames))
        {
            *oldest = Some(voice);
        }
        Some(voice_id)
    }

    fn stop_audition(&mut self, voice: i32) {
        for slot in &mut self.audition_voices {
            if slot.as_ref().is_some_and(|v| v.voice_id == voice) {
                *slot = None;
            }
        }
    }

    fn row_triggers(&mut self, order: usize, row: usize) -> RowTriggerSummary {
        let mut summary = RowTriggerSummary::default();
        let Some(ptr) = self.ptr else {
            return summary;
        };
        let (Ok(order_i32), Ok(row_i32)) = (i32::try_from(order), i32::try_from(row)) else {
            return summary;
        };
        // SAFETY: `ptr` is valid while `&mut self` holds `_lock_guard`.
        let pattern = unsafe { E::order_pattern(ptr.as_ptr(), order_i32) };
        if pattern < 0 {
            return summary;
        }
        // SAFETY: `ptr` is valid.
        let row_count = unsafe { E::pattern_rows(ptr.as_ptr(), pattern) };
        if row_i32 < 0 || row_i32 >= row_count {
            return summary;
        }
        let ch_count = self.metadata.channels.min(MAX_TRACKER_CHANNELS);
        for ch in 0..ch_count {
            let mut cell = ModtrakAuthCell::default();
            // SAFETY: `ptr` is valid and `cell` is stack-allocated.
            unsafe { E::cell(ptr.as_ptr(), pattern, row_i32, ch as i32, &mut cell) };
            let midi_pitch = match cell.note {
                121 | 122 => 255,
                1..=116 => (cell.note as u8) + 12,
                _ => 0,
            };
            let inst_id = if midi_pitch > 0 && midi_pitch != 255 {
                u16::from(cell.sample)
            } else {
                0
            };
            if midi_pitch != 0 || inst_id != 0 {
                let idx = usize::from(summary.count);
                if idx >= summary.items.len() {
                    break;
                }
                summary.items[idx] = RowTrigger {
                    channel: ch as u8,
                    midi_pitch,
                    inst_id,
                };
                summary.count += 1;
            }
        }
        summary
    }
}
