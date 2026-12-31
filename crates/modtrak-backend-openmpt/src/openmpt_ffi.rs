//! Minimal safe wrapper around libopenmpt's C API.
#![allow(non_camel_case_types)]
#![allow(unsafe_code)]

use modtrak_audio_core::tracker::CHANNEL_SCOPE_SAMPLES;
use std::{
    ffi::{CStr, c_char, c_int, c_void},
    marker::PhantomData,
    ptr::{self, NonNull},
};

#[repr(C)]
struct openmpt_module {
    _private: [u8; 0],
}

#[repr(C)]
struct openmpt_module_ext {
    _private: [u8; 0],
}

#[repr(C)]
struct openmpt_module_initial_ctl {
    ctl: *const c_char,
    value: *const c_char,
}

#[repr(C)]
#[derive(Default)]
struct openmpt_module_ext_interface_interactive {
    set_current_speed: Option<unsafe extern "C" fn(*mut openmpt_module_ext, i32) -> c_int>,
    set_current_tempo: Option<unsafe extern "C" fn(*mut openmpt_module_ext, i32) -> c_int>,
    set_tempo_factor: Option<unsafe extern "C" fn(*mut openmpt_module_ext, f64) -> c_int>,
    get_tempo_factor: Option<unsafe extern "C" fn(*mut openmpt_module_ext) -> f64>,
    set_pitch_factor: Option<unsafe extern "C" fn(*mut openmpt_module_ext, f64) -> c_int>,
    get_pitch_factor: Option<unsafe extern "C" fn(*mut openmpt_module_ext) -> f64>,
    set_global_volume: Option<unsafe extern "C" fn(*mut openmpt_module_ext, f64) -> c_int>,
    get_global_volume: Option<unsafe extern "C" fn(*mut openmpt_module_ext) -> f64>,
    set_channel_volume: Option<unsafe extern "C" fn(*mut openmpt_module_ext, i32, f64) -> c_int>,
    get_channel_volume: Option<unsafe extern "C" fn(*mut openmpt_module_ext, i32) -> f64>,
    set_channel_mute_status:
        Option<unsafe extern "C" fn(*mut openmpt_module_ext, i32, c_int) -> c_int>,
    get_channel_mute_status: Option<unsafe extern "C" fn(*mut openmpt_module_ext, i32) -> c_int>,
    set_instrument_mute_status:
        Option<unsafe extern "C" fn(*mut openmpt_module_ext, i32, c_int) -> c_int>,
    get_instrument_mute_status: Option<unsafe extern "C" fn(*mut openmpt_module_ext, i32) -> c_int>,
    play_note: Option<unsafe extern "C" fn(*mut openmpt_module_ext, i32, i32, f64, f64) -> i32>,
    stop_note: Option<unsafe extern "C" fn(*mut openmpt_module_ext, i32) -> c_int>,
}

#[repr(C)]
#[derive(Default)]
struct openmpt_module_ext_interface_interactive2 {
    note_off: Option<unsafe extern "C" fn(*mut openmpt_module_ext, i32) -> c_int>,
    note_fade: Option<unsafe extern "C" fn(*mut openmpt_module_ext, i32) -> c_int>,
    set_channel_panning: Option<unsafe extern "C" fn(*mut openmpt_module_ext, i32, f64) -> c_int>,
    get_channel_panning: Option<unsafe extern "C" fn(*mut openmpt_module_ext, i32) -> f64>,
    set_note_finetune: Option<unsafe extern "C" fn(*mut openmpt_module_ext, i32, f64) -> c_int>,
    get_note_finetune: Option<unsafe extern "C" fn(*mut openmpt_module_ext, i32) -> f64>,
}

#[expect(dead_code)]
pub const RENDER_MASTERGAIN_MILLIBEL: c_int = 1;
pub const RENDER_STEREOSEPARATION_PERCENT: c_int = 2;
pub const RENDER_INTERPOLATIONFILTER_LENGTH: c_int = 3;
pub const RENDER_VOLUMERAMPING_STRENGTH: c_int = 4;
pub const COMMAND_NOTE: c_int = 0;
pub const COMMAND_INSTRUMENT: c_int = 1;

type LogFunc = unsafe extern "C" fn(*const c_char, *mut c_void);
type ErrorFunc = unsafe extern "C" fn(c_int, *mut c_void) -> c_int;

