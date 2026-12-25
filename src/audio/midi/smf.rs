//! Shared Standard MIDI File (SMF 0/1, metrical PPQN) preflight and event-order merger.

use std::{cmp::Reverse, collections::BinaryHeap};

use midly::{Format, MetaMessage, MidiMessage, Smf, Timing, TrackEventKind};

pub const MIDI_LIMIT: u64 = 64 * 1024 * 1024;
const DEFAULT_TEMPO_US: u32 = 500_000;

pub enum SmfError {
    InvalidHeader,
    UnsupportedFormat(u16),
    UnsupportedTiming,
    Parse(midly::Error),
    Cancelled,
}

pub struct ParsedSmf<'a> {
    pub score: Smf<'a>,
    pub ppqn: f64,
}

pub fn preflight(bytes: &[u8]) -> Result<(), SmfError> {
    if bytes.len() < 14 || &bytes[..4] != b"MThd" || bytes[4..8] != [0, 0, 0, 6] {
        return Err(SmfError::InvalidHeader);
    }
    let tracks = u16::from_be_bytes([bytes[10], bytes[11]]);
    match u16::from_be_bytes([bytes[8], bytes[9]]) {
        0 if tracks != 1 => return Err(SmfError::InvalidHeader),
        0 | 1 => (),
        format => return Err(SmfError::UnsupportedFormat(format)),
    }
    if tracks == 0 {
        return Err(SmfError::InvalidHeader);
    }
    let division = u16::from_be_bytes([bytes[12], bytes[13]]);
    if division & 0x8000 != 0 {
        return Err(SmfError::UnsupportedTiming);
    }
    if division == 0 {
        return Err(SmfError::InvalidHeader);
    }
    Ok(())
}

pub fn parse_smf<'a>(
    bytes: &'a [u8],
    mut continue_fn: impl FnMut() -> bool,
) -> Result<ParsedSmf<'a>, SmfError> {
    preflight(bytes)?;
    if !continue_fn() {
        return Err(SmfError::Cancelled);
    }
    let score = Smf::parse(bytes).map_err(SmfError::Parse)?;
    match score.header.format {
        Format::SingleTrack if score.tracks.len() != 1 => return Err(SmfError::InvalidHeader),
        Format::SingleTrack | Format::Parallel => (),
        Format::Sequential => return Err(SmfError::UnsupportedFormat(2)),
    }
    let ppqn = match score.header.timing {
        Timing::Metrical(value) if value.as_int() != 0 => f64::from(value.as_int()),
        Timing::Metrical(_) => return Err(SmfError::InvalidHeader),
        Timing::Timecode(_, _) => return Err(SmfError::UnsupportedTiming),
    };
    Ok(ParsedSmf { score, ppqn })
}

pub struct SmfTimedEvent<'a> {
    pub seconds: f64,
    pub tick: u64,
    pub track: usize,
    pub kind: TrackEventKind<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MidiLoopKind {
    Cc111,
    Marker,
    Emidi,
}

