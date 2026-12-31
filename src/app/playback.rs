use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use super::{App, Overlay, Visual};
use crate::{
    audio::{Controller, PlaybackError, State, Track},
    library::import::{is_chip_extension, is_midi_extension},
    queue::PlaybackAction,
};

impl App {
    pub fn start_dsp(&mut self) {
        self.dsp = None;
        if let Some(controller) = &mut self.controller {
            let rate = controller.sample_rate();
            let generation = controller.generation().0;
            if let Some(tap) = controller.take_tap_receiver() {
                self.dsp = crate::analysis::worker::DspWorker::spawn(tap, rate, generation);
            }
        }
    }

    pub fn refresh_output_devices(&mut self) {
        if let Ok(devices) = crate::audio::output::list_output_devices() {
            let mut names = Vec::with_capacity(devices.len());
            for dev in devices {
                let name = dev.name.trim();
                if !name.is_empty() && !names.iter().any(|existing: &String| existing == name) {
                    names.push(name.to_owned());
                }
            }
            self.available_devices = names;
        }
        self.refresh_midi_ports();
    }

    pub fn refresh_midi_ports(&mut self) {
        self.midi_out_ports = crate::audio::midi::hardware::list_midi_output_ports();
        self.midi_in_ports = crate::audio::midi::hardware::list_midi_input_ports();
    }

    pub fn reconnect_midi_input(&mut self) {
        let Some(port) = self.midi_in_port.as_deref() else {
            self.midi_in = crate::audio::midi::hardware::MidiInputBridge::disabled();
            return;
        };
        match crate::audio::midi::hardware::MidiInputBridge::open(Some(port)) {
            Ok(bridge) => {
                self.midi_in = bridge;
            }
            Err(err) => {
                self.midi_in = crate::audio::midi::hardware::MidiInputBridge::disabled();
                self.message = format!("MIDI In '{port}' unavailable: {err}");
            }
        }
    }

    pub fn open_audio(&mut self) {
        self.dsp = None;
        let requested = self.output_device.clone();
        let res = match Controller::open_with_device(self.buffer_frames, requested.clone()) {
            Ok(controller) => Ok((controller, false)),
            Err(PlaybackError::Output(crate::audio::output::OutputError::DeviceNotFound(_)))
                if requested.is_some() =>
            {
                Controller::open_with_device(self.buffer_frames, None).map(|c| (c, true))
            }
            Err(err) => Err(err),
        };
        match res {
            Ok((controller, fell_back)) => {
                let snap = controller.current();
                log::info!("Audio output opened ({} Hz)", snap.sample_rate);
                self.generation = Some(snap.generation);
                self.controller = Some(controller);
                self.start_dsp();
                if matches!(self.overlay, Overlay::OutputRecovery) {
                    self.overlay = Overlay::None;
                }
                if fell_back {
                    if let Some(name) = requested {
                        self.output_device = None;
                        self.message =
                            format!("! Device '{name}' unavailable; using System Default");
                    }
                } else {
                    self.message.clear();
                }
            }
            Err(error) => {
                log::error!("Failed to open audio output: {error}");
                if matches!(error, PlaybackError::Output(_) | PlaybackError::Busy) {
                    self.overlay = Overlay::OutputRecovery;
                }
                self.message = format!("! ERROR R retry: {error}");
                self.controller = None;
            }
        }
    }

    pub fn switch_output_device(&mut self, device: Option<String>) {
        let requested = device.and_then(|d| {
            let t = d.trim();
            (!t.is_empty()).then(|| t.to_owned())
        });
        self.output_device = requested.clone();
        self.dsp = None;
        let Some(controller) = &mut self.controller else {
            self.open_audio();
            self.refresh_output_devices();
            return;
        };
        match controller.switch_device(requested.clone(), self.buffer_frames) {
            Ok(()) => {
                let actual = controller.device_name().map(str::to_owned);
                let generation = controller.current().generation;
                self.start_dsp();
                self.new_generation(generation);
                if matches!(self.overlay, Overlay::OutputRecovery) {
                    self.overlay = Overlay::None;
                }
                if requested.is_some() && actual.is_none() {
                    let missing = requested.unwrap_or_default();
                    self.output_device = None;
                    self.message =
                        format!("! Device '{missing}' unavailable; using System Default");
                } else {
                    self.message = match &actual {
                        Some(name) => format!("Output device: {name}"),
                        None => "Output device: System Default".to_owned(),
                    };
                }
            }
            Err(error) => {
                log::error!("Failed to switch audio output device: {error}");
                if matches!(error, PlaybackError::Output(_) | PlaybackError::Busy) {
                    self.overlay = Overlay::OutputRecovery;
                }
                self.message = format!("! ERROR R retry: {error}");
                self.controller = None;
            }
        }
        self.refresh_output_devices();
    }

    pub fn append_file(&mut self, path: PathBuf, play: bool) -> bool {
        if !self.allow_queue_duplicates
            && let Some(existing_id) = self
                .queue
                .entries()
                .iter()
                .find(|entry| entry.path == path)
                .map(|entry| entry.id)
        {
            self.queue.select(existing_id);
            self.play_entry(existing_id);
            return true;
        }
        let lib_match = self.library.entries().iter().find(|e| e.path == path);
        let title = lib_match
            .map(|e| e.title.trim())
            .filter(|t| !t.is_empty())
            .map(ToOwned::to_owned)
            .unwrap_or_else(|| {
                path.file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            });
        let duration = lib_match.and_then(|e| e.duration);
        match self.queue.append(path, title, duration) {
            Ok(id) => {
                if !self.message.starts_with('!') {
                    self.message = "Added to queue".to_owned();
                }
                self.add_highlight =
                    if self.visual_state.reduced_motion || self.message.starts_with('!') {
                        None
                    } else {
                        self.ui_fx.notify_enqueue();
                        Some((id, Instant::now() + Duration::from_millis(150)))
                    };
                if play {
                    self.play_entry(id);
                }
                true
            }
            Err(error) => {
                log::warn!("Failed to append track to queue: {error}");
                self.message = format!("! ERROR {error}");
                false
            }
        }
    }