unsafe extern "C" {
    fn openmpt_free_string(str: *const c_char);
    fn openmpt_log_func_silent(message: *const c_char, user: *mut c_void);
    fn openmpt_error_func_ignore(error: c_int, user: *mut c_void) -> c_int;
    fn openmpt_module_ext_create_from_memory(
        filedata: *const c_void,
        filesize: usize,
        logfunc: Option<LogFunc>,
        loguser: *mut c_void,
        errfunc: Option<ErrorFunc>,
        erruser: *mut c_void,
        error: *mut c_int,
        error_message: *mut *const c_char,
        ctls: *const c_void,
    ) -> *mut openmpt_module_ext;
    fn openmpt_module_ext_destroy(mod_ext: *mut openmpt_module_ext);
    fn openmpt_module_ext_get_module(mod_ext: *mut openmpt_module_ext) -> *mut openmpt_module;
    fn openmpt_module_ext_get_interface(
        mod_ext: *mut openmpt_module_ext,
        interface_id: *const c_char,
        interface: *mut c_void,
        interface_size: usize,
    ) -> c_int;
    fn openmpt_module_set_repeat_count(mod_: *mut openmpt_module, repeat_count: i32) -> c_int;
    fn openmpt_module_select_subsong(mod_: *mut openmpt_module, subsong: i32) -> c_int;
    fn openmpt_module_get_duration_seconds(mod_: *mut openmpt_module) -> f64;
    fn openmpt_module_set_position_seconds(mod_: *mut openmpt_module, seconds: f64) -> f64;
    fn openmpt_module_set_position_order_row(
        mod_: *mut openmpt_module,
        order: i32,
        row: i32,
    ) -> f64;
    fn openmpt_module_get_position_seconds(mod_: *mut openmpt_module) -> f64;
    fn openmpt_module_set_render_param(
        mod_: *mut openmpt_module,
        param: c_int,
        value: i32,
    ) -> c_int;
    fn openmpt_module_ctl_set_boolean(
        mod_: *mut openmpt_module,
        ctl: *const c_char,
        value: c_int,
    ) -> c_int;
    fn openmpt_module_ctl_set_integer(
        mod_: *mut openmpt_module,
        ctl: *const c_char,
        value: i64,
    ) -> c_int;
    fn openmpt_module_ctl_set_floatingpoint(
        mod_: *mut openmpt_module,
        ctl: *const c_char,
        value: f64,
    ) -> c_int;
    fn openmpt_module_ctl_set_text(
        mod_: *mut openmpt_module,
        ctl: *const c_char,
        value: *const c_char,
    ) -> c_int;
    fn openmpt_module_read_float_stereo(
        mod_: *mut openmpt_module,
        samplerate: i32,
        count: usize,
        left: *mut f32,
        right: *mut f32,
    ) -> usize;
    fn openmpt_module_get_metadata(mod_: *mut openmpt_module, key: *const c_char) -> *const c_char;
    fn openmpt_module_get_current_speed(mod_: *mut openmpt_module) -> i32;
    fn openmpt_module_get_current_tempo2(mod_: *mut openmpt_module) -> f64;
    fn openmpt_module_get_current_order(mod_: *mut openmpt_module) -> i32;
    fn openmpt_module_get_current_pattern(mod_: *mut openmpt_module) -> i32;
    fn openmpt_module_get_current_row(mod_: *mut openmpt_module) -> i32;
    fn openmpt_module_get_current_playing_channels(mod_: *mut openmpt_module) -> i32;
    fn openmpt_module_get_current_channel_vu_mono(mod_: *mut openmpt_module, channel: i32) -> f32;
    fn openmpt_module_get_current_channel_vu_left(mod_: *mut openmpt_module, channel: i32) -> f32;
    fn openmpt_module_get_current_channel_vu_right(mod_: *mut openmpt_module, channel: i32) -> f32;
    fn openmpt_module_get_num_subsongs(mod_: *mut openmpt_module) -> i32;
    fn openmpt_module_get_num_channels(mod_: *mut openmpt_module) -> i32;
    fn openmpt_module_get_num_orders(mod_: *mut openmpt_module) -> i32;
    fn openmpt_module_get_num_patterns(mod_: *mut openmpt_module) -> i32;
    fn openmpt_module_get_num_instruments(mod_: *mut openmpt_module) -> i32;
    fn openmpt_module_get_num_samples(mod_: *mut openmpt_module) -> i32;
    fn openmpt_module_get_subsong_name(mod_: *mut openmpt_module, index: i32) -> *const c_char;
    fn openmpt_module_get_channel_name(mod_: *mut openmpt_module, index: i32) -> *const c_char;
    fn openmpt_module_get_pattern_name(mod_: *mut openmpt_module, index: i32) -> *const c_char;
    fn openmpt_module_get_instrument_name(mod_: *mut openmpt_module, index: i32) -> *const c_char;
    fn openmpt_module_get_sample_name(mod_: *mut openmpt_module, index: i32) -> *const c_char;
    fn openmpt_module_get_order_pattern(mod_: *mut openmpt_module, order: i32) -> i32;
    fn openmpt_module_get_pattern_num_rows(mod_: *mut openmpt_module, pattern: i32) -> i32;
    fn openmpt_module_format_pattern_row_channel(
        mod_: *mut openmpt_module,
        pattern: i32,
        row: i32,
        channel: i32,
        width: usize,
        pad: c_int,
    ) -> *const c_char;
    fn openmpt_module_get_pattern_row_channel_command(
        mod_: *mut openmpt_module,
        pattern: i32,
        row: i32,
        channel: i32,
        command: c_int,
    ) -> u8;
}

