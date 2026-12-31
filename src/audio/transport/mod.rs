use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use ringbuf::{
    HeapCons, HeapProd,
    traits::{Consumer, Producer},
};
use thiserror::Error;

use super::{
    ActiveEngine,
    output::{Output, OutputError, OutputFormat, OutputStats, OutputStream, TapBlock, TapFrame},
    tracker::{LiveMixState, TrackerMetadata, TrackerPosition, TrackerRequest, TrackerViewport},
    worker::{self, Command, Mailbox, Notice, Replacement, Request, Shared, TrackerScopeBuf},
};
use crate::{
    DrainAck, End, Generation,
    concurrency::{TripleReader, triple_buffer},
};
mod events;
pub use super::tracker::RowTriggerSummary;
pub use super::worker::{PlaybackFailure, Track};

static OUTPUT_LEASE: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Error)]
pub enum PlaybackError {
    #[error(transparent)]
    Output(#[from] OutputError),
    #[error("playback worker is unavailable")]
    Worker,
    #[error("audio worker or backend did not shut down within two seconds; recovery is pending")]
    ShutdownTimeout,
    #[error("invalid seek time")]
    InvalidSeek,
    #[error("no track selected")]
    NoTrack,
    #[error("another playback controller still owns or is shutting down the output device")]
    Busy,
}

#[derive(Debug, Clone, PartialEq)]
pub enum State {
    Loading,
    Playing,
    Paused,
    Stopped,
    Seeking,
    Error(String),
}

#[derive(Debug, Clone)]
pub struct Snapshot {
    pub state: State,
    pub generation: Generation,
    pub track: Option<Track>,
    pub seconds: f64,
    pub song_frame: u64,
    pub sample_rate: u32,
    pub duration: Option<f64>,
    pub metadata: Option<std::sync::Arc<TrackerMetadata>>,
    pub chip_metadata: Option<std::sync::Arc<modtrak_audio_core::chip::ChipMetadata>>,
    pub active_engine: Option<ActiveEngine>,
    pub tracker_position: Option<TrackerPosition>,
    pub tracker_position_frame: Option<u64>,
    pub tracker_triggers: Option<RowTriggerSummary>,
    pub gain: f32,
    pub muted: bool,
}

#[derive(Debug)]
pub enum Event {
    Ready(Snapshot),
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
        result: Result<modtrak_audio_core::midi::SoundFontInfo, super::midi::MidiError>,
    },
    Seeking {
        generation: Generation,
        done: u64,
        total: u64,
    },
    Finished(DrainAck),
    Stopped(Generation),
    Error {
        generation: Generation,
        error: PlaybackFailure,
    },
}

pub struct Controller {
    stream: Option<OutputStream>,
    tap: Option<HeapCons<TapBlock>>,
    tap_staged: Option<(TapBlock, usize)>,
    acks: HeapCons<DrainAck>,
    audition: HeapProd<[f32; 2]>,
    shared: Arc<Shared>,
    commands: SyncSender<Command>,
    notices: Receiver<Notice>,
    worker: Option<JoinHandle<()>>,
    shutdown: Option<Receiver<()>>,
    snapshot: Snapshot,
    start_frame: u64,
    end: Option<End>,
    pending_ack: Option<DrainAck>,
    desired_play: bool,
    recovery_seek: Option<f64>,
    positions: VecDeque<(u64, TrackerPosition, Option<RowTriggerSummary>)>,
    notices_buf: VecDeque<Notice>,
    preferred_frames: Option<u32>,
    device_name: Option<String>,
    scope_reader: TripleReader<TrackerScopeBuf>,
    leased: bool,
}

fn acquire_output(
    preferred_frames: Option<u32>,
    device_name: Option<&str>,
) -> Result<Output, PlaybackError> {
    if OUTPUT_LEASE
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err(PlaybackError::Busy);
    }
    match Output::open_device(Generation(1), preferred_frames, device_name) {
        Ok(output) => Ok(output),
        Err(err) => {
            OUTPUT_LEASE.store(false, Ordering::SeqCst);
            Err(err.into())
        }
    }
}