    pub fn execute(&mut self, action: PlaybackAction, manual: bool) {
        match action {
            PlaybackAction::None => {}
            PlaybackAction::Stop => {
                if let Some(controller) = &mut self.controller {
                    match controller.stop() {
                        Ok(generation) => self.generation = Some(generation),
                        Err(error) => self.message = format!("! ERROR {error}"),
                    }
                }
                self.pending_entry = None;
                self.waiting_bank = false;
                self.bank_validation = None;
                self.analyzer = None;
                self.visual_state.reset();
            }
            PlaybackAction::Play(id) => {
                let Some(entry) = self.queue.entries().iter().find(|entry| entry.id == id) else {
                    return;
                };
                let path = entry.path.clone();
                if path.as_os_str().is_empty() {
                    self.report_error(super::ErrorDialog::new(
                        "Playback error",
                        "media path belongs to another platform",
                    ));
                    return;
                }
                if self.track_override_active && self.track_override_path.as_ref() != Some(&path) {
                    self.restore_global_baseline();
                }
                let chip = is_chip_extension(&path);
                let midi = is_midi_extension(&path);
                let bank = self.pending_bank.as_ref().or(self.bank.as_ref()).cloned();
                let needs_bank = midi
                    && bank.is_none()
                    && crate::audio::registry::resolve_midi_engine(self.midi_engine, false)
                        .is_ok_and(|id| id == crate::audio::MidiBackendId::SoundFont);
                if needs_bank {
                    self.pending_entry = Some(id);
                    self.waiting_bank = true;
                    self.open_bank();
                    return;
                }
                let keep_subsong =
                    !manual && self.queue.current() == Some(id) && self.subsong_index > 0;
                if !keep_subsong {
                    self.subsong_index = 0;
                }
                let subsong_to_restore = self.subsong_index;
                let track = if chip {
                    Track::Chip {
                        path,
                        duration_override_ms: None,
                        sid_silence_timeout_secs: self.sid_silence_timeout_secs,
                    }
                } else if midi {
                    Track::Midi {
                        path,
                        engine: self.midi_engine,
                        bank,
                        opl_bank: self.opl_bank,
                        custom_opl_bank: self.custom_opl_bank.clone(),
                        midi_out_port: self.midi_out_port.clone(),
                    }
                } else {
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .map(|s| s.to_ascii_lowercase())
                        .unwrap_or_default();
                    let mut engine = self.tracker_engine;
                    let mut dsp = self.tracker_dsp.clone();
                    if let Some(profile) = self.format_profiles.get(&ext) {
                        if let Some(pe) = profile.engine {
                            engine = pe;
                        }
                        profile.apply_to(&mut dsp);
                    }
                    self.live_mix.dsp = dsp;
                    self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
                    self.sync_live_mix();
                    Track::Tracker { path, engine }
                };
                self.manual_load = manual;
                self.pending_entry = Some(id);
                self.sync_repeat_one();
                if let Some(gain) = self.sleep_timer.take_saved_gain()
                    && let Some(controller) = &mut self.controller
                {
                    controller.set_gain(gain);
                }
                let Some(controller) = &mut self.controller else {
                    log::warn!("Playback requested with no audio output device");
                    self.message = "! ERROR R retry: no output device".to_owned();
                    return;
                };
                let track_desc = match &track {
                    Track::Tracker { path, engine } => {
                        format!("tracker '{}' ({})", path.display(), engine.label())
                    }
                    Track::Midi { path, engine, .. } => {
                        format!("MIDI '{}' ({})", path.display(), engine.label())
                    }
                    Track::Chip { path, .. } => format!("chiptune '{}'", path.display()),
                };
                let loading_name = track
                    .path()
                    .file_name()
                    .unwrap_or(track.path().as_os_str())
                    .to_string_lossy()
                    .into_owned();
                log::info!("Loading {track_desc}");
                let load_res = if subsong_to_restore > 0 {
                    controller
                        .load(track)
                        .and_then(|_| controller.subsong(subsong_to_restore))
                } else {
                    controller.load(track)
                };
                match load_res {
                    Ok(generation) => {
                        self.new_generation(generation);
                        self.message = format!("Loading {loading_name}...");
                    }
                    Err(error) => {
                        log::error!("Failed to load {track_desc}: {error}");
                        self.report_error(
                            super::ErrorDialog::new("Playback error", error.to_string())
                                .with_context("Track", loading_name),
                        );
                    }
                }
            }
        }
    }

    pub fn play_entry(&mut self, id: crate::EntryId) {
        let midi = self
            .queue
            .entries()
            .iter()
            .find(|entry| entry.id == id)
            .is_some_and(|entry| is_midi_extension(&entry.path));
        if midi
            && !matches!(
                self.midi_engine,
                crate::audio::MidiEngineChoice::YmfMidi | crate::audio::MidiEngineChoice::Hardware
            )
            && self.storage.restore_bank_pending
            && self.bank_validation.is_some()
        {
            self.pending_entry = Some(id);
            self.waiting_bank = true;
            self.message = "Validating restored SoundFont before playback...".to_owned();
            return;
        }
        let needs_bank = midi
            && self.bank.is_none()
            && self.pending_bank.is_none()
            && crate::audio::registry::resolve_midi_engine(self.midi_engine, false)
                .is_ok_and(|id| id == crate::audio::MidiBackendId::SoundFont);
        if needs_bank {
            self.pending_entry = Some(id);
            self.waiting_bank = true;
            self.open_bank();
        } else {
            let action = self.queue.play(id);
            self.execute(action, true);
        }
    }