#[cfg(modtrak_openmpt_scopes)]
unsafe extern "C" {
    fn modtrak_openmpt_copy_channel_scopes(
        mod_: *mut openmpt_module,
        out: *mut f32,
        max_channels: i32,
    ) -> i32;
    fn modtrak_openmpt_copy_channel_telemetry(
        mod_: *mut openmpt_module,
        out: *mut i32,
        max_channels: i32,
    ) -> i32;
    fn modtrak_openmpt_set_vblank_timing(mod_: *mut openmpt_module, mode: i32);
}

/// Convert a libopenmpt-owned C string to an owned `String` and free it via `openmpt_free_string`.
unsafe fn take_string(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: Caller passes a valid non-null NUL-terminated string allocated by libopenmpt.
    let text = unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned();
    // SAFETY: `ptr` came from libopenmpt and has not yet been freed.
    unsafe { openmpt_free_string(ptr) };
    text
}

/// Single-thread owner handle for a `libopenmpt` extension module (`!Send`, `!Sync`).
pub struct OpenMptModule {
    ext: NonNull<openmpt_module_ext>,
    ptr: NonNull<openmpt_module>,
    interactive: Option<openmpt_module_ext_interface_interactive>,
    interactive2: Option<openmpt_module_ext_interface_interactive2>,
    _not_send_sync: PhantomData<*mut openmpt_module_ext>,
}

impl OpenMptModule {
    pub fn create_from_memory(bytes: &[u8]) -> Option<Self> {
        Self::create_with_options(bytes, false)
    }

    pub fn create_metadata_only(bytes: &[u8]) -> Option<Self> {
        Self::create_with_options(bytes, true)
    }

