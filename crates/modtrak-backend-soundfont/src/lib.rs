//! Worker-thread-owned rustySynth-ext SoundFont (.sf2 / .sf3) MIDI backend.
#![cfg_attr(debug_assertions, deny(warnings))]
#![forbid(unsafe_code)]

use std::{
    io::Cursor,
    marker::PhantomData,
    panic::{AssertUnwindSafe, catch_unwind},
    rc::Rc,
    sync::Arc,
};

use modtrak_audio_core::{
    MidiBackendId,
    midi::{MidiMessageData, MidiSynth, MidiSynthError, SoundFontInfo, validate_midi_sample_rate},
    sanitize_stereo_pcm,
};
use rustysynth_ext::{SoundFont, Synthesizer, SynthesizerSettings};

fn check_riff_sfbk(bytes: &[u8]) -> Result<(), MidiSynthError> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"sfbk" {
        return Err(MidiSynthError::SoundFont(
            "not a valid RIFF/sfbk SoundFont".to_owned(),
        ));
    }
    Ok(())
}

fn load_soundfont(bytes: &[u8]) -> Result<Arc<SoundFont>, MidiSynthError> {
    check_riff_sfbk(bytes)?;
    let result = catch_unwind(AssertUnwindSafe(|| SoundFont::new(&mut Cursor::new(bytes))));
    match result {
        Ok(Ok(font)) => Ok(Arc::new(font)),
        Ok(Err(err)) => Err(MidiSynthError::SoundFont(format!("{err:?}"))),
        Err(_) => Err(MidiSynthError::SoundFont(
            "malformed SoundFont chunk structure".to_owned(),
        )),
    }
}

/// Validate a SoundFont (.sf2 or .sf3) buffer and return basic bank metadata.
pub fn validate_soundfont_bytes(bytes: &[u8]) -> Result<SoundFontInfo, MidiSynthError> {
    let font = load_soundfont(bytes)?;
    let info = font.get_info();
    let compressed_sf3 =
        info.get_version().get_major() >= 3 || bytes.windows(4).any(|w| w == b"OggS");
    let raw_name = info.get_bank_name().trim();
    let name = if raw_name.is_empty() {
        "SoundFont".to_owned()
    } else {
        raw_name.to_owned()
    };
    let preset_table = font
        .get_presets()
        .iter()
        .filter_map(|preset| {
            let bank = u16::try_from(preset.get_bank_number()).ok()?;
            let patch = u8::try_from(preset.get_patch_number()).ok()?;
            Some((bank, patch, preset.get_name().trim().to_owned()))
        })
        .collect();
    Ok(SoundFontInfo {
        name,
        presets: font.get_presets().len(),
        instruments: font.get_instruments().len(),
        samples: font.get_sample_headers().len(),
        compressed_sf3,
        preset_table,
    })
}

/// Parsed SoundFont handle reusable across `SoundFontBackend` instances on the worker thread.
#[derive(Clone)]
pub struct SoundFontHandle(Arc<SoundFont>);

pub fn load_soundfont_handle(bytes: &[u8]) -> Result<SoundFontHandle, MidiSynthError> {
    load_soundfont(bytes).map(SoundFontHandle)
}

/// Construct, use, and drop on the same playback worker thread.
pub struct SoundFontBackend {
    synth: Synthesizer,
    font: Arc<SoundFont>,
    fallback_synths: Vec<(Arc<SoundFont>, Synthesizer)>,
    rate: u32,
    channel_msb: [u8; 16],
    channel_lsb: [u8; 16],
    channel_target: [usize; 16],
    scratch_l: Vec<f32>,
    scratch_r: Vec<f32>,
    _owner_thread: PhantomData<Rc<()>>,
}

fn font_has_preset(font: &SoundFont, bank: i32, program: i32) -> bool {
    font.get_presets()
        .iter()
        .any(|p| p.get_bank_number() == bank && p.get_patch_number() == program)
}

impl SoundFontBackend {
    pub fn from_bytes(bytes: &[u8], rate: u32) -> Result<Self, MidiSynthError> {
        validate_midi_sample_rate(rate)?;
        let font = load_soundfont(bytes)?;
        Self::from_font(SoundFontHandle(font), rate)
    }

    pub fn from_font(font: SoundFontHandle, rate: u32) -> Result<Self, MidiSynthError> {
        validate_midi_sample_rate(rate)?;
        let synth = Self::build_synth(&font.0, rate)?;
        Ok(Self {
            synth,
            font: font.0,
            fallback_synths: Vec::new(),
            rate,
            channel_msb: [0; 16],
            channel_lsb: [0; 16],
            channel_target: [0; 16],
            scratch_l: Vec::new(),
            scratch_r: Vec::new(),
            _owner_thread: PhantomData,
        })
    }

