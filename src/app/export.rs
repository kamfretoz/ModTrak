use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
};

use crate::{
    app::{ActiveTab, Focus},
    audio::{
        Track,
        export::{
            ExportFormat, WavBitDepth, WavExportConfig, WavExportProgress, WavExportSummary,
            export_wav,
        },
    },
};

use super::{App, Overlay};

pub const SAMPLE_RATES: &[u32] = &[44_100, 48_000, 96_000];

#[derive(Debug, Clone)]
pub enum Phase {
    Configure,
    Exporting {
        rendered_frames: u64,
        estimated_total_frames: Option<u64>,
        sample_rate: u32,
    },
    Done(WavExportSummary),
    Error(String),
}

#[derive(Debug, Clone)]
pub struct Dialog {
    pub source: PathBuf,
    pub source_label: String,
    pub subsong: usize,
    pub output_text: String,
    pub format: ExportFormat,
    pub bit_depth: WavBitDepth,
    pub sample_rate: u32,
    pub stems: bool,
    pub respect_mutes: bool,
    pub phase: Phase,
}

impl Dialog {
    pub fn new(
        source: PathBuf,
        source_label: String,
        subsong: usize,
        output_text: String,
        sample_rate: u32,
    ) -> Self {
        Self {
            source,
            source_label,
            subsong,
            output_text,
            format: ExportFormat::Wav16,
            bit_depth: WavBitDepth::Pcm16,
            sample_rate,
            stems: false,
            respect_mutes: false,
            phase: Phase::Configure,
        }
    }

    pub fn cycle_format(&mut self) {
        self.format = self.format.next();
        self.bit_depth = self.format.as_bit_depth();
        let trimmed = self.output_text.trim();
        let path = Path::new(trimmed);
        if ExportFormat::from_extension(path).is_some() {
            let next_ext = self.format.extension();
            self.output_text = path.with_extension(next_ext).to_string_lossy().into_owned();
        }
    }

    pub fn cycle_sample_rate(&mut self) {
        let idx = SAMPLE_RATES
            .iter()
            .position(|&rate| rate == self.sample_rate)
            .unwrap_or(1);
        self.sample_rate = SAMPLE_RATES[(idx + 1) % SAMPLE_RATES.len()];
    }

    pub fn resolved_output(&self, cwd: Option<&Path>) -> Option<PathBuf> {
        let trimmed = self.output_text.trim();
        if trimmed.is_empty() {
            return None;
        }
        let path = PathBuf::from(trimmed);
        if path.is_absolute() {
            Some(path)
        } else if let Some(base) = cwd.filter(|p| !p.as_os_str().is_empty()) {
            Some(base.join(path))
        } else {
            Some(path)
        }
    }
}

pub enum ExportEvent {
    Progress(WavExportProgress),
    Finished(Result<WavExportSummary, String>),
}

pub struct ExportJob {
    pub output: PathBuf,
    pub cancel: Arc<AtomicBool>,
    pub rx: Receiver<ExportEvent>,
}

fn track_path_and_title(track: &Track, title: Option<&str>) -> (PathBuf, String) {
    let path = track.path();
    let label = title
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| {
            path.file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("track")
                .to_owned()
        });
    (path.to_path_buf(), label)
}

impl App {
    fn queue_entry_by_id(&self, id: crate::EntryId) -> Option<&crate::queue::Entry> {
        self.queue.entries().iter().find(|entry| entry.id == id)
    }

    fn resolve_export_source(&self) -> Option<(PathBuf, String, usize)> {
        let current_track = self.controller.as_ref().and_then(|c| {
            let snap = c.current();
            snap.track.as_ref().map(|track| {
                let title = snap.metadata.as_ref().map(|m| m.title.as_str());
                track_path_and_title(track, title)
            })
        });

        if self.active_tab == ActiveTab::Library && self.focus == Focus::Browser {
            if self.library_mode {
                if let Some(entry) = self.library.selected_entry() {
                    let subsong = if current_track
                        .as_ref()
                        .is_some_and(|(path, _)| path == &entry.path)
                    {
                        self.subsong_index
                    } else {
                        0
                    };
                    return Some((entry.path.clone(), entry.title.clone(), subsong));
                }
            } else if let Some(entry) = self.browser.as_ref().and_then(|b| b.selected())
                && !entry.directory
                && !entry.parent
            {
                let subsong = if current_track
                    .as_ref()
                    .is_some_and(|(path, _)| path == &entry.path)
                {
                    self.subsong_index
                } else {
                    0
                };
                return Some((entry.path.clone(), entry.name.clone(), subsong));
            }
        }

        if self.focus == Focus::Queue
            && let Some(entry) = self
                .queue
                .selected()
                .and_then(|id| self.queue_entry_by_id(id))
        {
            let subsong = if self.queue.current() == Some(entry.id) {
                self.subsong_index
            } else {
                0
            };
            return Some((
                entry.path.as_path().to_path_buf(),
                entry.title.clone(),
                subsong,
            ));
        }

        if let Some((path, label)) = current_track {
            return Some((path, label, self.subsong_index));
        }

        self.queue
            .current()
            .and_then(|id| self.queue_entry_by_id(id))
            .map(|entry| {
                (
                    entry.path.as_path().to_path_buf(),
                    entry.title.clone(),
                    self.subsong_index,
                )
            })
    }