fn spawn_stream_stop(
    stream: OutputStream,
    worker: Option<JoinHandle<()>>,
    done: Option<SyncSender<()>>,
) {
    thread::spawn(move || {
        if let Some(worker) = worker {
            let _ = worker.join();
        }
        let control = stream.control.clone();
        stream.stop();
        while control.callback_active() {
            thread::sleep(Duration::from_millis(2));
        }
        if done.is_none_or(|tx| tx.send(()).is_err()) {
            OUTPUT_LEASE.store(false, Ordering::SeqCst);
        }
    });
}

impl Controller {
    pub fn open_with_buffer(preferred_frames: Option<u32>) -> Result<Self, PlaybackError> {
        Self::open_with_device(preferred_frames, None)
    }

    pub fn open_with_device(
        preferred_frames: Option<u32>,
        device_name: Option<String>,
    ) -> Result<Self, PlaybackError> {
        let output = acquire_output(preferred_frames, device_name.as_deref())?;
        let mut controller = Self::from_output(output, None, 0.7, false);
        controller.preferred_frames = preferred_frames;
        Ok(controller)
    }

    fn from_output(output: Output, track: Option<Track>, gain: f32, muted: bool) -> Self {
        let (stream, pcm, tap, acks, audition) = output.split();
        let (commands, cmd_rx) = mpsc::sync_channel(32);
        let (notices_tx, notices) = mpsc::sync_channel(128);
        let shared = Arc::new(Shared {
            latest: Mutex::new(Mailbox::default()),
            wake: Condvar::new(),
            critical: Mutex::new(VecDeque::new()),
            live_mix: Mutex::new(LiveMixState::default()),
            live_mix_revision: AtomicU64::new(0),
            scopes_wanted: AtomicBool::new(false),
            triggers_wanted: AtomicBool::new(true),
            generation: AtomicU64::new(1),
            desired_run: AtomicBool::new(false),
            repeat_one: AtomicBool::new(false),
            quit: AtomicBool::new(false),
        });
        let worker_shared = Arc::clone(&shared);
        let (scope_writer, scope_reader) = triple_buffer(TrackerScopeBuf::default());
        let control = stream.control.clone();
        let rate = stream.format.sample_rate;
        let device_name = stream.device_name.clone();
        let worker = thread::Builder::new()
            .name("modtrak-audio".to_owned())
            .spawn(move || {
                worker::run(
                    pcm,
                    control,
                    worker_shared,
                    cmd_rx,
                    notices_tx,
                    rate,
                    scope_writer,
                )
            })
            .ok();
        stream.control.set_gain(if muted { 0.0 } else { gain });
        Self {
            stream: Some(stream),
            tap: Some(tap),
            tap_staged: None,
            acks,
            audition,
            shared,
            commands,
            notices,
            worker,
            shutdown: None,
            snapshot: Snapshot {
                state: State::Stopped,
                generation: Generation(1),
                track,
                seconds: 0.0,
                song_frame: 0,
                sample_rate: rate,
                duration: None,
                metadata: None,
                chip_metadata: None,
                active_engine: None,
                tracker_position: None,
                tracker_position_frame: None,
                tracker_triggers: None,
                gain,
                muted,
            },
            start_frame: 0,
            end: None,
            pending_ack: None,
            desired_play: false,
            recovery_seek: None,
            positions: VecDeque::new(),
            notices_buf: VecDeque::with_capacity(32),
            preferred_frames: None,
            device_name,
            scope_reader,
            leased: true,
        }
    }

    pub fn format(&self) -> Option<OutputFormat> {
        self.stream.as_ref().map(|s| s.format)
    }
    pub fn device_name(&self) -> Option<&str> {
        self.device_name.as_deref()
    }
    pub fn stats(&self) -> Option<OutputStats> {
        self.stream.as_ref().map(|s| s.control.stats())
    }
    pub fn state(&self) -> &State {
        &self.snapshot.state
    }
    pub fn generation(&self) -> Generation {
        self.snapshot.generation
    }
    pub fn sample_rate(&self) -> u32 {
        self.snapshot.sample_rate
    }
    pub fn gain(&self) -> f32 {
        self.snapshot.gain
    }
    pub fn muted(&self) -> bool {
        self.snapshot.muted
    }
    pub fn has_track(&self) -> bool {
        self.snapshot.track.is_some()
    }