impl MidiLoopKind {
    pub const fn badge_label(self) -> &'static str {
        match self {
            Self::Cc111 => "CC#111",
            Self::Marker => "Marker",
            Self::Emidi => "EMIDI",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MidiLoopPointsSeconds {
    pub start_seconds: f64,
    pub end_seconds: f64,
    pub kind: MidiLoopKind,
    pub count: Option<u8>,
}

#[derive(Default)]
pub struct MidiLoopScanner {
    cc111_start: Option<f64>,
    marker_start: Option<f64>,
    marker_end: Option<f64>,
    emidi_start: Option<(f64, u8)>,
    emidi_end: Option<f64>,
}

impl MidiLoopScanner {
    pub fn feed(&mut self, seconds: f64, kind: &TrackEventKind<'_>) {
        match kind {
            TrackEventKind::Midi {
                message: MidiMessage::Controller { controller, value },
                ..
            } => match controller.as_int() {
                111 if self.cc111_start.is_none() => self.cc111_start = Some(seconds),
                116 if self.emidi_start.is_none() => {
                    self.emidi_start = Some((seconds, value.as_int()));
                }
                117 => self.emidi_end = Some(seconds),
                _ => {}
            },
            TrackEventKind::Meta(
                MetaMessage::Marker(raw) | MetaMessage::CuePoint(raw) | MetaMessage::Text(raw),
            ) => {
                if let Ok(text) = std::str::from_utf8(raw) {
                    let norm = text.trim().to_ascii_lowercase();
                    if (norm == "loopstart"
                        || norm == "loop_start"
                        || norm.starts_with("loopstart=")
                        || norm.starts_with("loop_start="))
                        && self.marker_start.is_none()
                    {
                        self.marker_start = Some(seconds);
                    } else if norm == "loopend"
                        || norm == "loop_end"
                        || norm.starts_with("loopend=")
                        || norm.starts_with("loop_end=")
                    {
                        self.marker_end = Some(seconds);
                    }
                }
            }
            _ => {}
        }
    }

    pub fn finish(self, score_seconds: f64) -> Option<MidiLoopPointsSeconds> {
        if !score_seconds.is_finite() || score_seconds <= 0.05 {
            return None;
        }
        let validate = |start: f64, end: f64, kind: MidiLoopKind, count: Option<u8>| {
            let s = start.clamp(0.0, score_seconds);
            let e = end.clamp(0.0, score_seconds);
            (s.is_finite() && e.is_finite() && e > s + 0.05).then_some(MidiLoopPointsSeconds {
                start_seconds: s,
                end_seconds: e,
                kind,
                count,
            })
        };
        if let Some(start) = self.marker_start
            && let Some(lp) = validate(
                start,
                self.marker_end.unwrap_or(score_seconds),
                MidiLoopKind::Marker,
                None,
            )
        {
            return Some(lp);
        }
        if let Some((start, count)) = self.emidi_start
            && let Some(lp) = validate(
                start,
                self.emidi_end.unwrap_or(score_seconds),
                MidiLoopKind::Emidi,
                Some(count),
            )
        {
            return Some(lp);
        }
        if let Some(start) = self.cc111_start {
            return validate(start, score_seconds, MidiLoopKind::Cc111, None);
        }
        None
    }
}

pub fn walk_timed_events_with_meta<'a>(
    parsed: &'a ParsedSmf<'a>,
    mut continue_fn: impl FnMut() -> bool,
    mut on_event: impl FnMut(SmfTimedEvent<'a>),
) -> Result<f64, SmfError> {
    // One pending cursor per track: stable (tick, track, event) merge.
    let mut pending = BinaryHeap::new();
    for (track, events) in parsed.score.tracks.iter().enumerate() {
        if let Some(event) = events.first() {
            pending.push(Reverse((u64::from(event.delta.as_int()), track, 0_usize)));
        }
    }
    let (mut tick, mut micros, mut tempo) = (0_u64, 0_f64, DEFAULT_TEMPO_US);
    let mut events_seen = 0_usize;
    while let Some(Reverse((next_tick, track, index))) = pending.pop() {
        if events_seen.is_multiple_of(1024) && !continue_fn() {
            return Err(SmfError::Cancelled);
        }
        events_seen += 1;
        micros += (next_tick - tick) as f64 * f64::from(tempo) / parsed.ppqn;
        tick = next_tick;
        let event = parsed.score.tracks[track][index];
        if let TrackEventKind::Meta(MetaMessage::Tempo(value)) = event.kind {
            tempo = value.as_int();
        }
        on_event(SmfTimedEvent {
            seconds: micros / 1_000_000.0,
            tick,
            track,
            kind: event.kind,
        });
        if let Some(next) = parsed.score.tracks[track].get(index + 1) {
            pending.push(Reverse((
                tick + u64::from(next.delta.as_int()),
                track,
                index + 1,
            )));
        }
    }
    Ok(micros / 1_000_000.0)
}

pub fn walk_timed_events(
    parsed: &ParsedSmf<'_>,
    continue_fn: impl FnMut() -> bool,
    mut on_midi: impl FnMut(f64, u8, MidiMessage),
) -> Result<f64, SmfError> {
    walk_timed_events_with_meta(parsed, continue_fn, |ev| {
        if let TrackEventKind::Midi { channel, message } = ev.kind {
            on_midi(ev.seconds, channel.as_int(), message);
        }
    })
}