    pub fn open_export(&mut self) {
        if self.export_job.is_some() {
            return;
        }
        let Some((source, label, subsong)) = self.resolve_export_source() else {
            self.message = "! ERROR No track selected or loaded to export".to_owned();
            return;
        };
        let default_output = source.with_extension("wav");
        let output_text = default_output.to_string_lossy().into_owned();
        let sample_rate = self
            .controller
            .as_ref()
            .map(|c| c.current().sample_rate)
            .filter(|rate| SAMPLE_RATES.contains(rate))
            .unwrap_or(48_000);
        self.overlay = Overlay::Export(Dialog::new(
            source,
            label,
            subsong,
            output_text,
            sample_rate,
        ));
    }

    pub fn start_export(&mut self) {
        if self.export_job.is_some() {
            return;
        }
        let cwd = self.browser.as_ref().map(|b| b.cwd.clone());
        let Overlay::Export(dialog) = &mut self.overlay else {
            return;
        };
        let Some(output) = dialog.resolved_output(cwd.as_deref()) else {
            dialog.phase = Phase::Error("Enter an output file path".to_owned());
            return;
        };
        let effective_rate = dialog.format.effective_sample_rate(dialog.sample_rate);
        let config = WavExportConfig {
            input: dialog.source.clone(),
            output: output.clone(),
            soundfont: self.pending_bank.as_ref().or(self.bank.as_ref()).cloned(),
            tracker_engine: self.tracker_engine,
            midi_engine: self.midi_engine,
            opl_bank: self.opl_bank,
            custom_opl_bank: self.custom_opl_bank.clone(),
            sample_rate: effective_rate,
            subsong: dialog.subsong,
            all_subsongs: false,
            mute_mask: if dialog.respect_mutes {
                let mut mask = 0_u64;
                for (ch, ovr) in self.live_mix.channels.iter().enumerate().take(64) {
                    if self.live_mix.is_channel_muted(ch) || ovr.muted {
                        mask |= 1_u64 << ch;
                    }
                }
                mask
            } else {
                0
            },
            bit_depth: dialog.format.as_bit_depth(),
            max_duration: None,
            stems: dialog.stems,
            order_range: None,
            loop_count: 0,
            fadeout_secs: None,
            dsp: Some(self.live_mix.dsp.clone()),
            format: Some(dialog.format),
            vorbis_quality: None,
            opus_bitrate_kbps: None,
        };
        dialog.phase = Phase::Exporting {
            rendered_frames: 0,
            estimated_total_frames: None,
            sample_rate: effective_rate,
        };

        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_worker = Arc::clone(&cancel);
        let (tx, rx) = mpsc::channel();
        self.export_job = Some(ExportJob { output, cancel, rx });

        thread::spawn(move || {
            let result = export_wav(&config, Some(&cancel_worker), |progress| {
                let _ = tx.send(ExportEvent::Progress(progress));
            })
            .map_err(|err| format!("{err:#}"));
            let _ = tx.send(ExportEvent::Finished(result));
        });
    }

    pub fn cancel_export(&mut self) {
        if let Some(job) = self.export_job.take() {
            job.cancel.store(true, Ordering::Relaxed);
            self.message = "Audio export cancelled".to_owned();
        }
        self.overlay = Overlay::None;
    }

