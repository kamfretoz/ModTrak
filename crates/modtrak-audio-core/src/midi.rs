use thiserror::Error;

use crate::{MAX_AUDIO_RATE, MIN_MIDI_RATE, MidiBackendId};

#[derive(Debug, Error)]
pub enum MidiSynthError {
    #[error("SoundFont parser: {0}")]
    SoundFont(String),
    #[error("synthesizer: {0}")]
    Synthesizer(String),
    #[error("unsupported sample rate {0} Hz; expected 16000..=192000")]
    SampleRate(u32),
    #[error("MIDI backend unavailable: {0}")]
    Unavailable(&'static str),
}

pub fn validate_midi_sample_rate(rate: u32) -> Result<(), MidiSynthError> {
    if !(MIN_MIDI_RATE..=MAX_AUDIO_RATE).contains(&rate) {
        return Err(MidiSynthError::SampleRate(rate));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiMessageData {
    pub channel: u8,
    pub command: u8,
    pub data1: u8,
    pub data2: u8,
}

impl MidiMessageData {
    /// Serialize a channel voice MIDI message into 2- or 3-byte wire format.
    pub const fn to_raw_bytes(self) -> ([u8; 3], usize) {
        let status = (self.command & 0xF0) | (self.channel & 0x0F);
        let d1 = self.data1 & 0x7F;
        let d2 = self.data2 & 0x7F;
        match self.command & 0xF0 {
            0xC0 | 0xD0 => ([status, d1, 0], 2),
            0x80 | 0x90 | 0xA0 | 0xB0 | 0xE0 => ([status, d1, d2], 3),
            _ => ([0, 0, 0], 0),
        }
    }

    /// Parse a single channel voice MIDI message from raw wire bytes (ignores SysEx/System messages).
    pub fn from_raw_bytes(bytes: &[u8]) -> Option<Self> {
        let &status = bytes.first()?;
        if !(0x80..0xF0).contains(&status) {
            return None;
        }
        let command = status & 0xF0;
        let channel = status & 0x0F;
        match command {
            0xC0 | 0xD0 => (bytes.len() >= 2).then(|| Self {
                channel,
                command,
                data1: bytes[1] & 0x7F,
                data2: 0,
            }),
            0x80 | 0x90 | 0xA0 | 0xB0 | 0xE0 => (bytes.len() >= 3).then(|| Self {
                channel,
                command,
                data1: bytes[1] & 0x7F,
                data2: bytes[2] & 0x7F,
            }),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YmfMidiConfig {
    pub bank_id: u16,
    pub num_chips: u8,
    pub custom_bank_bytes: Option<std::sync::Arc<[u8]>>,
}

impl Default for YmfMidiConfig {
    fn default() -> Self {
        Self {
            bank_id: 0,
            num_chips: 4,
            custom_bank_bytes: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SoundFontInfo {
    pub name: String,
    pub presets: usize,
    pub instruments: usize,
    pub samples: usize,
    pub compressed_sf3: bool,
    pub preset_table: Vec<(u16, u8, String)>,
}

impl SoundFontInfo {
    /// Resolve requested `(bank, program)` against loaded SoundFont presets, flagging Bank 0 fallback.
    pub fn resolve_preset(&self, bank: u16, program: u8) -> (u16, bool, Option<&str>) {
        if let Some((_, _, name)) = self
            .preset_table
            .iter()
            .find(|(b, p, _)| *b == bank && *p == program)
        {
            return (bank, false, Some(name.as_str()));
        }
        if bank != 0
            && let Some((_, _, name)) = self
                .preset_table
                .iter()
                .find(|(b, p, _)| *b == 0 && *p == program)
        {
            return (0, true, Some(name.as_str()));
        }
        (0, true, None)
    }
}

/// Worker-thread-owned real-time MIDI synthesizer.
pub trait MidiSynth {
    fn backend_id(&self) -> MidiBackendId;
    fn process_message(&mut self, msg: MidiMessageData);
    fn render(&mut self, left: &mut [f32], right: &mut [f32]);
    fn reset(&mut self) -> Result<(), MidiSynthError>;
    fn all_notes_off(&mut self) {}
}