    #[inline]
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    pub fn sync_audible(&mut self) {
        if let Some(stream) = &self.stream
            && let Some(frame) = stream.control.audible_frame(self.snapshot.generation)
        {
            if self.start_frame > 0 && frame >= self.start_frame {
                self.start_frame = 0;
            }
            self.snapshot.song_frame = frame.max(self.start_frame);
            self.snapshot.seconds =
                self.snapshot.song_frame as f64 / f64::from(self.snapshot.sample_rate);
            let idx = self
                .positions
                .partition_point(|(at, _, _)| *at <= self.snapshot.song_frame);
            let position = idx.checked_sub(1).and_then(|i| self.positions.get(i));
            self.snapshot.tracker_position = position.map(|(_, pos, _)| *pos);
            self.snapshot.tracker_position_frame = position.map(|(at, _, _)| *at);
            self.snapshot.tracker_triggers = position.and_then(|(_, _, trig)| *trig);
        }
    }

    pub fn current(&self) -> Snapshot {
        let mut snapshot = self.snapshot.clone();
        if let Some(stream) = &self.stream
            && let Some(frame) = stream.control.audible_frame(snapshot.generation)
        {
            snapshot.song_frame = frame.max(self.start_frame);
            snapshot.seconds = snapshot.song_frame as f64 / f64::from(snapshot.sample_rate);
            let idx = self
                .positions
                .partition_point(|(at, _, _)| *at <= snapshot.song_frame);
            let position = idx.checked_sub(1).and_then(|i| self.positions.get(i));
            snapshot.tracker_position = position.map(|(_, pos, _)| *pos);
            snapshot.tracker_position_frame = position.map(|(at, _, _)| *at);
            snapshot.tracker_triggers = position.and_then(|(_, _, trig)| *trig);
        }
        snapshot
    }

    fn replace(
        &mut self,
        action: Replacement,
        state: State,
        play: bool,
    ) -> Result<Generation, PlaybackError> {
        let stream = self.stream.as_ref().ok_or(PlaybackError::ShutdownTimeout)?;
        let generation = Generation(self.snapshot.generation.0.wrapping_add(1));
        self.snapshot.generation = generation;
        self.snapshot.state = state;
        self.snapshot.song_frame = 0;
        self.snapshot.seconds = 0.0;
        self.snapshot.tracker_position = None;
        self.snapshot.tracker_position_frame = None;
        self.snapshot.tracker_triggers = None;
        self.start_frame = 0;
        self.desired_play = play;
        self.end = None;
        self.pending_ack = None;
        self.positions.clear();
        self.shared.desired_run.store(play, Ordering::SeqCst);
        self.shared.generation.store(generation.0, Ordering::SeqCst);
        stream.control.set_generation(generation);
        stream.control.set_running(false);
        if let Ok(mut box_) = self.shared.latest.lock() {
            box_.request = Some(Request { generation, action });
            self.shared.wake.notify_one();
        }
        Ok(generation)
    }

    pub fn load(&mut self, track: Track) -> Result<Generation, PlaybackError> {
        self.snapshot.track = Some(track.clone());
        self.snapshot.metadata = None;
        self.snapshot.active_engine = None;
        self.snapshot.duration = None;
        self.snapshot.seconds = 0.0;
        self.snapshot.song_frame = 0;
        self.replace(Replacement::Load(track), State::Loading, true)
    }

    pub fn reload_at(
        &mut self,
        track: Track,
        seek_seconds: f64,
        play: bool,
    ) -> Result<Generation, PlaybackError> {
        self.snapshot.track = Some(track.clone());
        self.snapshot.metadata = None;
        self.snapshot.active_engine = None;
        self.snapshot.duration = None;
        self.snapshot.seconds = 0.0;
        self.snapshot.song_frame = 0;
        let generation = self.replace(Replacement::Load(track), State::Loading, play)?;
        if seek_seconds > 0.0 && seek_seconds.is_finite() {
            self.recovery_seek = Some(seek_seconds);
        }
        Ok(generation)
    }

