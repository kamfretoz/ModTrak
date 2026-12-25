use crate::{
    audio::{State, Track},
    platform::ipc::{IpcCommand, IpcStatus, Server},
};

use super::App;

fn parse_seek_seconds(raw: &str) -> Result<f64, String> {
    let trimmed = raw.trim();
    if let Some((min, sec)) = trimmed.split_once(':') {
        let m: f64 = min
            .parse()
            .map_err(|_| format!("invalid seek time '{raw}'"))?;
        let s: f64 = sec
            .parse()
            .map_err(|_| format!("invalid seek time '{raw}'"))?;
        if !m.is_finite() || !s.is_finite() || m < 0.0 || s < 0.0 || s >= 60.0 {
            return Err(format!("invalid seek time '{raw}'"));
        }
        return Ok(m * 60.0 + s);
    }
    let val: f64 = trimmed
        .parse()
        .map_err(|_| format!("invalid seek time '{raw}'"))?;
    if !val.is_finite() {
        return Err(format!("invalid seek time '{raw}'"));
    }
    Ok(val)
}

impl App {
    pub fn start_ipc(&mut self) {
        if self.ipc.is_none() {
            self.ipc = Server::bind();
            if self.ipc.is_some() {
                log::info!("IPC control socket listening");
            } else {
                log::warn!("IPC control socket unavailable");
            }
        }
    }

    pub(super) fn poll_ipc(&mut self) -> bool {
        let Some(server) = self.ipc.take() else {
            return false;
        };
        let changed = server.poll(|cmd| self.apply_ipc_command(cmd));
        self.ipc = Some(server);
        if changed {
            self.commit_state();
        }
        changed
    }

    pub fn apply_ipc_command(&mut self, cmd: IpcCommand) -> Result<String, String> {
        match cmd {
            IpcCommand::Play => {
                if let Some(controller) = &self.controller
                    && matches!(controller.current().state, State::Stopped)
                    && let Some(id) = self
                        .queue
                        .current()
                        .or_else(|| self.queue.selected())
                        .or_else(|| self.queue.entries().first().map(|e| e.id))
                {
                    self.play_entry(id);
                    return Ok("playing".to_owned());
                }
                self.resume();
                Ok("playing".to_owned())
            }
            IpcCommand::Pause => {
                self.pause();
                Ok("paused".to_owned())
            }
            IpcCommand::Stop => {
                self.stop();
                Ok("stopped".to_owned())
            }
            IpcCommand::Next => {
                self.next_track();
                Ok("next".to_owned())
            }
            IpcCommand::Prev => {
                self.previous_track();
                Ok("previous".to_owned())
            }
            IpcCommand::Seek(raw) => {
                let trimmed = raw.trim();
                if trimmed.starts_with('+') || trimmed.starts_with('-') {
                    let delta = parse_seek_seconds(trimmed)?;
                    self.seek_by(delta);
                } else {
                    let target = parse_seek_seconds(trimmed)?;
                    if !self.seek_to(target) {
                        return Err(self.message.clone());
                    }
                }
                Ok("seeked".to_owned())
            }
            IpcCommand::Volume(raw) => {
                let trimmed = raw.trim();
                if trimmed.starts_with('+') || trimmed.starts_with('-') {
                    let delta: f32 = trimmed
                        .parse()
                        .map_err(|_| format!("invalid volume delta '{raw}'"))?;
                    if !delta.is_finite() {
                        return Err(format!("invalid volume delta '{raw}'"));
                    }
                    self.adjust_volume(delta / 100.0);
                } else {
                    let pct: f32 = trimmed
                        .parse()
                        .map_err(|_| format!("invalid volume percentage '{raw}'"))?;
                    if !pct.is_finite() || !(0.0..=100.0).contains(&pct) {
                        return Err("volume must be between 0 and 100".to_owned());
                    }
                    self.set_volume(pct / 100.0);
                }
                let pct = self.controller.as_ref().map_or(0, |c| {
                    (c.current().gain.clamp(0.0, 1.0) * 100.0).round() as u8
                });
                Ok(format!("volume {pct}%"))
            }
            IpcCommand::Mute(state) => {
                match state {
                    Some(muted) => {
                        if let Some(controller) = &mut self.controller {
                            controller.set_muted(muted);
                        }
                    }
                    None => self.toggle_mute(),
                }
                let muted = self.controller.as_ref().is_some_and(|c| c.current().muted);
                Ok(if muted {
                    "muted".to_owned()
                } else {
                    "unmuted".to_owned()
                })
            }
            IpcCommand::Repeat(repeat) => {
                self.queue.set_repeat(repeat);
                Ok(format!("repeat {repeat:?}").to_lowercase())
            }
            IpcCommand::Shuffle(state) => {
                let next = state.unwrap_or_else(|| !self.queue.shuffle());
                self.queue.set_shuffle(next);
                Ok(if next {
                    "shuffle on".to_owned()
                } else {
                    "shuffle off".to_owned()
                })
            }
            IpcCommand::Subsong(arg) => {
                match arg.trim() {
                    "next" => self.select_subsong(true),
                    "prev" => self.select_subsong(false),
                    raw => {
                        let idx: usize = raw
                            .parse()
                            .map_err(|_| format!("invalid subsong '{raw}'"))?;
                        let Some(controller) = &mut self.controller else {
                            return Err("no active audio controller".to_owned());
                        };
                        let snapshot = controller.current();
                        let subsong_count = match &snapshot.track {
                            Some(Track::Tracker { .. }) => {
                                snapshot.metadata.as_ref().map(|m| m.subsongs.len())
                            }
                            Some(Track::Chip { .. }) => {
                                snapshot.chip_metadata.as_ref().map(|m| m.subsongs.len())
                            }
                            _ => None,
                        };
                        let Some(count) = subsong_count else {
                            return Err(
                                "subsongs are available only for loaded trackers or chiptunes"
                                    .to_owned(),
                            );
                        };
                        if idx >= count {
                            return Err(format!("subsong {idx} out of range (0..{count})"));
                        }
                        let generation = controller.subsong(idx).map_err(|e| e.to_string())?;
                        self.subsong_index = idx;
                        self.new_generation(generation);
                    }
                }
                Ok(format!("subsong {}", self.subsong_index))
            }
            IpcCommand::Enqueue(paths) => {
                let count = paths.len();
                if let Some(browser) = &mut self.browser {
                    self.cli_import = Some(browser.import_paths(paths));
                    Ok(format!("enqueued {count} path(s)"))
                } else {
                    Err("file browser unavailable".to_owned())
                }
            }
            IpcCommand::Status { json } => {
                let status = self.ipc_status();
                Ok(if json {
                    status.to_json()
                } else {
                    status.to_text()
                })
            }
            IpcCommand::Quit => {
                self.quitting = true;
                Ok("quitting".to_owned())
            }
        }
    }

