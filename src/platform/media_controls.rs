use std::path::PathBuf;

use crate::queue::Repeat;

/// Inbound commands received from an MPRIS D-Bus client (e.g. KDE Plasma, playerctl).
#[derive(Debug, Clone, PartialEq)]
pub enum MprisCommand {
    Play,
    Pause,
    PlayPause,
    Stop,
    Next,
    Previous,
    SeekOffsetUs(i64),
    SetPosition {
        track_id: Option<String>,
        position_us: i64,
    },
    SetVolume(f64),
    SetLoopStatus(Repeat),
    SetShuffle(bool),
}

/// Playback status reported to MPRIS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MprisStatus {
    Playing,
    Paused,
    Stopped,
}

/// Snapshot of ModTrak's player state mirrored to MPRIS.
#[derive(Debug, Clone, PartialEq)]
pub struct MprisSnapshot {
    pub status: MprisStatus,
    pub repeat: Repeat,
    pub shuffle: bool,
    pub volume: f64,
    pub track_id: Option<u64>,
    pub title: String,
    pub format: Option<String>,
    pub path: Option<PathBuf>,
    pub duration_us: Option<i64>,
    pub can_go_next: bool,
    pub can_go_previous: bool,
    pub can_play: bool,
    pub can_pause: bool,
    pub can_seek: bool,
}

impl Default for MprisSnapshot {
    fn default() -> Self {
        Self {
            status: MprisStatus::Stopped,
            repeat: Repeat::Off,
            shuffle: false,
            volume: 1.0,
            track_id: None,
            title: String::new(),
            format: None,
            path: None,
            duration_us: None,
            can_go_next: false,
            can_go_previous: false,
            can_play: false,
            can_pause: false,
            can_seek: false,
        }
    }
}

pub fn format_track_id(id: u64) -> String {
    format!("/org/modtrak/track/{id}")
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) fn snapshot_duration_secs(duration_us: Option<i64>) -> Option<f64> {
    duration_us
        .filter(|&d| d > 0)
        .map(|d| d as f64 / 1_000_000.0)
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) fn position_secs_clamped(position_us: i64) -> f64 {
    (position_us.max(0) as f64) / 1_000_000.0
}