    pub fn play_pause(&mut self) {
        let saved_gain = self.sleep_timer.take_saved_gain();
        if let Some(controller) = &mut self.controller {
            match controller.current().state {
                State::Playing => controller.pause(),
                State::Paused => {
                    if let Some(gain) = saved_gain {
                        controller.set_gain(gain);
                    }
                    controller.resume();
                }
                State::Stopped => {
                    if let Some(gain) = saved_gain {
                        controller.set_gain(gain);
                    }
                    if let Some(id) = self.queue.current().or(self.queue.selected()) {
                        self.play_entry(id);
                    }
                }
                State::Loading | State::Seeking | State::Error(_) => {
                    self.message = "Wait for load/seek or R retry output".to_owned();
                }
            }
        } else {
            self.message = "! ERROR R retry: no output device".to_owned();
        }
    }

    pub fn pause(&mut self) {
        if let Some(controller) = &mut self.controller
            && matches!(controller.current().state, State::Playing)
        {
            controller.pause();
        }
    }

    pub fn resume(&mut self) {
        let saved_gain = self.sleep_timer.take_saved_gain();
        if let Some(controller) = &mut self.controller {
            match controller.current().state {
                State::Paused => {
                    if let Some(gain) = saved_gain {
                        controller.set_gain(gain);
                    }
                    controller.resume();
                }
                State::Stopped => {
                    if let Some(gain) = saved_gain {
                        controller.set_gain(gain);
                    }
                    if let Some(id) = self.queue.current().or(self.queue.selected()) {
                        self.play_entry(id);
                    }
                }
                State::Playing | State::Loading | State::Seeking | State::Error(_) => {}
            }
        }
    }

    pub fn stop(&mut self) {
        if let Some(gain) = self.sleep_timer.take_saved_gain()
            && let Some(controller) = &mut self.controller
        {
            controller.set_gain(gain);
        }
        let action = self.queue.stop();
        self.execute(action, true);
    }

    pub fn next_track(&mut self) {
        let action = self.queue.manual_next();
        self.execute(action, true);
    }

    pub fn previous_track(&mut self) {
        let elapsed = self.controller.as_ref().map_or(Duration::ZERO, |c| {
            crate::secs_to_duration(c.current().seconds.max(0.0))
        });
        let action = self.queue.previous(elapsed);
        self.execute(action, true);
    }

    pub fn seek_to(&mut self, seconds: f64) -> bool {
        let Some(controller) = &mut self.controller else {
            self.message = "! ERROR R retry: no output device".to_owned();
            return false;
        };
        let mut target = seconds.max(0.0);
        if let Some(dur) = controller.current().duration {
            target = target.min(dur.max(0.0));
        }
        match controller.seek(target) {
            Ok(generation) => {
                self.new_generation(generation);
                if let Some(bridge) = &mut self.mpris {
                    bridge.notify_seeked((target * 1_000_000.0).round() as i64);
                }
                true
            }
            Err(error) => {
                self.message = format!("! ERROR {error}");
                false
            }
        }
    }

    pub fn seek_by(&mut self, delta: f64) {
        if let Some(seconds) = self.controller.as_ref().map(|c| c.current().seconds) {
            self.seek_to(seconds + delta);
        }
    }

    pub fn set_loop_a(&mut self) {
        let Some(snap) = self.controller.as_ref().map(|c| c.current()) else {
            return;
        };
        if snap.track.is_none() {
            return;
        }
        let sec = snap.seconds.max(0.0);
        self.ab_loop.0 = Some(sec);
        if self.ab_loop.1.is_some_and(|b| b <= sec + 0.1) {
            self.ab_loop.1 = None;
        }
        self.ab_loop_seek_gen = None;
        let mins = (sec as u64) / 60;
        let secs = (sec as u64) % 60;
        self.message = format!("Loop A set at {mins:02}:{secs:02}");
    }

    pub fn set_loop_b(&mut self) {
        let Some(snap) = self.controller.as_ref().map(|c| c.current()) else {
            return;
        };
        if snap.track.is_none() {
            return;
        }
        let sec = snap.seconds.max(0.0);
        let a = self.ab_loop.0.get_or_insert(0.0);
        if sec <= *a + 0.1 {
            self.message = "! Loop B must be after Loop A".to_owned();
            return;
        }
        self.ab_loop.1 = Some(sec);
        self.ab_loop_seek_gen = None;
        self.sync_loop_live_mix();
        let mins = (sec as u64) / 60;
        let secs = (sec as u64) % 60;
        self.message = format!("Loop B set at {mins:02}:{secs:02}");
    }

    pub fn clear_ab_loop(&mut self) {
        if self.ab_loop != (None, None) || self.order_loop.is_some() {
            self.ab_loop = (None, None);
            self.order_loop = None;
            self.ab_loop_seek_gen = None;
            self.sync_loop_live_mix();
            self.message = "Loop markers cleared".to_owned();
        }
    }

    pub fn toggle_order_loop(&mut self) {
        if self.order_loop.is_some() {
            self.order_loop = None;
            self.ab_loop_seek_gen = None;
            self.sync_loop_live_mix();
            self.message = "Pattern loop off".to_owned();
            return;
        }
        let Some(snap) = self.controller.as_ref().map(|c| c.current()) else {
            return;
        };
        if !matches!(snap.track, Some(Track::Tracker { .. })) {
            self.message = "Pattern loop is for tracker modules (use { } for A-B loop)".to_owned();
            return;
        }
        let Some(pos) = snap.tracker_position else {
            return;
        };
        if let Ok(order) = usize::try_from(pos.order) {
            self.order_loop = Some((order, snap.seconds.max(0.0)));
            self.ab_loop_seek_gen = None;
            self.message = format!("Pattern loop on (Order {order:02})");
        }
    }