    fn create_with_options(bytes: &[u8], skip_samples: bool) -> Option<Self> {
        let data = if bytes.is_empty() {
            ptr::NonNull::<u8>::dangling().as_ptr().cast::<c_void>()
        } else {
            bytes.as_ptr().cast::<c_void>()
        };
        let ctls = [
            openmpt_module_initial_ctl {
                ctl: c"load.skip_samples".as_ptr(),
                value: c"1".as_ptr(),
            },
            openmpt_module_initial_ctl {
                ctl: c"load.skip_plugins".as_ptr(),
                value: c"1".as_ptr(),
            },
            openmpt_module_initial_ctl {
                ctl: ptr::null(),
                value: ptr::null(),
            },
        ];
        let ctl_ptr = if skip_samples {
            ctls.as_ptr().cast::<c_void>()
        } else {
            ptr::null()
        };
        // SAFETY: `data` points to `bytes.len()` valid readable bytes for the duration of the call;
        // silent/ignore callbacks and null optional pointers satisfy libopenmpt's contract.
        let raw_ext = unsafe {
            openmpt_module_ext_create_from_memory(
                data,
                bytes.len(),
                Some(openmpt_log_func_silent),
                ptr::null_mut(),
                Some(openmpt_error_func_ignore),
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null_mut(),
                ctl_ptr,
            )
        };
        let ext = NonNull::new(raw_ext)?;
        // SAFETY: `ext` is a valid constructed `openmpt_module_ext`.
        let raw_mod = unsafe { openmpt_module_ext_get_module(ext.as_ptr()) };
        let Some(ptr) = NonNull::new(raw_mod) else {
            // SAFETY: Clean up `ext` if module handle is unexpectedly null.
            unsafe { openmpt_module_ext_destroy(ext.as_ptr()) };
            return None;
        };
        let mut interactive = openmpt_module_ext_interface_interactive::default();
        // SAFETY: `interactive` matches `openmpt_module_ext_interface_interactive` C layout.
        let has_i1 = unsafe {
            openmpt_module_ext_get_interface(
                ext.as_ptr(),
                c"interactive".as_ptr(),
                (&raw mut interactive).cast::<c_void>(),
                std::mem::size_of::<openmpt_module_ext_interface_interactive>(),
            ) != 0
        };
        let mut interactive2 = openmpt_module_ext_interface_interactive2::default();
        // SAFETY: `interactive2` matches `openmpt_module_ext_interface_interactive2` C layout.
        let has_i2 = unsafe {
            openmpt_module_ext_get_interface(
                ext.as_ptr(),
                c"interactive2".as_ptr(),
                (&raw mut interactive2).cast::<c_void>(),
                std::mem::size_of::<openmpt_module_ext_interface_interactive2>(),
            ) != 0
        };
        Some(Self {
            ext,
            ptr,
            interactive: has_i1.then_some(interactive),
            interactive2: has_i2.then_some(interactive2),
            _not_send_sync: PhantomData,
        })
    }

    pub fn set_position_order_row(&mut self, order: i32, row: i32) -> f64 {
        // SAFETY: `self.ptr` is uniquely borrowed and valid.
        unsafe { openmpt_module_set_position_order_row(self.ptr.as_ptr(), order, row) }
    }

    pub fn set_render_param(&mut self, param: c_int, value: i32) -> bool {
        // SAFETY: `self.ptr` is uniquely borrowed and valid.
        unsafe { openmpt_module_set_render_param(self.ptr.as_ptr(), param, value) != 0 }
    }

    pub fn ctl_set_boolean(&mut self, ctl: &CStr, value: bool) -> bool {
        // SAFETY: `self.ptr` is valid and `ctl` is NUL-terminated.
        unsafe {
            openmpt_module_ctl_set_boolean(self.ptr.as_ptr(), ctl.as_ptr(), c_int::from(value)) != 0
        }
    }

    pub fn ctl_set_integer(&mut self, ctl: &CStr, value: i64) -> bool {
        // SAFETY: `self.ptr` is valid and `ctl` is NUL-terminated.
        unsafe { openmpt_module_ctl_set_integer(self.ptr.as_ptr(), ctl.as_ptr(), value) != 0 }
    }

    pub fn ctl_set_floatingpoint(&mut self, ctl: &CStr, value: f64) -> bool {
        // SAFETY: `self.ptr` is valid and `ctl` is NUL-terminated.
        unsafe { openmpt_module_ctl_set_floatingpoint(self.ptr.as_ptr(), ctl.as_ptr(), value) != 0 }
    }

    pub fn ctl_set_text(&mut self, ctl: &CStr, value: &CStr) -> bool {
        // SAFETY: `self.ptr` is valid and `ctl`/`value` are NUL-terminated.
        unsafe { openmpt_module_ctl_set_text(self.ptr.as_ptr(), ctl.as_ptr(), value.as_ptr()) != 0 }
    }

    pub fn set_channel_mute_status(&mut self, channel: i32, muted: bool) -> bool {
        if let Some(f) = self
            .interactive
            .as_ref()
            .and_then(|i| i.set_channel_mute_status)
        {
            // SAFETY: `self.ext` is valid and `f` came from `openmpt_module_ext_get_interface`.
            return unsafe { f(self.ext.as_ptr(), channel, c_int::from(muted)) != 0 };
        }
        false
    }

    pub fn set_channel_volume(&mut self, channel: i32, volume: f64) -> bool {
        if let Some(f) = self.interactive.as_ref().and_then(|i| i.set_channel_volume) {
            // SAFETY: `self.ext` is valid and `f` came from `openmpt_module_ext_get_interface`.
            return unsafe { f(self.ext.as_ptr(), channel, volume) != 0 };
        }
        false
    }

