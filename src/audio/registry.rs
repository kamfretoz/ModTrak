//! Compile-time and runtime registry of compiled tracker and MIDI backends.

use modtrak_audio_core::{
    MidiBackendId, MidiEngineChoice, TrackerBackendId, TrackerEngineChoice,
    midi::{MidiSynth, MidiSynthError, SoundFontInfo, YmfMidiConfig},
    tracker::{TrackerBackend, TrackerBackendError},
};

pub const AVAILABLE_TRACKER_ENGINES: &[TrackerEngineChoice] = &[
    #[cfg(any(
        feature = "backend-replayers",
        feature = "backend-openmpt",
        feature = "backend-xmp"
    ))]
    TrackerEngineChoice::Auto,
    #[cfg(feature = "backend-replayers")]
    TrackerEngineChoice::ProTracker2,
    #[cfg(feature = "backend-replayers")]
    TrackerEngineChoice::FastTracker2,
    #[cfg(feature = "backend-replayers")]
    TrackerEngineChoice::ScreamTracker3,
    #[cfg(feature = "backend-replayers")]
    TrackerEngineChoice::ImpulseTracker2,
    #[cfg(feature = "backend-openmpt")]
    TrackerEngineChoice::OpenMpt,
    #[cfg(feature = "backend-xmp")]
    TrackerEngineChoice::LibXmp,
];

pub const AVAILABLE_MIDI_ENGINES: &[MidiEngineChoice] = &[
    #[cfg(any(feature = "backend-soundfont", feature = "backend-ymfmidi"))]
    MidiEngineChoice::Auto,
    #[cfg(feature = "backend-soundfont")]
    MidiEngineChoice::SoundFont,
    #[cfg(feature = "backend-ymfmidi")]
    MidiEngineChoice::YmfMidi,
    #[cfg(feature = "midi-hardware")]
    MidiEngineChoice::Hardware,
];

pub fn available_tracker_engines() -> &'static [TrackerEngineChoice] {
    AVAILABLE_TRACKER_ENGINES
}

pub fn available_midi_engines() -> &'static [MidiEngineChoice] {
    AVAILABLE_MIDI_ENGINES
}

fn fallback_general_tracker_backend() -> Result<TrackerBackendId, TrackerBackendError> {
    if is_tracker_compiled(TrackerBackendId::OpenMpt) {
        return Ok(TrackerBackendId::OpenMpt);
    }
    if is_tracker_compiled(TrackerBackendId::LibXmp) {
        return Ok(TrackerBackendId::LibXmp);
    }
    Err(TrackerBackendError::Unavailable(
        "no tracker backend compiled",
    ))
}

pub fn resolve_tracker_engine(
    choice: TrackerEngineChoice,
) -> Result<TrackerBackendId, TrackerBackendError> {
    let preferred = match choice {
        TrackerEngineChoice::OpenMpt => Some(TrackerBackendId::OpenMpt),
        TrackerEngineChoice::LibXmp => Some(TrackerBackendId::LibXmp),
        TrackerEngineChoice::ProTracker2 => Some(TrackerBackendId::ProTracker2),
        TrackerEngineChoice::FastTracker2 => Some(TrackerBackendId::FastTracker2),
        TrackerEngineChoice::ScreamTracker3 => Some(TrackerBackendId::ScreamTracker3),
        TrackerEngineChoice::ImpulseTracker2 => Some(TrackerBackendId::ImpulseTracker2),
        TrackerEngineChoice::Auto => None,
    };
    if let Some(id) = preferred {
        if is_tracker_compiled(id) {
            return Ok(id);
        }
        return Err(TrackerBackendError::Unavailable(match id {
            TrackerBackendId::OpenMpt => "libopenmpt not compiled",
            TrackerBackendId::LibXmp => "libxmp not compiled",
            TrackerBackendId::ProTracker2
            | TrackerBackendId::FastTracker2
            | TrackerBackendId::ScreamTracker3
            | TrackerBackendId::ImpulseTracker2 => "replayer tracker backends not compiled",
        }));
    }
    fallback_general_tracker_backend()
}

const fn is_tracker_compiled(id: TrackerBackendId) -> bool {
    match id {
        TrackerBackendId::OpenMpt => cfg!(feature = "backend-openmpt"),
        TrackerBackendId::LibXmp => cfg!(feature = "backend-xmp"),
        TrackerBackendId::ProTracker2
        | TrackerBackendId::FastTracker2
        | TrackerBackendId::ScreamTracker3
        | TrackerBackendId::ImpulseTracker2 => cfg!(feature = "backend-replayers"),
    }
}