    pub fn ipc_status(&self) -> IpcStatus {
        let current_entry = self
            .queue
            .current()
            .and_then(|id| self.queue.entries().iter().find(|e| e.id == id));
        let Some(controller) = &self.controller else {
            return IpcStatus {
                state: "stopped".to_owned(),
                title: current_entry.map(|e| e.title.clone()),
                path: current_entry.map(|e| e.path.display().to_string()),
                format: None,
                engine: None,
                elapsed_seconds: None,
                duration_seconds: current_entry.and_then(|e| e.duration.map(|d| d.as_secs_f64())),
                volume_percent: None,
                muted: false,
                repeat: self.queue.repeat(),
                shuffle: self.queue.shuffle(),
                queue_len: self.queue.entries().len(),
            };
        };
        let snap = controller.current();
        let state = match snap.state {
            State::Loading => "loading",
            State::Playing => "playing",
            State::Paused => "paused",
            State::Stopped => "stopped",
            State::Seeking => "seeking",
            State::Error(_) => "error",
        }
        .to_owned();
        let path = snap
            .track
            .as_ref()
            .map(|t| t.path().to_path_buf())
            .or_else(|| current_entry.map(|e| e.path.clone()));
        let fallback_name = path
            .as_ref()
            .and_then(|p| p.file_stem().or_else(|| p.file_name()))
            .map(|s| s.to_string_lossy().into_owned());
        let title = snap
            .metadata
            .as_ref()
            .map(|m| m.title.trim())
            .filter(|t| !t.is_empty())
            .or_else(|| {
                snap.chip_metadata
                    .as_ref()
                    .map(|m| m.title.trim())
                    .filter(|t| !t.is_empty())
            })
            .map(ToOwned::to_owned)
            .or_else(|| current_entry.map(|e| e.title.clone()))
            .or(fallback_name);
        let format = match &snap.track {
            Some(Track::Tracker { .. }) => snap
                .metadata
                .as_ref()
                .map(|m| m.format.trim())
                .filter(|f| !f.is_empty())
                .map(ToOwned::to_owned)
                .or_else(|| Some("Tracker".to_owned())),
            Some(Track::Chip { .. }) => snap
                .chip_metadata
                .as_ref()
                .map(|m| m.format.trim())
                .filter(|f| !f.is_empty())
                .map(ToOwned::to_owned)
                .or_else(|| Some("Chiptune".to_owned())),
            Some(Track::Midi { .. }) => Some("MIDI".to_owned()),
            None => None,
        };
        IpcStatus {
            state,
            title,
            path: path.map(|p| p.display().to_string()),
            format,
            engine: snap.active_engine.map(|e| e.label().to_owned()),
            elapsed_seconds: snap.track.as_ref().map(|_| snap.seconds.max(0.0)),
            duration_seconds: snap
                .duration
                .filter(|d| d.is_finite() && *d >= 0.0)
                .or_else(|| current_entry.and_then(|e| e.duration.map(|d| d.as_secs_f64()))),
            volume_percent: Some((snap.gain.clamp(0.0, 1.0) * 100.0).round() as u8),
            muted: snap.muted,
            repeat: self.queue.repeat(),
            shuffle: self.queue.shuffle(),
            queue_len: self.queue.entries().len(),
        }
    }
}
