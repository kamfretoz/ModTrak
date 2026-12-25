use crate::{
    audio::{State, Track},
    platform::media_controls::{
        MprisBridge, MprisCommand, MprisSnapshot, MprisStatus, format_track_id,
    },
};

use super::App;

impl App {
    pub fn start_mpris(&mut self) {
        self.mpris_active = true;
        if self.mpris_enabled && self.mpris.is_none() {
            self.mpris = MprisBridge::start();
            if self.mpris.is_some() {
                log::info!("Media controls bridge started");
            } else {
                log::warn!("Media controls bridge unavailable");
            }
        }
    }

    pub(super) fn poll_mpris(&mut self) -> bool {
        let Some(bridge) = &self.mpris else {
            return false;
        };
        let mut commands = Vec::new();
        while let Some(cmd) = bridge.try_recv() {
            commands.push(cmd);
        }
        if commands.is_empty() {
            return false;
        }
        for cmd in commands {
            self.apply_mpris_command(cmd);
        }
        self.commit_state();
        true
    }

    pub fn apply_mpris_command(&mut self, cmd: MprisCommand) {
        match cmd {
            MprisCommand::Play => self.resume(),
            MprisCommand::Pause => self.pause(),
            MprisCommand::PlayPause => self.play_pause(),
            MprisCommand::Stop => self.stop(),
            MprisCommand::Next => self.next_track(),
            MprisCommand::Previous => self.previous_track(),
            MprisCommand::SeekOffsetUs(offset_us) => self.seek_by(offset_us as f64 / 1_000_000.0),
            MprisCommand::SetPosition {
                track_id,
                position_us,
            } => {
                let current_id = self.queue.current().map(|id| format_track_id(id.0));
                if let (Some(expected), Some(got)) = (current_id.as_deref(), track_id.as_deref())
                    && expected != got
                {
                    return;
                }
                let _ = self.seek_to(position_us as f64 / 1_000_000.0);
            }
            MprisCommand::SetVolume(volume) => {
                if let Some(controller) = &mut self.controller {
                    let gain = volume.clamp(0.0, 1.0) as f32;
                    controller.set_gain(gain);
                    if gain > 0.0 && controller.muted() {
                        controller.set_muted(false);
                    }
                }
            }
            MprisCommand::SetLoopStatus(repeat) => {
                self.queue.set_repeat(repeat);
            }
            MprisCommand::SetShuffle(shuffle) => {
                self.queue.set_shuffle(shuffle);
            }
        }
    }

    pub(super) fn sync_mpris_at(&mut self, now: std::time::Instant, force: bool) {
        if !self.mpris_active {
            return;
        }
        if !self.mpris_enabled {
            self.mpris = None;
            self.last_mpris_sync = None;
            return;
        }
        if !force
            && self.last_mpris_sync.is_some_and(|prev| {
                now.saturating_duration_since(prev) < std::time::Duration::from_millis(200)
            })
        {
            return;
        }
        if self.mpris.is_none() {
            self.mpris = MprisBridge::start();
        }
        self.last_mpris_sync = Some(now);
        let (snapshot, position_us) = self.mpris_snapshot();
        if let Some(bridge) = &mut self.mpris {
            bridge.sync(snapshot, position_us);
        }
    }

    pub fn mpris_snapshot(&self) -> (MprisSnapshot, i64) {
        let has_queue = !self.queue.entries().is_empty();
        let current_entry = self
            .queue
            .current()
            .and_then(|id| self.queue.entries().iter().find(|entry| entry.id == id));
        let Some(controller) = &self.controller else {
            return (
                MprisSnapshot {
                    repeat: self.queue.repeat(),
                    shuffle: self.queue.shuffle(),
                    can_go_next: has_queue,
                    can_go_previous: has_queue,
                    ..MprisSnapshot::default()
                },
                0,
            );
        };
        let snap = controller.snapshot();
        let status = match snap.state {
            State::Playing | State::Loading | State::Seeking => MprisStatus::Playing,
            State::Paused => MprisStatus::Paused,
            State::Stopped | State::Error(_) => MprisStatus::Stopped,
        };
        let volume = if snap.muted {
            0.0
        } else {
            snap.gain.clamp(0.0, 1.0) as f64
        };
        let path = snap
            .track
            .as_ref()
            .map(|t| t.path().to_path_buf())
            .or_else(|| current_entry.map(|e| e.path.clone()));

        let fallback_name = path
            .as_ref()
            .and_then(|p| p.file_stem().or_else(|| p.file_name()))
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();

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
            .map(str::to_owned)
            .unwrap_or(fallback_name);

        let format = match (&snap.track, &snap.metadata, &snap.chip_metadata) {
            (_, Some(meta), _) if !meta.format.trim().is_empty() => {
                Some(meta.format.trim().to_owned())
            }
            (_, _, Some(chip)) if !chip.format.trim().is_empty() => {
                Some(chip.format.trim().to_owned())
            }
            (Some(Track::Midi { .. }), _, _) => Some("MIDI".to_owned()),
            (Some(Track::Chip { .. }), _, _) => Some("Chiptune".to_owned()),
            _ => None,
        };

        let track_id = self
            .queue
            .current()
            .or_else(|| {
                snap.track
                    .as_ref()
                    .map(|_| crate::EntryId(snap.generation.0))
            })
            .map(|id| id.0);

        let duration_us = snap
            .duration
            .filter(|d| d.is_finite() && *d >= 0.0)
            .map(|d| (d * 1_000_000.0).round() as i64);

        let position_us = if snap.seconds.is_finite() && snap.seconds >= 0.0 {
            (snap.seconds * 1_000_000.0).round() as i64
        } else {
            0
        };

        let can_play = has_queue || snap.track.is_some();
        let can_pause = matches!(snap.state, State::Playing | State::Paused);
        let can_seek =
            snap.track.is_some() && !matches!(snap.state, State::Stopped | State::Error(_));

        (
            MprisSnapshot {
                status,
                repeat: self.queue.repeat(),
                shuffle: self.queue.shuffle(),
                volume,
                track_id,
                title,
                format,
                path,
                duration_us,
                can_go_next: has_queue,
                can_go_previous: has_queue,
                can_play,
                can_pause,
                can_seek,
            },
            position_us,
        )
    }
}