    pub fn adjust_volume(&mut self, delta: f32) {
        if self.sleep_timer.is_fading() {
            self.sleep_timer.cancel_fade();
            self.message = "Timer fade canceled".to_owned();
        } else {
            let _ = self.sleep_timer.take_saved_gain();
        }
        if let Some(controller) = &mut self.controller {
            controller.set_gain(controller.current().gain + delta);
        }
    }

    pub fn set_volume(&mut self, gain: f32) {
        if self.sleep_timer.is_fading() {
            self.sleep_timer.cancel_fade();
            self.message = "Timer fade canceled".to_owned();
        } else {
            let _ = self.sleep_timer.take_saved_gain();
        }
        if let Some(controller) = &mut self.controller {
            let clamped = gain.clamp(0.0, 1.0);
            controller.set_gain(clamped);
            if clamped > 0.0 && controller.current().muted {
                controller.set_muted(false);
            }
        }
    }

    pub fn toggle_mute(&mut self) {
        if self.sleep_timer.is_fading() {
            self.sleep_timer.cancel_fade();
            self.message = "Timer fade canceled".to_owned();
        } else {
            let _ = self.sleep_timer.take_saved_gain();
        }
        if let Some(controller) = &mut self.controller {
            controller.set_muted(!controller.current().muted);
        }
    }

    pub fn retry_audio(&mut self) {
        self.dsp = None;
        if let Some(controller) = &mut self.controller {
            match controller.retry_with_buffer(self.buffer_frames) {
                Ok(()) => {
                    let generation = controller.current().generation;
                    self.start_dsp();
                    self.new_generation(generation);
                    self.overlay = Overlay::None;
                    self.message = "Output restored paused; Space to play".to_owned();
                }
                Err(error) => self.message = format!("! ERROR R retry: {error}"),
            }
        } else {
            self.open_audio();
        }
    }

    pub(super) fn clear_restore_bank(&mut self, clear_soundfont: bool) {
        if self.storage.restore_bank_pending {
            self.storage.restore_bank_pending = false;
            if clear_soundfont {
                self.storage.settings.soundfont = None;
            }
        }
    }

    pub fn midi_panic(&mut self) {
        if let Some(controller) = &self.controller {
            controller.panic_midi();
            self.message = "MIDI Panic sent (CC#120/123)".to_owned();
        }
    }

    pub fn select_bank(&mut self, bank: PathBuf) {
        let Some(controller) = &self.controller else {
            self.message = "! ERROR R retry: no output device to validate SF2".to_owned();
            if let Overlay::Bank(dialog) = &mut self.overlay {
                dialog.phase = super::soundfont::Phase::Error(self.message.clone());
            }
            return;
        };
        self.bank_request_id = self.bank_request_id.wrapping_add(1);
        let id = self.bank_request_id;
        if controller.validate_bank(id, bank.clone()) {
            self.bank_validation = Some((id, bank.clone()));
            if let Overlay::Bank(dialog) = &mut self.overlay {
                dialog.phase = super::soundfont::Phase::Validating(id, bank);
            }
            self.message = "Validating SoundFont...".to_owned();
        } else {
            self.bank_validation = None;
            self.message = "! ERROR SoundFont check busy; press b to retry".to_owned();
            if let Overlay::Bank(dialog) = &mut self.overlay {
                dialog.phase = super::soundfont::Phase::Error(self.message.clone());
            }
        }
    }

    pub fn bank_validated(
        &mut self,
        id: u64,
        bank: PathBuf,
        result: Result<modtrak_audio_core::midi::SoundFontInfo, crate::audio::midi::MidiError>,
    ) {
        if !matches!(&self.bank_validation, Some((eid, ebank)) if *eid == id && ebank == &bank) {
            return;
        }
        self.bank_validation = None;
        self.clear_restore_bank(result.is_err());
        match result {
            Ok(info) => {
                self.soundfont_info = Some(info);
                if matches!(&self.overlay, Overlay::Bank(dialog) if matches!(&dialog.phase, super::soundfont::Phase::Validating(request, candidate) if *request == id && candidate == &bank))
                {
                    self.overlay = Overlay::None;
                    if let Some(browser) = &mut self.browser {
                        browser.close_picker();
                    }
                }
                self.apply_validated_bank(bank);
            }
            Err(error) => {
                self.message = format!("! ERROR SoundFont: {error}");
                if let Overlay::Bank(dialog) = &mut self.overlay {
                    dialog.phase = super::soundfont::Phase::Error(self.message.clone());
                } else if !matches!(
                    self.midi_engine,
                    crate::audio::MidiEngineChoice::YmfMidi
                        | crate::audio::MidiEngineChoice::Hardware
                ) && (self.storage.ready || self.bank.is_none())
                {
                    self.open_bank();
                    if let Overlay::Bank(dialog) = &mut self.overlay {
                        dialog.phase = super::soundfont::Phase::Error(self.message.clone());
                    }
                }
            }
        }
    }

