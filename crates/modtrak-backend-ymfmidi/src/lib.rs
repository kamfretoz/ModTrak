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
    fn modtrak_ymfmidi_reset(dev: *mut ModtrakYmfMidi);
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

pub fn validate_opl_bank_bytes(bytes: &[u8]) -> Result<(), MidiSynthError> {
    if bytes.is_empty() {
        return Err(MidiSynthError::Synthesizer(
            "OPL patch bank file is empty".to_owned(),
        ));
    }
    // SAFETY: `bytes` is a valid non-empty slice for the duration of the call.
    let raw = unsafe { modtrak_ymfmidi_create(44_100, 1, bytes.as_ptr(), bytes.len()) };
    if raw.is_null() {
        return Err(MidiSynthError::Synthesizer(
            "unsupported or malformed OPL patch bank (.wopl/.op2/.ad/.opl/.tmb)".to_owned(),
        ));
    }
    // SAFETY: `raw` is non-null and owned by this validation call.
    unsafe { modtrak_ymfmidi_destroy(raw) };
    Ok(())
}

/// Construct, use, and drop on the same playback worker thread.
pub struct YmfMidiBackend {
    ptr: NonNull<ModtrakYmfMidi>,
    _owner_thread: PhantomData<Rc<()>>,
}

impl YmfMidiBackend {
    pub fn new(config: YmfMidiConfig, rate: u32) -> Result<Self, MidiSynthError> {
        validate_midi_sample_rate(rate)?;
        let bank = config
            .custom_bank_bytes
            .as_deref()
            .unwrap_or_else(|| bank_bytes(config.bank_id));
        let chips = c_int::from(config.num_chips.max(1));
        // SAFETY: Valid parameters and patch bank slice passed to `modtrak_ymfmidi_create`.
        let raw = unsafe {
            modtrak_ymfmidi_create(c_long::from(rate as i32), chips, bank.as_ptr(), bank.len())
        };
        let ptr = NonNull::new(raw).ok_or_else(|| {
            MidiSynthError::Synthesizer("ymfmidi OPL3 initialization failed".to_owned())
        })?;
        Ok(Self {
            ptr,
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
        // SAFETY: `self.ptr` is exclusively owned and live; `OPLPlayer::reset()` retains loaded patches.
        unsafe { modtrak_ymfmidi_reset(self.ptr.as_ptr()) };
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

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn render_rms(synth: &mut YmfMidiBackend, frames: usize) -> f32 {
        let mut left = vec![0.0_f32; frames];
        let mut right = vec![0.0_f32; frames];
        synth.render(&mut left, &mut right);
        let energy: f64 = left
            .iter()
            .zip(&right)
            .map(|(&l, &r)| f64::from(l) * f64::from(l) + f64::from(r) * f64::from(r))
            .sum();
        (energy / (2.0 * frames.max(1) as f64)).sqrt() as f32
    }

    fn msg(channel: u8, command: u8, data1: u8, data2: u8) -> MidiMessageData {
        MidiMessageData {
            channel,
            command,
            data1,
            data2,
        }
    }

    #[test]
    fn note_off_and_vel_zero_release_and_allow_retrigger() -> Result<(), MidiSynthError> {
        for patch in [19_u8, 90_u8] {
            let mut synth = YmfMidiBackend::new(YmfMidiConfig::default(), RATE)?;
            synth.process_message(msg(0, 0xC0, patch, 0));

            // Play, release via NoteOff, verify silence.
            synth.process_message(msg(0, 0x90, 60, 100));
            let active_rms = render_rms(&mut synth, 12_000);
            assert!(
                active_rms > 0.02,
                "patch {patch}: expected audible note, got RMS {active_rms}"
            );

            synth.process_message(msg(0, 0x80, 60, 0));
            let _ = render_rms(&mut synth, 96_000);
            let tail_rms = render_rms(&mut synth, 12_000);
            assert!(
                tail_rms < 0.005,
                "patch {patch}: note stayed stuck after NoteOff (tail RMS {tail_rms})"
            );

            // Retrigger the exact same note, then release via NoteOn vel=0.
            synth.process_message(msg(0, 0x90, 60, 100));
            let retriggered_rms = render_rms(&mut synth, 12_000);
            assert!(
                retriggered_rms > 0.02,
                "patch {patch}: failed to retrigger same note (RMS {retriggered_rms})"
            );

            synth.process_message(msg(0, 0x90, 60, 0));
            let _ = render_rms(&mut synth, 96_000);
            let tail2_rms = render_rms(&mut synth, 12_000);
            assert!(
                tail2_rms < 0.005,
                "patch {patch}: note stayed stuck after NoteOn vel=0 (tail RMS {tail2_rms})"
            );
        }
        Ok(())
    }

    #[test]
    fn cc123_and_cc120_release_even_before_rendering() -> Result<(), MidiSynthError> {
        let mut synth = YmfMidiBackend::new(YmfMidiConfig::default(), RATE)?;
        synth.process_message(msg(0, 0xC0, 19, 0));
        synth.process_message(msg(0, 0x90, 60, 100));
        synth.process_message(msg(0, 0xB0, 123, 0));
        let _ = render_rms(&mut synth, 96_000);
        let tail_rms = render_rms(&mut synth, 12_000);
        assert!(
            tail_rms < 0.005,
            "CC 123 failed to release same-frame NoteOn (tail RMS {tail_rms})"
        );

        synth.process_message(msg(0, 0x90, 64, 100));
        let active_rms = render_rms(&mut synth, 4_800);
        assert!(active_rms > 0.02);
        synth.process_message(msg(0, 0xB0, 120, 0));
        let _ = render_rms(&mut synth, 4_800);
        let cut_rms = render_rms(&mut synth, 4_800);
        assert!(
            cut_rms < 0.005,
            "CC 120 failed to silence active note immediately (RMS {cut_rms})"
        );
        Ok(())
    }

    #[test]
    fn same_frame_note_on_then_note_off_without_prior_voice_does_not_stick()
    -> Result<(), MidiSynthError> {
        let mut synth = YmfMidiBackend::new(YmfMidiConfig::default(), RATE)?;
        synth.process_message(msg(0, 0xC0, 19, 0));
        synth.process_message(msg(0, 0x90, 60, 100));
        synth.process_message(msg(0, 0x80, 60, 0));
        let _ = render_rms(&mut synth, 96_000);
        let tail_rms = render_rms(&mut synth, 12_000);
        assert!(
            tail_rms < 0.005,
            "same-frame NoteOn+NoteOff stayed stuck (tail RMS {tail_rms})"
        );
        Ok(())
    }

    #[test]
    fn same_frame_overlap_note_on_before_note_off_keeps_new_note() -> Result<(), MidiSynthError> {
        let mut synth = YmfMidiBackend::new(YmfMidiConfig::default(), RATE)?;
        synth.process_message(msg(0, 0xC0, 19, 0));
        synth.process_message(msg(0, 0x90, 60, 100));
        let _ = render_rms(&mut synth, 4_800);

        // Retrigger on same frame before previous note's NoteOff arrives.
        synth.process_message(msg(0, 0x90, 60, 100));
        synth.process_message(msg(0, 0x80, 60, 0));
        let held_rms = render_rms(&mut synth, 24_000);
        assert!(
            held_rms > 0.02,
            "same-frame overlap killed the new note (RMS {held_rms})"
        );

        synth.process_message(msg(0, 0x80, 60, 0));
        let _ = render_rms(&mut synth, 96_000);
        let tail_rms = render_rms(&mut synth, 12_000);
        assert!(
            tail_rms < 0.005,
            "retriggered note stayed stuck after final NoteOff (tail RMS {tail_rms})"
        );
        Ok(())
    }

    #[test]
    fn voices_remain_reusable_after_exceeding_chip_polyphony() -> Result<(), MidiSynthError> {
        let mut synth = YmfMidiBackend::new(YmfMidiConfig::default(), RATE)?;
        synth.process_message(msg(0, 0xC0, 19, 0));
        for i in 0_u8..100 {
            let note = 36 + (i % 48);
            synth.process_message(msg(0, 0x90, note, 100));
            let _ = render_rms(&mut synth, 240);
            synth.process_message(msg(0, 0x80, note, 0));
            let _ = render_rms(&mut synth, 240);
        }
        let _ = render_rms(&mut synth, 96_000);
        let quiet_rms = render_rms(&mut synth, 12_000);
        assert!(
            quiet_rms < 0.005,
            "stuck voices left ringing after 100 notes (RMS {quiet_rms})"
        );

        synth.process_message(msg(0, 0x90, 64, 100));
        let new_note_rms = render_rms(&mut synth, 12_000);
        assert!(
            new_note_rms > 0.02,
            "could not allocate voice after 100 notes (RMS {new_note_rms})"
        );
        Ok(())
    }

    #[test]
    fn simultaneous_polyphony_steals_oldest_and_releases_cleanly() -> Result<(), MidiSynthError> {
        let mut synth = YmfMidiBackend::new(YmfMidiConfig::default(), RATE)?;
        for ch in 0_u8..4 {
            synth.process_message(msg(ch, 0xC0, 19, 0));
        }
        // Hold 80 simultaneous notes (exceeding 4 * 18 = 72 OPL3 voices), advancing between onsets.
        for i in 0_u8..80 {
            let ch = i / 20;
            let note = 40 + (i % 20);
            synth.process_message(msg(ch, 0x90, note, 100));
            let _ = render_rms(&mut synth, 64);
        }
        let held_rms = render_rms(&mut synth, 4_800);
        assert!(held_rms > 0.05);

        for i in 0_u8..80 {
            let ch = i / 20;
            let note = 40 + (i % 20);
            synth.process_message(msg(ch, 0x80, note, 0));
        }
        let _ = render_rms(&mut synth, 96_000);
        let tail_rms = render_rms(&mut synth, 12_000);
        assert!(
            tail_rms < 0.005,
            "stolen/held voices stayed stuck after NoteOff (RMS {tail_rms})"
        );
        Ok(())
    }

    #[test]
    fn reset_clears_voices_and_retains_loaded_patches() -> Result<(), MidiSynthError> {
        let mut synth = YmfMidiBackend::new(YmfMidiConfig::default(), RATE)?;
        synth.process_message(msg(0, 0xC0, 19, 0));
        synth.process_message(msg(0, 0x90, 60, 100));
        assert!(render_rms(&mut synth, 4_800) > 0.02);

        synth.reset()?;
        assert!(render_rms(&mut synth, 4_800) < 0.001);

        synth.process_message(msg(0, 0xC0, 19, 0));
        synth.process_message(msg(0, 0x90, 60, 100));
        assert!(render_rms(&mut synth, 4_800) > 0.02);
        Ok(())
    }
}