#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
pub(crate) const fn playback_rate_for(status: MprisStatus) -> f64 {
    match status {
        MprisStatus::Playing => 1.0,
        MprisStatus::Paused | MprisStatus::Stopped => 0.0,
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use std::{
        sync::mpsc::{self, Receiver, SyncSender},
        thread::{self, JoinHandle},
    };

    use async_channel::Sender;
    use futures_lite::future;
    use mpris_server::{LoopStatus, Metadata, PlaybackStatus, Player, Time, TrackId};

    use super::{MprisCommand, MprisSnapshot, MprisStatus, format_track_id};
    use crate::queue::Repeat;

    enum MprisEvent {
        Sync(MprisSnapshot),
        Position(i64),
        Seeked(i64),
        Shutdown,
    }

    pub struct MprisBridge {
        events: Sender<MprisEvent>,
        commands: Receiver<MprisCommand>,
        worker: Option<JoinHandle<()>>,
        last_snapshot: Option<MprisSnapshot>,
        last_position_us: i64,
    }

    impl MprisBridge {
        pub fn start() -> Option<Self> {
            let (cmd_tx, cmd_rx) = mpsc::sync_channel::<MprisCommand>(64);
            let (evt_tx, evt_rx) = async_channel::bounded::<MprisEvent>(64);
            let worker = thread::Builder::new()
                .name("modtrak-mpris".to_owned())
                .spawn(move || {
                    async_io::block_on(run_mpris_worker(cmd_tx, evt_rx));
                })
                .ok()?;
            Some(Self {
                events: evt_tx,
                commands: cmd_rx,
                worker: Some(worker),
                last_snapshot: None,
                last_position_us: 0,
            })
        }

        pub fn try_recv(&self) -> Option<MprisCommand> {
            self.commands.try_recv().ok()
        }

        pub fn sync(&mut self, snapshot: MprisSnapshot, position_us: i64) {
            if self.last_snapshot.as_ref() != Some(&snapshot)
                && self
                    .events
                    .try_send(MprisEvent::Sync(snapshot.clone()))
                    .is_ok()
            {
                self.last_snapshot = Some(snapshot);
            }
            let delta = (position_us - self.last_position_us).abs();
            if (delta >= 250_000 || (position_us == 0 && self.last_position_us != 0))
                && self
                    .events
                    .try_send(MprisEvent::Position(position_us))
                    .is_ok()
            {
                self.last_position_us = position_us;
            }
        }

        pub fn notify_seeked(&mut self, position_us: i64) {
            self.last_position_us = position_us;
            let _ = self.events.try_send(MprisEvent::Position(position_us));
            let _ = self.events.try_send(MprisEvent::Seeked(position_us));
        }
    }

    impl Drop for MprisBridge {
        fn drop(&mut self) {
            let _ = self.events.try_send(MprisEvent::Shutdown);
            self.events.close();
            if let Some(handle) = self.worker.take() {
                let _ = handle.join();
            }
        }
    }

    async fn run_mpris_worker(
        cmd_tx: SyncSender<MprisCommand>,
        evt_rx: async_channel::Receiver<MprisEvent>,
    ) {
        let bus_suffix = format!("modtrak.instance{}", std::process::id());
        let Ok(player) = Player::builder(&bus_suffix)
            .identity("ModTrak")
            .desktop_entry("modtrak")
            .can_control(true)
            .can_quit(false)
            .can_raise(false)
            .can_set_fullscreen(false)
            .has_track_list(false)
            .supported_uri_schemes(["file"])
            .supported_mime_types([
                "audio/x-mod",
                "audio/x-xm",
                "audio/x-s3m",
                "audio/x-it",
                "audio/midi",
            ])
            .build()
            .await
        else {
            return;
        };

        connect_callbacks(&player, cmd_tx);

        let run_fut = player.run();
        let evt_fut = async {
            while let Ok(event) = evt_rx.recv().await {
                match event {
                    MprisEvent::Sync(snapshot) => apply_snapshot(&player, &snapshot).await,
                    MprisEvent::Position(us) => player.set_position(Time::from_micros(us.max(0))),
                    MprisEvent::Seeked(us) => {
                        let time = Time::from_micros(us.max(0));
                        player.set_position(time);
                        let _ = player.seeked(time).await;
                    }
                    MprisEvent::Shutdown => break,
                }
            }
        };

        future::race(run_fut, evt_fut).await;
    }

    fn connect_callbacks(player: &Player, cmd_tx: SyncSender<MprisCommand>) {
        let tx = cmd_tx.clone();
        player.connect_play(move |_| {
            let _ = tx.try_send(MprisCommand::Play);
        });

        let tx = cmd_tx.clone();
        player.connect_pause(move |_| {
            let _ = tx.try_send(MprisCommand::Pause);
        });

        let tx = cmd_tx.clone();
        player.connect_play_pause(move |_| {
            let _ = tx.try_send(MprisCommand::PlayPause);
        });

        let tx = cmd_tx.clone();
        player.connect_stop(move |_| {
            let _ = tx.try_send(MprisCommand::Stop);
        });

        let tx = cmd_tx.clone();
        player.connect_next(move |_| {
            let _ = tx.try_send(MprisCommand::Next);
        });

        let tx = cmd_tx.clone();
        player.connect_previous(move |_| {
            let _ = tx.try_send(MprisCommand::Previous);
        });

        let tx = cmd_tx.clone();
        player.connect_seek(move |_, offset| {
            let _ = tx.try_send(MprisCommand::SeekOffsetUs(offset.as_micros()));
        });

        let tx = cmd_tx.clone();
        player.connect_set_position(move |_, track_id, position| {
            let _ = tx.try_send(MprisCommand::SetPosition {
                track_id: Some(track_id.as_str().to_owned()),
                position_us: position.as_micros(),
            });
        });

        let tx = cmd_tx.clone();
        player.connect_set_volume(move |_, volume| {
            let _ = tx.try_send(MprisCommand::SetVolume(volume));
        });

        let tx = cmd_tx.clone();
        player.connect_set_loop_status(move |_, status| {
            let repeat = match status {
                LoopStatus::None => Repeat::Off,
                LoopStatus::Track => Repeat::One,
                LoopStatus::Playlist => Repeat::All,
            };
            let _ = tx.try_send(MprisCommand::SetLoopStatus(repeat));
        });

        player.connect_set_shuffle(move |_, shuffle| {
            let _ = cmd_tx.try_send(MprisCommand::SetShuffle(shuffle));
        });
    }

    async fn apply_snapshot(player: &Player, snapshot: &MprisSnapshot) {
        let status = match snapshot.status {
            MprisStatus::Playing => PlaybackStatus::Playing,
            MprisStatus::Paused => PlaybackStatus::Paused,
            MprisStatus::Stopped => PlaybackStatus::Stopped,
        };
        let loop_status = match snapshot.repeat {
            Repeat::Off => LoopStatus::None,
            Repeat::One => LoopStatus::Track,
            Repeat::All => LoopStatus::Playlist,
        };

        let metadata = build_metadata(snapshot);
        let _ = player.set_metadata(metadata).await;
        let _ = player.set_playback_status(status).await;
        let _ = player.set_loop_status(loop_status).await;
        let _ = player.set_shuffle(snapshot.shuffle).await;
        let _ = player.set_volume(snapshot.volume.clamp(0.0, 1.0)).await;
        let _ = player.set_can_go_next(snapshot.can_go_next).await;
        let _ = player.set_can_go_previous(snapshot.can_go_previous).await;
        let _ = player.set_can_play(snapshot.can_play).await;
        let _ = player.set_can_pause(snapshot.can_pause).await;
        let _ = player.set_can_seek(snapshot.can_seek).await;
    }

    fn build_metadata(snapshot: &MprisSnapshot) -> Metadata {
        let Some(id) = snapshot.track_id else {
            return Metadata::builder().trackid(TrackId::NO_TRACK).build();
        };
        let mut builder = Metadata::builder();
        if let Ok(track_id) = TrackId::try_from(format_track_id(id)) {
            builder = builder.trackid(track_id);
        } else {
            builder = builder.trackid(TrackId::NO_TRACK);
        }
        if !snapshot.title.is_empty() {
            builder = builder.title(snapshot.title.clone());
        }
        if let Some(format) = &snapshot.format
            && !format.is_empty()
        {
            builder = builder.album(format.clone());
        }
        if let Some(path) = &snapshot.path {
            builder = builder.url(file_url(path));
        }
        if let Some(length_us) = snapshot.duration_us {
            builder = builder.length(Time::from_micros(length_us.max(0)));
        }
        builder.build()
    }

    fn file_url(path: &std::path::Path) -> String {
        let raw = path.to_string_lossy();
        let mut out = String::with_capacity(raw.len() + 8);
        out.push_str("file://");
        for byte in raw.bytes() {
            match byte {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                    out.push(byte as char);
                }
                _ => {
                    use std::fmt::Write as _;
                    let _ = write!(out, "%{byte:02X}");
                }
            }
        }
        out
    }
}

