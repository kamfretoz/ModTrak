//! Worker-thread-owned ymfmidi / ymfm OPL3 FM MIDI backend.
#![cfg_attr(debug_assertions, deny(warnings))]
#![allow(unsafe_code)]

use std::{
    ffi::{c_int, c_long},
    marker::PhantomData,
    ptr::NonNull,
    rc::Rc,
};

use modtrak_audio_core::{
    MidiBackendId,
    midi::{MidiMessageData, MidiSynth, MidiSynthError, YmfMidiConfig, validate_midi_sample_rate},
    scale_clamp_stereo_pcm,
};

const BANK_DMXOPL_GM: &[u8] = include_bytes!("../../../third_party/ymfmidi/GENMIDI.wopl");
const BANK_DMXOPL_XG: &[u8] = include_bytes!("../../../third_party/ymfmidi/GENMIDI(XG).wopl");

const EMBEDDED_BANKS: &[(&str, &[u8])] = &[
    ("DMXOPL (General MIDI)", BANK_DMXOPL_GM),
    ("DMXOPL (Yamaha XG)", BANK_DMXOPL_XG),
];

#[repr(C)]
struct ModtrakYmfMidi {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn modtrak_ymfmidi_create(
        rate: c_long,
        num_chips: c_int,
        patch_data: *const u8,
        patch_len: usize,
    ) -> *mut ModtrakYmfMidi;
    fn modtrak_ymfmidi_destroy(dev: *mut ModtrakYmfMidi);
    fn modtrak_ymfmidi_reset(dev: *mut ModtrakYmfMidi, patch_data: *const u8, patch_len: usize);
    fn modtrak_ymfmidi_rt_note_on(dev: *mut ModtrakYmfMidi, ch: u8, note: u8, vel: u8);
    fn modtrak_ymfmidi_rt_note_off(dev: *mut ModtrakYmfMidi, ch: u8, note: u8);
    fn modtrak_ymfmidi_rt_note_aftertouch(dev: *mut ModtrakYmfMidi, ch: u8, note: u8, val: u8);
    fn modtrak_ymfmidi_rt_controller(dev: *mut ModtrakYmfMidi, ch: u8, ctrl: u8, val: u8);
    fn modtrak_ymfmidi_rt_patch(dev: *mut ModtrakYmfMidi, ch: u8, patch: u8);
    fn modtrak_ymfmidi_rt_channel_aftertouch(dev: *mut ModtrakYmfMidi, ch: u8, val: u8);
    fn modtrak_ymfmidi_rt_pitch_bend(dev: *mut ModtrakYmfMidi, ch: u8, msb: u8, lsb: u8);
    fn modtrak_ymfmidi_generate_f32(
        dev: *mut ModtrakYmfMidi,
        frames: c_int,
        out_l: *mut f32,
        out_r: *mut f32,
    ) -> c_int;
}

pub fn bank_count() -> u16 {
    EMBEDDED_BANKS.len() as u16
}

pub fn bank_name(bank_id: u16) -> Option<&'static str> {
    EMBEDDED_BANKS
        .get(usize::from(bank_id))
        .map(|(name, _)| *name)
}

fn bank_bytes(bank_id: u16) -> &'static [u8] {
    EMBEDDED_BANKS
        .get(usize::from(bank_id))
        .unwrap_or(&EMBEDDED_BANKS[0])
        .1
}

/// Construct, use, and drop on the same playback worker thread.
pub struct YmfMidiBackend {
    ptr: NonNull<ModtrakYmfMidi>,
    config: YmfMidiConfig,
    _owner_thread: PhantomData<Rc<()>>,
}

impl YmfMidiBackend {
    pub fn new(config: YmfMidiConfig, rate: u32) -> Result<Self, MidiSynthError> {
        validate_midi_sample_rate(rate)?;
        let bank = bank_bytes(config.bank_id);
        let chips = c_int::from(config.num_chips.max(1));
        // SAFETY: Valid parameters and static WOPL bank slice passed to `modtrak_ymfmidi_create`.
        let raw = unsafe {
            modtrak_ymfmidi_create(c_long::from(rate as i32), chips, bank.as_ptr(), bank.len())
        };
        let ptr = NonNull::new(raw).ok_or_else(|| {
            MidiSynthError::Synthesizer("ymfmidi OPL3 initialization failed".to_owned())
        })?;
        Ok(Self {
            ptr,
            config,
            _owner_thread: PhantomData,
        })
    }
}

impl Drop for YmfMidiBackend {
    fn drop(&mut self) {
        // SAFETY: `self.ptr` is exclusively owned and freed once.
        unsafe { modtrak_ymfmidi_destroy(self.ptr.as_ptr()) };
    }
}

impl MidiSynth for YmfMidiBackend {
    fn backend_id(&self) -> MidiBackendId {
        MidiBackendId::YmfMidi
    }

    fn process_message(&mut self, msg: MidiMessageData) {
        let ch = msg.channel & 0x0f;
        let d1 = msg.data1 & 0x7f;
        let d2 = msg.data2 & 0x7f;
        let dev = self.ptr.as_ptr();
        // SAFETY: `dev` is exclusively owned and live.
        unsafe {
            match msg.command {
                0x80 => modtrak_ymfmidi_rt_note_off(dev, ch, d1),
                0x90 => {
                    if d2 == 0 {
                        modtrak_ymfmidi_rt_note_off(dev, ch, d1);
                    } else {
                        modtrak_ymfmidi_rt_note_on(dev, ch, d1, d2);
                    }
                }
                0xA0 => modtrak_ymfmidi_rt_note_aftertouch(dev, ch, d1, d2),
                0xB0 => modtrak_ymfmidi_rt_controller(dev, ch, d1, d2),
                0xC0 => modtrak_ymfmidi_rt_patch(dev, ch, d1),
                0xD0 => modtrak_ymfmidi_rt_channel_aftertouch(dev, ch, d1),
                0xE0 => modtrak_ymfmidi_rt_pitch_bend(dev, ch, d2, d1),
                _ => {}
            }
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let frames = left.len().min(right.len());
        if frames == 0 {
            return;
        }
        let chunk = frames.min((c_int::MAX / 2) as usize);
        // SAFETY: `self.ptr`, `left`, and `right` are valid for `chunk` planar `f32` samples.
        let rendered = unsafe {
            modtrak_ymfmidi_generate_f32(
                self.ptr.as_ptr(),
                chunk as c_int,
                left.as_mut_ptr(),
                right.as_mut_ptr(),
            )
        };
        let count = usize::try_from(rendered).unwrap_or(0).min(chunk);
        // Compensate for OPL3's low nominal output compared to SoundFont playback.
        scale_clamp_stereo_pcm(&mut left[..count], &mut right[..count], 2.0);
        if count < frames {
            left[count..frames].fill(0.0);
            right[count..frames].fill(0.0);
        }
    }

    fn reset(&mut self) -> Result<(), MidiSynthError> {
        let bank = bank_bytes(self.config.bank_id);
        // SAFETY: `self.ptr` is exclusively owned and `bank` is static.
        unsafe { modtrak_ymfmidi_reset(self.ptr.as_ptr(), bank.as_ptr(), bank.len()) };
        Ok(())
    }

    fn all_notes_off(&mut self) {
        let dev = self.ptr.as_ptr();
        for ch in 0u8..16 {
            // SAFETY: `dev` is exclusively owned and live; CC 123 turns off all notes on `ch`.
            unsafe { modtrak_ymfmidi_rt_controller(dev, ch, 123, 0) };
        }
    }
}
