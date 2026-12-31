use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{Receiver, SyncSender, TryRecvError},
    },
    time::Duration,
};

use ringbuf::{
    HeapProd,
    traits::{Observer, Producer},
};
use thiserror::Error;

use modtrak_audio_core::{
    ActiveEngine, MasterDspChain, MidiBackendId, MidiEngineChoice, TrackerEngineChoice,
    chip::{ChipMetadata, ChipTelemetry, MAX_CHIP_VOICES},
    midi::{MidiMessageData, YmfMidiConfig},
};

use super::{
    chip::{ChipError, ChipPlayback},
    midi::{MidiError, MidiPlayback, MidiSynthSpec, ParsedMidiScore},
    output::OutputControl,
    registry,
    tracker::{
        CHANNEL_SCOPE_SAMPLES, CHUNK_FRAMES, ChannelTelemetry, LiveMixState, MAX_TRACKER_CHANNELS,
        RowTriggerSummary, Tracker, TrackerError, TrackerMetadata, TrackerPosition, TrackerRequest,
        TrackerViewport,
    },
};
use crate::{
    End, Generation, PCM_BLOCK_FRAMES, PcmBlock, PcmChunk,
    concurrency::{TripleWriter, set_current_thread_nice},
};

#[derive(Debug, Error)]
pub enum PlaybackFailure {
    #[error("output device: {0:?}")]
    Output(cpal::ErrorKind),
    #[error(transparent)]
    Tracker(#[from] TrackerError),
    #[error(transparent)]
    Midi(#[from] MidiError),
    #[error(transparent)]
    Chip(#[from] ChipError),
    #[error("SoundFont not found: {0}")]
    MissingBank(PathBuf),
    #[error("no song loaded")]
    NoTrack,
    #[error("subsong selection requires a tracker")]
    NotTracker,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Track {
    Tracker {
        path: PathBuf,
        engine: TrackerEngineChoice,
    },
    Midi {
        path: PathBuf,
        engine: MidiEngineChoice,
        bank: Option<PathBuf>,
        opl_bank: u16,
        custom_opl_bank: Option<PathBuf>,
        midi_out_port: Option<String>,
    },
    Chip {
        path: PathBuf,
        duration_override_ms: Option<u64>,
        sid_silence_timeout_secs: Option<u16>,
    },
}

impl Track {
    pub fn tracker(path: PathBuf) -> Self {
        Self::Tracker {
            path,
            engine: TrackerEngineChoice::default(),
        }
    }

    pub fn midi(path: PathBuf, bank: PathBuf) -> Self {
        Self::Midi {
            path,
            engine: MidiEngineChoice::Auto,
            bank: Some(bank),
            opl_bank: 0,
            custom_opl_bank: None,
            midi_out_port: None,
        }
    }

    pub fn chip(path: PathBuf, duration_override_ms: Option<u64>) -> Self {
        Self::Chip {
            path,
            duration_override_ms,
            sid_silence_timeout_secs: None,
        }
    }

    pub fn path(&self) -> &Path {
        match self {
            Self::Tracker { path, .. } | Self::Midi { path, .. } | Self::Chip { path, .. } => path,
        }
    }
}

pub enum Replacement {
    Load(Track),
    Seek {
        track: Track,
        seconds: f64,
    },
    SeekOrderRow {
        track: Track,
        order: usize,
        row: usize,
    },
    HotSwap {
        track: Track,
        target_order_row: Option<(usize, usize)>,
        fallback_seconds: f64,
    },
    Subsong {
        track: Track,
        index: usize,
    },
    Stop,
}

pub struct Request {
    pub generation: Generation,
    pub action: Replacement,
}

pub enum Command {
    Viewport {
        generation: Generation,
        request: TrackerRequest,
    },
    ValidateBank {
        generation: Generation,
        id: u64,
        path: PathBuf,
    },
    LiveMidi {
        msg: MidiMessageData,
        tracker_instrument: usize,
    },
    AllNotesOff,
    MidiPanic,
    SetExtraBanks(Vec<PathBuf>),
    StartRecording(PathBuf),
    StopRecording,
    QueueOrder(Option<usize>),
    StepSingleRow {
        order: usize,
        row: usize,
    },
    Quit,
}

#[derive(Default)]
pub struct Mailbox {
    pub request: Option<Request>,
    pub preload: Option<Option<Track>>,
    pub cmd_seq: u64,
}

pub enum Notice {
    Ready {
        generation: Generation,
        track: Track,
        duration: Option<f64>,
        start_frame: u64,
        metadata: Option<Arc<TrackerMetadata>>,
        chip_metadata: Option<Arc<ChipMetadata>>,
        active_engine: Option<ActiveEngine>,
    },
    Position {
        generation: Generation,
        song_frame: u64,
        position: TrackerPosition,
        triggers: Option<RowTriggerSummary>,
    },
    Viewport(TrackerViewport),
    Bank {
        generation: Generation,
        id: u64,
        path: PathBuf,
        result: Result<modtrak_audio_core::midi::SoundFontInfo, MidiError>,
    },
    Seeking {
        generation: Generation,
        done: u64,
        total: u64,
    },
    Stopped(Generation),
    Error(Generation, PlaybackFailure),
    End(End),
}

enum Decoder {
    Tracker(Tracker),
    Midi(MidiPlayback),
    Chip(ChipPlayback),
}

fn load_custom_opl_bank_bytes(
    path: Option<&Path>,
) -> Result<Option<Arc<[u8]>>, PlaybackFailure> {
    let Some(path) = path else {
        return Ok(None);
    };
    const MAX_OPL_BANK_BYTES: u64 = 4 * 1024 * 1024;
    let bytes = super::read::read_bounded_regular(path, MAX_OPL_BANK_BYTES)
        .map_err(MidiError::File)?;
    Ok(Some(Arc::from(bytes)))
}

fn open_track(track: &Track, rate: u32) -> Result<Decoder, PlaybackFailure> {
    match track {
        Track::Tracker { path, engine } => Tracker::load_with_engine(path, rate, *engine)
            .map(Decoder::Tracker)
            .map_err(Into::into),
        Track::Chip {
            path,
            duration_override_ms,
            sid_silence_timeout_secs,
        } => {
            let override_secs = duration_override_ms.map(|ms| ms as f64 / 1000.0);
            ChipPlayback::open_file(
                path,
                rate,
                override_secs,
                sid_silence_timeout_secs.map(f64::from),
            )
            .map(Decoder::Chip)
            .map_err(Into::into)
        }
        Track::Midi {
            path,
            engine,
            bank,
            opl_bank,
            custom_opl_bank,
            midi_out_port,
        } => {
            let resolved =
                registry::resolve_midi_engine(*engine, bank.is_some()).map_err(MidiError::from)?;
            match resolved {
                MidiBackendId::SoundFont => {
                    let Some(bank_path) = bank.as_ref() else {
                        return Err(PlaybackFailure::MissingBank(PathBuf::new()));
                    };
                    MidiPlayback::open_with_spec(
                        path,
                        &MidiSynthSpec::SoundFont {
                            bank_path: bank_path.clone(),
                        },
                        rate,
                    )
                    .map(Decoder::Midi)
                    .map_err(|error| {
                        if error.missing_bank(bank_path) {
                            PlaybackFailure::MissingBank(bank_path.clone())
                        } else {
                            error.into()
                        }
                    })
                }
                MidiBackendId::YmfMidi => {
                    let custom_bank_bytes = load_custom_opl_bank_bytes(custom_opl_bank.as_deref())?;
                    MidiPlayback::open_with_spec(
                        path,
                        &MidiSynthSpec::YmfMidi(YmfMidiConfig {
                            bank_id: *opl_bank,
                            num_chips: 4,
                            custom_bank_bytes,
                        }),
                        rate,
                    )
                    .map(Decoder::Midi)
                    .map_err(Into::into)
                }
                MidiBackendId::Hardware => MidiPlayback::open_with_spec(
                    path,
                    &MidiSynthSpec::Hardware {
                        port_name: midi_out_port.clone(),
                    },
                    rate,
                )
                .map(Decoder::Midi)
                .map_err(Into::into),
            }
        }
    }
}

impl Decoder {
    fn active_engine(&self) -> ActiveEngine {
        match self {
            Self::Tracker(d) => ActiveEngine::Tracker(d.backend_id()),
            Self::Midi(d) => ActiveEngine::Midi(d.backend_id()),
            Self::Chip(d) => ActiveEngine::Chip(d.backend_id()),
        }
    }
    fn render(
        &mut self,
        left: &mut [f32; CHUNK_FRAMES],
        right: &mut [f32; CHUNK_FRAMES],
    ) -> Result<usize, PlaybackFailure> {
        match self {
            Self::Tracker(decoder) => Ok(decoder.render(left, right)),
            Self::Midi(decoder) => decoder.render(left, right).map_err(Into::into),
            Self::Chip(decoder) => Ok(decoder.render(left, right)),
        }
    }
    fn duration(&mut self) -> Option<f64> {
        match self {
            Self::Tracker(d) => d.duration_seconds(),
            Self::Midi(d) => Some(d.duration_seconds()),
            Self::Chip(d) => d.duration_seconds(),
        }
    }
}

#[derive(Clone)]
pub struct TrackerScopeBuf {
    pub generation: Generation,
    pub scopes: Box<[[f32; CHANNEL_SCOPE_SAMPLES]; MAX_TRACKER_CHANNELS]>,
    pub scopes_len: usize,
    pub telemetry: Box<[ChannelTelemetry; MAX_TRACKER_CHANNELS]>,
    pub telemetry_len: usize,
    pub chip_telemetry: Option<ChipTelemetry>,
}

impl Default for TrackerScopeBuf {
    fn default() -> Self {
        Self {
            generation: Generation(0),
            scopes: Box::new([[0.0_f32; CHANNEL_SCOPE_SAMPLES]; MAX_TRACKER_CHANNELS]),
            scopes_len: 0,
            telemetry: Box::new([ChannelTelemetry::default(); MAX_TRACKER_CHANNELS]),
            telemetry_len: 0,
            chip_telemetry: None,
        }
    }
}

pub struct Shared {
    pub latest: Mutex<Mailbox>,
    pub wake: Condvar,
    pub critical: Mutex<VecDeque<Notice>>,
    pub live_mix: Mutex<LiveMixState>,
    pub live_mix_revision: AtomicU64,
    pub scopes_wanted: AtomicBool,
    pub triggers_wanted: AtomicBool,
    pub generation: AtomicU64,
    pub desired_run: AtomicBool,
    pub repeat_one: AtomicBool,
    pub quit: AtomicBool,
}

impl Shared {
    pub fn notify_command(&self) {
        if let Ok(mut box_) = self.latest.lock() {
            box_.cmd_seq = box_.cmd_seq.wrapping_add(1);
        }
        self.wake.notify_one();
    }

    fn publish(&self, notice: Notice) {
        if let Ok(mut queue) = self.critical.lock() {
            if queue.len() >= 64 {
                queue.pop_front();
            }
            queue.push_back(notice);
        }
    }
}

#[cfg(feature = "backend-soundfont")]
#[derive(Clone, PartialEq, Eq)]
struct BankKey {
    path: PathBuf,
    len: u64,
    mtime: Option<std::time::SystemTime>,
}

#[cfg(feature = "backend-soundfont")]
fn bank_key(path: &Path) -> Option<BankKey> {
    let meta = std::fs::metadata(path).ok()?;
    Some(BankKey {
        path: path.to_path_buf(),
        len: meta.len(),
        mtime: meta.modified().ok(),
    })
}

fn is_preloadable_track(track: &Track) -> bool {
    match track {
        Track::Tracker { engine, .. } => matches!(
            engine,
            TrackerEngineChoice::OpenMpt | TrackerEngineChoice::LibXmp
        ),
        Track::Midi { .. } | Track::Chip { .. } => true,
    }
}

#[derive(Default)]
struct PreloadRequestSlot {
    next: Option<Track>,
    pending: bool,
    quit: bool,
}

struct PreloadWorker {
    req: Arc<(Mutex<PreloadRequestSlot>, Condvar)>,
    ready: Arc<Mutex<Option<Track>>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl PreloadWorker {
    fn spawn() -> Self {
        let req = Arc::new((Mutex::new(PreloadRequestSlot::default()), Condvar::new()));
        let ready = Arc::new(Mutex::new(None));
        let req_bg = Arc::clone(&req);
        let ready_bg = Arc::clone(&ready);
        let thread = std::thread::Builder::new()
            .name("modtrak-preload".to_owned())
            .spawn(move || {
                set_current_thread_nice(10);
                let (lock, cvar) = &*req_bg;
                loop {
                    let track = {
                        let Ok(mut guard) = lock.lock() else { break };
                        while !guard.pending && !guard.quit {
                            guard = match cvar.wait(guard) {
                                Ok(g) => g,
                                Err(p) => p.into_inner(),
                            };
                        }
                        if guard.quit {
                            break;
                        }
                        guard.pending = false;
                        guard.next.take()
                    };
                    let Some(track) = track else {
                        if let Ok(mut slot) = ready_bg.lock() {
                            *slot = None;
                        }
                        continue;
                    };
                    // Warm the file into the OS page cache off the audio thread.
                    if super::read::read_bounded_regular(track.path(), 64 * 1024 * 1024).is_ok()
                        && let Ok(mut slot) = ready_bg.lock()
                    {
                        *slot = Some(track);
                    }
                }
            })
            .ok();
        Self { req, ready, thread }
    }

    fn request(&self, track: Option<Track>) {
        let (lock, cvar) = &*self.req;
        if let Ok(mut guard) = lock.lock() {
            guard.next = track;
            guard.pending = true;
            cvar.notify_one();
        }
    }

    fn poll_ready(&self) -> Option<Track> {
        self.ready.try_lock().ok().and_then(|mut g| g.take())
    }

    fn shutdown(&mut self) {
        let (lock, cvar) = &*self.req;
        if let Ok(mut guard) = lock.lock() {
            guard.quit = true;
            guard.next = None;
            cvar.notify_one();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

struct WorkerState {
    pcm: HeapProd<PcmChunk>,
    control: OutputControl,
    shared: Arc<Shared>,
    commands: Receiver<Command>,
    notices: SyncSender<Notice>,
    rate: u32,
    decoder: Option<Decoder>,
    track: Option<Track>,
    preloaded: Option<(Track, Decoder)>,
    preloader: PreloadWorker,
    cached_module: Option<(PathBuf, Arc<[u8]>)>,
    cached_midi: Option<(PathBuf, ParsedMidiScore)>,
    #[cfg(feature = "backend-soundfont")]
    cached_bank: Option<(BankKey, modtrak_backend_soundfont::SoundFontHandle)>,
    #[cfg(feature = "backend-soundfont")]
    active_bank_key: Option<BankKey>,
    extra_banks: Vec<PathBuf>,
    generation: Generation,
    next_frame: u64,
    base_frame: u64,
    rendered_total_frames: u64,
    end_sequence: u64,
    ended: bool,
    prefilled: bool,
    just_rewound: bool,
    pending: VecDeque<PcmChunk>,
    applied_mix_revision: Option<u64>,
    master_dsp: MasterDspChain,
    varispeed_resampler: modtrak_audio_core::LinearResampler,
    varispeed: f32,
    vinyl_brake: bool,
    crossfade_secs: f32,
    crossfade_tail: Option<(Decoder, u64, u64)>,
    varispeed_out_l: [f32; CHUNK_FRAMES * 2],
    varispeed_out_r: [f32; CHUNK_FRAMES * 2],
    recorder: Option<super::export::LiveRecorder>,
    scope_writer: TripleWriter<TrackerScopeBuf>,
    last_trigger_pos: Option<(i32, i32)>,
    last_cmd_seq: u64,
    audition_voices: Vec<(u8, i32)>,
    queued_order: Option<usize>,
    last_tracker_order: Option<i32>,
}

impl WorkerState {
    fn retire_decoder(&mut self) {
        self.audition_voices.clear();
        #[cfg(feature = "backend-soundfont")]
        {
            let key = self.active_bank_key.take();
            if let (Some(Decoder::Midi(midi)), Some(k)) = (self.decoder.take(), key)
                && let Some(font) = midi.into_soundfont_handle()
            {
                self.cached_bank = Some((k, font));
            }
        }
        #[cfg(not(feature = "backend-soundfont"))]
        {
            self.decoder = None;
        }
    }

    fn open_track_cached(&mut self, track: &Track) -> Result<Decoder, PlaybackFailure> {
        if let Track::Tracker { path, engine } = track {
            let bytes = if let Some((cached_path, cached_bytes)) = &self.cached_module
                && cached_path == path
            {
                Arc::clone(cached_bytes)
            } else {
                let loaded_bytes = Tracker::read_module_bytes(path)?;
                self.cached_module = Some((path.clone(), Arc::clone(&loaded_bytes)));
                loaded_bytes
            };
            let fname = path.file_name().and_then(|s| s.to_str());
            return Tracker::load_bytes_with_engine(&bytes, fname, self.rate, *engine)
                .map(Decoder::Tracker)
                .map_err(Into::into);
        }
        if let Track::Midi {
            path,
            engine,
            bank,
            opl_bank,
            custom_opl_bank,
            midi_out_port,
        } = track
        {
            let parsed = if let Some((cached_path, score)) = &self.cached_midi
                && cached_path == path
            {
                score.clone()
            } else {
                let loaded = MidiPlayback::parse_file(path, self.rate)?;
                self.cached_midi = Some((path.clone(), loaded.clone()));
                loaded
            };
            let resolved =
                registry::resolve_midi_engine(*engine, bank.is_some()).map_err(MidiError::from)?;
            #[cfg(feature = "backend-soundfont")]
            if resolved == MidiBackendId::SoundFont {
                let Some(bank_path) = bank.as_ref() else {
                    return Err(PlaybackFailure::MissingBank(PathBuf::new()));
                };
                if let Some(key) = bank_key(bank_path)
                    && self
                        .cached_bank
                        .as_ref()
                        .is_some_and(|(cached_key, _)| cached_key == &key)
                    && let Some((k, font)) = self.cached_bank.take()
                {
                    let mut midi = MidiPlayback::open_parsed_with_soundfont(parsed, font)?;
                    midi.stack_soundfonts(&self.extra_banks);
                    self.active_bank_key = Some(k);
                    return Ok(Decoder::Midi(midi));
                }
                let mut midi = MidiPlayback::open_parsed_with_spec(
                    parsed,
                    &MidiSynthSpec::SoundFont {
                        bank_path: bank_path.clone(),
                    },
                )
                .map_err(|error| {
                    if error.missing_bank(bank_path) {
                        PlaybackFailure::MissingBank(bank_path.clone())
                    } else {
                        PlaybackFailure::from(error)
                    }
                })?;
                midi.stack_soundfonts(&self.extra_banks);
                self.active_bank_key = bank_key(bank_path);
                return Ok(Decoder::Midi(midi));
            }
            let spec = match resolved {
                MidiBackendId::SoundFont => {
                    let Some(bank_path) = bank.as_ref() else {
                        return Err(PlaybackFailure::MissingBank(PathBuf::new()));
                    };
                    MidiSynthSpec::SoundFont {
                        bank_path: bank_path.clone(),
                    }
                }
                MidiBackendId::YmfMidi => MidiSynthSpec::YmfMidi(YmfMidiConfig {
                    bank_id: *opl_bank,
                    num_chips: 4,
                    custom_bank_bytes: load_custom_opl_bank_bytes(custom_opl_bank.as_deref())?,
                }),
                MidiBackendId::Hardware => MidiSynthSpec::Hardware {
                    port_name: midi_out_port.clone(),
                },
            };
            return MidiPlayback::open_parsed_with_spec(parsed, &spec)
                .map(Decoder::Midi)
                .map_err(Into::into);
        }
        open_track(track, self.rate)
    }

    fn poll_preloaded(&mut self) {
        if let Some(track) = self.preloader.poll_ready() {
            let stats = self.control.stats();
            if stats.underruns == 0
                && stats.xruns == 0
                && let Ok(decoder) = open_track(&track, self.rate)
            {
                self.preloaded = Some((track, decoder));
            }
        }
    }

    fn handle_preload(&mut self, next: Option<Track>) {
        let Some(track) = next else {
            self.preloaded = None;
            self.preloader.request(None);
            return;
        };
        if self.preloaded.as_ref().is_some_and(|(t, _)| t == &track) {
            return;
        }
        if !is_preloadable_track(&track) {
            self.preloaded = None;
            self.preloader.request(None);
            return;
        }
        #[cfg(feature = "backend-soundfont")]
        if matches!(track, Track::Midi { .. }) && self.active_bank_key.is_some() {
            // Active SoundFont synth already holds the SoundFont; `cached_bank` handles reuse on load.
            self.preloaded = None;
            self.preloader.request(None);
            return;
        }
        let stats = self.control.stats();
        if stats.underruns > 0 || stats.xruns > 0 {
            return;
        }
        self.preloader.request(Some(track));
    }

    fn ensure_decoder(&mut self, selected: Track) -> Result<(), PlaybackFailure> {
        if self.decoder.is_none() || self.track.as_ref() != Some(&selected) {
            self.retire_decoder();
            let loaded = self.open_track_cached(&selected)?;
            self.decoder = Some(loaded);
            self.track = Some(selected);
        }
        Ok(())
    }

    fn handle_replacement(&mut self, request: Request) -> bool {
        if request.generation.0 < self.shared.generation.load(Ordering::SeqCst) {
            return false;
        }
        self.generation = request.generation;
        self.control.set_running(false);
        self.pending.clear();
        self.prefilled = false;
        self.ended = false;
        self.just_rewound = false;
        self.last_trigger_pos = None;
        self.queued_order = None;
        self.last_tracker_order = None;
        let generation = self.generation;
        let result: Result<Option<f64>, PlaybackFailure> = match request.action {
            Replacement::Load(selected) => {
                let outgoing_for_xfade = if self.crossfade_secs > 0.05 && !self.ended {
                    self.decoder.take()
                } else {
                    self.retire_decoder();
                    None
                };
                self.track = Some(selected.clone());
                let res = if let Some((pre_track, pre_decoder)) = self.preloaded.take() {
                    if pre_track == selected {
                        self.decoder = Some(pre_decoder);
                        Ok(Some(0.0))
                    } else {
                        drop(pre_decoder);
                        self.open_track_cached(&selected).map(|loaded| {
                            self.decoder = Some(loaded);
                            Some(0.0)
                        })
                    }
                } else {
                    self.open_track_cached(&selected).map(|loaded| {
                        self.decoder = Some(loaded);
                        Some(0.0)
                    })
                };
                if res.is_ok()
                    && let Some(old_dec) = outgoing_for_xfade
                {
                    let total = ((self.crossfade_secs as f64) * f64::from(self.rate))
                        .round()
                        .max(1.0) as u64;
                    self.crossfade_tail = Some((old_dec, 0, total));
                } else {
                    self.crossfade_tail = None;
                }
                res
            }
            Replacement::Seek {
                track: selected,
                seconds,
            } => self
                .ensure_decoder(selected)
                .and_then(|()| match self.decoder.as_mut() {
                    Some(Decoder::Tracker(d)) => {
                        let target = seconds.min(d.duration_seconds().unwrap_or(seconds));
                        let notices = &self.notices;
                        let shared = &self.shared;
                        d.seek_cancellable(target, &mut |done, total| {
                            if total > 0 {
                                let _ = notices.try_send(Notice::Seeking {
                                    generation,
                                    done,
                                    total,
                                });
                            }
                            !shared.quit.load(Ordering::SeqCst)
                                && shared.generation.load(Ordering::SeqCst) == generation.0
                        })
                        .map(Some)
                        .map_err(Into::into)
                    }
                    Some(Decoder::Midi(d)) => {
                        let target = seconds.min(d.duration_seconds());
                        let notices = &self.notices;
                        let shared = &self.shared;
                        d.seek(target, |done, total| {
                            let _ = notices.try_send(Notice::Seeking {
                                generation,
                                done,
                                total,
                            });
                            !shared.quit.load(Ordering::SeqCst)
                                && shared.generation.load(Ordering::SeqCst) == generation.0
                        })
                        .map(Some)
                        .map_err(Into::into)
                    }
                    Some(Decoder::Chip(d)) => {
                        let target = seconds.min(d.duration_seconds().unwrap_or(seconds));
                        d.seek(target).map(Some).map_err(Into::into)
                    }
                    None => Err(PlaybackFailure::NoTrack),
                }),
            Replacement::SeekOrderRow {
                track: selected,
                order,
                row,
            } => self
                .ensure_decoder(selected)
                .and_then(|()| match self.decoder.as_mut() {
                    Some(Decoder::Tracker(d)) => {
                        d.seek_order_row(order, row).map(Some).map_err(Into::into)
                    }
                    Some(Decoder::Midi(_)) | Some(Decoder::Chip(_)) => {
                        Err(PlaybackFailure::NotTracker)
                    }
                    None => Err(PlaybackFailure::NoTrack),
                }),
            Replacement::HotSwap {
                track: selected,
                target_order_row,
                fallback_seconds,
            } => {
                self.retire_decoder();
                self.preloaded = None;
                self.track = Some(selected.clone());
                self.open_track_cached(&selected).map(|mut loaded| {
                    let actual = match &mut loaded {
                        Decoder::Tracker(d) => {
                            if let Ok(mix) = self.shared.live_mix.lock() {
                                d.apply_live_mix(&mix);
                            }
                            if let Some((ord, rw)) = target_order_row {
                                if let Ok(pos) = d.seek_order_row(ord, rw) {
                                    Some(pos)
                                } else if fallback_seconds > 0.0 {
                                    d.seek(fallback_seconds).ok()
                                } else {
                                    Some(0.0)
                                }
                            } else if fallback_seconds > 0.0 {
                                d.seek(fallback_seconds).ok()
                            } else {
                                Some(0.0)
                            }
                        }
                        Decoder::Midi(d) => {
                            if let Ok(mix) = self.shared.live_mix.lock() {
                                d.apply_live_mix(&mix);
                            }
                            d.set_repeat_one(self.shared.repeat_one.load(Ordering::Relaxed));
                            if fallback_seconds > 0.0 {
                                d.seek(fallback_seconds, |_, _| true).ok()
                            } else {
                                Some(0.0)
                            }
                        }
                        Decoder::Chip(d) => {
                            if let Ok(mix) = self.shared.live_mix.lock() {
                                let mut mutes = [false; MAX_CHIP_VOICES];
                                for (ch, slot) in mutes.iter_mut().enumerate() {
                                    *slot = mix.is_channel_muted(ch);
                                }
                                d.apply_channel_mutes(&mutes);
                            }
                            if fallback_seconds > 0.0 {
                                d.seek(fallback_seconds).ok()
                            } else {
                                Some(0.0)
                            }
                        }
                    };
                    self.decoder = Some(loaded);
                    actual.or(Some(0.0))
                })
            }
            Replacement::Subsong {
                track: selected,
                index,
            } => self
                .ensure_decoder(selected)
                .and_then(|()| match self.decoder.as_mut() {
                    Some(Decoder::Tracker(d)) => {
                        d.select_subsong(index).map(Some).map_err(Into::into)
                    }
                    Some(Decoder::Chip(d)) => d.select_subsong(index).map(Some).map_err(Into::into),
                    Some(Decoder::Midi(_)) => Err(PlaybackFailure::NotTracker),
                    None => Err(PlaybackFailure::NoTrack),
                }),
            Replacement::Stop => {
                match self.decoder.as_mut() {
                    Some(Decoder::Tracker(d)) => {
                        for (_, voice) in self.audition_voices.drain(..) {
                            d.stop_audition(voice);
                        }
                        let _ = d.seek(0.0);
                    }
                    Some(Decoder::Midi(d)) => d.reset(),
                    Some(Decoder::Chip(d)) => {
                        let _ = d.seek(0.0);
                    }
                    None => {}
                }
                self.next_frame = 0;
                self.base_frame = 0;
                self.rendered_total_frames = 0;
                self.ended = true;
                self.shared.publish(Notice::Stopped(generation));
                return true;
            }
        };
        if self.shared.generation.load(Ordering::SeqCst) != generation.0 {
            return true;
        }
        match result {
            Ok(actual) => {
                self.applied_mix_revision = None;
                self.next_frame = (actual.unwrap_or(0.0).max(0.0) * f64::from(self.rate)) as u64;
                self.base_frame = self.next_frame;
                self.rendered_total_frames = 0;
                let metadata = match self.decoder.as_ref() {
                    Some(Decoder::Tracker(d)) => Some(Arc::new(d.metadata().clone())),
                    Some(Decoder::Midi(_)) | Some(Decoder::Chip(_)) | None => None,
                };
                let chip_metadata = match self.decoder.as_ref() {
                    Some(Decoder::Chip(d)) => Some(Arc::new(d.metadata().clone())),
                    _ => None,
                };
                let active_engine = self.decoder.as_ref().map(Decoder::active_engine);
                let duration = self.decoder.as_mut().and_then(Decoder::duration);
                if let Some(selected) = self.track.as_ref() {
                    self.shared.publish(Notice::Ready {
                        generation,
                        track: selected.clone(),
                        duration,
                        start_frame: self.next_frame,
                        metadata,
                        chip_metadata,
                        active_engine,
                    });
                }
                false
            }
            Err(err) => {
                self.decoder = None;
                self.ended = true;
                self.shared.publish(Notice::Error(generation, err));
                true
            }
        }
    }

    fn handle_command(&mut self) -> bool {
        for _ in 0..32 {
            match self.commands.try_recv() {
                Ok(Command::Quit) | Err(TryRecvError::Disconnected) => return false,
                Ok(Command::Viewport {
                    generation: requested,
                    request,
                }) => {
                    if let Some(Decoder::Tracker(d)) = self
                        .decoder
                        .as_mut()
                        .filter(|_| requested == self.generation)
                    {
                        let view = d.viewport(request, self.generation.0);
                        let _ = self.notices.try_send(Notice::Viewport(view));
                    }
                }
                Ok(Command::ValidateBank {
                    generation: requested,
                    id,
                    path,
                }) => {
                    if self.shared.generation.load(Ordering::SeqCst) == requested.0 {
                        let result = MidiPlayback::validate_bank_info(&path);
                        if self.shared.generation.load(Ordering::SeqCst) == requested.0 {
                            self.shared.publish(Notice::Bank {
                                generation: requested,
                                id,
                                path,
                                result,
                            });
                        }
                    }
                }
                Ok(Command::LiveMidi {
                    msg,
                    tracker_instrument,
                }) => match self.decoder.as_mut() {
                    Some(Decoder::Midi(d)) => d.process_live_message(msg),
                    Some(Decoder::Tracker(d)) => {
                        if msg.command == 0x90 && msg.data2 > 0 {
                            self.audition_voices.retain(|&(note, voice)| {
                                if note == msg.data1 {
                                    d.stop_audition(voice);
                                    false
                                } else {
                                    true
                                }
                            });
                            let vel = f32::from(msg.data2) / 127.0;
                            if let Some(voice) =
                                d.audition_note(tracker_instrument, msg.data1, vel)
                            {
                                self.audition_voices.push((msg.data1, voice));
                            }
                        } else if msg.command == 0x80 || (msg.command == 0x90 && msg.data2 == 0) {
                            self.audition_voices.retain(|&(note, voice)| {
                                if note == msg.data1 {
                                    d.stop_audition(voice);
                                    false
                                } else {
                                    true
                                }
                            });
                        } else if msg.command == 0xB0 && matches!(msg.data1, 120 | 123) {
                            for (_, voice) in self.audition_voices.drain(..) {
                                d.stop_audition(voice);
                            }
                        }
                    }
                    Some(Decoder::Chip(_)) | None => {}
                },
                Ok(Command::AllNotesOff) => match self.decoder.as_mut() {
                    Some(Decoder::Midi(d)) => d.all_notes_off(),
                    Some(Decoder::Tracker(d)) => {
                        for (_, voice) in self.audition_voices.drain(..) {
                            d.stop_audition(voice);
                        }
                    }
                    Some(Decoder::Chip(_)) | None => {}
                },
                Ok(Command::MidiPanic) => match self.decoder.as_mut() {
                    Some(Decoder::Midi(d)) => d.panic(),
                    Some(Decoder::Tracker(d)) => {
                        for (_, voice) in self.audition_voices.drain(..) {
                            d.stop_audition(voice);
                        }
                    }
                    Some(Decoder::Chip(_)) | None => {}
                },
                Ok(Command::SetExtraBanks(banks)) => {
                    self.extra_banks = banks;
                }
                Ok(Command::StartRecording(path)) => {
                    if let Some(prev) = self.recorder.take() {
                        let _ = prev.finish();
                    }
                    match super::export::LiveRecorder::start(path, self.rate) {
                        Ok(rec) => self.recorder = Some(rec),
                        Err(err) => log::warn!("Live recording start failed: {err}"),
                    }
                }
                Ok(Command::StopRecording) => {
                    if let Some(rec) = self.recorder.take() {
                        let _ = rec.finish();
                    }
                }
                Ok(Command::QueueOrder(target)) => {
                    self.queued_order = target;
                }
                Ok(Command::StepSingleRow { order, row }) => {
                    if let Some(Decoder::Tracker(d)) = self.decoder.as_mut()
                        && d.seek_order_row(order, row).is_ok()
                    {
                        self.shared.desired_run.store(false, Ordering::SeqCst);
                        self.pending.clear();
                        let max_frames = (self.rate as usize / 2).max(CHUNK_FRAMES);
                        let mut rendered = 0usize;
                        let mut step_l = [0.0_f32; CHUNK_FRAMES];
                        let mut step_r = [0.0_f32; CHUNK_FRAMES];
                        while rendered < max_frames {
                            let n = d.render(&mut step_l, &mut step_r);
                            if n == 0 {
                                break;
                            }
                            self.master_dsp
                                .process_block(&mut step_l[..n], &mut step_r[..n]);
                            let mut off = 0usize;
                            while off < n {
                                let take = (n - off).min(PCM_BLOCK_FRAMES);
                                let mut block = PcmBlock::empty(self.generation, self.next_frame);
                                block.len = take as u16;
                                for (dst, (&l, &r)) in block.samples[..take].iter_mut().zip(
                                    step_l[off..off + take]
                                        .iter()
                                        .zip(&step_r[off..off + take]),
                                ) {
                                    *dst = [l, r];
                                }
                                self.next_frame = self.next_frame.saturating_add(take as u64);
                                if self.pcm.try_push(PcmChunk::Block(block)).is_err() {
                                    break;
                                }
                                off += take;
                            }
                            rendered += n;
                            let pos = d.position();
                            if pos.order != order as i32 || pos.row != row as i32 {
                                let _ = self.notices.try_send(Notice::Position {
                                    generation: self.generation,
                                    song_frame: self.next_frame,
                                    position: pos,
                                    triggers: None,
                                });
                                break;
                            }
                        }
                        self.prefilled = true;
                        self.control.set_running(true);
                    }
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        true
    }

    fn wait_until_ready(&self, max_wait: Option<Duration>) {
        let Ok(guard) = self.shared.latest.lock() else {
            return;
        };
        let has_work = |m: &Mailbox| {
            m.request.is_some()
                || m.cmd_seq != self.last_cmd_seq
                || self.shared.quit.load(Ordering::Acquire)
        };
        if has_work(&guard) {
            return;
        }
        match max_wait {
            None => {
                drop(self.shared.wake.wait_while(guard, |m| {
                    !has_work(m)
                        && (self.ended
                            || self.decoder.is_none()
                            || (!self.shared.desired_run.load(Ordering::Acquire) && self.prefilled))
                }));
            }
            Some(dur) => {
                drop(
                    self.shared
                        .wake
                        .wait_timeout_while(guard, dur, |m| !has_work(m)),
                );
            }
        }
    }

    fn flush_pending(&mut self) -> bool {
        while let Some(item) = self.pending.front().copied() {
            match self.pcm.try_push(item) {
                Ok(()) => {
                    self.pending.pop_front();
                    if self.pending.is_empty() && self.ended {
                        self.control
                            .set_running(self.shared.desired_run.load(Ordering::Acquire));
                    }
                }
                Err(_) => {
                    self.wait_until_ready(Some(Duration::from_millis(4)));
                    return true;
                }
            }
        }
        false
    }

    fn render_chunk(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) {
        if self.ended || self.decoder.is_none() {
            self.wait_until_ready(None);
            return;
        }
        let prefill_target = u64::from(self.rate / 10)
            .min(((self.pcm.capacity().get() / 2) * PCM_BLOCK_FRAMES) as u64);
        if !self.prefilled && self.rendered_total_frames >= prefill_target {
            self.prefilled = true;
            self.control
                .set_running(self.shared.desired_run.load(Ordering::Acquire));
        }
        if !self.shared.desired_run.load(Ordering::Acquire) && self.prefilled {
            self.wait_until_ready(None);
            return;
        }
        let min_blocks = (CHUNK_FRAMES * 4)
            .div_ceil(PCM_BLOCK_FRAMES)
            .max((prefill_target as usize).div_ceil(PCM_BLOCK_FRAMES) + 1);
        let cap_blocks = self.pcm.capacity().get();
        let stats = self.control.stats();
        // Keep a ~400 ms cushion by default; expand up to ~85% of the ring (~1.3 s) if
        // the callback has seen any underruns or xruns under host CPU pressure.
        let normal_blocks = ((self.rate as usize * 2) / 5).div_ceil(PCM_BLOCK_FRAMES);
        let desired_blocks = if stats.underruns > 0 || stats.xruns > 0 {
            (cap_blocks * 7) / 8
        } else {
            normal_blocks
        };
        let needed_blocks = CHUNK_FRAMES.div_ceil(PCM_BLOCK_FRAMES) + 1;
        let max_buffered_blocks = desired_blocks
            .max(min_blocks)
            .min(cap_blocks.saturating_sub(needed_blocks).max(min_blocks));
        let occupied = cap_blocks.saturating_sub(self.pcm.vacant_len());
        if occupied >= max_buffered_blocks || self.pcm.vacant_len() < needed_blocks {
            let low_water = max_buffered_blocks / 2;
            let drain_blocks = occupied.saturating_sub(low_water).max(1);
            let wait_ms = ((drain_blocks * PCM_BLOCK_FRAMES) as u64 * 1000
                / u64::from(self.rate).max(1))
            .clamp(2, 40);
            self.wait_until_ready(Some(Duration::from_millis(wait_ms)));
            return;
        }
        let target_mix_rev = self.shared.live_mix_revision.load(Ordering::Acquire);
        let live_mix = if self.applied_mix_revision != Some(target_mix_rev) {
            self.shared.live_mix.lock().ok().map(|g| g.clone())
        } else {
            None
        };
        let Some(active) = self.decoder.as_mut() else {
            return;
        };
        if let Some(mix) = live_mix {
            self.master_dsp.set_config(&mix.master_dsp);
            self.master_dsp.set_measured_lufs(mix.track_loudness_lufs);
            self.varispeed = mix.master_dsp.varispeed.clamp(0.5, 2.0);
            self.vinyl_brake = mix.master_dsp.vinyl_brake;
            self.crossfade_secs = mix.master_dsp.crossfade_secs.clamp(0.0, 10.0);
            match active {
                Decoder::Tracker(d) => d.apply_live_mix(&mix),
                Decoder::Chip(d) => {
                    let mut mutes = [false; MAX_CHIP_VOICES];
                    for (ch, slot) in mutes.iter_mut().enumerate() {
                        *slot = mix.is_channel_muted(ch);
                    }
                    d.apply_channel_mutes(&mutes);
                    d.apply_chip_dsp(&mix.chip_dsp);
                }
                Decoder::Midi(d) => d.apply_live_mix(&mix),
            }
            self.applied_mix_revision = Some(mix.revision);
        }
        let Some(active) = self.decoder.as_mut() else {
            return;
        };
        if let Decoder::Midi(d) = active {
            d.set_repeat_one(self.shared.repeat_one.load(Ordering::Relaxed));
        }
        let frame_at_chunk = if let Decoder::Midi(d) = active {
            d.position_frames()
        } else {
            self.next_frame
        };
        match active.render(left, right) {
            Ok(count) => {
                if count > 0
                    && let Some((mut old_dec, mut done, total)) = self.crossfade_tail.take()
                {
                    let mut tail_l = [0.0_f32; CHUNK_FRAMES];
                    let mut tail_r = [0.0_f32; CHUNK_FRAMES];
                    let tail_n = old_dec.render(&mut tail_l, &mut tail_r).unwrap_or(0);
                    for i in 0..count {
                        let t = (done as f32 / total.max(1) as f32).clamp(0.0, 1.0);
                        let (g_out, g_in) = modtrak_audio_core::dsp::equal_power_gains(t);
                        let ol = if i < tail_n { tail_l[i] } else { 0.0 };
                        let or = if i < tail_n { tail_r[i] } else { 0.0 };
                        left[i] = left[i] * g_in + ol * g_out;
                        right[i] = right[i] * g_in + or * g_out;
                        done = done.saturating_add(1);
                    }
                    if done < total && tail_n > 0 {
                        self.crossfade_tail = Some((old_dec, done, total));
                    }
                }
                if count > 0 {
                    self.master_dsp
                        .process_block(&mut left[..count], &mut right[..count]);
                }
                if let Decoder::Tracker(d) = active {
                    if count > 0 {
                        let position = d.position();
                        if let Some(target_order) = self.queued_order
                            && let Some(prev_order) = self.last_tracker_order
                            && position.order != prev_order
                            && position.order >= 0
                        {
                            self.queued_order = None;
                            let _ = d.seek_order_row(target_order, 0);
                        }
                        self.last_tracker_order = Some(position.order);
                        let ch_count = d.metadata().channels.min(MAX_TRACKER_CHANNELS);
                        if self.shared.scopes_wanted.load(Ordering::Relaxed) && ch_count > 0 {
                            let slot = self.scope_writer.input_mut();
                            let scope_n = d.copy_channel_scopes(&mut slot.scopes[..ch_count]);
                            let tel_n = d.channel_telemetry(&mut slot.telemetry[..ch_count]);
                            slot.generation = self.generation;
                            slot.scopes_len = scope_n;
                            slot.telemetry_len = tel_n;
                            slot.chip_telemetry = None;
                            self.scope_writer.publish();
                        }
                        let row_key = (position.order, position.row);
                        let triggers = if self.shared.triggers_wanted.load(Ordering::Relaxed)
                            && self.last_trigger_pos != Some(row_key)
                            && position.order >= 0
                            && position.row >= 0
                            && ch_count > 0
                        {
                            self.last_trigger_pos = Some(row_key);
                            Some(d.row_triggers(position.order as usize, position.row as usize))
                        } else {
                            None
                        };
                        let _ = self.notices.try_send(Notice::Position {
                            generation: self.generation,
                            song_frame: frame_at_chunk,
                            position,
                            triggers,
                        });
                    }
                } else if let Decoder::Chip(d) = active
                    && count > 0
                    && (self.shared.scopes_wanted.load(Ordering::Relaxed)
                        || self.shared.triggers_wanted.load(Ordering::Relaxed))
                {
                    let tele = d.telemetry();
                    let ch_count = tele.voice_count.min(MAX_TRACKER_CHANNELS);
                    let slot = self.scope_writer.input_mut();
                    let scope_n = if ch_count > 0 {
                        d.copy_voice_scopes(&mut slot.scopes[..ch_count])
                    } else {
                        0
                    };
                    for i in 0..ch_count {
                        let v = &tele.voices[i];
                        slot.telemetry[i] = ChannelTelemetry {
                            active: v.gate && !v.muted,
                            note: (v.midi_note > 0).then_some(v.midi_note),
                            volume: v.volume.saturating_mul(4).min(64),
                            frequency_hz: (v.freq_hz > 10.0).then_some(v.freq_hz.round() as u32),
                            ..ChannelTelemetry::default()
                        };
                    }
                    slot.generation = self.generation;
                    slot.scopes_len = scope_n;
                    slot.telemetry_len = ch_count;
                    slot.chip_telemetry = Some(tele);
                    self.scope_writer.publish();
                }
                let mut out_l: &[f32] = &left[..count];
                let mut out_r: &[f32] = &right[..count];
                let mut out_count = count;
                if count > 0 && (self.varispeed - 1.0).abs() > 1e-3 {
                    self.varispeed_resampler
                        .push_planar(&left[..count], &right[..count]);
                    let produced = self.varispeed_resampler.resample(
                        &mut self.varispeed_out_l,
                        &mut self.varispeed_out_r,
                        f64::from(self.varispeed),
                    );
                    out_l = &self.varispeed_out_l[..produced];
                    out_r = &self.varispeed_out_r[..produced];
                    out_count = produced;
                }
                if out_count > 0
                    && let Some(ref recorder) = self.recorder
                {
                    recorder.push_planar(out_l, out_r);
                }
                let mut offset = 0usize;
                let mut ring_full = false;
                let mut block_frame = frame_at_chunk;
                while offset < out_count {
                    let take = (out_count - offset).min(PCM_BLOCK_FRAMES);
                    let mut block = PcmBlock::empty(self.generation, block_frame);
                    block.len = take as u16;
                    for (dst, (&l, &r)) in block.samples[..take].iter_mut().zip(
                        out_l[offset..offset + take]
                            .iter()
                            .zip(&out_r[offset..offset + take]),
                    ) {
                        *dst = [l, r];
                    }
                    block_frame += take as u64;
                    self.rendered_total_frames += take as u64;
                    offset += take;
                    let chunk = PcmChunk::Block(block);
                    if ring_full {
                        self.pending.push_back(chunk);
                    } else if let Err(item) = self.pcm.try_push(chunk) {
                        ring_full = true;
                        self.pending.push_back(item);
                    }
                }
                self.next_frame = if let Decoder::Midi(d) = active {
                    d.position_frames()
                } else {
                    block_frame
                };
                if count > 0 {
                    self.just_rewound = false;
                }
                let midi_loop_wrapped =
                    matches!(active, Decoder::Midi(d) if count > 0 && !d.is_ended());
                if !midi_loop_wrapped && (count == 0 || count < CHUNK_FRAMES) {
                    let rewound = if self.shared.repeat_one.load(Ordering::Relaxed)
                        && !(count == 0 && self.just_rewound)
                    {
                        match active {
                            Decoder::Tracker(d) => d.seek(0.0).is_ok(),
                            Decoder::Chip(d) => d.seek(0.0).is_ok(),
                            Decoder::Midi(d) => {
                                d.reset();
                                true
                            }
                        }
                    } else {
                        false
                    };
                    if rewound {
                        self.next_frame = 0;
                        self.base_frame = 0;
                        self.rendered_total_frames = 0;
                        self.just_rewound = count == 0;
                    } else {
                        self.end_sequence = self.end_sequence.wrapping_add(1);
                        let end = End {
                            generation: self.generation,
                            end_sequence: self.end_sequence,
                            total_frames: self.rendered_total_frames,
                        };
                        self.pending.push_back(PcmChunk::End(end));
                        self.shared.publish(Notice::End(end));
                        self.ended = true;
                        self.control
                            .set_running(self.shared.desired_run.load(Ordering::SeqCst));
                    }
                }
            }
            Err(err) => {
                self.ended = true;
                self.control.set_running(false);
                self.shared.publish(Notice::Error(self.generation, err));
            }
        }
    }
}

pub fn run(
    pcm: HeapProd<PcmChunk>,
    control: OutputControl,
    shared: Arc<Shared>,
    commands: Receiver<Command>,
    notices: SyncSender<Notice>,
    rate: u32,
    scope_writer: TripleWriter<TrackerScopeBuf>,
) {
    set_current_thread_nice(-5);
    let mut state = WorkerState {
        pcm,
        control,
        shared,
        commands,
        notices,
        rate,
        decoder: None,
        track: None,
        preloaded: None,
        preloader: PreloadWorker::spawn(),
        cached_module: None,
        cached_midi: None,
        #[cfg(feature = "backend-soundfont")]
        cached_bank: None,
        #[cfg(feature = "backend-soundfont")]
        active_bank_key: None,
        extra_banks: Vec::new(),
        generation: Generation(0),
        next_frame: 0,
        base_frame: 0,
        rendered_total_frames: 0,
        end_sequence: 0,
        ended: true,
        prefilled: false,
        just_rewound: false,
        pending: VecDeque::with_capacity(8),
        applied_mix_revision: None,
        master_dsp: MasterDspChain::new(rate),
        varispeed_resampler: modtrak_audio_core::LinearResampler::with_capacity(CHUNK_FRAMES * 4),
        varispeed: 1.0,
        vinyl_brake: false,
        crossfade_secs: 0.0,
        crossfade_tail: None,
        varispeed_out_l: [0.0; CHUNK_FRAMES * 2],
        varispeed_out_r: [0.0; CHUNK_FRAMES * 2],
        recorder: None,
        scope_writer,
        last_trigger_pos: None,
        last_cmd_seq: 0,
        audition_voices: Vec::new(),
        queued_order: None,
        last_tracker_order: None,
    };
    let mut left = [0.0; CHUNK_FRAMES];
    let mut right = [0.0; CHUNK_FRAMES];
    loop {
        if state.shared.quit.load(Ordering::Acquire) {
            break;
        }
        state.poll_preloaded();
        let (request, preload) =
            state
                .shared
                .latest
                .lock()
                .ok()
                .map_or((None, None), |mut box_| {
                    state.last_cmd_seq = box_.cmd_seq;
                    (box_.request.take(), box_.preload.take())
                });
        if let Some(request) = request
            && state.handle_replacement(request)
        {
            continue;
        }
        if let Some(next_track) = preload {
            state.handle_preload(next_track);
        }
        if !state.handle_command() {
            break;
        }
        if state.flush_pending() {
            continue;
        }
        state.render_chunk(&mut left, &mut right);
    }
    state.preloader.shutdown();
    state.control.set_running(false);
}
