use std::time::{Duration, Instant};

use super::{App, Overlay, Visual};
use crate::{
    analysis::analyzer::Analyzer,
    audio::{Controller, Event, PlaybackFailure, State, Track},
    queue::Availability,
    ui::player::SignalStatus,
};

impl App {
    pub fn tick(&mut self) -> bool {
        let now = Instant::now();
        let mpris_changed = self.poll_mpris();
        let ipc_changed = self.poll_ipc();
        let mut changed = mpris_changed | ipc_changed;
        let browser_changed = self.browser.as_mut().is_some_and(|browser| browser.poll());
        changed |= browser_changed;
        changed |= self.poll_library();
        changed |= self.poll_picker();
        changed |= self.poll_storage();
        let imported = self.poll_import();
        changed |= imported;
        changed |= self.poll_export();
        changed |= self.poll_timeline();
        changed |= self.poll_file_info();
        let events = self
            .controller
            .as_mut()
            .map(Controller::poll)
            .unwrap_or_default();
        let state_events = !events.is_empty();
        if let Some(generation) = self.controller.as_ref().map(Controller::generation)
            && self.generation != Some(generation)
        {
            self.new_generation(generation);
        }
        changed |= state_events;
        self.sync_repeat_one();
        self.handle_audio_events(events, now);
        let mut midi_msgs = Vec::new();
        self.midi_in.poll_messages(&mut midi_msgs);
        if !midi_msgs.is_empty() {
            changed = true;
            let selected_inst = match self.timeline.state.subview {
                crate::ui::timeline::TrackerSubView::Instruments => {
                    self.timeline.state.selected_instrument
                }
                _ => self.timeline.state.selected_sample,
            };
            let is_playing = self
                .controller
                .as_ref()
                .is_some_and(|c| matches!(c.current().state, State::Playing));
            for msg in midi_msgs {
                if msg.command == 0xB0 && self.apply_midi_cc(msg.channel, msg.data1, msg.data2) {
                    continue;
                }
                if is_playing {
                    if let Some(controller) = &self.controller {
                        controller.send_live_midi(msg, selected_inst);
                    }
                } else if msg.command == 0x90 && msg.data2 > 0 {
                    self.audition_current_sample(msg.data1);
                }
            }
        }
        if browser_changed || imported || state_events {
            self.commit_state();
        }
        changed |= self.drain_analyzer_taps(now);
        if let Some(rx) = &self.scrubber_scan_rx
            && let Ok((key, env)) = rx.try_recv()
        {
            if self.scrubber_track.as_ref() == Some(&key) {
                for (dst, src) in self.scrubber_envelope.iter_mut().zip(env) {
                    if src > *dst {
                        *dst = src;
                    }
                }
                changed = true;
            }
            self.scrubber_scan_rx = None;
            self.scrubber_scan_cancel = None;
        }
        if let Some(snapshot) = self.controller.as_ref().map(|c| c.current()) {
            let track_key = snapshot
                .track
                .as_ref()
                .map(|t| (t.path().to_path_buf(), self.subsong_index));
            if self.scrubber_track != track_key {
                if let Some(cancel) = self.scrubber_scan_cancel.take() {
                    cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                self.scrubber_scan_rx = None;
                self.scrubber_track = track_key.clone();
                self.scrubber_envelope = [0; super::SCRUBBER_BUCKETS];
                self.scrubber_prescan_started = false;
            }
            if !self.scrubber_prescan_started {
                match snapshot.track.as_ref() {
                    Some(crate::audio::Track::Tracker { path, .. }) => {
                        if let Some(dur) = snapshot
                            .duration
                            .filter(|d| d.is_finite() && *d > 0.0 && *d <= 600.0)
                        {
                            let cancel =
                                std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                            let cancel_worker = std::sync::Arc::clone(&cancel);
                            let (tx, rx) = std::sync::mpsc::channel();
                            let engine = self.tracker_engine;
                            let subsong = self.subsong_index;
                            let scan_path = path.clone();
                            let key_worker = (path.clone(), subsong);
                            self.scrubber_prescan_started = true;
                            if std::thread::Builder::new()
                                .name("modtrak-wave-scan".to_owned())
                                .spawn(move || {
                                    crate::concurrency::set_current_thread_nice(10);
                                    if let Some(env) = crate::audio::export::scan_tracker_waveform(
                                        &scan_path,
                                        engine,
                                        subsong,
                                        dur,
                                        super::SCRUBBER_BUCKETS,
                                        &cancel_worker,
                                    ) {
                                        let _ = tx.send((key_worker, env));
                                    }
                                })
                                .is_ok()
                            {
                                self.scrubber_scan_cancel = Some(cancel);
                                self.scrubber_scan_rx = Some(rx);
                            }
                        }
                    }
                    Some(crate::audio::Track::Midi { path, .. }) => {
                        if let Some(notes) = self.timeline.notes.as_ref()
                            && self
                                .timeline
                                .target
                                .as_ref()
                                .is_some_and(|(tpath, _)| tpath == path)
                        {
                            let env = notes.waveform_envelope(super::SCRUBBER_BUCKETS);
                            for (dst, src) in self.scrubber_envelope.iter_mut().zip(env) {
                                if src > *dst {
                                    *dst = src;
                                }
                            }
                            self.scrubber_prescan_started = true;
                            changed = true;
                        } else if self.timeline.notes.is_none() {
                            self.refresh_timeline();
                        }
                    }
                    _ => {}
                }
            }
            if matches!(snapshot.state, State::Playing)
                && let Some(dur) = snapshot.duration.filter(|d| d.is_finite() && *d > 0.0)
            {
                let audible_secs =
                    snapshot.song_frame as f64 / f64::from(snapshot.sample_rate.max(1));
                let ratio = (audible_secs / dur).clamp(0.0, 0.9999);
                let bucket = ((ratio * super::SCRUBBER_BUCKETS as f64) as usize)
                    .min(super::SCRUBBER_BUCKETS - 1);
                let peak = self.dsp_levels.peak[0]
                    .max(self.dsp_levels.peak[1])
                    .clamp(0.0, 1.0);
                let quantized = (peak * 255.0).round() as u8;
                if quantized > self.scrubber_envelope[bucket] {
                    self.scrubber_envelope[bucket] = quantized;
                }
            }
        }
        self.enforce_loops();
        changed |= self.tick_timer_at(now);
        changed |= self.tick_discovery_radio(now);
        changed |= self.tick_visual_cycle_at(now);
        if !self.message.is_empty() && self.message_until.is_none() {
            self.message_until = Some(now + Duration::from_secs(7));
        }
        if self.message_until.is_some_and(|until| now >= until) {
            self.message_until = None;
            self.message.clear();
            changed = true;
        }
        if self.poll_alerts_at(now).is_some() {
            changed = true;
        }
        self.last_tick = now;
        changed |= self.timeline_visible() && self.timeline.retry_due(now);
        if let Overlay::Logs(logs) = &mut self.overlay {
            let rev = crate::platform::logging::revision();
            if rev != logs.last_seen_rev {
                logs.last_seen_rev = rev;
                changed = true;
            }
        }
        self.sync_mpris_at(now, state_events || mpris_changed || ipc_changed);
        changed
    }

    fn handle_audio_events(&mut self, events: Vec<Event>, now: Instant) {
        for event in events {
            match event {
                Event::Ready(snapshot)
                    if Some(snapshot.generation) == self.generation
                        && self
                            .controller
                            .as_ref()
                            .and_then(|c| c.stats())
                            .is_none_or(|s| s.fault.is_none()) =>
                {
                    log::debug!(
                        "Track ready (gen={}, rate={} Hz)",
                        snapshot.generation.0,
                        snapshot.sample_rate
                    );
                    if self.message.starts_with("Loading ") {
                        self.message.clear();
                    }
                    if let Some(id) = self.pending_entry {
                        self.queue.set_availability(id, Availability::Available);
                        if let Some(secs) = snapshot.duration.filter(|d| d.is_finite() && *d >= 0.0)
                        {
                            self.queue
                                .set_duration(id, Some(crate::secs_to_duration(secs)));
                        }
                        if let Some(entry) = self.queue.entries().iter().find(|e| e.id == id)
                            && !entry.path.as_os_str().is_empty()
                        {
                            let path = entry.path.clone();
                            self.request_track_markers_for(Some(path.clone()));
                            let secs = self.library.mark_played(&path);
                            self.storage
                                .track_user_data
                                .entry(path.clone())
                                .and_modify(|e| e.1 = secs)
                                .or_insert((false, secs));
                            if !self.storage.startup_options.no_save
                                && let Some(browser) = &self.browser
                            {
                                browser.set_track_played(path, secs);
                            }
                        }
                    }
                    if matches!(snapshot.track, Some(Track::Midi { .. }))
                        && let Some(bank) = self.pending_bank.take()
                    {
                        self.bank = Some(bank);
                    }
                    self.waiting_bank = false;
                    self.failed_loads = 0;
                    self.message.clear();
                    if self.dsp.is_none()
                        && let Ok(mut analyzer) = Analyzer::new(snapshot.sample_rate)
                    {
                        analyzer.set_frequency_enabled(!self.frozen);
                        self.analyzer = Some(analyzer);
                    }
                    self.queue_track_alert_at(&snapshot, now);
                    if self.discord_rpc_enabled {
                        let title = snapshot
                            .metadata
                            .as_ref()
                            .map(|m| m.title.clone())
                            .filter(|s| !s.trim().is_empty())
                            .or_else(|| {
                                snapshot
                                    .track
                                    .as_ref()
                                    .and_then(|t| t.path().file_name())
                                    .map(|n| n.to_string_lossy().into_owned())
                            })
                            .unwrap_or_else(|| "ModTrak".to_owned());
                        let fmt = snapshot
                            .metadata
                            .as_ref()
                            .map(|m| m.format.clone())
                            .unwrap_or_else(|| "Tracker / Chiptune".to_owned());
                        self.integrations.update_presence(title, fmt, true);
                    }
                    if let Some(subsong) =
                        self.storage.pending_subsong.take().filter(|&idx| idx > 0)
                    {
                        let max_subsongs = match &snapshot.track {
                            Some(Track::Tracker { .. }) => {
                                snapshot.metadata.as_ref().map(|m| m.subsongs.len())
                            }
                            Some(Track::Chip { .. }) => {
                                snapshot.chip_metadata.as_ref().map(|m| m.subsongs.len())
                            }
                            _ => None,
                        };
                        if let Some(count) = max_subsongs {
                            if subsong < count {
                                if let Some(controller) = &mut self.controller {
                                    match controller.subsong(subsong) {
                                        Ok(generation) => {
                                            self.subsong_index = subsong;
                                            self.new_generation(generation);
                                        }
                                        Err(error) => {
                                            log::warn!(
                                                "Failed to select subsong {subsong}: {error}"
                                            );
                                            self.message = format!("! ERROR {error}");
                                        }
                                    }
                                }
                            } else {
                                log::warn!("Requested subsong {subsong} out of range");
                                self.message = format!("! ERROR Subsong {subsong} out of range");
                            }
                        }
                    }
                    self.preload_next_in_queue();
                }
                Event::Error { generation, error } if Some(generation) == self.generation => {
                    log::error!("Playback error (gen={}): {error}", generation.0);
                    self.pending_bank = None;
                    self.message = format!("! ERROR {error}");
                    let is_fatal_track_error = matches!(
                        error,
                        PlaybackFailure::Tracker(_)
                            | PlaybackFailure::Midi(_)
                            | PlaybackFailure::Chip(_)
                    );
                    let track_name = self.pending_track_name();
                    if matches!(error, PlaybackFailure::MissingBank(_)) {
                        self.waiting_bank = self.bank.is_none();
                        self.open_bank();
                        if let Overlay::Bank(dialog) = &mut self.overlay {
                            dialog.phase = super::soundfont::Phase::Error(self.message.clone());
                        }
                    } else if matches!(error, PlaybackFailure::Output(_)) {
                        self.message = format!("! ERROR R retry: {error}");
                        self.overlay = Overlay::OutputRecovery;
                    } else if !self.manual_load && self.failed_loads < self.queue.entries().len() {
                        self.failed_loads += 1;
                        if let Some(id) = self.pending_entry {
                            let action = self.queue.load_failed(id, error.to_string());
                            let stopped = matches!(action, crate::queue::PlaybackAction::Stop);
                            self.execute(action, false);
                            if stopped && is_fatal_track_error {
                                self.report_error(
                                    super::ErrorDialog::new("Playback error", error.to_string())
                                        .with_optional_context("Track", track_name),
                                );
                            }
                        }
                    } else if is_fatal_track_error {
                        self.report_error(
                            super::ErrorDialog::new("Playback error", error.to_string())
                                .with_optional_context("Track", track_name),
                        );
                    }
                }
                Event::Finished(ack)
                    if Some(ack.generation) == self.generation
                        && self
                            .controller
                            .as_ref()
                            .and_then(|c| c.stats())
                            .is_none_or(|s| s.fault.is_none()) =>
                {
                    if self.scrobble_enabled
                        && let Some(snap) = self.controller.as_ref().map(|c| c.current())
                    {
                        let title = snap
                            .metadata
                            .as_ref()
                            .map(|m| m.title.clone())
                            .filter(|s| !s.trim().is_empty())
                            .or_else(|| {
                                snap.track
                                    .as_ref()
                                    .and_then(|t| t.path().file_name())
                                    .map(|n| n.to_string_lossy().into_owned())
                            })
                            .unwrap_or_default();
                        if !title.is_empty() {
                            let artist = snap
                                .metadata
                                .as_ref()
                                .map(|m| m.extra.artist.clone())
                                .unwrap_or_default();
                            let fmt = snap
                                .metadata
                                .as_ref()
                                .map(|m| m.format.clone())
                                .unwrap_or_default();
                            self.integrations.record_scrobble(title, artist, fmt);
                        }
                    }
                    if self.sleep_timer.is_end_of_track() {
                        let _ = self
                            .sleep_timer
                            .set_preset(super::timer::TimerPreset::Off, Instant::now());
                        self.stop();
                        self.message = "Timer complete (end of track)".to_owned();
                        self.trigger_immediate_alert(
                            "ModTrak",
                            "Timer complete — stopped after track",
                        );
                    } else {
                        let action = self.queue.finished();
                        self.execute(action, false);
                    }
                }
                Event::Stopped => {}
                Event::Viewport(view)
                    if Some(view.generation) == self.generation.map(|generation| generation.0) =>
                {
                    self.receive_viewport(view);
                }
                Event::Bank {
                    generation,
                    id,
                    path,
                    result,
                } if Some(generation) == self.generation => {
                    self.bank_validated(id, path, result);
                }
                Event::Seeking {
                    generation,
                    done,
                    total,
                } if Some(generation) == self.generation
                    && total > 0
                    && self
                        .controller
                        .as_ref()
                        .is_some_and(|c| *c.state() == State::Seeking) =>
                {
                    let pct = ((done as f64 / total as f64) * 100.0)
                        .round()
                        .clamp(0.0, 100.0) as u8;
                    self.message = format!("Seeking... {pct}%");
                }
                Event::Ready(_)
                | Event::Viewport(_)
                | Event::Bank { .. }
                | Event::Seeking { .. }
                | Event::Error { .. }
                | Event::Finished(_) => {}
            }
        }
    }

    fn visual_demand_flags(&self) -> u32 {
        use crate::analysis::worker::*;
        let mut flags = DEMAND_LEVELS;
        if self.frozen {
            flags |= DEMAND_FROZEN;
        }
        let viz_tab = self.active_tab == super::ActiveTab::Visualizer;
        if viz_tab {
            match self.visual {
                Visual::Vfd => flags |= DEMAND_SPECTRUM | DEMAND_WAVEFORM | DEMAND_XY,
                Visual::Scope => flags |= DEMAND_WAVEFORM,
                Visual::Spectrum | Visual::OctaveRta | Visual::Chromagram | Visual::Demoscene => {
                    flags |= DEMAND_SPECTRUM;
                }
                Visual::Spectrogram => flags |= DEMAND_SPECTROGRAM,
                Visual::Dash => {
                    use crate::persistence::DashPane;
                    for pane in self.dash_panes {
                        match pane {
                            DashPane::Scope => flags |= DEMAND_WAVEFORM,
                            DashPane::Goniometer => flags |= DEMAND_XY,
                            DashPane::Spectrum | DashPane::OctaveRta => flags |= DEMAND_SPECTRUM,
                            DashPane::Spectrogram => flags |= DEMAND_SPECTROGRAM,
                            DashPane::Levels | DashPane::PitchRoll => {}
                        }
                    }
                }
                Visual::Goniometer => flags |= DEMAND_XY,
                Visual::Levels | Visual::NoteDots | Visual::Keyboard | Visual::AnalogVu => {}
            }
        }
        if self.visual_deck && self.deck_panel_policy != crate::persistence::DeckPanelPolicy::Off {
            match self.deck_scope_mode {
                crate::persistence::DeckScopeMode::XyScope
                | crate::persistence::DeckScopeMode::CrtScope
                | crate::persistence::DeckScopeMode::PolarWave
                | crate::persistence::DeckScopeMode::PhaseRadar => flags |= DEMAND_XY,
                crate::persistence::DeckScopeMode::RadialSpectrum
                | crate::persistence::DeckScopeMode::RadarSweep
                | crate::persistence::DeckScopeMode::ChromaWheel => flags |= DEMAND_SPECTRUM,
                crate::persistence::DeckScopeMode::TapeReel
                | crate::persistence::DeckScopeMode::ArcVu
                | crate::persistence::DeckScopeMode::Vinyl
                | crate::persistence::DeckScopeMode::BeatRipples => {}
            }
            let center_shows_mini_viz = matches!(
                self.deck_panel_policy,
                crate::persistence::DeckPanelPolicy::MiniVisualizer
            ) || (self.deck_panel_policy
                == crate::persistence::DeckPanelPolicy::Auto
                && !matches!(
                    self.active_tab,
                    super::ActiveTab::Visualizer | super::ActiveTab::Timeline
                ));
            let effective_center = if self.deck_center_mode == crate::ui::fx::DeckCenterMode::Off {
                self.ui_fx.mini_viz_mode()
            } else {
                self.deck_center_mode
            };
            if center_shows_mini_viz && effective_center == crate::ui::fx::DeckCenterMode::Spectrum
            {
                flags |= DEMAND_SPECTRUM;
            }
        }
        if (flags & (DEMAND_SPECTRUM | DEMAND_SPECTROGRAM)) != 0 {
            flags |= DEMAND_FREQUENCY;
        }
        flags
    }

    pub fn needs_high_fps(&self) -> bool {
        if self.ui_fx.is_animating() || self.sleep_timer.is_fading() {
            return true;
        }
        match self.active_tab {
            super::ActiveTab::Visualizer => !self.frozen,
            super::ActiveTab::Timeline => true,
            super::ActiveTab::Library | super::ActiveTab::Settings => {
                self.visual_deck
                    && self.deck_panel_policy != crate::persistence::DeckPanelPolicy::Off
                    && (!self.frozen
                        || self.deck_panel_policy
                            == crate::persistence::DeckPanelPolicy::MiniVisualizer
                        || (self.deck_panel_policy == crate::persistence::DeckPanelPolicy::Auto
                            && self.deck_center_mode != crate::ui::fx::DeckCenterMode::Off))
            }
        }
    }

    fn drain_analyzer_taps(&mut self, now: Instant) -> bool {
        let status = self.signal_status();
        let demand = self.visual_demand_flags();
        let active_state = self
            .controller
            .as_ref()
            .is_some_and(|c| matches!(c.state(), State::Playing | State::Loading | State::Seeking));
        let cur_second = self.controller.as_ref().map(|c| {
            let snap = c.snapshot();
            snap.song_frame / u64::from(snap.sample_rate.max(1))
        });
        let second_changed = cur_second != self.last_rendered_second;
        self.last_rendered_second = cur_second;
        let high_fps = self.needs_high_fps();

        if let Some(controller) = &self.controller {
            controller.set_triggers_wanted(
                self.animating_allowed()
                    && active_state
                    && !self.visual_state.reduced_motion
                    && !self.ascii_mode
                    && !self.low_bandwidth_console,
            );
        }
        let animating = self.animating_allowed();
        if let Some(dsp) = &mut self.dsp {
            let dsp_needed = animating && active_state && !self.frozen;
            let base_interval = if self.low_bandwidth_console
                || self.visual_state.reduced_motion
                || self.load_degraded
            {
                33
            } else {
                12
            };
            dsp.set_demand(demand);
            dsp.set_interval_ms(self.dsp_interval_ms.max(base_interval));
            dsp.set_active(dsp_needed);
            let (frame, updated) = dsp.read();
            self.dsp_levels = frame.levels;
            self.visual_state.update_from_frame(frame, status, now);
            return (updated && high_fps) || (active_state && (high_fps || second_changed));
        }

        let Some(controller) = &mut self.controller else {
            return false;
        };
        let sample_rate = controller.sample_rate();
        let active_state = matches!(
            controller.state(),
            State::Playing | State::Loading | State::Seeking
        );
        let mut count = 0;
        let mut batch = [[0.0_f32; 2]; 256];
        let mut batch_len = 0usize;
        let mut batch_first_frame = 0u64;
        while count < 8192 {
            let Some(tap) = controller.pop_tap() else {
                break;
            };
            count += 1;
            if Some(tap.generation) == self.generation {
                let contiguous = batch_len > 0
                    && batch_first_frame.checked_add(batch_len as u64) == Some(tap.device_frame);
                if !contiguous && batch_len > 0 {
                    if let Some(analyzer) = &mut self.analyzer {
                        analyzer.ingest_batch(
                            tap.generation.0,
                            batch_first_frame,
                            &batch[..batch_len],
                        );
                    }
                    batch_len = 0;
                }
                if batch_len == 0 {
                    batch_first_frame = tap.device_frame;
                }
                batch[batch_len] = [tap.left, tap.right];
                batch_len += 1;
                if batch_len == batch.len() {
                    if let Some(analyzer) = &mut self.analyzer {
                        analyzer.ingest_batch(
                            tap.generation.0,
                            batch_first_frame,
                            &batch[..batch_len],
                        );
                    }
                    batch_len = 0;
                }
            }
        }
        if batch_len > 0
            && let (Some(generation), Some(analyzer)) = (self.generation, &mut self.analyzer)
        {
            analyzer.ingest_batch(generation.0, batch_first_frame, &batch[..batch_len]);
        }
        self.last_tap = count;
        if let Some(analyzer) = &self.analyzer {
            self.visual_state.update(analyzer, sample_rate, status, now);
        }
        count > 0 || active_state
    }

    fn enforce_loops(&mut self) {
        let Some(controller) = self.controller.as_ref() else {
            return;
        };
        if !controller.has_track() {
            self.ab_loop = (None, None);
            self.order_loop = None;
            self.ab_loop_seek_gen = None;
            return;
        }
        if *controller.state() != State::Playing {
            return;
        }
        if self.ab_loop_seek_gen == Some(controller.generation()) {
            return;
        }
        if self.ab_loop == (None, None) && self.order_loop.is_none() {
            return;
        }
        let snap = controller.snapshot();
        if let (Some(a), Some(b)) = self.ab_loop
            && b > a + 0.1
            && snap.seconds >= b
        {
            if self.seek_to(a) {
                self.ab_loop_seek_gen = self.generation;
            }
            return;
        }
        if let Some((locked_order, ref mut start_sec)) = self.order_loop
            && let Some(pos) = snap.tracker_position
            && let Ok(cur_order) = usize::try_from(pos.order)
        {
            if cur_order == locked_order && pos.row == 0 {
                *start_sec = (*start_sec).min(snap.seconds.max(0.0));
            } else if cur_order != locked_order {
                if let Some(controller) = &mut self.controller
                    && let Ok(generation) = controller.seek_order_row(locked_order, 0)
                {
                    self.generation = Some(generation);
                    self.ab_loop_seek_gen = self.generation;
                    return;
                }
                let target = *start_sec;
                if self.seek_to(target) {
                    self.ab_loop_seek_gen = self.generation;
                }
            }
        }
    }

    pub fn signal_status(&self) -> SignalStatus {
        if self
            .controller
            .as_ref()
            .and_then(|c| c.stats())
            .is_some_and(|s| s.fault.is_some())
        {
            return SignalStatus::NoData;
        }
        match self.controller.as_ref().map(Controller::state) {
            Some(State::Playing) => SignalStatus::Playing,
            Some(State::Paused) => SignalStatus::Paused,
            Some(State::Stopped) => SignalStatus::Stopped,
            Some(State::Loading | State::Seeking | State::Error(_)) | None => SignalStatus::NoData,
        }
    }

    pub fn queue_track_alert_at(&mut self, snapshot: &crate::audio::Snapshot, now: Instant) {
        if !self.desktop_alerts || self.terminal_focused {
            return;
        }
        let Some(track) = snapshot.track.as_ref() else {
            return;
        };
        let file_title = track
            .path()
            .file_name()
            .unwrap_or(track.path().as_os_str())
            .to_string_lossy()
            .into_owned();
        let meta_title = snapshot
            .metadata
            .as_ref()
            .map(|m| m.title.trim())
            .filter(|t| !t.is_empty());
        let title_str = meta_title.unwrap_or(&file_title);
        let fmt = snapshot
            .metadata
            .as_ref()
            .map(|m| m.format.trim())
            .filter(|f| !f.is_empty());
        let body = match fmt {
            Some(f) => format!("{title_str} ({f})"),
            None => title_str.to_owned(),
        };
        let track_key = format!("{}|{}", track.path().to_string_lossy(), body);
        if self.last_notified_track.as_deref() == Some(track_key.as_str()) {
            return;
        }
        self.pending_track_alert = Some((
            now + Duration::from_millis(400),
            track_key,
            "ModTrak — Now Playing".to_owned(),
            body,
        ));
    }

    pub fn poll_alerts_at(&mut self, now: Instant) -> Option<(String, String)> {
        let due = self
            .pending_track_alert
            .as_ref()
            .is_some_and(|(at, ..)| now >= *at);
        if !due {
            return None;
        }
        let (_, track_key, title, body) = self.pending_track_alert.take()?;
        if !self.desktop_alerts || self.terminal_focused {
            return None;
        }
        self.last_notified_track = Some(track_key);
        if self.dispatch_os_alerts {
            self.alerts.send(&title, &body);
        }
        Some((title, body))
    }

    fn preload_next_in_queue(&self) {
        let Some(controller) = &self.controller else {
            return;
        };
        if self.queue.shuffle() || self.queue.repeat() == crate::queue::Repeat::One {
            controller.preload_next(None);
            return;
        }
        let entries = self.queue.entries();
        let Some((idx, _)) = self.queue.current_position() else {
            return;
        };
        let next_entry = if idx + 1 < entries.len() {
            Some(&entries[idx + 1])
        } else if self.queue.repeat() == crate::queue::Repeat::All && !entries.is_empty() {
            Some(&entries[0])
        } else {
            None
        };
        let next_track = next_entry.and_then(|entry| {
            if entry.path.as_os_str().is_empty() {
                return None;
            }
            if crate::library::import::is_chip_extension(&entry.path) {
                Some(Track::Chip {
                    duration_override_ms: None,
                    sid_silence_timeout_secs: self.sid_silence_timeout_secs,
                    path: entry.path.clone(),
                })
            } else if crate::library::import::is_midi_extension(&entry.path) {
                let bank = self.pending_bank.as_ref().or(self.bank.as_ref()).cloned();
                Some(Track::Midi {
                    path: entry.path.clone(),
                    engine: self.midi_engine,
                    bank,
                    opl_bank: self.opl_bank,
                    custom_opl_bank: self.custom_opl_bank.clone(),
                    midi_out_port: self.midi_out_port.clone(),
                })
            } else {
                let ext = entry
                    .path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();
                let engine = self
                    .format_profiles
                    .get(&ext)
                    .and_then(|p| p.engine)
                    .unwrap_or(self.tracker_engine);
                Some(Track::Tracker {
                    path: entry.path.clone(),
                    engine,
                })
            }
        });
        controller.preload_next(next_track);
    }

    pub(crate) fn tick_visual_cycle_at(&mut self, now: Instant) -> bool {
        use crate::persistence::{VisualCycle, VisualCycleOrder};

        if self.visual_cycle == VisualCycle::Off {
            self.visual_cycle_last = None;
            self.visual_cycle_generation = self.generation;
            return false;
        }
        let playing = self
            .controller
            .as_ref()
            .is_some_and(|c| matches!(c.current().state, State::Playing));
        let eligible = self.active_tab == super::ActiveTab::Visualizer
            && playing
            && !self.frozen
            && matches!(self.overlay, Overlay::None);
        if !eligible {
            self.visual_cycle_last = None;
            self.visual_cycle_generation = self.generation;
            return false;
        }

        let should_advance = match self.visual_cycle.interval() {
            Some(interval) => match self.visual_cycle_last {
                Some(last) if now.saturating_duration_since(last) >= interval => true,
                Some(_) => false,
                None => {
                    self.visual_cycle_last = Some(now);
                    false
                }
            },
            None => {
                // PerTrack: advance when a new playback generation begins.
                let changed = self.generation.is_some()
                    && self.visual_cycle_generation.is_some()
                    && self.generation != self.visual_cycle_generation;
                self.visual_cycle_generation = self.generation;
                changed
            }
        };

        if !should_advance {
            return false;
        }

        let enabled = self.enabled_visuals();
        if enabled.len() <= 1 {
            return false;
        }
        let next = match self.visual_cycle_order {
            VisualCycleOrder::Sequential => {
                let idx = enabled.iter().position(|&v| v == self.visual).unwrap_or(0);
                enabled[(idx + 1) % enabled.len()]
            }
            VisualCycleOrder::Random => {
                let eligible_count = enabled.iter().filter(|&&v| v != self.visual).count();
                let pick = rand::random_range(0..eligible_count.max(1));
                enabled
                    .iter()
                    .copied()
                    .filter(|&v| v != self.visual)
                    .nth(pick)
                    .unwrap_or(enabled[0])
            }
        };
        self.set_visual(next);
        self.visual_cycle_last = Some(now);
        true
    }

    pub fn trigger_immediate_alert(&mut self, title: &str, body: &str) {
        if self.desktop_alerts && self.dispatch_os_alerts {
            self.alerts.send(title, body);
        }
    }

    fn tick_discovery_radio(&mut self, now: Instant) -> bool {
        if !self.discovery_radio.enabled || self.discovery_radio.kept_current {
            return false;
        }
        let Some(snapshot) = self.controller.as_ref().map(|c| c.current()) else {
            return false;
        };
        if !matches!(snapshot.state, State::Playing) {
            return false;
        }
        let gen_id = snapshot.generation.0;
        let skip_intro = f64::from(self.discovery_radio.skip_intro_secs);
        let clip = f64::from(self.discovery_radio.clip_secs.max(5));
        if self.discovery_radio.skipped_intro_for_gen != Some(gen_id) {
            self.discovery_radio.skipped_intro_for_gen = Some(gen_id);
            self.discovery_radio.track_started_at = Some(now);
            if snapshot
                .duration
                .is_some_and(|d| d.is_finite() && d > skip_intro + clip + 5.0)
                && snapshot.seconds < skip_intro
            {
                let _ = self.seek_to(skip_intro);
                return true;
            }
        }
        let elapsed = self
            .discovery_radio
            .track_started_at
            .map_or(Duration::ZERO, |t| now.saturating_duration_since(t));
        if elapsed >= Duration::from_secs(u64::from(self.discovery_radio.clip_secs.max(5))) {
            self.discovery_radio.track_started_at = Some(now);
            self.discovery_radio.kept_current = false;
            self.play_feeling_lucky();
            return true;
        }
        false
    }
}