pub fn resolve_midi_engine(
    choice: MidiEngineChoice,
    has_soundfont: bool,
) -> Result<MidiBackendId, MidiSynthError> {
    match choice {
        MidiEngineChoice::Auto => {
            if has_soundfont && cfg!(feature = "backend-soundfont") {
                Ok(MidiBackendId::SoundFont)
            } else if cfg!(feature = "backend-ymfmidi") {
                Ok(MidiBackendId::YmfMidi)
            } else if cfg!(feature = "backend-soundfont") {
                Ok(MidiBackendId::SoundFont)
            } else {
                Err(MidiSynthError::Unavailable("no MIDI backend compiled"))
            }
        }
        MidiEngineChoice::SoundFont => {
            if cfg!(feature = "backend-soundfont") {
                Ok(MidiBackendId::SoundFont)
            } else {
                Err(MidiSynthError::Unavailable(
                    "SoundFont backend not compiled",
                ))
            }
        }
        MidiEngineChoice::YmfMidi => {
            if cfg!(feature = "backend-ymfmidi") {
                Ok(MidiBackendId::YmfMidi)
            } else {
                Err(MidiSynthError::Unavailable("ymfmidi backend not compiled"))
            }
        }
        MidiEngineChoice::Hardware => {
            if cfg!(feature = "midi-hardware") {
                Ok(MidiBackendId::Hardware)
            } else {
                Err(MidiSynthError::Unavailable(
                    "hardware MIDI feature not compiled",
                ))
            }
        }
    }
}

pub fn open_tracker_bytes(
    bytes: &[u8],
    sample_rate: u32,
    backend: TrackerBackendId,
) -> Result<Box<dyn TrackerBackend>, TrackerBackendError> {
    match backend {
        TrackerBackendId::OpenMpt => {
            #[cfg(feature = "backend-openmpt")]
            {
                Ok(Box::new(
                    modtrak_backend_openmpt::OpenMptBackend::from_bytes(bytes, sample_rate)?,
                ))
            }
            #[cfg(not(feature = "backend-openmpt"))]
            {
                let _ = (bytes, sample_rate);
                Err(TrackerBackendError::Unavailable("libopenmpt not compiled"))
            }
        }
        TrackerBackendId::LibXmp => {
            #[cfg(feature = "backend-xmp")]
            {
                Ok(Box::new(modtrak_backend_xmp::XmpBackend::from_bytes(
                    bytes,
                    sample_rate,
                )?))
            }
            #[cfg(not(feature = "backend-xmp"))]
            {
                let _ = (bytes, sample_rate);
                Err(TrackerBackendError::Unavailable("libxmp not compiled"))
            }
        }
        TrackerBackendId::ProTracker2 => {
            #[cfg(feature = "backend-replayers")]
            {
                Ok(Box::new(
                    modtrak_backend_replayers::Pt2Backend::open_memory(bytes, sample_rate)?,
                ))
            }
            #[cfg(not(feature = "backend-replayers"))]
            {
                let _ = (bytes, sample_rate);
                Err(TrackerBackendError::Unavailable(
                    "replayer tracker backends not compiled",
                ))
            }
        }
        TrackerBackendId::FastTracker2 => {
            #[cfg(feature = "backend-replayers")]
            {
                Ok(Box::new(
                    modtrak_backend_replayers::Ft2Backend::open_memory(bytes, sample_rate)?,
                ))
            }
            #[cfg(not(feature = "backend-replayers"))]
            {
                let _ = (bytes, sample_rate);
                Err(TrackerBackendError::Unavailable(
                    "replayer tracker backends not compiled",
                ))
            }
        }
        TrackerBackendId::ScreamTracker3 => {
            #[cfg(feature = "backend-replayers")]
            {
                Ok(Box::new(
                    modtrak_backend_replayers::St3Backend::open_memory(bytes, sample_rate)?,
                ))
            }
            #[cfg(not(feature = "backend-replayers"))]
            {
                let _ = (bytes, sample_rate);
                Err(TrackerBackendError::Unavailable(
                    "replayer tracker backends not compiled",
                ))
            }
        }
        TrackerBackendId::ImpulseTracker2 => {
            #[cfg(feature = "backend-replayers")]
            {
                Ok(Box::new(
                    modtrak_backend_replayers::It2Backend::open_memory(bytes, sample_rate)?,
                ))
            }
            #[cfg(not(feature = "backend-replayers"))]
            {
                let _ = (bytes, sample_rate);
                Err(TrackerBackendError::Unavailable(
                    "replayer tracker backends not compiled",
                ))
            }
        }
    }
}