    pub fn set_channel_panning(&mut self, channel: i32, pan: f64) -> bool {
        if let Some(f) = self
            .interactive2
            .as_ref()
            .and_then(|i| i.set_channel_panning)
        {
            // SAFETY: `self.ext` is valid and `f` came from `openmpt_module_ext_get_interface`.
            return unsafe { f(self.ext.as_ptr(), channel, pan) != 0 };
        }
        false
    }

    pub fn set_instrument_mute_status(&mut self, instrument: i32, muted: bool) -> bool {
        if let Some(f) = self
            .interactive
            .as_ref()
            .and_then(|i| i.set_instrument_mute_status)
        {
            // SAFETY: `self.ext` is valid and `f` came from `openmpt_module_ext_get_interface`.
            return unsafe { f(self.ext.as_ptr(), instrument, c_int::from(muted)) != 0 };
        }
        false
    }

    pub fn set_tempo_factor(&mut self, factor: f64) -> bool {
        if let Some(f) = self.interactive.as_ref().and_then(|i| i.set_tempo_factor) {
            // SAFETY: `self.ext` is valid and `f` came from `openmpt_module_ext_get_interface`.
            return unsafe { f(self.ext.as_ptr(), factor) != 0 };
        }
        false
    }

    pub fn set_pitch_factor(&mut self, factor: f64) -> bool {
        if let Some(f) = self.interactive.as_ref().and_then(|i| i.set_pitch_factor) {
            // SAFETY: `self.ext` is valid and `f` came from `openmpt_module_ext_get_interface`.
            return unsafe { f(self.ext.as_ptr(), factor) != 0 };
        }
        false
    }

    pub fn play_note(&mut self, instrument: i32, note: i32, volume: f64, panning: f64) -> i32 {
        if let Some(f) = self.interactive.as_ref().and_then(|i| i.play_note) {
            // SAFETY: `self.ext` is valid and `f` came from `openmpt_module_ext_get_interface`.
            return unsafe { f(self.ext.as_ptr(), instrument, note, volume, panning) };
        }
        -1
    }

    pub fn stop_note(&mut self, channel: i32) -> bool {
        if let Some(f) = self.interactive.as_ref().and_then(|i| i.stop_note) {
            // SAFETY: `self.ext` is valid and `f` came from `openmpt_module_ext_get_interface`.
            return unsafe { f(self.ext.as_ptr(), channel) != 0 };
        }
        false
    }

    pub fn set_repeat_count(&mut self, repeat_count: i32) -> bool {
        // SAFETY: `self.ptr` is uniquely borrowed and valid.
        unsafe { openmpt_module_set_repeat_count(self.ptr.as_ptr(), repeat_count) != 0 }
    }

    pub fn select_subsong(&mut self, subsong: i32) -> bool {
        // SAFETY: `self.ptr` is uniquely borrowed and valid.
        unsafe { openmpt_module_select_subsong(self.ptr.as_ptr(), subsong) != 0 }
    }

    pub fn duration_seconds(&mut self) -> f64 {
        // SAFETY: `self.ptr` is uniquely borrowed and valid.
        unsafe { openmpt_module_get_duration_seconds(self.ptr.as_ptr()) }
    }

    pub fn set_position_seconds(&mut self, seconds: f64) -> f64 {
        // SAFETY: `self.ptr` is uniquely borrowed and valid.
        unsafe { openmpt_module_set_position_seconds(self.ptr.as_ptr(), seconds) }
    }

    pub fn position_seconds(&mut self) -> f64 {
        // SAFETY: `self.ptr` is uniquely borrowed and valid.
        unsafe { openmpt_module_get_position_seconds(self.ptr.as_ptr()) }
    }

    pub fn read_float_stereo(
        &mut self,
        sample_rate: i32,
        left: &mut [f32],
        right: &mut [f32],
    ) -> usize {
        let count = left.len().min(right.len());
        if count == 0 {
            return 0;
        }
        // SAFETY: Both `left` and `right` are valid writable buffers of at least `count` `f32` elements.
        unsafe {
            openmpt_module_read_float_stereo(
                self.ptr.as_ptr(),
                sample_rate,
                count,
                left.as_mut_ptr(),
                right.as_mut_ptr(),
            )
        }
    }