    fn apply_validated_bank(&mut self, bank: PathBuf) {
        self.pending_bank = Some(bank.clone());
        if self.waiting_bank {
            self.waiting_bank = false;
            if let Some(id) = self.pending_entry {
                self.play_entry(id);
            }
            return;
        }
        if matches!(
            self.midi_engine,
            crate::audio::MidiEngineChoice::YmfMidi | crate::audio::MidiEngineChoice::Hardware
        ) {
            self.bank = Some(bank);
            self.commit_state();
            self.message = format!(
                "SoundFont saved (unused while MIDI Engine is {})",
                self.midi_engine.label()
            );
            return;
        }
        if let Some(controller) = &mut self.controller {
            let snapshot = controller.current();
            if let Some(Track::Midi { path, .. }) = snapshot.track
                && matches!(
                    snapshot.state,
                    State::Playing
                        | State::Paused
                        | State::Loading
                        | State::Seeking
                        | State::Error(_)
                )
                && controller.stats().is_none_or(|stats| stats.fault.is_none())
            {
                let play = matches!(snapshot.state, State::Playing);
                let pos = snapshot.seconds;
                self.manual_load = true;
                match controller.hot_swap_engine(
                    Track::Midi {
                        path,
                        engine: self.midi_engine,
                        bank: Some(bank.clone()),
                        opl_bank: self.opl_bank,
                        custom_opl_bank: self.custom_opl_bank.clone(),
                        midi_out_port: self.midi_out_port.clone(),
                    },
                    None,
                    pos,
                    play,
                ) {
                    Ok(generation) => {
                        self.bank = Some(bank);
                        self.pending_bank = None;
                        self.new_generation(generation);
                        self.commit_state();
                        self.message = "SoundFont swapped cleanly".to_owned();
                    }
                    Err(error) => {
                        self.pending_bank = None;
                        let track = self.pending_track_name();
                        self.report_error(
                            super::ErrorDialog::new("Playback error", error.to_string())
                                .with_optional_context("Track", track)
                                .with_hint("Press b to choose another SoundFont."),
                        );
                    }
                }
                return;
            }
        }
        self.bank = Some(bank);
        self.pending_bank = None;
        self.message = "SoundFont validated and selected".to_owned();
    }

    pub fn reload_current_for_engine_change(&mut self, for_tracker: bool) -> bool {
        if for_tracker {
            if let Err(err) = crate::audio::registry::resolve_tracker_engine(self.tracker_engine) {
                let track = self.pending_track_name();
                self.report_error(
                    super::ErrorDialog::new("Engine error", err.to_string())
                        .with_optional_context("Track", track),
                );
                return true;
            }
        } else {
            let has_bank = self.bank.is_some() || self.pending_bank.is_some();
            if let Err(err) =
                crate::audio::registry::resolve_midi_engine(self.midi_engine, has_bank)
            {
                let track = self.pending_track_name();
                self.report_error(
                    super::ErrorDialog::new("Engine error", err.to_string())
                        .with_optional_context("Track", track),
                );
                return true;
            }
            if self.midi_engine == crate::audio::MidiEngineChoice::SoundFont && !has_bank {
                self.message =
                    "! SoundFont requires a SoundFont (.sf2/.sf3); press b to select one"
                        .to_owned();
                return true;
            }
        }
        let Some(controller) = &mut self.controller else {
            return false;
        };
        let snapshot = controller.current();
        if !matches!(
            snapshot.state,
            State::Playing | State::Paused | State::Loading | State::Seeking | State::Error(_)
        ) || controller.stats().is_some_and(|s| s.fault.is_some())
        {
            return false;
        }
        let next_track = match (&snapshot.track, for_tracker) {
            (Some(Track::Tracker { path, .. }), true) => Track::Tracker {
                path: path.clone(),
                engine: self.tracker_engine,
            },
            (Some(Track::Midi { path, .. }), false) => Track::Midi {
                path: path.clone(),
                engine: self.midi_engine,
                bank: self.pending_bank.as_ref().or(self.bank.as_ref()).cloned(),
                opl_bank: self.opl_bank,
                custom_opl_bank: self.custom_opl_bank.clone(),
                midi_out_port: self.midi_out_port.clone(),
            },
            _ => return false,
        };
        let play = matches!(snapshot.state, State::Playing);
        let pos = snapshot.seconds;
        let target_order_row = if for_tracker {
            snapshot.tracker_position.and_then(|tp| {
                (tp.order >= 0 && tp.row >= 0).then_some((tp.order as usize, tp.row as usize))
            })
        } else {
            None
        };
        self.manual_load = true;
        match controller.hot_swap_engine(next_track, target_order_row, pos, play) {
            Ok(generation) => {
                self.generation = Some(generation);
                if let Some(dsp) = &self.dsp {
                    dsp.set_generation(generation.0);
                }
                self.analyzer = None;
                self.visual_state.reset();
                false
            }
            Err(error) => {
                let track = self.pending_track_name();
                self.report_error(
                    super::ErrorDialog::new("Engine error", error.to_string())
                        .with_optional_context("Track", track),
                );
                true
            }
        }
    }

    pub(super) fn pending_track_name(&self) -> Option<String> {
        let from_queue = self.pending_entry.and_then(|id| {
            self.queue
                .entries()
                .iter()
                .find(|entry| entry.id == id)
                .map(|entry| {
                    entry
                        .path
                        .file_name()
                        .unwrap_or(entry.path.as_os_str())
                        .to_string_lossy()
                        .into_owned()
                })
        });
        from_queue.or_else(|| {
            self.controller.as_ref().and_then(|c| {
                c.current().track.as_ref().map(|t| {
                    t.path()
                        .file_name()
                        .unwrap_or(t.path().as_os_str())
                        .to_string_lossy()
                        .into_owned()
                })
            })
        })
    }