pub fn open_tracker_bytes_for_choice(
    bytes: &[u8],
    sample_rate: u32,
    choice: TrackerEngineChoice,
) -> Result<Box<dyn TrackerBackend>, TrackerBackendError> {
    if choice == TrackerEngineChoice::Auto {
        if let Some(auth_id) = modtrak_audio_core::detect_replayer_tracker_backend(bytes)
            && is_tracker_compiled(auth_id)
        {
            match open_tracker_bytes(bytes, sample_rate, auth_id) {
                Ok(backend) => return Ok(backend),
                Err(TrackerBackendError::InvalidModule) => {}
                Err(err) => return Err(err),
            }
        }
        let fallback = fallback_general_tracker_backend()?;
        return open_tracker_bytes(bytes, sample_rate, fallback);
    }
    let resolved = resolve_tracker_engine(choice)?;
    match open_tracker_bytes(bytes, sample_rate, resolved) {
        Ok(backend) => Ok(backend),
        Err(TrackerBackendError::InvalidModule) => {
            let reason = match resolved {
                TrackerBackendId::ProTracker2 => {
                    "only supports 4-ch .mod; use Automatic or OpenMPT"
                }
                TrackerBackendId::FastTracker2 => {
                    "only supports .xm/.mod; use Automatic or OpenMPT"
                }
                TrackerBackendId::ScreamTracker3 => "only supports .s3m; use Automatic or OpenMPT",
                TrackerBackendId::ImpulseTracker2 => "only supports .it; use Automatic or OpenMPT",
                TrackerBackendId::OpenMpt | TrackerBackendId::LibXmp => {
                    "unsupported or corrupt module"
                }
            };
            Err(TrackerBackendError::Rejected {
                engine: resolved.label(),
                reason,
            })
        }
        Err(err) => Err(err),
    }
}

fn probe_opened_backend(
    mut backend: Box<dyn TrackerBackend>,
    max_frames: usize,
) -> Result<(TrackerBackendId, usize), TrackerBackendError> {
    let target = max_frames.max(1);
    let mut left = [0.0_f32; modtrak_audio_core::CHUNK_FRAMES];
    let mut right = [0.0_f32; modtrak_audio_core::CHUNK_FRAMES];
    let mut total = 0usize;
    while total < target {
        let n = backend.render(&mut left, &mut right);
        if n == 0 {
            break;
        }
        let take = n.min(target - total);
        if left[..take]
            .iter()
            .chain(&right[..take])
            .any(|v| !v.is_finite())
        {
            return Err(TrackerBackendError::InvalidModule);
        }
        total += take;
    }
    if total == 0 {
        return Err(TrackerBackendError::InvalidModule);
    }
    Ok((backend.backend_id(), total))
}

pub fn probe_tracker_bytes_with_backend(
    bytes: &[u8],
    sample_rate: u32,
    max_frames: usize,
    choice: TrackerEngineChoice,
) -> Result<(TrackerBackendId, usize), TrackerBackendError> {
    if choice != TrackerEngineChoice::Auto {
        let resolved = resolve_tracker_engine(choice)?;
        match resolved {
            TrackerBackendId::OpenMpt => {
                #[cfg(feature = "backend-openmpt")]
                {
                    let frames =
                        modtrak_backend_openmpt::probe_memory(bytes, sample_rate, max_frames)?;
                    return Ok((resolved, frames));
                }
                #[cfg(not(feature = "backend-openmpt"))]
                {
                    let _ = (bytes, sample_rate, max_frames);
                    return Err(TrackerBackendError::Unavailable("libopenmpt not compiled"));
                }
            }
            TrackerBackendId::LibXmp => {
                #[cfg(feature = "backend-xmp")]
                {
                    let frames = modtrak_backend_xmp::probe_memory(bytes, sample_rate, max_frames)?;
                    return Ok((resolved, frames));
                }
                #[cfg(not(feature = "backend-xmp"))]
                {
                    let _ = (bytes, sample_rate, max_frames);
                    return Err(TrackerBackendError::Unavailable("libxmp not compiled"));
                }
            }
            _ => {}
        }
    }

    let backend = open_tracker_bytes_for_choice(bytes, sample_rate, choice)?;
    probe_opened_backend(backend, max_frames)
}