    pub fn metadata(&mut self, key: &CStr) -> String {
        // SAFETY: `self.ptr` is valid and `key` is NUL-terminated.
        let raw = unsafe { openmpt_module_get_metadata(self.ptr.as_ptr(), key.as_ptr()) };
        // SAFETY: `raw` is null or a libopenmpt-allocated string.
        unsafe { take_string(raw) }
    }

    pub fn current_speed(&mut self) -> i32 {
        // SAFETY: `self.ptr` is valid.
        unsafe { openmpt_module_get_current_speed(self.ptr.as_ptr()) }
    }

    pub fn current_tempo(&mut self) -> i32 {
        // SAFETY: `self.ptr` is valid.
        let tempo = unsafe { openmpt_module_get_current_tempo2(self.ptr.as_ptr()) };
        if tempo.is_finite() {
            tempo.round() as i32
        } else {
            0
        }
    }

    pub fn current_order(&mut self) -> i32 {
        // SAFETY: `self.ptr` is valid.
        unsafe { openmpt_module_get_current_order(self.ptr.as_ptr()) }
    }

    pub fn current_pattern(&mut self) -> i32 {
        // SAFETY: `self.ptr` is valid.
        unsafe { openmpt_module_get_current_pattern(self.ptr.as_ptr()) }
    }

    pub fn current_row(&mut self) -> i32 {
        // SAFETY: `self.ptr` is valid.
        unsafe { openmpt_module_get_current_row(self.ptr.as_ptr()) }
    }

    pub fn current_playing_channels(&mut self) -> i32 {
        // SAFETY: `self.ptr` is valid.
        unsafe { openmpt_module_get_current_playing_channels(self.ptr.as_ptr()) }
    }

    pub fn current_channel_vu_mono(&mut self, channel: i32) -> f32 {
        // SAFETY: `self.ptr` is valid.
        unsafe { openmpt_module_get_current_channel_vu_mono(self.ptr.as_ptr(), channel) }
    }

    pub fn current_channel_vu_left(&mut self, channel: i32) -> f32 {
        // SAFETY: `self.ptr` is valid.
        unsafe { openmpt_module_get_current_channel_vu_left(self.ptr.as_ptr(), channel) }
    }

    pub fn current_channel_vu_right(&mut self, channel: i32) -> f32 {
        // SAFETY: `self.ptr` is valid.
        unsafe { openmpt_module_get_current_channel_vu_right(self.ptr.as_ptr(), channel) }
    }

    pub fn num_subsongs(&mut self) -> i32 {
        // SAFETY: `self.ptr` is valid.
        unsafe { openmpt_module_get_num_subsongs(self.ptr.as_ptr()) }
    }

    pub fn num_channels(&mut self) -> i32 {
        // SAFETY: `self.ptr` is valid.
        unsafe { openmpt_module_get_num_channels(self.ptr.as_ptr()) }
    }

    pub fn num_orders(&mut self) -> i32 {
        // SAFETY: `self.ptr` is valid.
        unsafe { openmpt_module_get_num_orders(self.ptr.as_ptr()) }
    }

    pub fn num_patterns(&mut self) -> i32 {
        // SAFETY: `self.ptr` is valid.
        unsafe { openmpt_module_get_num_patterns(self.ptr.as_ptr()) }
    }

    pub fn num_instruments(&mut self) -> i32 {
        // SAFETY: `self.ptr` is valid.
        unsafe { openmpt_module_get_num_instruments(self.ptr.as_ptr()) }
    }

    pub fn num_samples(&mut self) -> i32 {
        // SAFETY: `self.ptr` is valid.
        unsafe { openmpt_module_get_num_samples(self.ptr.as_ptr()) }
    }

    pub fn subsong_name(&mut self, index: i32) -> String {
        // SAFETY: `self.ptr` is valid.
        let raw = unsafe { openmpt_module_get_subsong_name(self.ptr.as_ptr(), index) };
        // SAFETY: `raw` is null or a libopenmpt-allocated string.
        unsafe { take_string(raw) }
    }

    pub fn channel_name(&mut self, index: i32) -> String {
        // SAFETY: `self.ptr` is valid.
        let raw = unsafe { openmpt_module_get_channel_name(self.ptr.as_ptr(), index) };
        // SAFETY: `raw` is null or a libopenmpt-allocated string.
        unsafe { take_string(raw) }
    }