    pub fn cycle_tracker_engine_hot(&mut self) {
        let engines = crate::audio::registry::available_tracker_engines();
        if engines.is_empty() {
            return;
        }
        let idx = engines
            .iter()
            .position(|&e| e == self.tracker_engine)
            .unwrap_or(0);
        self.tracker_engine = engines[(idx + 1) % engines.len()];
        if self.engine_ab.enabled {
            if self.engine_ab.active_b {
                self.engine_ab.slot_b = self.tracker_engine;
            } else {
                self.engine_ab.slot_a = self.tracker_engine;
            }
        }
        let err = self.reload_current_for_engine_change(true);
        if !err {
            self.message = format!("Tracker engine: {}", self.tracker_engine.label());
        }
        self.commit_state();
    }

    pub fn toggle_engine_ab(&mut self) {
        // When a MIDI track is active, A/B cycles SoundFont Bank A -> SoundFont Bank B (if set) -> OPL3.
        if let Some(controller) = &mut self.controller
            && let Some(Track::Midi { path, .. }) = controller.current().track.clone()
        {
            let snapshot = controller.current();
            let play = matches!(snapshot.state, State::Playing);
            let pos = snapshot.seconds;
            let (next_engine, next_bank, label) = match self.midi_engine {
                crate::audio::MidiEngineChoice::YmfMidi => {
                    if let Some(bank) = self.bank.clone() {
                        (
                            crate::audio::MidiEngineChoice::SoundFont,
                            Some(bank),
                            "SoundFont [A]".to_owned(),
                        )
                    } else {
                        self.message = "MIDI A/B: select a SoundFont (b) to compare against OPL3".to_owned();
                        return;
                    }
                }
                _ => {
                    let cur_bank = match &snapshot.track {
                        Some(Track::Midi { bank, .. }) => bank.clone(),
                        _ => None,
                    };
                    if let Some(alt_bank) = self.extra_banks.first().cloned()
                        && cur_bank.as_ref() != Some(&alt_bank)
                    {
                        (
                            crate::audio::MidiEngineChoice::SoundFont,
                            Some(alt_bank),
                            "SoundFont [B]".to_owned(),
                        )
                    } else {
                        (
                            crate::audio::MidiEngineChoice::YmfMidi,
                            self.bank.clone(),
                            "OPL3 FM [OPL]".to_owned(),
                        )
                    }
                }
            };
            self.midi_engine = next_engine;
            let next_track = Track::Midi {
                path,
                engine: next_engine,
                bank: next_bank,
                opl_bank: self.opl_bank,
                custom_opl_bank: self.custom_opl_bank.clone(),
                midi_out_port: self.midi_out_port.clone(),
            };
            self.manual_load = true;
            match controller.hot_swap_engine(next_track, None, pos, play) {
                Ok(generation) => {
                    self.generation = Some(generation);
                    if let Some(dsp) = &self.dsp {
                        dsp.set_generation(generation.0);
                    }
                    self.message = format!("MIDI Synth A/B: {label}");
                }
                Err(err) => self.message = format!("! ERROR MIDI A/B: {err}"),
            }
            return;
        }
        let engines = crate::audio::registry::available_tracker_engines();
        if engines.len() < 2 {
            self.message = "A/B comparison requires at least 2 tracker engines".to_owned();
            return;
        }
        if !self.engine_ab.enabled {
            let slot_a = if engines.contains(&self.tracker_engine) {
                self.tracker_engine
            } else {
                engines[0]
            };
            let slot_b =
                if engines.contains(&self.engine_ab.slot_b) && self.engine_ab.slot_b != slot_a {
                    self.engine_ab.slot_b
                } else {
                    engines
                        .iter()
                        .copied()
                        .find(|&e| e != slot_a)
                        .unwrap_or(engines[0])
                };
            self.engine_ab = super::EngineAbState {
                enabled: true,
                slot_a,
                slot_b,
                active_b: true,
            };
            self.tracker_engine = slot_b;
        } else {
            self.engine_ab.active_b = !self.engine_ab.active_b;
            self.tracker_engine = if self.engine_ab.active_b {
                self.engine_ab.slot_b
            } else {
                self.engine_ab.slot_a
            };
        }
        let err = self.reload_current_for_engine_change(true);
        if !err {
            let tag = if self.engine_ab.active_b { "B" } else { "A" };
            self.message = format!("Engine A/B [{tag}]: {}", self.tracker_engine.label());
        }
    }

    /// Sends a live MIDI Program Change on `channel` (0..16) to re-voice it on the fly.
    pub fn revoice_midi_channel(&mut self, channel: u8, delta: i8) {
        let ch = usize::from(channel.min(15));
        let next = (i16::from(self.midi_channel_programs[ch]) + i16::from(delta)).rem_euclid(128)
            as u8;
        self.midi_channel_programs[ch] = next;
        if let Some(controller) = &self.controller {
            controller.send_live_midi(
                modtrak_audio_core::midi::MidiMessageData {
                    channel: ch as u8,
                    command: 0xC0,
                    data1: next,
                    data2: 0,
                },
                0,
            );
        }
        self.message = format!("MIDI Ch {} Program -> {:03}", ch + 1, next + 1);
    }

    pub fn cycle_engine_ab_slot_b(&mut self) {
        let engines = crate::audio::registry::available_tracker_engines();
        if engines.len() < 2 {
            self.message = "A/B comparison requires at least 2 tracker engines".to_owned();
            return;
        }
        if !self.engine_ab.enabled {
            self.engine_ab.slot_a = if engines.contains(&self.tracker_engine) {
                self.tracker_engine
            } else {
                engines[0]
            };
            self.engine_ab.enabled = true;
            self.engine_ab.active_b = false;
        }
        let cur_idx = engines
            .iter()
            .position(|&e| e == self.engine_ab.slot_b)
            .unwrap_or(0);
        let mut next = self.engine_ab.slot_b;
        for step in 1..=engines.len() {
            let cand = engines[(cur_idx + step) % engines.len()];
            if cand != self.engine_ab.slot_a {
                next = cand;
                break;
            }
        }
        self.engine_ab.slot_b = next;
        if self.engine_ab.active_b {
            self.tracker_engine = next;
            let err = self.reload_current_for_engine_change(true);
            if !err {
                self.message = format!("Engine A/B [B]: {}", next.label());
            }
        } else {
            self.message = format!("Engine A/B Slot B: {}", next.label());
        }
    }

