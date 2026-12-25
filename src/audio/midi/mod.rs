//! Worker-owned MIDI playback over pluggable `MidiSynth` backends (SoundFont & ymfmidi).

pub mod hardware;
pub mod score;
pub(crate) mod smf;

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use midly::MidiMessage;
pub use modtrak_audio_core::{
    MidiBackendId, MidiEngineChoice,
    midi::{MidiMessageData, MidiSynth, MidiSynthError, SoundFontInfo, YmfMidiConfig},
};
use thiserror::Error;

use super::{read, registry};
use crate::audio::midi::smf::{MIDI_LIMIT, MidiLoopKind, MidiLoopScanner, SmfError};
use modtrak_audio_core::MidiLoopPolicy;

const BANK_LIMIT: u64 = 512 * 1024 * 1024;
const TAIL_SECONDS: u64 = 2;
const PREROLL_SECONDS: u64 = 2;
const FADE_SECONDS: f64 = 0.01;

#[derive(Debug, Error)]
pub enum MidiError {
    #[error(transparent)]
    File(#[from] read::FileError),
    #[error("invalid MIDI header or timing")]
    InvalidHeader,
    #[error("unsupported MIDI format {0}; only SMF 0/1 are supported")]
    UnsupportedFormat(u16),
    #[error("unsupported MIDI SMPTE timing; positive PPQN is required")]
    UnsupportedTiming,
    #[error("MIDI parser: {0}")]
    Midi(#[from] midly::Error),
    #[error("SoundFont parser: {0}")]
    SoundFont(String),
    #[error("synthesizer: {0}")]
    Synthesizer(String),
    #[error("unsupported sample rate {0} Hz; expected 16000..=192000")]
    SampleRate(u32),
    #[error("MIDI backend unavailable: {0}")]
    Unavailable(&'static str),
    #[error("nonfinite or negative seek target")]
    SeekTarget,
    #[error("MIDI seek cancelled")]
    Cancelled,
    #[error("stereo output buffers must have equal lengths")]
    BufferLength,
    #[error("MIDI duration cannot be represented in output frames")]
    Duration,
}

impl From<MidiSynthError> for MidiError {
    fn from(error: MidiSynthError) -> Self {
        match error {
            MidiSynthError::SoundFont(msg) => Self::SoundFont(msg),
            MidiSynthError::Synthesizer(msg) => Self::Synthesizer(msg),
            MidiSynthError::SampleRate(rate) => Self::SampleRate(rate),
            MidiSynthError::Unavailable(msg) => Self::Unavailable(msg),
        }
    }
}

impl MidiError {
    pub fn missing_bank(&self, bank: &Path) -> bool {
        matches!(self, Self::File(read::FileError::Io { path, source })
            if path == bank && source.kind() == std::io::ErrorKind::NotFound)
    }
}

impl From<SmfError> for MidiError {
    fn from(error: SmfError) -> Self {
        match error {
            SmfError::InvalidHeader => Self::InvalidHeader,
            SmfError::UnsupportedFormat(format) => Self::UnsupportedFormat(format),
            SmfError::UnsupportedTiming => Self::UnsupportedTiming,
            SmfError::Parse(err) => Self::Midi(err),
            SmfError::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Debug, Clone)]
pub enum MidiSynthSpec {
    SoundFont { bank_path: PathBuf },
    YmfMidi(YmfMidiConfig),
    Hardware { port_name: Option<String> },
}

#[derive(Debug, Clone, Copy)]
struct MidiEvent {
    frame: u64,
    channel: u8,
    command: u8,
    data1: u8,
    data2: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoteState {
    Off,
    Held(u8),
    Sustained(u8),
}

struct FastForwardState {
    sustain: [bool; 16],
    notes: [NoteState; 16 * 128],
}

impl FastForwardState {
    fn new() -> Self {
        Self {
            sustain: [false; 16],
            notes: [NoteState::Off; 16 * 128],
        }
    }

    fn note_off(&mut self, channel: usize, key: u8) {
        let slot = &mut self.notes[channel * 128 + usize::from(key & 0x7f)];
        if self.sustain[channel] {
            if let NoteState::Held(vel) = *slot {
                *slot = NoteState::Sustained(vel);
            }
        } else {
            *slot = NoteState::Off;
        }
    }

    fn note_on(&mut self, channel: usize, key: u8, velocity: u8) {
        if velocity == 0 {
            self.note_off(channel, key);
        } else {
            self.notes[channel * 128 + usize::from(key & 0x7f)] = NoteState::Held(velocity);
        }
    }

    fn release_sustained(&mut self, channel: usize) {
        for slot in &mut self.notes[channel * 128..(channel + 1) * 128] {
            if matches!(*slot, NoteState::Sustained(_)) {
                *slot = NoteState::Off;
            }
        }
    }

    fn apply_event(&mut self, event: MidiEvent, synth: &mut dyn MidiSynth) {
        let ch = usize::from(event.channel & 0x0f);
        match event.command {
            0x80 => self.note_off(ch, event.data1),
            0x90 => self.note_on(ch, event.data1, event.data2),
            0xB0 => {
                synth.process_message(MidiMessageData {
                    channel: event.channel,
                    command: 0xB0,
                    data1: event.data1,
                    data2: event.data2,
                });
                match event.data1 {
                    64 => {
                        let down = event.data2 >= 64;
                        self.sustain[ch] = down;
                        if !down {
                            self.release_sustained(ch);
                        }
                    }
                    120 | 123 => self.notes[ch * 128..(ch + 1) * 128].fill(NoteState::Off),
                    121 => {
                        self.sustain[ch] = false;
                        self.release_sustained(ch);
                    }
                    _ => (),
                }
            }
            0xA0 | 0xC0 | 0xD0 | 0xE0 => {
                synth.process_message(MidiMessageData {
                    channel: event.channel,
                    command: event.command,
                    data1: event.data1,
                    data2: event.data2,
                });
            }
            _ => (),
        }
    }

    fn retrigger_active(&self, synth: &mut dyn MidiSynth) {
        for ch in 0..16 {
            // GM channel 10 (index 9) is percussion where NoteOff is routinely omitted;
            // retriggering accumulated drum hits on seek causes a spurious cymbal/drum burst.
            if ch == 9 {
                continue;
            }
            for key in 0..128 {
                match self.notes[ch * 128 + key] {
                    NoteState::Off => (),
                    NoteState::Held(vel) => {
                        synth.process_message(MidiMessageData {
                            channel: ch as u8,
                            command: 0x90,
                            data1: key as u8,
                            data2: vel,
                        });
                    }
                    NoteState::Sustained(vel) => {
                        synth.process_message(MidiMessageData {
                            channel: ch as u8,
                            command: 0x90,
                            data1: key as u8,
                            data2: vel,
                        });
                        synth.process_message(MidiMessageData {
                            channel: ch as u8,
                            command: 0x80,
                            data1: key as u8,
                            data2: 0,
                        });
                    }
                }
            }
        }
    }
}

fn encode_midi_message(message: MidiMessage) -> Option<(u8, u8, u8)> {
    match message {
        MidiMessage::NoteOff { key, vel } => Some((0x80, key.as_int(), vel.as_int())),
        MidiMessage::NoteOn { key, vel } => Some((0x90, key.as_int(), vel.as_int())),
        MidiMessage::Aftertouch { key, vel } => Some((0xA0, key.as_int(), vel.as_int())),
        MidiMessage::Controller { controller, value } => {
            Some((0xB0, controller.as_int(), value.as_int()))
        }
        MidiMessage::ProgramChange { program } => Some((0xC0, program.as_int(), 0)),
        MidiMessage::ChannelAftertouch { vel } => Some((0xD0, vel.as_int(), 0)),
        MidiMessage::PitchBend { bend } => {
            let raw = bend.0.as_int();
            Some((0xE0, (raw & 0x7f) as u8, ((raw >> 7) & 0x7f) as u8))
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiLoopPoints {
    pub start_frame: u64,
    pub end_frame: u64,
    pub kind: MidiLoopKind,
    pub count: Option<u8>,
}

#[derive(Clone)]
pub struct ParsedMidiScore {
    events: Arc<[MidiEvent]>,
    rate: u32,
    score_seconds: f64,
    score_frames: u64,
    loop_points: Option<MidiLoopPoints>,
}

fn parse_events(bytes: &[u8], rate: u32) -> Result<ParsedMidiScore, MidiError> {
    let parsed = smf::parse_smf(bytes, || true)?;
    let mut timed = Vec::<(f64, u8, u8, u8, u8)>::new();
    let mut loop_scanner = MidiLoopScanner::default();
    let score_seconds = smf::walk_timed_events_with_meta(
        &parsed,
        || true,
        |ev| {
            loop_scanner.feed(ev.seconds, &ev.kind);
            if let midly::TrackEventKind::Midi { channel, message } = ev.kind
                && let Some((command, data1, data2)) = encode_midi_message(message)
            {
                timed.push((ev.seconds, channel.as_int(), command, data1, data2));
            }
        },
    )?;

    let frames = (score_seconds * f64::from(rate)).ceil();
    if !frames.is_finite()
        || frames < 0.0
        || frames >= (u64::MAX - u64::from(rate) * TAIL_SECONDS) as f64
    {
        return Err(MidiError::Duration);
    }
    let score_frames = frames as u64;
    let loop_points = loop_scanner.finish(score_seconds).and_then(|lp| {
        let start_frame = ((lp.start_seconds * f64::from(rate)).round() as u64).min(score_frames);
        let end_frame = ((lp.end_seconds * f64::from(rate)).round() as u64).min(score_frames);
        (end_frame > start_frame).then_some(MidiLoopPoints {
            start_frame,
            end_frame,
            kind: lp.kind,
            count: lp.count,
        })
    });

    let events = timed
        .into_iter()
        .map(|(seconds, channel, command, data1, data2)| MidiEvent {
            frame: (seconds * f64::from(rate)).round() as u64,
            channel,
            command,
            data1,
            data2,
        })
        .collect::<Vec<_>>()
        .into();

    Ok(ParsedMidiScore {
        events,
        rate,
        score_seconds,
        score_frames,
        loop_points,
    })
}

/// One score and synthesizer; never transfer it between playback threads.
enum SynthSlot {
    #[cfg(feature = "backend-soundfont")]
    SoundFont(Box<modtrak_backend_soundfont::SoundFontBackend>),
    Dyn(Box<dyn MidiSynth>),
}

impl SynthSlot {
    #[inline]
    fn as_mut(&mut self) -> &mut dyn MidiSynth {
        match self {
            #[cfg(feature = "backend-soundfont")]
            Self::SoundFont(backend) => &mut **backend,
            Self::Dyn(backend) => &mut **backend,
        }
    }

    #[inline]
    fn as_ref(&self) -> &dyn MidiSynth {
        match self {
            #[cfg(feature = "backend-soundfont")]
            Self::SoundFont(backend) => &**backend,
            Self::Dyn(backend) => &**backend,
        }
    }
}

pub struct MidiPlayback {
    events: Arc<[MidiEvent]>,
    event_index: usize,
    synth: SynthSlot,
    rate: u32,
    score_seconds: f64,
    score_frames: u64,
    end_frames: u64,
    position_frames: u64,
    muted_mask: u16,
    loop_points: Option<MidiLoopPoints>,
    loop_policy: MidiLoopPolicy,
    repeat_one: bool,
    user_ab_loop: bool,
    loops_done: u16,
}

impl MidiPlayback {
    pub fn validate_bank(path: &Path) -> Result<(), MidiError> {
        Self::validate_bank_info(path).map(|_| ())
    }

    pub fn validate_bank_info(path: &Path) -> Result<SoundFontInfo, MidiError> {
        let bytes = read::read_bounded_regular(path, BANK_LIMIT)?;
        registry::validate_soundfont_bytes(&bytes).map_err(Into::into)
    }

    /// Open selected MIDI and SoundFont paths via SoundFont synth on the calling playback worker.
    pub fn open(midi_path: &Path, bank_path: &Path, rate: u32) -> Result<Self, MidiError> {
        Self::open_with_spec(
            midi_path,
            &MidiSynthSpec::SoundFont {
                bank_path: bank_path.to_path_buf(),
            },
            rate,
        )
    }

    /// Open selected MIDI path using SoundFont, ymfmidi OPL3, or Hardware MIDI on the calling playback worker.
    pub fn open_with_spec(
        midi_path: &Path,
        spec: &MidiSynthSpec,
        rate: u32,
    ) -> Result<Self, MidiError> {
        modtrak_audio_core::midi::validate_midi_sample_rate(rate).map_err(MidiError::from)?;
        let bytes = read::read_bounded_regular(midi_path, MIDI_LIMIT)?;
        let parsed = parse_events(&bytes, rate)?;
        Self::open_parsed_with_spec(parsed, spec)
    }

    pub fn parse_file(midi_path: &Path, rate: u32) -> Result<ParsedMidiScore, MidiError> {
        modtrak_audio_core::midi::validate_midi_sample_rate(rate).map_err(MidiError::from)?;
        let bytes = read::read_bounded_regular(midi_path, MIDI_LIMIT)?;
        parse_events(&bytes, rate)
    }

    pub fn open_parsed_with_spec(
        parsed: ParsedMidiScore,
        spec: &MidiSynthSpec,
    ) -> Result<Self, MidiError> {
        let rate = parsed.rate;
        modtrak_audio_core::midi::validate_midi_sample_rate(rate).map_err(MidiError::from)?;
        let synth = match spec {
            MidiSynthSpec::SoundFont { bank_path } => {
                let sf_bytes = read::read_bounded_regular(bank_path, BANK_LIMIT)?;
                #[cfg(feature = "backend-soundfont")]
                {
                    SynthSlot::SoundFont(Box::new(
                        modtrak_backend_soundfont::SoundFontBackend::from_bytes(&sf_bytes, rate)
                            .map_err(MidiError::from)?,
                    ))
                }
                #[cfg(not(feature = "backend-soundfont"))]
                {
                    SynthSlot::Dyn(registry::open_soundfont_bytes(&sf_bytes, rate)?)
                }
            }
            MidiSynthSpec::YmfMidi(config) => {
                SynthSlot::Dyn(registry::open_ymfmidi(*config, rate)?)
            }
            MidiSynthSpec::Hardware { port_name } => {
                SynthSlot::Dyn(registry::open_hardware_midi(port_name.as_deref(), rate)?)
            }
        };
        Ok(Self::from_parsed_and_synth(parsed, synth))
    }

    fn from_parsed_and_synth(parsed: ParsedMidiScore, synth: SynthSlot) -> Self {
        Self {
            events: parsed.events,
            event_index: 0,
            synth,
            rate: parsed.rate,
            score_seconds: parsed.score_seconds,
            score_frames: parsed.score_frames,
            end_frames: parsed.score_frames + u64::from(parsed.rate) * TAIL_SECONDS,
            position_frames: 0,
            muted_mask: 0,
            loop_points: parsed.loop_points,
            loop_policy: MidiLoopPolicy::default(),
            repeat_one: false,
            user_ab_loop: false,
            loops_done: 0,
        }
    }

    #[cfg(feature = "backend-soundfont")]
    pub fn open_parsed_with_soundfont(
        parsed: ParsedMidiScore,
        font: modtrak_backend_soundfont::SoundFontHandle,
    ) -> Result<Self, MidiError> {
        modtrak_audio_core::midi::validate_midi_sample_rate(parsed.rate)
            .map_err(MidiError::from)?;
        let backend = modtrak_backend_soundfont::SoundFontBackend::from_font(font, parsed.rate)?;
        Ok(Self::from_parsed_and_synth(
            parsed,
            SynthSlot::SoundFont(Box::new(backend)),
        ))
    }

    #[cfg(feature = "backend-soundfont")]
    pub fn into_soundfont_handle(self) -> Option<modtrak_backend_soundfont::SoundFontHandle> {
        match self.synth {
            SynthSlot::SoundFont(backend) => backend.into_font(),
            SynthSlot::Dyn(_) => None,
        }
    }

    pub fn stack_soundfonts(&mut self, paths: &[PathBuf]) {
        #[cfg(feature = "backend-soundfont")]
        if let SynthSlot::SoundFont(backend) = &mut self.synth {
            for path in paths {
                if let Ok(bytes) = read::read_bounded_regular(path, BANK_LIMIT) {
                    let _ = backend.add_fallback_bytes(&bytes);
                }
            }
        }
        #[cfg(not(feature = "backend-soundfont"))]
        let _ = paths;
    }

    pub fn backend_id(&self) -> MidiBackendId {
        self.synth.as_ref().backend_id()
    }

    pub fn duration_seconds(&self) -> f64 {
        self.score_seconds
    }

    /// Decoder-produced cursor, not the audible position of queued PCM.
    pub fn position_seconds(&self) -> f64 {
        self.position_frames.min(self.score_frames) as f64 / f64::from(self.rate)
    }

    pub const fn position_frames(&self) -> u64 {
        self.position_frames
    }

    pub const fn loop_points(&self) -> Option<MidiLoopPoints> {
        self.loop_points
    }

    pub fn set_repeat_one(&mut self, repeat_one: bool) {
        self.repeat_one = repeat_one;
    }

    pub fn is_ended(&self) -> bool {
        self.position_frames >= self.effective_end_frames()
    }

    fn active_wrap_target(&self) -> Option<MidiLoopPoints> {
        if self.user_ab_loop || self.loop_policy == MidiLoopPolicy::Off {
            return None;
        }
        let lp = self.loop_points?;
        if self.repeat_one || self.loop_policy == MidiLoopPolicy::Infinite {
            return Some(lp);
        }
        let max_wraps = lp.count.filter(|&c| c > 0).map(u16::from).unwrap_or(1);
        (self.loops_done < max_wraps).then_some(lp)
    }

    fn effective_end_frames(&self) -> u64 {
        if !self.user_ab_loop
            && self.loop_policy == MidiLoopPolicy::LoopTwiceFade
            && !self.repeat_one
            && let Some(lp) = self.loop_points
            && lp.end_frame < self.score_frames
        {
            let fade_frames = (f64::from(self.rate) * FADE_SECONDS) as u64;
            return lp
                .end_frame
                .saturating_add(fade_frames)
                .min(self.end_frames);
        }
        self.end_frames
    }

    fn wrap_to_loop_start(&mut self, start_frame: u64) {
        self.synth.as_mut().all_notes_off();
        for ch in 0..16_u8 {
            self.synth.as_mut().process_message(MidiMessageData {
                channel: ch,
                command: 0xB0,
                data1: 121,
                data2: 0,
            });
            self.synth.as_mut().process_message(MidiMessageData {
                channel: ch,
                command: 0xB0,
                data1: 64,
                data2: 0,
            });
        }
        self.event_index = 0;
        self.position_frames = 0;
        if start_frame > 0 {
            let mut state = FastForwardState::new();
            while let Some(&event) = self.events.get(self.event_index) {
                if event.frame >= start_frame {
                    break;
                }
                state.apply_event(event, self.synth.as_mut());
                self.event_index += 1;
            }
            state.retrigger_active(self.synth.as_mut());
            self.position_frames = start_frame;
        }
        self.loops_done = self.loops_done.saturating_add(1);
    }

    pub fn apply_live_mix(&mut self, mix: &modtrak_audio_core::tracker::LiveMixState) {
        self.loop_policy = mix.midi_loop_policy;
        self.user_ab_loop = mix.user_ab_loop;
        let mut next_mask = 0_u16;
        for ch in 0..16_usize {
            if mix.is_channel_muted(ch) {
                next_mask |= 1_u16 << ch;
                if (self.muted_mask & (1_u16 << ch)) == 0 {
                    self.synth.as_mut().process_message(MidiMessageData {
                        channel: ch as u8,
                        command: 0xB0,
                        data1: 123,
                        data2: 0,
                    });
                }
            }
        }
        self.muted_mask = next_mask;
    }

    pub fn set_muted_mask(&mut self, next_mask: u16) {
        self.muted_mask = next_mask;
    }

    fn render_raw(&mut self, left: &mut [f32], right: &mut [f32]) {
        let count = left.len();
        let mut offset = 0;
        while offset < count {
            while let Some(&event) = self.events.get(self.event_index) {
                if event.frame > self.position_frames {
                    break;
                }
                let is_note_on = event.command == 0x90 && event.data2 > 0;
                let ch_muted = (self.muted_mask & (1_u16 << (event.channel & 0x0F))) != 0;
                if !(is_note_on && ch_muted) {
                    self.synth.as_mut().process_message(MidiMessageData {
                        channel: event.channel,
                        command: event.command,
                        data1: event.data1,
                        data2: event.data2,
                    });
                }
                self.event_index += 1;
            }
            let next_event = self
                .events
                .get(self.event_index)
                .map_or(u64::MAX, |event| event.frame);
            let until_next = next_event
                .saturating_sub(self.position_frames)
                .min(usize::MAX as u64) as usize;
            let step = (count - offset).min(until_next.max(1));
            self.synth.as_mut().render(
                &mut left[offset..offset + step],
                &mut right[offset..offset + step],
            );
            offset += step;
            self.position_frames += step as u64;
        }
    }

    /// Fill up to the remaining score plus two seconds of release (or wrap at embedded loop end), fading the last 10ms.
    pub fn render(&mut self, left: &mut [f32], right: &mut [f32]) -> Result<usize, MidiError> {
        if left.len() != right.len() {
            return Err(MidiError::BufferLength);
        }
        let wrap_target = self.active_wrap_target();
        let end_target = self.effective_end_frames();
        let cap_frame = wrap_target
            .filter(|lp| self.position_frames < lp.end_frame)
            .map_or(end_target, |lp| lp.end_frame.min(end_target));
        let count =
            (left.len() as u64).min(cap_frame.saturating_sub(self.position_frames)) as usize;
        if count == 0 {
            return Ok(0);
        }
        let start_frame = self.position_frames;
        self.render_raw(&mut left[..count], &mut right[..count]);
        modtrak_audio_core::apply_stereo_crossfeed(
            &mut left[..count],
            &mut right[..count],
            0.88,
            0.12,
        );
        let wrapping_now = wrap_target.is_some_and(|lp| self.position_frames >= lp.end_frame);
        if !wrapping_now {
            let fade_frames = (f64::from(self.rate) * FADE_SECONDS) as u64;
            if fade_frames > 0
                && start_frame + count as u64 > end_target.saturating_sub(fade_frames)
            {
                for (index, (l, r)) in left[..count]
                    .iter_mut()
                    .zip(&mut right[..count])
                    .enumerate()
                {
                    let remaining = end_target.saturating_sub(start_frame + index as u64);
                    if remaining <= fade_frames {
                        let gain = remaining as f32 / fade_frames as f32;
                        *l *= gain;
                        *r *= gain;
                    }
                }
            }
        }
        if let Some(lp) = wrap_target
            && self.position_frames >= lp.end_frame
        {
            self.wrap_to_loop_start(lp.start_frame);
        }
        Ok(count)
    }

    /// Restart without re-reading either input; retains the same worker-owned synthesizer.
    pub fn reset(&mut self) {
        let _ = self.synth.as_mut().reset();
        self.event_index = 0;
        self.position_frames = 0;
        self.loops_done = 0;
    }

    /// Dispatch a live incoming MIDI message into the active worker synth.
    pub fn process_live_message(&mut self, msg: MidiMessageData) {
        self.synth.as_mut().process_message(msg);
    }

    /// Silence all active notes cleanly on pause without altering playback position.
    pub fn all_notes_off(&mut self) {
        self.synth.as_mut().all_notes_off();
    }

    /// Hard MIDI panic: silence voices plus CC#120 (All Sound Off) and CC#123 (All Notes Off) on all channels.
    pub fn panic(&mut self) {
        self.synth.as_mut().all_notes_off();
        for ch in 0..16_u8 {
            self.synth.as_mut().process_message(MidiMessageData {
                channel: ch,
                command: 0xB0,
                data1: 120,
                data2: 0,
            });
            self.synth.as_mut().process_message(MidiMessageData {
                channel: ch,
                command: 0xB0,
                data1: 123,
                data2: 0,
            });
        }
    }

    /// Event-only fast-forward to `target - 2s`, followed by a 2s DSP pre-roll so active
    /// voices and effects converge without rendering the entire preceding song.
    pub fn seek(
        &mut self,
        seconds: f64,
        mut continue_replay: impl FnMut(u64, u64) -> bool,
    ) -> Result<f64, MidiError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(MidiError::SeekTarget);
        }
        let target = (seconds.min(self.score_seconds) * f64::from(self.rate)).floor() as u64;
        self.synth.as_mut().reset()?;
        self.event_index = 0;
        self.position_frames = 0;
        self.loops_done = 0;

        let preroll_frames = u64::from(self.rate) * PREROLL_SECONDS;
        let fast_forward_until = target.saturating_sub(preroll_frames);
        if fast_forward_until > 0 {
            let mut state = FastForwardState::new();
            let mut processed = 0_usize;
            while let Some(&event) = self.events.get(self.event_index) {
                if event.frame >= fast_forward_until {
                    break;
                }
                if processed.is_multiple_of(1024) && !continue_replay(event.frame, target) {
                    return Err(MidiError::Cancelled);
                }
                processed += 1;
                state.apply_event(event, self.synth.as_mut());
                self.event_index += 1;
            }
            state.retrigger_active(self.synth.as_mut());
            self.position_frames = fast_forward_until;
        }

        let (mut left, mut right) = ([0.0; 1024], [0.0; 1024]);
        while self.position_frames < target {
            if !continue_replay(self.position_frames, target) {
                return Err(MidiError::Cancelled);
            }
            let count = (target - self.position_frames).min(1024) as usize;
            self.render_raw(&mut left[..count], &mut right[..count]);
        }
        Ok(self.position_seconds())
    }
}