    pub fn pattern_name(&mut self, index: i32) -> String {
        // SAFETY: `self.ptr` is valid.
        let raw = unsafe { openmpt_module_get_pattern_name(self.ptr.as_ptr(), index) };
        // SAFETY: `raw` is null or a libopenmpt-allocated string.
        unsafe { take_string(raw) }
    }

    pub fn instrument_name(&mut self, index: i32) -> String {
        // SAFETY: `self.ptr` is valid.
        let raw = unsafe { openmpt_module_get_instrument_name(self.ptr.as_ptr(), index) };
        // SAFETY: `raw` is null or a libopenmpt-allocated string.
        unsafe { take_string(raw) }
    }

    pub fn sample_name(&mut self, index: i32) -> String {
        // SAFETY: `self.ptr` is valid.
        let raw = unsafe { openmpt_module_get_sample_name(self.ptr.as_ptr(), index) };
        // SAFETY: `raw` is null or a libopenmpt-allocated string.
        unsafe { take_string(raw) }
    }

    pub fn order_pattern(&mut self, order: i32) -> Option<i32> {
        // SAFETY: `self.ptr` is valid.
        let pattern = unsafe { openmpt_module_get_order_pattern(self.ptr.as_ptr(), order) };
        let count = self.num_patterns();
        if pattern >= 0 && pattern < count && self.pattern_num_rows(pattern) > 0 {
            Some(pattern)
        } else {
            None
        }
    }

    pub fn pattern_num_rows(&mut self, pattern: i32) -> i32 {
        // SAFETY: `self.ptr` is valid.
        unsafe { openmpt_module_get_pattern_num_rows(self.ptr.as_ptr(), pattern) }
    }

    pub fn format_cell(
        &mut self,
        pattern: i32,
        row: i32,
        channel: i32,
        width: usize,
        pad: bool,
    ) -> String {
        // SAFETY: `self.ptr` is valid.
        let raw = unsafe {
            openmpt_module_format_pattern_row_channel(
                self.ptr.as_ptr(),
                pattern,
                row,
                channel,
                width,
                c_int::from(pad),
            )
        };
        // SAFETY: `raw` is null or a libopenmpt-allocated string.
        unsafe { take_string(raw) }
    }

    pub fn pattern_row_channel_command(
        &mut self,
        pattern: i32,
        row: i32,
        channel: i32,
        command: c_int,
    ) -> u8 {
        // SAFETY: `self.ptr` is valid.
        unsafe {
            openmpt_module_get_pattern_row_channel_command(
                self.ptr.as_ptr(),
                pattern,
                row,
                channel,
                command,
            )
        }
    }

    #[cfg(modtrak_openmpt_scopes)]
    pub fn copy_channel_scopes(&mut self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let Ok(cap) = i32::try_from(out.len()) else {
            return 0;
        };
        if cap <= 0 {
            return 0;
        }
        // SAFETY: `self.ptr` is valid and `out` contains `cap * 256` contiguous `f32` elements.
        let n = unsafe {
            modtrak_openmpt_copy_channel_scopes(
                self.ptr.as_ptr(),
                out.as_mut_ptr().cast::<f32>(),
                cap,
            )
        };
        usize::try_from(n).unwrap_or(0)
    }

    /// Copies 4 values per channel (note, instrument, volume 0..4096, pan 0..256).
    #[cfg(modtrak_openmpt_scopes)]
    pub fn copy_channel_telemetry(&mut self, out: &mut [i32]) -> usize {
        let cap = i32::try_from(out.len() / 4).unwrap_or(0);
        if cap <= 0 {
            return 0;
        }
        // SAFETY: `self.ptr` is valid; `out` holds at least `cap * 4` slots.
        let n = unsafe {
            modtrak_openmpt_copy_channel_telemetry(self.ptr.as_ptr(), out.as_mut_ptr(), cap)
        };
        usize::try_from(n).unwrap_or(0)
    }

    #[cfg(modtrak_openmpt_scopes)]
    pub fn set_vblank_timing(&mut self, mode: i32) {
        // SAFETY: `self.ptr` is valid and uniquely borrowed.
        unsafe { modtrak_openmpt_set_vblank_timing(self.ptr.as_ptr(), mode) };
    }
}

impl Drop for OpenMptModule {
    fn drop(&mut self) {
        // SAFETY: `self.ext` is exclusively owned and destroyed exactly once on drop.
        unsafe { openmpt_module_ext_destroy(self.ext.as_ptr()) };
    }
}