#[cfg(target_os = "windows")]
mod platform {
    use std::{
        sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
        thread::{self, JoinHandle},
        time::{Duration, Instant},
    };

    use windows::{
        Foundation::{TimeSpan, TypedEventHandler},
        Media::{
            AutoRepeatModeChangeRequestedEventArgs, MediaPlaybackAutoRepeatMode,
            MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs,
            ShuffleEnabledChangeRequestedEventArgs, SystemMediaTransportControls,
            SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
            SystemMediaTransportControlsTimelineProperties,
        },
        Win32::{
            System::{
                Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
                WinRT::ISystemMediaTransportControlsInterop,
            },
            UI::WindowsAndMessaging::{
                CreateWindowExW, DestroyWindow, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW,
                TranslateMessage, WINDOW_EX_STYLE, WS_OVERLAPPED,
            },
        },
        core::{HSTRING, Ref, factory, w},
    };

    use super::{MprisCommand, MprisSnapshot, MprisStatus};

    enum SmtcEvent {
        Sync(MprisSnapshot),
        Position(i64),
        Seeked(i64),
        Shutdown,
    }

    pub struct MprisBridge {
        events: Option<SyncSender<SmtcEvent>>,
        commands: Receiver<MprisCommand>,
        worker: Option<JoinHandle<()>>,
        last_snapshot: Option<MprisSnapshot>,
        last_position_us: i64,
    }