    pub fn from_stack(fonts: Vec<SoundFontHandle>, rate: u32) -> Result<Self, MidiSynthError> {
        let mut iter = fonts.into_iter();
        let primary = iter
            .next()
            .ok_or_else(|| MidiSynthError::SoundFont("empty SoundFont stack".to_owned()))?;
        let mut backend = Self::from_font(primary, rate)?;
        for extra in iter {
            let synth = Self::build_synth(&extra.0, rate)?;
            backend.fallback_synths.push((extra.0, synth));
        }
        Ok(backend)
    }

    pub fn add_fallback_bytes(&mut self, bytes: &[u8]) -> Result<(), MidiSynthError> {
        let font = load_soundfont(bytes)?;
        let synth = Self::build_synth(&font, self.rate)?;
        self.fallback_synths.push((font, synth));
        Ok(())
    }

    pub fn into_font(self) -> Option<SoundFontHandle> {
        Some(SoundFontHandle(self.font))
    }

    fn build_synth(font: &Arc<SoundFont>, rate: u32) -> Result<Synthesizer, MidiSynthError> {
        let settings = SynthesizerSettings::new(rate as i32);
        let mut synth = Synthesizer::new(font, &settings)
            .map_err(|err| MidiSynthError::Synthesizer(format!("{err:?}")))?;
        synth.set_master_volume(0.6);
        Ok(synth)
    }

    fn resolve_target(&self, ch: usize, program: i32) -> usize {
        if self.fallback_synths.is_empty() {
            return 0;
        }
        let bank = if ch == 9 {
            128
        } else {
            i32::from(self.channel_msb[ch])
        };
        if font_has_preset(&self.font, bank, program) || font_has_preset(&self.font, 0, program) {
            return 0;
        }
        for (idx, (font, _)) in self.fallback_synths.iter().enumerate() {
            if font_has_preset(font, bank, program) || font_has_preset(font, 0, program) {
                return idx + 1;
            }
        }
        0
    }
}

impl MidiSynth for SoundFontBackend {
    fn backend_id(&self) -> MidiBackendId {
        MidiBackendId::SoundFont
    }

    fn process_message(&mut self, msg: MidiMessageData) {
        let ch_idx = usize::from(msg.channel & 0x0f);
        let ch = i32::from(msg.channel & 0x0f);
        let d1 = i32::from(msg.data1 & 0x7f);
        let d2 = i32::from(msg.data2 & 0x7f);
        let cmd = if msg.command == 0x90 && d2 == 0 {
            0x80
        } else {
            i32::from(msg.command & 0xf0)
        };
        if cmd == 0xB0 {
            if d1 == 0 {
                self.channel_msb[ch_idx] = d2 as u8;
            } else if d1 == 32 {
                self.channel_lsb[ch_idx] = d2 as u8;
            }
            self.synth.process_midi_message(ch, cmd, d1, d2);
            for (_, fb) in &mut self.fallback_synths {
                fb.process_midi_message(ch, cmd, d1, d2);
            }
            return;
        }
        if cmd == 0xC0 {
            let next_target = self.resolve_target(ch_idx, d1);
            if next_target != self.channel_target[ch_idx] {
                self.synth.process_midi_message(ch, 0xB0, 123, 0);
                for (_, fb) in &mut self.fallback_synths {
                    fb.process_midi_message(ch, 0xB0, 123, 0);
                }
                self.channel_target[ch_idx] = next_target;
            }
        }
        let target = self.channel_target[ch_idx];
        if target == 0 {
            self.synth.process_midi_message(ch, cmd, d1, d2);
        } else if let Some((_, fb)) = self.fallback_synths.get_mut(target - 1) {
            fb.process_midi_message(ch, cmd, d1, d2);
        }
    }

    fn render(&mut self, left: &mut [f32], right: &mut [f32]) {
        let len = left.len().min(right.len());
        if len == 0 {
            return;
        }
        self.synth.render(&mut left[..len], &mut right[..len]);
        if !self.fallback_synths.is_empty() {
            if self.scratch_l.len() < len {
                self.scratch_l.resize(len, 0.0);
                self.scratch_r.resize(len, 0.0);
            }
            for (_, fb) in &mut self.fallback_synths {
                fb.render(&mut self.scratch_l[..len], &mut self.scratch_r[..len]);
                for i in 0..len {
                    left[i] += self.scratch_l[i];
                    right[i] += self.scratch_r[i];
                }
            }
        }
        sanitize_stereo_pcm(&mut left[..len], &mut right[..len]);
    }

    fn reset(&mut self) -> Result<(), MidiSynthError> {
        self.synth.reset();
        for (_, fb) in &mut self.fallback_synths {
            fb.reset();
        }
        self.channel_msb.fill(0);
        self.channel_lsb.fill(0);
        self.channel_target.fill(0);
        Ok(())
    }

    fn all_notes_off(&mut self) {
        self.synth.note_off_all(false);
        for (_, fb) in &mut self.fallback_synths {
            fb.note_off_all(false);
        }
    }
}