    pub fn toggle_pin_preferred_engine(&mut self) {
        let Some(path) = self.active_marker_path() else {
            self.message = "No active track to pin engine".to_owned();
            return;
        };
        self.request_track_markers_for(Some(path.clone()));
        let active_slug = self.tracker_engine.slug();
        let next = if self.track_preferred_engine.as_deref() == Some(active_slug) {
            None
        } else {
            Some(active_slug.to_owned())
        };
        self.track_preferred_engine = next.clone();
        self.preferred_engine_applied_path = Some(path.clone());
        if let Some(browser) = &self.browser {
            browser.set_track_preferred_engine(path, next.clone());
        }
        self.message = match next {
            Some(_) => format!("Pinned {} for track", self.tracker_engine.label()),
            None => "Cleared pinned track engine".to_owned(),
        };
    }

    pub fn engine_ab_badge(&self) -> Option<String> {
        let pin = self.track_preferred_engine.is_some();
        let ovr = self.track_override_active;
        let base = if self.engine_ab.enabled {
            let a = self.engine_ab.slot_a.slug();
            let b = self.engine_ab.slot_b.slug();
            let ab = if self.engine_ab.active_b {
                format!("{a}/*{b}")
            } else {
                format!("*{a}/{b}")
            };
            Some(if pin {
                format!("[A/B: {ab} pin]")
            } else {
                format!("[A/B: {ab}]")
            })
        } else if pin {
            self.track_preferred_engine
                .as_deref()
                .and_then(crate::audio::TrackerEngineChoice::from_slug)
                .map(|eng| format!("[pin: {}]", eng.slug()))
        } else {
            None
        };
        match (base, ovr) {
            (Some(b), true) => Some(format!("{b} [OVR]")),
            (Some(b), false) => Some(b),
            (None, true) => Some("[OVR]".to_owned()),
            (None, false) => None,
        }
    }

    pub fn capture_synth_dsp_baseline(&self) -> crate::app::GlobalSynthDspBaseline {
        crate::app::GlobalSynthDspBaseline {
            tracker_engine: self.tracker_engine,
            tracker_dsp: self.tracker_dsp.clone(),
            midi_engine: self.midi_engine,
            bank: self.bank.clone(),
            opl_bank: self.opl_bank,
            midi_loop_policy: self.midi_loop_policy,
            master_dsp: self.master_dsp.clone(),
        }
    }

    pub fn snapshot_global_baseline(&mut self) {
        if !self.track_override_active {
            self.global_baseline = self.capture_synth_dsp_baseline();
        }
    }

    fn sync_dsp_after_override_change(&mut self, reload_needed: bool) {
        self.live_mix.dsp = self.tracker_dsp.clone();
        self.live_mix.master_dsp = self.master_dsp.clone();
        self.live_mix.midi_loop_policy = self.midi_loop_policy;
        self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
        self.sync_live_mix();
        if reload_needed {
            let _ = self.reload_current_for_engine_change(true);
        }
    }

    pub fn restore_global_baseline(&mut self) {
        let base = self.global_baseline.clone();
        let reload_needed = self.tracker_engine != base.tracker_engine
            || self.midi_engine != base.midi_engine
            || self.bank != base.bank
            || self.opl_bank != base.opl_bank;
        self.tracker_engine = base.tracker_engine;
        self.tracker_dsp = base.tracker_dsp;
        self.midi_engine = base.midi_engine;
        self.bank = base.bank;
        self.opl_bank = base.opl_bank;
        self.midi_loop_policy = base.midi_loop_policy;
        self.master_dsp = base.master_dsp;
        self.track_override_active = false;
        self.track_override_path = None;
        self.track_saved_overrides = None;
        self.sync_dsp_after_override_change(reload_needed);
    }

    pub fn apply_track_overrides(
        &mut self,
        path: PathBuf,
        overrides: Option<crate::persistence::TrackOverrides>,
    ) {
        let Some(ovr) = overrides.filter(|o| !o.is_empty()) else {
            if self.track_override_active {
                self.restore_global_baseline();
            }
            return;
        };
        if !self.track_override_active {
            self.snapshot_global_baseline();
        }
        let base = self.global_baseline.clone();
        let target_tracker_engine = ovr.tracker_engine.unwrap_or(base.tracker_engine);
        let target_midi_engine = ovr.midi_engine.unwrap_or(base.midi_engine);
        let target_bank = ovr
            .soundfont
            .as_ref()
            .and_then(|p| p.on_host(None).ok().flatten())
            .or(base.bank);
        let target_opl = ovr.opl_bank.unwrap_or(base.opl_bank);
        let reload_needed = self.tracker_engine != target_tracker_engine
            || self.midi_engine != target_midi_engine
            || self.bank != target_bank
            || self.opl_bank != target_opl;

        self.tracker_engine = target_tracker_engine;
        self.tracker_dsp = ovr.tracker_dsp.clone().unwrap_or(base.tracker_dsp);
        self.midi_engine = target_midi_engine;
        self.bank = target_bank;
        self.opl_bank = target_opl;
        self.midi_loop_policy = ovr.midi_loop_policy.unwrap_or(base.midi_loop_policy);
        self.master_dsp = ovr.master_dsp.clone().unwrap_or(base.master_dsp);
        self.track_override_active = true;
        self.track_override_path = Some(path);
        self.track_saved_overrides = Some(ovr);
        self.sync_dsp_after_override_change(reload_needed);
    }

