//! Worker-owned decoders and UI-owned output transport.
pub mod archive;
pub mod audition;
pub mod chip;
pub mod export;
pub mod midi;
pub mod output;
pub mod read;
pub mod registry;
pub mod tracker;
mod transport;
mod worker;

use std::path::Path;

pub use modtrak_audio_core::{
    ActiveEngine, BackendCapabilities, ChipBackendId, MidiBackendId, MidiEngineChoice,
    TrackerBackendId, TrackerEngineChoice,
    chip::{ChipMetadata, ChipTelemetry, ChipVoiceTelemetry},
    format_info,
    tracker::TrackerMetadata,
};
pub use transport::{
    Controller, Event, PlaybackError, PlaybackFailure, RowTriggerSummary, Snapshot, State, Track,
};

#[derive(Debug, Clone)]
pub enum InspectedFileInfo {
    Tracker {
        metadata: TrackerMetadata,
        duration_seconds: Option<f64>,
        nfo: Option<(String, String)>,
    },
    Midi {
        format: u8,
        tracks: usize,
        ppqn: u16,
        duration_seconds: f64,
        events: usize,
        channels: Vec<u8>,
        nfo: Option<(String, String)>,
    },
    Chip {
        metadata: ChipMetadata,
        stil: Option<String>,
        buglist: Option<String>,
        nfo: Option<(String, String)>,
    },
}

impl InspectedFileInfo {
    pub fn nfo(&self) -> Option<&(String, String)> {
        match self {
            Self::Tracker { nfo, .. } | Self::Midi { nfo, .. } | Self::Chip { nfo, .. } => {
                nfo.as_ref()
            }
        }
    }
}

pub fn inspect_audio_file(
    path: &Path,
    tracker_engine: TrackerEngineChoice,
) -> Result<InspectedFileInfo, String> {
    let nfo = archive::find_companion_nfo(path);
    if crate::library::import::is_chip_extension(path) {
        return chip::ChipPlayback::inspect_file_with_hvsc(path)
            .map(|(metadata, stil, buglist)| InspectedFileInfo::Chip {
                metadata,
                stil,
                buglist,
                nfo,
            })
            .map_err(|err| err.to_string());
    }
    if crate::library::import::is_midi_extension(path) {
        let bytes =
            read::read_bounded_regular(path, 64 * 1024 * 1024).map_err(|err| err.to_string())?;
        let parsed = crate::audio::midi::smf::parse_smf(&bytes, || true)
            .map_err(|err| midi::MidiError::from(err).to_string())?;
        let format = match parsed.score.header.format {
            midly::Format::SingleTrack => 0,
            midly::Format::Parallel => 1,
            midly::Format::Sequential => 2,
        };
        let tracks = parsed.score.tracks.len();
        let ppqn = parsed.ppqn.round() as u16;
        let mut events = 0_usize;
        let mut ch_mask = 0_u16;
        let duration_seconds = crate::audio::midi::smf::walk_timed_events(
            &parsed,
            || true,
            |_, ch, _| {
                events += 1;
                if ch < 16 {
                    ch_mask |= 1_u16 << ch;
                }
            },
        )
        .map_err(|err| midi::MidiError::from(err).to_string())?;
        let channels = (0..16_u8)
            .filter(|ch| (ch_mask & (1_u16 << ch)) != 0)
            .map(|ch| ch + 1)
            .collect();
        return Ok(InspectedFileInfo::Midi {
            format,
            tracks,
            ppqn,
            duration_seconds,
            events,
            channels,
            nfo,
        });
    }

    match tracker::Tracker::load_with_engine(path, 48_000, tracker_engine) {
        Ok(mut song) => {
            let duration_seconds = song
                .duration_seconds()
                .or(song.metadata().extra.duration_seconds);
            let metadata = song.metadata().clone();
            Ok(InspectedFileInfo::Tracker {
                metadata,
                duration_seconds,
                nfo,
            })
        }
        Err(err) => {
            if let Ok(bytes) = read::read_bounded_regular(path, 64 * 1024 * 1024)
                && let Some(parsed) = format_info::parse_tracker_headers(&bytes)
            {
                let fallback_engine = match tracker_engine {
                    TrackerEngineChoice::OpenMpt => TrackerBackendId::OpenMpt,
                    TrackerEngineChoice::LibXmp => TrackerBackendId::LibXmp,
                    TrackerEngineChoice::ProTracker2 => TrackerBackendId::ProTracker2,
                    TrackerEngineChoice::FastTracker2 => TrackerBackendId::FastTracker2,
                    TrackerEngineChoice::ScreamTracker3 => TrackerBackendId::ScreamTracker3,
                    TrackerEngineChoice::ImpulseTracker2 => TrackerBackendId::ImpulseTracker2,
                    TrackerEngineChoice::Auto => {
                        modtrak_audio_core::detect_replayer_tracker_backend(&bytes)
                            .unwrap_or(TrackerBackendId::OpenMpt)
                    }
                };
                let duration_seconds = parsed.extra.duration_seconds;
                return Ok(InspectedFileInfo::Tracker {
                    metadata: TrackerMetadata {
                        engine: fallback_engine,
                        title: parsed.title,
                        format: parsed.format_long,
                        channels: parsed.channels,
                        samples: parsed.samples,
                        instruments: parsed.instruments,
                        subsongs: Vec::new(),
                        channel_names: Vec::new(),
                        pattern_names: Vec::new(),
                        patterns: parsed.patterns,
                        orders: parsed.orders,
                        extra: parsed.extra,
                    },
                    duration_seconds,
                    nfo,
                });
            }
            Err(err.to_string())
        }
    }
}
