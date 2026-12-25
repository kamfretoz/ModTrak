use std::sync::MutexGuard;

use modtrak_audio_core::{
    CHUNK_FRAMES, TrackerBackendId, TrackerDspConfig,
    sync::UnpoisonedMutex,
    tracker::{
        CHANNEL_SCOPE_SAMPLES, ChannelTelemetry, LiveMixState, TrackerBackend, TrackerBackendError,
        TrackerMetadata, TrackerPosition, TrackerRequest, TrackerViewport,
    },
};

use crate::common::{
    EngineFfi, ModtrakAuthCell, ModtrakAuthChannelTelemetry, ModtrakAuthMeta, ModtrakAuthPos,
    ModtrakAuthSampleInfo, ReplayerDecoder, probe_engine_memory,
};

#[repr(C)]
pub(crate) struct ModtrakSt3State {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn modtrak_st3_open(data: *const u8, len: usize, sample_rate: u32) -> *mut ModtrakSt3State;
    fn modtrak_st3_close(st: *mut ModtrakSt3State);
    fn modtrak_st3_render(
        st: *mut ModtrakSt3State,
        out_l: *mut f32,
        out_r: *mut f32,
        frames: usize,
        out_ended: *mut u8,
    ) -> usize;
    fn modtrak_st3_meta(st: *const ModtrakSt3State, out_meta: *mut ModtrakAuthMeta);
    fn modtrak_st3_pos(st: *const ModtrakSt3State, out_pos: *mut ModtrakAuthPos);
    fn modtrak_st3_order_pattern(st: *const ModtrakSt3State, order: i32) -> i32;
    fn modtrak_st3_cell(
        st: *const ModtrakSt3State,
        pattern: i32,
        row: i32,
        channel: i32,
        out_cell: *mut ModtrakAuthCell,
    );
    fn modtrak_st3_set_channel_mix(
        st: *mut ModtrakSt3State,
        channel: i32,
        mute: i32,
        vol: f32,
        pan: f32,
    );
    fn modtrak_st3_set_instrument_mute(st: *mut ModtrakSt3State, idx: i32, mute: i32);
    fn modtrak_st3_set_dsp(
        st: *mut ModtrakSt3State,
        opl_factor: f32,
        tempo_factor: f64,
        pitch_factor: f64,
    );
    fn modtrak_st3_seek_order_row(st: *mut ModtrakSt3State, order: i32, row: i32) -> i32;
    fn modtrak_st3_copy_scopes(st: *mut ModtrakSt3State, out: *mut f32, max_ch: i32) -> i32;
    fn modtrak_st3_sample_info(
        st: *const ModtrakSt3State,
        instrument: i32,
        note: i32,
        out: *mut ModtrakAuthSampleInfo,
    ) -> i32;
    fn modtrak_st3_channel_telemetry(
        st: *const ModtrakSt3State,
        out: *mut ModtrakAuthChannelTelemetry,
        max_ch: i32,
    ) -> i32;
}

static ST3_LOCK: UnpoisonedMutex<()> = UnpoisonedMutex::new(());

pub(crate) struct St3Ffi;

impl EngineFfi for St3Ffi {
    type State = ModtrakSt3State;

    const BACKEND_ID: TrackerBackendId = TrackerBackendId::ScreamTracker3;
    const ENGINE_LABEL: &'static str = "Scream Tracker 3 (st3play)";

    fn native_sample_rate(requested: u32) -> u32 {
        requested.clamp(8_000, 192_000)
    }