    pub fn hot_swap_engine(
        &mut self,
        track: Track,
        target_order_row: Option<(usize, usize)>,
        fallback_seconds: f64,
        play: bool,
    ) -> Result<Generation, PlaybackError> {
        self.snapshot.track = Some(track.clone());
        self.snapshot.metadata = None;
        self.snapshot.active_engine = None;
        self.snapshot.duration = None;
        let fallback = if fallback_seconds.is_finite() && fallback_seconds >= 0.0 {
            fallback_seconds
        } else {
            0.0
        };
        let generation = self.replace(
            Replacement::HotSwap {
                track,
                target_order_row,
                fallback_seconds: fallback,
            },
            State::Loading,
            play,
        )?;
        self.snapshot.seconds = fallback;
        self.snapshot.song_frame = (fallback * f64::from(self.snapshot.sample_rate)).round() as u64;
        Ok(generation)
    }

    pub fn seek_order_row(
        &mut self,
        order: usize,
        row: usize,
    ) -> Result<Generation, PlaybackError> {
        let track = self.snapshot.track.clone().ok_or(PlaybackError::NoTrack)?;
        let play = self.desired_play;
        self.replace(
            Replacement::SeekOrderRow { track, order, row },
            State::Seeking,
            play,
        )
    }
    pub fn play(&mut self) -> Result<(), PlaybackError> {
        if self.snapshot.track.is_none() {
            return Err(PlaybackError::NoTrack);
        }
        if matches!(self.snapshot.state, State::Stopped) {
            let track = self.snapshot.track.clone().ok_or(PlaybackError::NoTrack)?;
            self.replace(Replacement::Load(track), State::Loading, true)?;
        } else {
            self.resume();
        }
        Ok(())
    }
    pub fn pause(&mut self) {
        self.desired_play = false;
        self.shared.desired_run.store(false, Ordering::SeqCst);
        let _ = self.commands.try_send(Command::AllNotesOff);
        self.shared.notify_command();
        if let Some(stream) = &self.stream {
            stream.control.set_running(false);
        }
        if matches!(self.snapshot.state, State::Playing) {
            self.snapshot.state = State::Paused;
        }
    }
    pub fn resume(&mut self) {
        self.desired_play = true;
        self.shared.desired_run.store(true, Ordering::SeqCst);
        self.shared.notify_command();
        if matches!(self.snapshot.state, State::Paused) {
            self.snapshot.state = State::Playing;
            if let Some(stream) = &self.stream {
                stream.control.set_running(true);
            }
        }
    }
    pub fn stop(&mut self) -> Result<Generation, PlaybackError> {
        self.snapshot.seconds = 0.0;
        self.snapshot.song_frame = 0;
        self.start_frame = 0;
        self.replace(Replacement::Stop, State::Stopped, false)
    }
    pub fn seek(&mut self, seconds: f64) -> Result<Generation, PlaybackError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(PlaybackError::InvalidSeek);
        }
        let track = self.snapshot.track.clone().ok_or(PlaybackError::NoTrack)?;
        let play = self.desired_play;
        let clamped = seconds.min(self.snapshot.duration.unwrap_or(seconds));
        let generation = self.replace(
            Replacement::Seek {
                track,
                seconds: clamped,
            },
            State::Seeking,
            play,
        )?;
        self.snapshot.seconds = clamped;
        self.snapshot.song_frame = (clamped * f64::from(self.snapshot.sample_rate)).round() as u64;
        Ok(generation)
    }
    pub fn subsong(&mut self, index: usize) -> Result<Generation, PlaybackError> {
        let track = self.snapshot.track.clone().ok_or(PlaybackError::NoTrack)?;
        self.replace(
            Replacement::Subsong { track, index },
            State::Loading,
            self.desired_play,
        )
    }
    pub fn set_gain(&mut self, gain: f32) {
        self.snapshot.gain = if gain.is_finite() {
            gain.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.apply_gain();
    }
    pub fn set_muted(&mut self, muted: bool) {
        self.snapshot.muted = muted;
        self.apply_gain();
    }
    fn apply_gain(&self) {
        if let Some(stream) = &self.stream {
            stream.control.set_gain(if self.snapshot.muted {
                0.0
            } else {
                self.snapshot.gain
            });
        }
    }
    pub fn request_timeline_viewport(&self, request: TrackerRequest) -> bool {
        let ok = self
            .commands
            .try_send(Command::Viewport {
                generation: self.snapshot.generation,
                request,
            })
            .is_ok();
        if ok {
            self.shared.notify_command();
        }
        ok
    }
    pub fn validate_bank(&self, id: u64, path: PathBuf) -> bool {
        let ok = self
            .commands
            .try_send(Command::ValidateBank {
                generation: self.snapshot.generation,
                id,
                path,
            })
            .is_ok();
        if ok {
            self.shared.notify_command();
        }
        ok
    }

    pub fn set_extra_banks(&self, banks: Vec<PathBuf>) {
        if self
            .commands
            .try_send(Command::SetExtraBanks(banks))
            .is_ok()
        {
            self.shared.notify_command();
        }
    }

    pub fn queue_order(&self, order: Option<usize>) {
        if self.commands.try_send(Command::QueueOrder(order)).is_ok() {
            self.shared.notify_command();
        }
    }

    pub fn step_single_row(&mut self, order: usize, row: usize) {
        self.desired_play = false;
        self.snapshot.state = State::Paused;
        if self
            .commands
            .try_send(Command::StepSingleRow { order, row })
            .is_ok()
        {
            self.shared.notify_command();
        }
    }
    pub fn send_live_midi(
        &self,
        msg: modtrak_audio_core::midi::MidiMessageData,
        tracker_instrument: usize,
    ) -> bool {
        let ok = self
            .commands
            .try_send(Command::LiveMidi {
                msg,
                tracker_instrument,
            })
            .is_ok();
        if ok {
            self.shared.notify_command();
        }
        ok
    }
    pub fn panic_midi(&self) -> bool {
        let ok = self.commands.try_send(Command::MidiPanic).is_ok();
        if ok {
            self.shared.notify_command();
        }
        ok
    }

    pub fn start_recording(&self, path: PathBuf) -> bool {
        let ok = self.commands.try_send(Command::StartRecording(path)).is_ok();
        if ok {
            self.shared.notify_command();
        }
        ok
    }

    pub fn stop_recording(&self) -> bool {
        let ok = self.commands.try_send(Command::StopRecording).is_ok();
        if ok {
            self.shared.notify_command();
        }
        ok
    }
    pub fn set_live_mix(&self, mix: LiveMixState) {
        let rev = mix.revision;
        if let Ok(mut slot) = self.shared.live_mix.lock() {
            *slot = mix;
        }
        self.shared.live_mix_revision.store(rev, Ordering::Release);
    }

    pub fn set_repeat_one(&self, enabled: bool) {
        self.shared.repeat_one.store(enabled, Ordering::Relaxed);
    }
    pub fn set_scopes_wanted(&self, wanted: bool) {
        self.shared.scopes_wanted.store(wanted, Ordering::Relaxed);
    }
    pub fn set_triggers_wanted(&self, wanted: bool) {
        self.shared.triggers_wanted.store(wanted, Ordering::Relaxed);
    }
    pub fn preload_next(&self, track: Option<Track>) {
        if let Ok(mut box_) = self.shared.latest.lock() {
            box_.preload = Some(track);
            self.shared.wake.notify_one();
        }
    }

    pub fn latest_tracker_scopes(&mut self) -> Option<&TrackerScopeBuf> {
        let generation = self.snapshot.generation;
        let buf = self.scope_reader.read();
        (buf.generation == generation && (buf.scopes_len > 0 || buf.telemetry_len > 0))
            .then_some(buf)
    }
    pub fn take_tap_receiver(&mut self) -> Option<HeapCons<TapBlock>> {
        self.tap_staged = None;
        self.tap.take()
    }

    pub fn pop_tap(&mut self) -> Option<TapFrame> {
        loop {
            if let Some((block, idx)) = &mut self.tap_staged {
                if *idx < usize::from(block.len) {
                    let frame = TapFrame {
                        device_frame: block.first_frame + (*idx as u64),
                        generation: block.generation,
                        left: block.samples[*idx][0],
                        right: block.samples[*idx][1],
                    };
                    *idx += 1;
                    if *idx >= usize::from(block.len) {
                        self.tap_staged = None;
                    }
                    return Some(frame);
                }
                self.tap_staged = None;
            }
            let block = self.tap.as_mut()?.try_pop()?;
            if block.len > 0 {
                self.tap_staged = Some((block, 0));
            }
        }
    }
    pub fn push_audition(&mut self, frames: &[[f32; 2]]) {
        for &frame in frames {
            if self.audition.try_push(frame).is_err() {
                break;
            }
        }
    }

    pub fn retry_with_buffer(
        &mut self,
        preferred_frames: Option<u32>,
    ) -> Result<(), PlaybackError> {
        let device = self.device_name.clone();
        self.reopen_stream(device, preferred_frames, false)
    }

    pub fn switch_device(
        &mut self,
        device_name: Option<String>,
        preferred_frames: Option<u32>,
    ) -> Result<(), PlaybackError> {
        let was_playing = self.desired_play || matches!(self.snapshot.state, State::Playing);
        self.reopen_stream(device_name, preferred_frames, was_playing)
    }

    fn reopen_stream(
        &mut self,
        device_name: Option<String>,
        preferred_frames: Option<u32>,
        play: bool,
    ) -> Result<(), PlaybackError> {
        let track = self.snapshot.track.clone();
        let position = self.current().seconds;
        let gain = self.snapshot.gain;
        let muted = self.snapshot.muted;
        let live_mix = self.shared.live_mix.lock().ok().map(|g| g.clone());
        let repeat_one = self.shared.repeat_one.load(Ordering::Relaxed);
        let scopes_wanted = self.shared.scopes_wanted.load(Ordering::Relaxed);
        let triggers_wanted = self.shared.triggers_wanted.load(Ordering::Relaxed);
        self.close()?;
        let output = match acquire_output(preferred_frames, device_name.as_deref()) {
            Ok(out) => out,
            Err(PlaybackError::Output(OutputError::DeviceNotFound(_))) if device_name.is_some() => {
                acquire_output(preferred_frames, None)?
            }
            Err(err) => return Err(err),
        };
        *self = Self::from_output(output, track.clone(), gain, muted);
        self.preferred_frames = preferred_frames;
        if let Some(mix) = live_mix {
            self.set_live_mix(mix);
        }
        self.set_repeat_one(repeat_one);
        self.set_scopes_wanted(scopes_wanted);
        self.set_triggers_wanted(triggers_wanted);
        if let Some(track) = track {
            self.replace(Replacement::Load(track), State::Loading, play)?;
            if position > 0.0 && position.is_finite() {
                self.recovery_seek = Some(position);
            }
        }
        Ok(())
    }

    pub fn close(&mut self) -> Result<(), PlaybackError> {
        let deadline = Instant::now() + Duration::from_secs(2);
        self.shared.quit.store(true, Ordering::SeqCst);
        let _ = self.commands.try_send(Command::Quit);
        self.shared.notify_command();
        if let Some(worker) = self.worker.as_ref() {
            while !worker.is_finished() {
                if Instant::now() >= deadline {
                    return Err(PlaybackError::ShutdownTimeout);
                }
                thread::sleep(Duration::from_millis(2));
            }
        }
        if let Some(worker) = self.worker.take() {
            worker.join().map_err(|_| PlaybackError::Worker)?;
        }
        if self.shutdown.is_none()
            && let Some(stream) = self.stream.take()
        {
            let (tx, rx) = mpsc::sync_channel(1);
            spawn_stream_stop(stream, None, Some(tx));
            self.shutdown = Some(rx);
        }
        if let Some(rx) = &self.shutdown {
            rx.recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .map_err(|_| PlaybackError::ShutdownTimeout)?;
            self.shutdown = None;
        }
        if self.leased {
            OUTPUT_LEASE.store(false, Ordering::SeqCst);
            self.leased = false;
        }
        Ok(())
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        if self.close().is_err()
            && let Some(stream) = self.stream.take()
        {
            let worker = self.worker.take();
            spawn_stream_stop(stream, worker, None);
        }
    }
}