    impl MprisBridge {
        pub fn start() -> Option<Self> {
            let (cmd_tx, cmd_rx) = mpsc::sync_channel::<MprisCommand>(64);
            let (evt_tx, evt_rx) = mpsc::sync_channel::<SmtcEvent>(64);
            let worker = thread::Builder::new()
                .name("modtrak-smtc".to_owned())
                .spawn(move || {
                    run_smtc_worker(cmd_tx, evt_rx);
                })
                .ok()?;
            Some(Self {
                events: Some(evt_tx),
                commands: cmd_rx,
                worker: Some(worker),
                last_snapshot: None,
                last_position_us: 0,
            })
        }

        pub fn try_recv(&self) -> Option<MprisCommand> {
            self.commands.try_recv().ok()
        }

        pub fn sync(&mut self, snapshot: MprisSnapshot, position_us: i64) {
            let Some(events) = self.events.as_ref() else {
                return;
            };
            if self.last_snapshot.as_ref() != Some(&snapshot)
                && events.try_send(SmtcEvent::Sync(snapshot.clone())).is_ok()
            {
                self.last_snapshot = Some(snapshot);
            }
            let delta = (position_us - self.last_position_us).abs();
            if (delta >= 250_000 || (position_us == 0 && self.last_position_us != 0))
                && events.try_send(SmtcEvent::Position(position_us)).is_ok()
            {
                self.last_position_us = position_us;
            }
        }

        pub fn notify_seeked(&mut self, position_us: i64) {
            self.last_position_us = position_us;
            if let Some(events) = self.events.as_ref() {
                let _ = events.try_send(SmtcEvent::Position(position_us));
                let _ = events.try_send(SmtcEvent::Seeked(position_us));
            }
        }
    }