    fn try_lock() -> Option<MutexGuard<'static, ()>> {
        ST3_LOCK.try_lock()
    }

    unsafe fn open(data: *const u8, len: usize, sample_rate: u32) -> *mut Self::State {
        // SAFETY: Forwarded to C ABI under `ST3_LOCK`.
        unsafe { modtrak_st3_open(data, len, sample_rate) }
    }

    unsafe fn close(st: *mut Self::State) {
        // SAFETY: Forwarded to C ABI under `ST3_LOCK`.
        unsafe { modtrak_st3_close(st) }
    }

    unsafe fn render(
        st: *mut Self::State,
        out_l: *mut f32,
        out_r: *mut f32,
        frames: usize,
        out_ended: *mut u8,
    ) -> usize {
        // SAFETY: Forwarded to C ABI under `ST3_LOCK`.
        unsafe { modtrak_st3_render(st, out_l, out_r, frames, out_ended) }
    }

    unsafe fn meta(st: *const Self::State, out_meta: *mut ModtrakAuthMeta) {
        // SAFETY: Forwarded to C ABI under `ST3_LOCK`.
        unsafe { modtrak_st3_meta(st, out_meta) }
    }

    unsafe fn pos(st: *const Self::State, out_pos: *mut ModtrakAuthPos) {
        // SAFETY: Forwarded to C ABI under `ST3_LOCK`.
        unsafe { modtrak_st3_pos(st, out_pos) }
    }

    unsafe fn order_pattern(st: *const Self::State, order: i32) -> i32 {
        // SAFETY: Forwarded to C ABI under `ST3_LOCK`.
        unsafe { modtrak_st3_order_pattern(st, order) }
    }

    unsafe fn pattern_rows(_st: *const Self::State, _pattern: i32) -> i32 {
        64
    }

    unsafe fn cell(
        st: *const Self::State,
        pattern: i32,
        row: i32,
        channel: i32,
        out_cell: *mut ModtrakAuthCell,
    ) {
        // SAFETY: Forwarded to C ABI under `ST3_LOCK`.
        unsafe { modtrak_st3_cell(st, pattern, row, channel, out_cell) }
    }

    unsafe fn set_channel_mix(st: *mut Self::State, channel: i32, mute: i32, vol: f32, pan: f32) {
        // SAFETY: Forwarded to C ABI under `ST3_LOCK`.
        unsafe { modtrak_st3_set_channel_mix(st, channel, mute, vol, pan) }
    }

    unsafe fn set_instrument_mute(st: *mut Self::State, idx: i32, mute: i32) {
        // SAFETY: Forwarded to C ABI under `ST3_LOCK`.
        unsafe { modtrak_st3_set_instrument_mute(st, idx, mute) }
    }

    unsafe fn set_dsp(
        st: *mut Self::State,
        dsp: &TrackerDspConfig,
        tempo_factor: f64,
        pitch_factor: f64,
    ) {
        // SAFETY: Forwarded to C ABI under `ST3_LOCK`.
        unsafe { modtrak_st3_set_dsp(st, dsp.opl_volume_factor, tempo_factor, pitch_factor) };
    }

    unsafe fn seek_order_row(st: *mut Self::State, order: i32, row: i32) -> i32 {
        // SAFETY: Forwarded to C ABI under `ST3_LOCK`.
        unsafe { modtrak_st3_seek_order_row(st, order, row) }
    }

    unsafe fn copy_scopes(st: *mut Self::State, out: *mut f32, max_ch: i32) -> i32 {
        // SAFETY: Forwarded to C ABI under `ST3_LOCK`.
        unsafe { modtrak_st3_copy_scopes(st, out, max_ch) }
    }

    unsafe fn sample_info(
        st: *const Self::State,
        instrument: i32,
        note: i32,
        out: *mut ModtrakAuthSampleInfo,
    ) -> i32 {
        // SAFETY: Forwarded to C ABI under `ST3_LOCK`.
        unsafe { modtrak_st3_sample_info(st, instrument, note, out) }
    }

    unsafe fn channel_telemetry(
        st: *const Self::State,
        out: *mut ModtrakAuthChannelTelemetry,
        max_ch: i32,
    ) -> i32 {
        // SAFETY: Forwarded to C ABI under `ST3_LOCK`.
        unsafe { modtrak_st3_channel_telemetry(st, out, max_ch) }
    }
}

/// Scream Tracker 3 (`st3play`) S3M replayer backend.
pub struct St3Backend(ReplayerDecoder<St3Ffi>);

impl St3Backend {
    pub fn open_memory(bytes: &[u8], sample_rate: u32) -> Result<Self, TrackerBackendError> {
        ReplayerDecoder::open_memory(bytes, sample_rate).map(Self)
    }

    pub fn probe_memory(
        bytes: &[u8],
        sample_rate: u32,
    ) -> Result<TrackerMetadata, TrackerBackendError> {
        probe_engine_memory::<St3Ffi>(bytes, sample_rate)
    }
}

impl TrackerBackend for St3Backend {
    fn backend_id(&self) -> TrackerBackendId {
        self.0.backend_id()
    }

    fn metadata(&self) -> &TrackerMetadata {
        self.0.metadata()
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        self.0.render(left, right)
    }

    fn seek(
        &mut self,
        seconds: f64,
        progress: &mut dyn FnMut(u64, u64) -> bool,
    ) -> Result<f64, TrackerBackendError> {
        self.0.seek(seconds, progress)
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, TrackerBackendError> {
        self.0.select_subsong(index)
    }

    fn duration_seconds(&mut self) -> Option<f64> {
        self.0.duration_seconds()
    }

    fn position(&mut self) -> TrackerPosition {
        self.0.position()
    }

    fn viewport(&mut self, request: TrackerRequest, generation: u64) -> TrackerViewport {
        self.0.viewport(request, generation)
    }

    fn apply_live_mix(&mut self, mix: &LiveMixState) {
        self.0.apply_live_mix(mix);
    }

    fn seek_order_row(&mut self, order: usize, row: usize) -> Result<f64, TrackerBackendError> {
        self.0.seek_order_row(order, row)
    }

    fn copy_channel_scopes(&mut self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        self.0.copy_channel_scopes(out)
    }

    fn channel_telemetry(&mut self, out: &mut [ChannelTelemetry]) -> usize {
        self.0.channel_telemetry(out)
    }

    fn audition_note(&mut self, instrument: usize, note: u8, volume: f32) -> Option<i32> {
        self.0.audition_note(instrument, note, volume)
    }

    fn stop_audition(&mut self, voice: i32) {
        self.0.stop_audition(voice);
    }

    fn row_triggers(
        &mut self,
        order: usize,
        row: usize,
    ) -> modtrak_audio_core::tracker::RowTriggerSummary {
        self.0.row_triggers(order, row)
    }
}