    pub fn export_vfd_snapshot(&mut self) {
        let snap = self.controller.as_ref().map(|c| c.current());
        let title = snap
            .as_ref()
            .and_then(|s| s.metadata.as_ref().map(|m| m.title.clone()))
            .or_else(|| {
                snap.as_ref()
                    .and_then(|s| s.chip_metadata.as_ref().map(|m| m.title.clone()))
            })
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_else(|| "modtrak".to_owned());
        let slug: String = title
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .take(40)
            .collect();
        let slug = slug.trim_matches('_');
        let stem = if slug.is_empty() { "modtrak" } else { slug };
        let base_dir = self
            .browser
            .as_ref()
            .map(|b| b.cwd.clone())
            .unwrap_or_else(|| PathBuf::from("."));
        let out_path = base_dir.join(format!("{stem}_card.png"));
        let status = match snap.as_ref().map(|s| &s.state) {
            Some(crate::audio::State::Playing) => crate::ui::player::SignalStatus::Playing,
            Some(crate::audio::State::Paused) => crate::ui::player::SignalStatus::Paused,
            _ => crate::ui::player::SignalStatus::NoData,
        };
        let tel = crate::ui::player::vfd::VfdTelemetry {
            track_title: &title,
            engine_label: snap
                .as_ref()
                .and_then(|s| s.active_engine)
                .map(|e| e.label()),
            master_dsp: &self.master_dsp,
            gain: snap.as_ref().map_or(self.storage.settings.volume, |s| s.gain),
            muted: snap.as_ref().map_or(self.storage.settings.muted, |s| s.muted),
            playback_secs: snap.as_ref().map_or(0.0, |s| s.seconds),
            sample_rate: snap.as_ref().map_or(48_000, |s| s.sample_rate),
            tracker_order: snap
                .as_ref()
                .and_then(|s| s.tracker_position)
                .and_then(|p| usize::try_from(p.order).ok()),
            tracker_row: snap
                .as_ref()
                .and_then(|s| s.tracker_position)
                .and_then(|p| usize::try_from(p.row).ok()),
            tracker_bpm: snap
                .as_ref()
                .and_then(|s| s.tracker_position)
                .and_then(|p| u16::try_from(p.tempo).ok()),
            repeat: self.queue.repeat(),
            shuffle: self.queue.shuffle(),
            ab_loop: self.ab_loop.0.is_some() && self.ab_loop.1.is_some(),
            order_loop: self.order_loop.is_some(),
            sleep_active: self.sleep_timer.is_active(),
            track_override: self.track_override_active,
            recording: self.recording_path.is_some(),
            status,
            frozen: self.visual_state.frozen,
            reduced_motion: self.visual_state.reduced_motion,
            mode: self.visual_vfd_mode,
        };
        match self
            .visual_state
            .export_vfd_postcard_png(&tel, self.theme, 1280, 540, &out_path)
        {
            Ok(()) => self.message = format!("Saved VFD card: {}", out_path.display()),
            Err(err) => self.message = format!("! Snapshot failed: {err}"),
        }
    }

    pub fn toggle_live_recording(&mut self) {
        let Some(controller) = &self.controller else {
            self.message = "! Audio output unavailable".to_owned();
            return;
        };
        if let Some(path) = self.recording_path.take() {
            let _ = controller.stop_recording();
            self.message = format!("Saved live recording: {}", path.display());
            return;
        }
        let base_dir = self
            .browser
            .as_ref()
            .map(|b| b.cwd.clone())
            .unwrap_or_else(|| PathBuf::from("."));
        let ts = chrono::Local::now().format("%Y%m%d_%H%M%S");
        let path = base_dir.join(format!("modtrak_rec_{ts}.wav"));
        if controller.start_recording(path.clone()) {
            self.message = format!("REC started -> {}", path.display());
            self.recording_path = Some(path);
        } else {
            self.message = "! Failed to start live recording".to_owned();
        }
    }

    pub fn poll_export(&mut self) -> bool {
        let Some(job) = self.export_job.as_ref() else {
            return false;
        };
        let mut changed = false;
        let mut finished = None;
        loop {
            match job.rx.try_recv() {
                Ok(ExportEvent::Progress(progress)) => {
                    changed = true;
                    if let Overlay::Export(dialog) = &mut self.overlay
                        && matches!(dialog.phase, Phase::Exporting { .. })
                    {
                        dialog.phase = Phase::Exporting {
                            rendered_frames: progress.rendered_frames,
                            estimated_total_frames: progress.estimated_total_frames,
                            sample_rate: progress.sample_rate,
                        };
                    }
                }
                Ok(ExportEvent::Finished(result)) => {
                    changed = true;
                    finished = Some(result);
                    break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    changed = true;
                    finished = Some(Err("WAV export worker terminated unexpectedly".to_owned()));
                    break;
                }
            }
        }

        if let Some(result) = finished {
            let output = self.export_job.take().map(|j| j.output).unwrap_or_default();
            match result {
                Ok(summary) => {
                    self.message = format!("Exported {}", output.display());
                    if let Overlay::Export(dialog) = &mut self.overlay {
                        dialog.phase = Phase::Done(summary);
                    }
                }
                Err(err) => {
                    self.message = format!("! ERROR {err}");
                    if let Overlay::Export(dialog) = &mut self.overlay {
                        dialog.phase = Phase::Error(err);
                    }
                }
            }
        }
        changed
    }
}