    pub fn build_diff_track_overrides(&self) -> crate::persistence::TrackOverrides {
        let base = &self.global_baseline;
        let mut ovr = crate::persistence::TrackOverrides::default();
        if self.tracker_engine != base.tracker_engine {
            ovr.tracker_engine = Some(self.tracker_engine);
        }
        if self.tracker_dsp != base.tracker_dsp {
            ovr.tracker_dsp = Some(self.tracker_dsp.clone());
        }
        if self.midi_engine != base.midi_engine {
            ovr.midi_engine = Some(self.midi_engine);
        }
        if self.bank != base.bank
            && let Some(bank) = &self.bank
        {
            ovr.soundfont = Some(crate::persistence::NativePath::from_path(bank));
        }
        if self.opl_bank != base.opl_bank {
            ovr.opl_bank = Some(self.opl_bank);
        }
        if self.midi_loop_policy != base.midi_loop_policy {
            ovr.midi_loop_policy = Some(self.midi_loop_policy);
        }
        if self.master_dsp != base.master_dsp {
            ovr.master_dsp = Some(self.master_dsp.clone());
        }
        if ovr.is_empty() {
            ovr.tracker_dsp = Some(self.tracker_dsp.clone());
            ovr.master_dsp = Some(self.master_dsp.clone());
        }
        ovr
    }

    pub fn save_current_track_override(&mut self) {
        let Some(path) = self.active_marker_path() else {
            self.message = "No active track to save override".to_owned();
            return;
        };
        let ovr = self.build_diff_track_overrides();
        match ovr.to_toml() {
            Ok(toml_str) => {
                if let Some(browser) = &self.browser {
                    browser.set_track_overrides(path.clone(), Some(toml_str));
                }
                self.track_override_active = true;
                self.track_override_path = Some(path.clone());
                self.track_saved_overrides = Some(ovr);
                self.overrides_applied_path = Some(path);
                self.message = "Saved per-track DSP/synth override [OVR]".to_owned();
            }
            Err(err) => {
                self.message = format!("! ERROR saving override: {err}");
            }
        }
    }

    pub fn clear_current_track_override(&mut self) {
        let mut reset_parts: Vec<&'static str> = Vec::new();
        let base = &self.global_baseline;
        if self.tracker_engine != base.tracker_engine {
            reset_parts.push("tracker engine");
        }
        if self.tracker_dsp != base.tracker_dsp {
            reset_parts.push("tracker DSP");
        }
        if self.midi_engine != base.midi_engine {
            reset_parts.push("MIDI engine");
        }
        if self.bank != base.bank {
            reset_parts.push("SoundFont");
        }
        if self.opl_bank != base.opl_bank {
            reset_parts.push("OPL bank");
        }
        if self.midi_loop_policy != base.midi_loop_policy {
            reset_parts.push("MIDI loop");
        }
        if self.master_dsp != base.master_dsp {
            reset_parts.push("master DSP");
        }
        let path = self
            .track_override_path
            .clone()
            .or_else(|| self.active_marker_path());
        if let Some(path) = path
            && let Some(browser) = &self.browser
        {
            browser.set_track_overrides(path, None);
        }
        let was_active = self.track_override_active || !reset_parts.is_empty();
        self.restore_global_baseline();
        self.message = if !was_active {
            "No active track override to clear".to_owned()
        } else if reset_parts.is_empty() {
            "Cleared track override".to_owned()
        } else {
            format!("Cleared track override (reset {})", reset_parts.join(", "))
        };
    }

    pub fn new_generation(&mut self, generation: crate::Generation) {
        self.generation = Some(generation);
        self.clear_restore_bank(true);
        self.bank_validation = None;
        if self.waiting_bank {
            self.waiting_bank = false;
            self.pending_entry = None;
        }
        if let Overlay::Bank(dialog) = &mut self.overlay
            && matches!(dialog.phase, super::soundfont::Phase::Validating(_, _))
        {
            dialog.phase = super::soundfont::Phase::Idle;
        }
        self.timeline.preview_path = None;
        self.analyzer = None;
        if let Some(dsp) = &self.dsp {
            dsp.set_generation(generation.0);
        }
        self.visual_state.reset();
        if self.timeline_visible() || matches!(self.overlay, Overlay::Info { .. }) {
            self.refresh_timeline();
        }
    }

    pub fn set_visual(&mut self, mode: Visual) {
        let mode = if mode == Visual::Vfd && !self.vfd_available() {
            Visual::Spectrum
        } else {
            mode
        };
        self.visual = mode;
        self.visual_state.set_mode(mode);
        self.visual_cycle_last = Some(std::time::Instant::now());
        self.frequency_mode();
    }

    /// Cycles the Visualizer's isolated channel; `None` (master mix) is one of the stops.
    pub fn cycle_visual_channel(&mut self, forward: bool) {
        let total = self
            .controller
            .as_ref()
            .and_then(|c| c.current().metadata.as_ref().map(|m| m.channels))
            .unwrap_or(0)
            .min(64);
        if total == 0 {
            self.message = "Channel source needs a tracker module".to_owned();
            return;
        }
        self.visual_channel = match (self.visual_channel, forward) {
            (None, true) => Some(0),
            (None, false) => Some(total - 1),
            (Some(ch), true) => (ch + 1 < total).then_some(ch + 1),
            (Some(ch), false) => ch.checked_sub(1),
        };
    }

    pub fn frequency_mode(&mut self) {
        if let Some(analyzer) = &mut self.analyzer {
            analyzer.set_frequency_enabled(!self.frozen);
        }
    }
}