    impl Drop for MprisBridge {
        fn drop(&mut self) {
            if let Some(tx) = self.events.take() {
                let _ = tx.try_send(SmtcEvent::Shutdown);
                drop(tx);
            }
            if let Some(handle) = self.worker.take() {
                let deadline = Instant::now() + Duration::from_millis(500);
                while !handle.is_finished() && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(5));
                }
                if handle.is_finished() {
                    let _ = handle.join();
                }
            }
        }
    }

    #[allow(unsafe_code)]
    fn run_smtc_worker(cmd_tx: SyncSender<MprisCommand>, evt_rx: Receiver<SmtcEvent>) {
        let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if com_hr.is_err() {
            return;
        }
        run_smtc_session(cmd_tx, evt_rx);
        unsafe {
            CoUninitialize();
        }
    }

    #[allow(unsafe_code)]
    fn run_smtc_session(cmd_tx: SyncSender<MprisCommand>, evt_rx: Receiver<SmtcEvent>) {
        let Ok(hwnd) = (unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("ModTrak SMTC"),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                None,
                None,
                None,
                None,
            )
        }) else {
            return;
        };

        let smtc_res: windows::core::Result<SystemMediaTransportControls> = (|| {
            let interop: ISystemMediaTransportControlsInterop =
                factory::<SystemMediaTransportControls, ISystemMediaTransportControlsInterop>()?;
            unsafe { interop.GetForWindow(hwnd) }
        })();
        let Ok(smtc) = smtc_res else {
            unsafe {
                let _ = DestroyWindow(hwnd);
            }
            return;
        };

        let btn_tx = cmd_tx.clone();
        let button_token = smtc.ButtonPressed(&TypedEventHandler::new(
            move |_sender: Ref<'_, SystemMediaTransportControls>,
                  args: Ref<'_, SystemMediaTransportControlsButtonPressedEventArgs>| {
                if let Some(args) = args.as_ref() {
                    let cmd = match args.Button()? {
                        SystemMediaTransportControlsButton::Play => MprisCommand::Play,
                        SystemMediaTransportControlsButton::Pause => MprisCommand::Pause,
                        SystemMediaTransportControlsButton::Stop => MprisCommand::Stop,
                        SystemMediaTransportControlsButton::Next => MprisCommand::Next,
                        SystemMediaTransportControlsButton::Previous => MprisCommand::Previous,
                        _ => return Ok(()),
                    };
                    let _ = btn_tx.try_send(cmd);
                }
                Ok(())
            },
        ));

        let seek_tx = cmd_tx.clone();
        let seek_token = smtc.PlaybackPositionChangeRequested(&TypedEventHandler::new(
            move |_sender: Ref<'_, SystemMediaTransportControls>,
                  args: Ref<'_, PlaybackPositionChangeRequestedEventArgs>| {
                if let Some(args) = args.as_ref() {
                    let pos = args.RequestedPlaybackPosition()?;
                    let _ = seek_tx.try_send(MprisCommand::SetPosition {
                        track_id: None,
                        position_us: pos.Duration / 10,
                    });
                }
                Ok(())
            },
        ));

        let repeat_tx = cmd_tx.clone();
        let repeat_token = smtc.AutoRepeatModeChangeRequested(&TypedEventHandler::new(
            move |_sender: Ref<'_, SystemMediaTransportControls>,
                  args: Ref<'_, AutoRepeatModeChangeRequestedEventArgs>| {
                if let Some(args) = args.as_ref() {
                    let repeat = match args.RequestedAutoRepeatMode()? {
                        MediaPlaybackAutoRepeatMode::Track => crate::queue::Repeat::One,
                        MediaPlaybackAutoRepeatMode::List => crate::queue::Repeat::All,
                        _ => crate::queue::Repeat::Off,
                    };
                    let _ = repeat_tx.try_send(MprisCommand::SetLoopStatus(repeat));
                }
                Ok(())
            },
        ));

        let shuffle_token = smtc.ShuffleEnabledChangeRequested(&TypedEventHandler::new(
            move |_sender: Ref<'_, SystemMediaTransportControls>,
                  args: Ref<'_, ShuffleEnabledChangeRequestedEventArgs>| {
                if let Some(args) = args.as_ref() {
                    let _ =
                        cmd_tx.try_send(MprisCommand::SetShuffle(args.RequestedShuffleEnabled()?));
                }
                Ok(())
            },
        ));

        let mut last_snapshot: Option<MprisSnapshot> = None;
        let mut last_position_us = 0_i64;
        let mut msg = MSG::default();

        loop {
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            match evt_rx.recv_timeout(Duration::from_millis(50)) {
                Ok(evt) => {
                    if !handle_event(&smtc, evt, &mut last_snapshot, &mut last_position_us) {
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            let mut stop = false;
            while let Ok(evt) = evt_rx.try_recv() {
                if !handle_event(&smtc, evt, &mut last_snapshot, &mut last_position_us) {
                    stop = true;
                    break;
                }
            }
            if stop {
                break;
            }
        }

        let _ = smtc.SetIsEnabled(false);
        if let Ok(token) = button_token {
            let _ = smtc.RemoveButtonPressed(token);
        }
        if let Ok(token) = seek_token {
            let _ = smtc.RemovePlaybackPositionChangeRequested(token);
        }
        if let Ok(token) = repeat_token {
            let _ = smtc.RemoveAutoRepeatModeChangeRequested(token);
        }
        if let Ok(token) = shuffle_token {
            let _ = smtc.RemoveShuffleEnabledChangeRequested(token);
        }
        unsafe {
            let _ = DestroyWindow(hwnd);
        }
    }

    fn handle_event(
        smtc: &SystemMediaTransportControls,
        evt: SmtcEvent,
        last_snapshot: &mut Option<MprisSnapshot>,
        last_position_us: &mut i64,
    ) -> bool {
        match evt {
            SmtcEvent::Sync(snapshot) => {
                apply_snapshot(smtc, &snapshot);
                update_timeline(smtc, *last_position_us, snapshot.duration_us);
                *last_snapshot = Some(snapshot);
                true
            }
            SmtcEvent::Position(us) | SmtcEvent::Seeked(us) => {
                *last_position_us = us;
                update_timeline(smtc, us, last_snapshot.as_ref().and_then(|s| s.duration_us));
                true
            }
            SmtcEvent::Shutdown => false,
        }
    }

    fn apply_snapshot(smtc: &SystemMediaTransportControls, snapshot: &MprisSnapshot) {
        let status = match snapshot.status {
            MprisStatus::Playing => MediaPlaybackStatus::Playing,
            MprisStatus::Paused => MediaPlaybackStatus::Paused,
            MprisStatus::Stopped => MediaPlaybackStatus::Stopped,
        };
        let _ = smtc.SetIsEnabled(true);
        let _ = smtc.SetIsPlayEnabled(snapshot.can_play);
        let _ = smtc.SetIsPauseEnabled(snapshot.can_pause);
        let _ = smtc.SetIsStopEnabled(true);
        let _ = smtc.SetIsNextEnabled(snapshot.can_go_next);
        let _ = smtc.SetIsPreviousEnabled(snapshot.can_go_previous);
        let _ = smtc.SetPlaybackStatus(status);
        let auto_repeat = match snapshot.repeat {
            crate::queue::Repeat::Off => MediaPlaybackAutoRepeatMode::None,
            crate::queue::Repeat::One => MediaPlaybackAutoRepeatMode::Track,
            crate::queue::Repeat::All => MediaPlaybackAutoRepeatMode::List,
        };
        let _ = smtc.SetAutoRepeatMode(auto_repeat);
        let _ = smtc.SetShuffleEnabled(snapshot.shuffle);

        if let Ok(updater) = smtc.DisplayUpdater() {
            let _ = updater.SetType(MediaPlaybackType::Music);
            if let Ok(music) = updater.MusicProperties() {
                let _ = music.SetTitle(&HSTRING::from(snapshot.title.as_str()));
                let artist = snapshot.format.as_deref().unwrap_or("");
                let _ = music.SetArtist(&HSTRING::from(artist));
            }
            let _ = updater.Update();
        }
    }

    fn update_timeline(
        smtc: &SystemMediaTransportControls,
        position_us: i64,
        duration_us: Option<i64>,
    ) {
        let Some(duration_us) = duration_us.filter(|&d| d > 0) else {
            return;
        };
        let Ok(timeline) = SystemMediaTransportControlsTimelineProperties::new() else {
            return;
        };
        let pos_ticks = position_us.clamp(0, duration_us).saturating_mul(10);
        let end_ticks = duration_us.saturating_mul(10);
        let _ = timeline.SetStartTime(TimeSpan { Duration: 0 });
        let _ = timeline.SetMinSeekTime(TimeSpan { Duration: 0 });
        let _ = timeline.SetPosition(TimeSpan {
            Duration: pos_ticks,
        });
        let _ = timeline.SetMaxSeekTime(TimeSpan {
            Duration: end_ticks,
        });
        let _ = timeline.SetEndTime(TimeSpan {
            Duration: end_ticks,
        });
        let _ = smtc.UpdateTimelineProperties(&timeline);
    }
}

#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
mod platform {
    use std::{
        ptr::NonNull,
        sync::mpsc::{self, Receiver, SyncSender},
    };

    use block2::RcBlock;
    use objc2::{Message, rc::Retained, runtime::AnyObject};
    use objc2_foundation::{NSMutableDictionary, NSNumber, NSString};
    use objc2_media_player::{
        MPChangePlaybackPositionCommandEvent, MPMediaItemPropertyArtist,
        MPMediaItemPropertyPlaybackDuration, MPMediaItemPropertyTitle, MPNowPlayingInfoCenter,
        MPNowPlayingInfoPropertyElapsedPlaybackTime, MPNowPlayingInfoPropertyPlaybackRate,
        MPNowPlayingPlaybackState, MPRemoteCommand, MPRemoteCommandCenter, MPRemoteCommandEvent,
        MPRemoteCommandHandlerStatus,
    };

    use super::{
        MprisCommand, MprisSnapshot, MprisStatus, playback_rate_for, position_secs_clamped,
        snapshot_duration_secs,
    };

    struct RegisteredTarget {
        command: Retained<MPRemoteCommand>,
        token: Retained<AnyObject>,
    }

    pub struct MprisBridge {
        commands: Receiver<MprisCommand>,
        last_snapshot: Option<MprisSnapshot>,
        last_position_us: i64,
        targets: Vec<RegisteredTarget>,
    }

    // SAFETY: `MprisBridge` is only held on the UI thread matching `MPRemoteCommandCenter` /
    // `MPNowPlayingInfoCenter`, and Objective-C command/info objects use thread-safe dispatch or
    // single-owner drop cleanup.
    unsafe impl Send for MprisBridge {}

    impl MprisBridge {
        pub fn start() -> Option<Self> {
            let (cmd_tx, cmd_rx) = mpsc::sync_channel::<MprisCommand>(64);
            let mut targets = Vec::with_capacity(7);
            unsafe {
                let center = MPRemoteCommandCenter::sharedCommandCenter();
                Self::bind_simple(
                    &center.playCommand(),
                    &cmd_tx,
                    MprisCommand::Play,
                    &mut targets,
                );
                Self::bind_simple(
                    &center.pauseCommand(),
                    &cmd_tx,
                    MprisCommand::Pause,
                    &mut targets,
                );
                Self::bind_simple(
                    &center.togglePlayPauseCommand(),
                    &cmd_tx,
                    MprisCommand::PlayPause,
                    &mut targets,
                );
                Self::bind_simple(
                    &center.stopCommand(),
                    &cmd_tx,
                    MprisCommand::Stop,
                    &mut targets,
                );
                Self::bind_simple(
                    &center.nextTrackCommand(),
                    &cmd_tx,
                    MprisCommand::Next,
                    &mut targets,
                );
                Self::bind_simple(
                    &center.previousTrackCommand(),
                    &cmd_tx,
                    MprisCommand::Previous,
                    &mut targets,
                );

                let seek_cmd = center.changePlaybackPositionCommand();
                let seek_base: &MPRemoteCommand = &seek_cmd;
                seek_base.setEnabled(true);
                let tx = cmd_tx.clone();
                let block = RcBlock::new(move |event: NonNull<MPRemoteCommandEvent>| {
                    let event_ref = event.as_ref();
                    let ptr = event_ref as *const MPRemoteCommandEvent
                        as *const MPChangePlaybackPositionCommandEvent;
                    let secs = (*ptr).positionTime();
                    if secs.is_finite() && secs >= 0.0 {
                        let position_us = (secs * 1_000_000.0).round() as i64;
                        let _ = tx.try_send(MprisCommand::SetPosition {
                            track_id: None,
                            position_us,
                        });
                    }
                    MPRemoteCommandHandlerStatus::Success
                });
                let token = seek_base.addTargetWithHandler(&block);
                targets.push(RegisteredTarget {
                    command: seek_base.retain(),
                    token,
                });
            }
            Some(Self {
                commands: cmd_rx,
                last_snapshot: None,
                last_position_us: 0,
                targets,
            })
        }

        unsafe fn bind_simple(
            command: &MPRemoteCommand,
            cmd_tx: &SyncSender<MprisCommand>,
            msg: MprisCommand,
            targets: &mut Vec<RegisteredTarget>,
        ) {
            unsafe {
                command.setEnabled(true);
                let tx = cmd_tx.clone();
                let block = RcBlock::new(move |_event: NonNull<MPRemoteCommandEvent>| {
                    let _ = tx.try_send(msg.clone());
                    MPRemoteCommandHandlerStatus::Success
                });
                let token = command.addTargetWithHandler(&block);
                targets.push(RegisteredTarget {
                    command: command.retain(),
                    token,
                });
            }
        }

        pub fn try_recv(&self) -> Option<MprisCommand> {
            self.commands.try_recv().ok()
        }

        pub fn sync(&mut self, snapshot: MprisSnapshot, position_us: i64) {
            let delta = (position_us - self.last_position_us).abs();
            let snapshot_changed = self.last_snapshot.as_ref() != Some(&snapshot);
            if !snapshot_changed
                && delta < 500_000
                && !(position_us == 0 && self.last_position_us != 0)
            {
                return;
            }
            self.last_snapshot = Some(snapshot.clone());
            self.last_position_us = position_us;
            unsafe {
                let center = MPNowPlayingInfoCenter::defaultCenter();
                let state = match snapshot.status {
                    MprisStatus::Playing => MPNowPlayingPlaybackState::Playing,
                    MprisStatus::Paused => MPNowPlayingPlaybackState::Paused,
                    MprisStatus::Stopped => MPNowPlayingPlaybackState::Stopped,
                };
                center.setPlaybackState(state);
                if snapshot.status == MprisStatus::Stopped && snapshot.title.is_empty() {
                    center.setNowPlayingInfo(None);
                    return;
                }
                let dict: Retained<NSMutableDictionary<NSString, AnyObject>> =
                    NSMutableDictionary::new();
                if !snapshot.title.is_empty() {
                    let title = NSString::from_str(&snapshot.title);
                    dict.insert(
                        MPMediaItemPropertyTitle,
                        &*Retained::cast_unchecked::<AnyObject>(title),
                    );
                }
                if let Some(fmt) = snapshot.format.as_deref().filter(|s| !s.is_empty()) {
                    let artist = NSString::from_str(fmt);
                    dict.insert(
                        MPMediaItemPropertyArtist,
                        &*Retained::cast_unchecked::<AnyObject>(artist),
                    );
                }
                if let Some(dur) = snapshot_duration_secs(snapshot.duration_us) {
                    let num = NSNumber::new_f64(dur);
                    dict.insert(
                        MPMediaItemPropertyPlaybackDuration,
                        &*Retained::cast_unchecked::<AnyObject>(num),
                    );
                }
                let elapsed = NSNumber::new_f64(position_secs_clamped(position_us));
                dict.insert(
                    MPNowPlayingInfoPropertyElapsedPlaybackTime,
                    &*Retained::cast_unchecked::<AnyObject>(elapsed),
                );
                let rate = NSNumber::new_f64(playback_rate_for(snapshot.status));
                dict.insert(
                    MPNowPlayingInfoPropertyPlaybackRate,
                    &*Retained::cast_unchecked::<AnyObject>(rate),
                );
                center.setNowPlayingInfo(Some(&dict));
            }
        }

        pub fn notify_seeked(&mut self, position_us: i64) {
            self.last_position_us = position_us;
            if let Some(snap) = self.last_snapshot.clone() {
                self.last_snapshot = None;
                self.sync(snap, position_us);
            }
        }
    }

    impl Drop for MprisBridge {
        fn drop(&mut self) {
            unsafe {
                let center = MPNowPlayingInfoCenter::defaultCenter();
                center.setNowPlayingInfo(None);
                center.setPlaybackState(MPNowPlayingPlaybackState::Stopped);
                for reg in self.targets.drain(..) {
                    reg.command.removeTarget(Some(&reg.token));
                    reg.command.setEnabled(false);
                }
            }
        }
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_os = "macos")))]
mod platform {
    use super::{MprisCommand, MprisSnapshot};

    pub struct MprisBridge;

    impl MprisBridge {
        pub fn start() -> Option<Self> {
            None
        }
        pub fn try_recv(&self) -> Option<MprisCommand> {
            None
        }
        pub fn sync(&mut self, _snapshot: MprisSnapshot, _position_us: i64) {}
        pub fn notify_seeked(&mut self, _position_us: i64) {}
    }
}

pub use platform::MprisBridge;