pub fn probe_tracker_bytes(
    bytes: &[u8],
    sample_rate: u32,
    max_frames: usize,
    choice: TrackerEngineChoice,
) -> Result<usize, TrackerBackendError> {
    probe_tracker_bytes_with_backend(bytes, sample_rate, max_frames, choice).map(|(_, n)| n)
}

pub fn open_soundfont_bytes(
    sf_bytes: &[u8],
    rate: u32,
) -> Result<Box<dyn MidiSynth>, MidiSynthError> {
    #[cfg(feature = "backend-soundfont")]
    {
        Ok(Box::new(
            modtrak_backend_soundfont::SoundFontBackend::from_bytes(sf_bytes, rate)?,
        ))
    }
    #[cfg(not(feature = "backend-soundfont"))]
    {
        let _ = (sf_bytes, rate);
        Err(MidiSynthError::Unavailable("SoundFont not compiled"))
    }
}

pub fn open_ymfmidi(
    config: YmfMidiConfig,
    rate: u32,
) -> Result<Box<dyn MidiSynth>, MidiSynthError> {
    #[cfg(feature = "backend-ymfmidi")]
    {
        Ok(Box::new(modtrak_backend_ymfmidi::YmfMidiBackend::new(
            config, rate,
        )?))
    }
    #[cfg(not(feature = "backend-ymfmidi"))]
    {
        let _ = (config, rate);
        Err(MidiSynthError::Unavailable("ymfmidi not compiled"))
    }
}

pub fn open_hardware_midi(
    port_name: Option<&str>,
    rate: u32,
) -> Result<Box<dyn MidiSynth>, MidiSynthError> {
    Ok(Box::new(super::midi::hardware::HardwareMidiSynth::open(
        port_name, rate,
    )?))
}

pub fn validate_soundfont_bytes(bytes: &[u8]) -> Result<SoundFontInfo, MidiSynthError> {
    #[cfg(feature = "backend-soundfont")]
    {
        modtrak_backend_soundfont::validate_soundfont_bytes(bytes)
    }
    #[cfg(not(feature = "backend-soundfont"))]
    {
        let _ = bytes;
        Err(MidiSynthError::Unavailable("SoundFont not compiled"))
    }
}

pub fn opl_bank_count() -> u16 {
    #[cfg(feature = "backend-ymfmidi")]
    {
        modtrak_backend_ymfmidi::bank_count()
    }
    #[cfg(not(feature = "backend-ymfmidi"))]
    {
        0
    }
}

pub fn opl_bank_name(bank_id: u16) -> Option<&'static str> {
    #[cfg(feature = "backend-ymfmidi")]
    {
        modtrak_backend_ymfmidi::bank_name(bank_id)
    }
    #[cfg(not(feature = "backend-ymfmidi"))]
    {
        let _ = bank_id;
        None
    }
}

pub fn extract_module_assets(bytes: &[u8]) -> Option<modtrak_audio_core::assets::ModuleAssets> {
    #[cfg(feature = "backend-xmp")]
    {
        modtrak_backend_xmp::extract_assets_from_bytes(bytes)
    }
    #[cfg(not(feature = "backend-xmp"))]
    {
        let _ = bytes;
        None
    }
}

pub fn depack_module_bytes(
    bytes: &[u8],
    filename: Option<&str>,
    max_out: usize,
) -> Option<Vec<u8>> {
    #[cfg(feature = "backend-xmp")]
    {
        modtrak_backend_xmp::depack_in_memory(bytes, filename, max_out)
    }
    #[cfg(not(feature = "backend-xmp"))]
    {
        let _ = (bytes, filename, max_out);
        None
    }
}

pub fn probe_tracker_metadata(
    bytes: &[u8],
) -> Option<modtrak_audio_core::tracker::TrackerMetadata> {
    #[cfg(feature = "backend-openmpt")]
    {
        modtrak_backend_openmpt::probe_metadata_memory(bytes)
    }
    #[cfg(not(feature = "backend-openmpt"))]
    {
        let _ = bytes;
        None
    }
}
