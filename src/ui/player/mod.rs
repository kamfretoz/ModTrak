pub(super) mod deck;
mod deck_scope;
mod extras;
mod spectrum;
pub(in crate::ui) use spectrum::TrackerNoteDots;
pub(super) mod transport;
pub(crate) mod vfd;
pub(super) mod visualizer;

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use ratatui::{
    Frame,
    buffer::Buffer,
    layout::Rect,
    style::{Color, Modifier, Style},
    symbols,
    widgets::{Block, Borders},
};
use tachyonfx::{Effect, EffectRenderer, fx};

use super::{
    ASCII_BORDER,
    palette::{DIVIDER, ERROR, FOCUS, MUTED, PLAYING, SIGNAL_LOW, SURFACE, TEXT, WARNING},
};
use crate::{
    analysis::analyzer::{Analyzer, BANDS, Levels, MinMax, RTA_BANDS},
    app::{LevelsMode, ScopeMode, SpectrumMode, VfdMode, Visual},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignalStatus {
    Playing,
    Paused,
    Stopped,
    NoData,
}

/// Playback position is audible time, not the decoder's ahead-of-output cursor.
#[derive(Clone, Copy)]
pub struct Transport {
    pub elapsed: Duration,
    pub total: Option<Duration>,
    pub volume: f32,
    pub muted: bool,
}

#[derive(Clone)]
pub struct VisualSnapshot {
    waveform: Vec<MinMax>,
    levels: Levels,
    bands: [f32; BANDS],
    bands_lr: Box<[[f32; BANDS]; 2]>,
    rta_db: [f32; RTA_BANDS],
    history: VecDeque<Option<[f32; BANDS]>>,
    history_seq: u64,
    pub sample_rate: u32,
    has_data: bool,
}

impl VisualSnapshot {
    pub(crate) fn capture_with_history(
        analyzer: &Analyzer,
        sample_rate: u32,
        need_history: bool,
    ) -> Self {
        let waveform = analyzer.waveform(512);
        let history = if need_history {
            analyzer.history().clone()
        } else {
            VecDeque::new()
        };
        Self {
            has_data: !waveform.is_empty(),
            waveform,
            levels: analyzer.levels(),
            bands: *analyzer.bands_db(),
            bands_lr: Box::new(*analyzer.bands_lr_db()),
            rta_db: *analyzer.rta_bands_db(),
            history,
            history_seq: analyzer.history_seq(),
            sample_rate,
        }
    }
}

struct SplitSpectrumState {
    spectrum: [[f32; BANDS]; 2],
    peaks: [[f32; BANDS]; 2],
    peak_until: [[Option<Instant>; BANDS]; 2],
}

impl Default for SplitSpectrumState {
    fn default() -> Self {
        Self {
            spectrum: [[-80.0; BANDS]; 2],
            peaks: [[-80.0; BANDS]; 2],
            peak_until: [[None; BANDS]; 2],
        }
    }
}

pub struct VisualState {
    mode: Visual,
    pub frozen: bool,
    pub reduced_motion: bool,
    pub ascii: bool,
    pub safe_glyphs: bool,
    pub show_gauges: bool,
    /// Vertical scope gain set from the app; `1` is the recorded amplitude.
    pub scale: u8,
    /// Bands the Spectrum draws, already cropped from the analyzer's full range.
    pub spectrum_bands: usize,
    /// Active sub-mode inside `Visual::Scope`.
    pub scope_mode: ScopeMode,
    /// Active sub-mode inside `Visual::Spectrum`.
    pub spectrum_mode: SpectrumMode,
    /// Active sub-mode inside `Visual::Vfd`.
    pub vfd_mode: VfdMode,
    /// Active sub-mode inside `Visual::Levels`.
    pub levels_mode: LevelsMode,
    /// Selected visualization for each of the 4 Dashboard quadrants (TL, TR, BL, BR).
    pub dash_panes: [crate::persistence::DashPane; 4],
    /// Selected channel source for Spectrum/Spectrogram; `None` analyses the mix.
    pub channel: Option<usize>,
    // Boxed: the analyzer holds a 2048-frame PCM window inline.
    channel_analyzer: Option<Box<crate::analysis::analyzer::ChannelAnalyzer>>,
    snapshot: Option<VisualSnapshot>,
    spectrum: [f32; BANDS],
    peaks: [f32; BANDS],
    peak_until: Box<[Option<Instant>; BANDS]>,
    split_lr: Box<SplitSpectrumState>,
    rta_db: [f32; RTA_BANDS],
    rta_peaks: [f32; RTA_BANDS],
    rta_peak_until: [Option<Instant>; RTA_BANDS],
    levels_history: VecDeque<spectrum::LevelsSample>,
    levels_session_peak: [f32; 2],
    levels_clip_count: [u64; 2],
    fade: Option<Effect>,
    outgoing: Option<Outgoing>,
    fade_tick: Option<Instant>,
    last_tick: Option<Instant>,
    continuity: Option<u64>,
    prior_spectrum: Option<([f32; BANDS], Instant)>,
    last_bands: Option<[f32; BANDS]>,
    xy_stereo: Box<[[f32; 2]; 512]>,
    xy_len: usize,
    vfd_ballistics: vfd::VfdBallistics,
    note_dots: std::collections::VecDeque<Vec<(u8, u8, u8)>>,
    note_dots_cap: usize,
    key_tracker: crate::analysis::chroma::KeyTracker,
    demoscene_origin: Instant,
}

struct Outgoing {
    mode: Visual,
    effect: Effect,
    snapshot: VisualSnapshot,
    spectrum: [f32; BANDS],
    peaks: [f32; BANDS],
    tick: Option<Instant>,
}

impl VisualState {
    pub fn new(mode: Visual) -> Self {
        Self {
            mode,
            frozen: false,
            reduced_motion: false,
            ascii: false,
            safe_glyphs: false,
            show_gauges: true,
            snapshot: None,
            spectrum: [-80.0; BANDS],
            peaks: [-80.0; BANDS],
            peak_until: Box::new([None; BANDS]),
            split_lr: Box::default(),
            rta_db: [-80.0; RTA_BANDS],
            rta_peaks: [-80.0; RTA_BANDS],
            rta_peak_until: [None; RTA_BANDS],
            levels_history: VecDeque::with_capacity(512),
            levels_session_peak: [0.0; 2],
            levels_clip_count: [0; 2],
            scale: 1,
            spectrum_bands: BANDS,
            scope_mode: ScopeMode::Stereo,
            spectrum_mode: SpectrumMode::Combined,
            vfd_mode: VfdMode::Console,
            levels_mode: LevelsMode::Combined,
            dash_panes: crate::persistence::DashPane::DEFAULT_LAYOUT,
            channel: None,
            channel_analyzer: None,
            fade: None,
            outgoing: None,
            fade_tick: None,
            last_tick: None,
            continuity: None,
            prior_spectrum: None,
            last_bands: None,
            xy_stereo: Box::new([[0.0; 2]; 512]),
            xy_len: 0,
            vfd_ballistics: vfd::VfdBallistics::default(),
            note_dots: std::collections::VecDeque::with_capacity(256),
            note_dots_cap: 256,
            key_tracker: crate::analysis::chroma::KeyTracker::default(),
            demoscene_origin: Instant::now(),
        }
    }

    pub fn push_note_dots(&mut self, notes: &[(u8, u8, u8)]) {
        if self.frozen {
            return;
        }
        let cap = self.note_dots_cap.max(1);
        while self.note_dots.len() >= cap {
            self.note_dots.pop_front();
        }
        self.note_dots.push_back(notes.to_vec());
    }

    /// Call on each UI tick after draining PCM; frozen state retains the last displayed samples.
    pub fn update(&mut self, analyzer: &Analyzer, rate: u32, status: SignalStatus, now: Instant) {
        if self.frozen || status != SignalStatus::Playing || self.reduced_motion || self.ascii {
            self.prior_spectrum = None;
            if self.frozen || status != SignalStatus::Playing {
                return;
            }
        }
        if self
            .continuity
            .is_some_and(|epoch| epoch != analyzer.discontinuity())
        {
            self.prior_spectrum = None;
            self.last_bands = None;
        }
        self.continuity = Some(analyzer.discontinuity());
        let snapshot = VisualSnapshot::capture_with_history(
            analyzer,
            rate,
            matches!(self.mode, Visual::Spectrogram | Visual::Dash) || self.frozen,
        );
        self.apply_snapshot(snapshot, now);
        self.xy_len = analyzer.fill_recent_stereo(&mut *self.xy_stereo);
    }

    /// Updates `VisualState` from a `modtrak-dsp` triple-buffered `VisualFrame` without
    /// running FFTs or cloning `VecDeque`s on the UI thread when not needed.
    pub fn update_from_frame(
        &mut self,
        frame: &crate::analysis::worker::VisualFrame,
        status: SignalStatus,
        now: Instant,
    ) {
        if self.frozen || status != SignalStatus::Playing || self.reduced_motion || self.ascii {
            self.prior_spectrum = None;
            if self.frozen || status != SignalStatus::Playing {
                return;
            }
        }
        if self
            .continuity
            .is_some_and(|epoch| epoch != frame.discontinuity)
        {
            self.prior_spectrum = None;
            self.last_bands = None;
            self.levels_history.clear();
            self.levels_session_peak = [0.0; 2];
            self.levels_clip_count = [0; 2];
            self.key_tracker.reset();
        }
        self.continuity = Some(frame.discontinuity);

        let mut snapshot = self.snapshot.take().unwrap_or_else(|| VisualSnapshot {
            waveform: Vec::with_capacity(512),
            levels: frame.levels,
            bands: frame.bands_db,
            bands_lr: Box::new(frame.bands_lr_db),
            rta_db: frame.rta_db,
            history: VecDeque::new(),
            history_seq: frame.history_seq,
            sample_rate: frame.sample_rate,
            has_data: frame.has_data,
        });
        snapshot.waveform.clear();
        snapshot.waveform.extend_from_slice(&frame.waveform);
        snapshot.levels = frame.levels;
        snapshot.bands = frame.bands_db;
        *snapshot.bands_lr = frame.bands_lr_db;
        snapshot.rta_db = frame.rta_db;
        snapshot.sample_rate = frame.sample_rate;
        snapshot.has_data = frame.has_data;
        let need_history = self.mode == Visual::Spectrogram
            || (self.mode == Visual::Dash
                && self
                    .dash_panes
                    .iter()
                    .any(|p| matches!(p, crate::persistence::DashPane::Spectrogram)))
            || self.frozen;
        if need_history {
            if snapshot.history_seq != frame.history_seq
                || snapshot.history.len() != frame.history.len()
            {
                snapshot.history.clear();
                snapshot.history.extend(frame.history.iter().copied());
                snapshot.history_seq = frame.history_seq;
            }
        } else if !snapshot.history.is_empty() {
            snapshot.history.clear();
            snapshot.history_seq = 0;
        }
        self.apply_snapshot(snapshot, now);
        self.xy_len = frame.xy_len.min(self.xy_stereo.len());
        self.xy_stereo[..self.xy_len].copy_from_slice(&frame.xy_stereo[..self.xy_len]);
    }

    fn apply_snapshot(&mut self, snapshot: VisualSnapshot, now: Instant) {
        if self.channel.is_some() {
            // The channel analyzer owns `spectrum`/`peaks`/history while a source is isolated.
            self.last_tick = Some(now);
            self.snapshot = Some(snapshot);
            return;
        }
        if self.mode == Visual::Spectrum
            && !self.reduced_motion
            && !self.ascii
            && self.prior_spectrum.is_none()
            && self.last_bands.as_ref().is_some_and(|last| {
                last.iter()
                    .zip(snapshot.bands)
                    .any(|(old, new)| *old > new + 1.0 && *old > -80.0)
            })
        {
            self.prior_spectrum = Some((self.spectrum, now));
        }
        self.last_bands = Some(snapshot.bands);
        let elapsed = self
            .last_tick
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
        decay_spectrum_bands(
            &snapshot.bands,
            &mut self.spectrum,
            &mut self.peaks,
            &mut self.peak_until,
            elapsed,
            now,
        );
        for ch in 0..2 {
            decay_spectrum_bands(
                &snapshot.bands_lr[ch],
                &mut self.split_lr.spectrum[ch],
                &mut self.split_lr.peaks[ch],
                &mut self.split_lr.peak_until[ch],
                elapsed,
                now,
            );
        }
        decay_spectrum_bands(
            &snapshot.rta_db,
            &mut self.rta_db,
            &mut self.rta_peaks,
            &mut self.rta_peak_until,
            elapsed,
            now,
        );
        // Record real timestamped Levels samples for the Stereo Level History graph.
        if snapshot.has_data || snapshot.levels.peak[0] > 0.0 || snapshot.levels.peak[1] > 0.0 {
            const MAX_HISTORY_AGE: Duration = Duration::from_secs(60);
            const MAX_HISTORY_SAMPLES: usize = 600;
            while self
                .levels_history
                .front()
                .is_some_and(|s| now.saturating_duration_since(s.at) > MAX_HISTORY_AGE)
            {
                self.levels_history.pop_front();
            }
            if self.levels_history.len() >= MAX_HISTORY_SAMPLES {
                self.levels_history.pop_front();
            }
            self.levels_history.push_back(spectrum::LevelsSample {
                at: now,
                levels: snapshot.levels,
            });
            for ch in 0..2 {
                self.levels_session_peak[ch] =
                    self.levels_session_peak[ch].max(snapshot.levels.peak[ch]);
                if snapshot.levels.clipping[ch] {
                    self.levels_clip_count[ch] = self.levels_clip_count[ch].saturating_add(1);
                }
            }
        }
        self.last_tick = Some(now);
        self.snapshot = Some(snapshot);
    }

    /// Analyses one channel tap. `None` restores the master mix on the next frame.
    pub fn update_channel(&mut self, tap: Option<&[f32]>, rate: u32, now: Instant) {
        let Some(tap) = tap.filter(|tap| !tap.is_empty()) else {
            if self.channel.take().is_some() {
                self.reset();
            }
            return;
        };
        // Rebuild only when absent or the output sample rate changed.
        let need_rebuild = self
            .channel_analyzer
            .as_ref()
            .is_none_or(|a| a.sample_rate() != rate);
        if need_rebuild {
            match crate::analysis::analyzer::ChannelAnalyzer::new(rate) {
                Ok(new_analyzer) => {
                    self.channel_analyzer = Some(Box::new(new_analyzer));
                }
                Err(_) => {
                    self.channel_analyzer = None;
                    if self.channel.take().is_some() {
                        self.reset();
                    }
                    return;
                }
            }
        }
        let Some(analyzer) = self.channel_analyzer.as_mut() else {
            return;
        };
        analyzer.ingest(tap);
        let bands = *analyzer.bands_db();
        let elapsed = self
            .last_tick
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
        decay_spectrum_bands(
            &bands,
            &mut self.spectrum,
            &mut self.peaks,
            &mut self.peak_until,
            elapsed,
            now,
        );
        self.last_tick = Some(now);
    }

    /// Spectrogram history for the active source: the isolated channel, or the mix.
    fn channel_history<'a>(
        &'a self,
        data: &'a VisualSnapshot,
    ) -> &'a VecDeque<Option<[f32; BANDS]>> {
        match self.channel.and(self.channel_analyzer.as_ref()) {
            Some(analyzer) => analyzer.history(),
            None => &data.history,
        }
    }

    fn channel_history_seq(&self, data: &VisualSnapshot) -> u64 {
        match self.channel.and(self.channel_analyzer.as_ref()) {
            Some(analyzer) => analyzer.history_seq(),
            None => data.history_seq,
        }
    }

    pub fn xy_samples(&self) -> &[[f32; 2]] {
        &self.xy_stereo[..self.xy_len]
    }

    pub fn has_signal(&self) -> bool {
        self.snapshot.as_ref().is_some_and(|s| s.has_data)
    }

    pub fn telemetry(&self) -> Option<(u32, f32, bool)> {
        let data = self.snapshot.as_ref().filter(|s| s.has_data)?;
        let peak_amp = data.levels.peak[0].max(data.levels.peak[1]);
        let peak_db = crate::analysis::amplitude_to_db(peak_amp);
        let clipping = data.levels.clipping[0] || data.levels.clipping[1];
        Some((data.sample_rate, peak_db, clipping))
    }

    pub fn set_frozen(&mut self, frozen: bool) {
        if frozen {
            self.prior_spectrum = None;
        }
        if self.frozen && !frozen {
            self.reset();
        }
        self.frozen = frozen;
    }

    pub fn reset(&mut self) {
        self.snapshot = None;
        self.spectrum = [-80.0; BANDS];
        self.peaks = [-80.0; BANDS];
        self.peak_until.fill(None);
        *self.split_lr = SplitSpectrumState::default();
        self.rta_db = [-80.0; RTA_BANDS];
        self.rta_peaks = [-80.0; RTA_BANDS];
        self.rta_peak_until = [None; RTA_BANDS];
        self.levels_history.clear();
        self.levels_session_peak = [0.0; 2];
        self.levels_clip_count = [0; 2];
        self.note_dots.clear();
        self.key_tracker.reset();
        self.last_tick = None;
        self.fade_tick = None;
        self.outgoing = None;
        self.prior_spectrum = None;
        self.last_bands = None;
        self.continuity = None;
        self.xy_len = 0;
        self.vfd_ballistics.reset();
        self.fade = None;
        if let Some(analyzer) = self.channel_analyzer.as_mut() {
            analyzer.reset();
        }
    }

    pub fn bands_and_peaks(&self) -> (&[f32; BANDS], &[f32; BANDS]) {
        (&self.spectrum, &self.peaks)
    }

    pub fn mini_eq(&self, status: SignalStatus) -> Option<[f32; 5]> {
        if status != SignalStatus::Playing || self.frozen || self.reduced_motion || self.ascii {
            return None;
        }
        if !self.has_signal() {
            return None;
        }
        if self.spectrum.iter().all(|value| *value <= -79.5) {
            return None;
        }
        let mut out = [0.0_f32; 5];
        for (bin, slot) in out.iter_mut().enumerate() {
            let start = bin * BANDS / 5;
            let end = ((bin + 1) * BANDS / 5).max(start + 1).min(BANDS);
            let sum: f32 = self.spectrum[start..end].iter().copied().sum();
            let avg_db = sum / (end - start) as f32;
            *slot = ((avg_db + 60.0) / 60.0).clamp(0.0, 1.0);
        }
        Some(out)
    }

    pub const fn mode(&self) -> Visual {
        self.mode
    }

    pub fn set_mode(&mut self, mode: Visual) {
        if self.mode != mode {
            let previous = self.mode;
            self.mode = mode;
            if mode != Visual::Spectrum {
                self.prior_spectrum = None;
                self.last_bands = None;
            }
            let animate = !self.reduced_motion
                && !self.ascii
                && !self.frozen
                && self.snapshot.as_ref().is_some_and(|data| data.has_data);
            self.outgoing = if animate {
                self.snapshot.clone().map(|snapshot| Outgoing {
                    mode: previous,
                    effect: fx::fade_to_fg(SURFACE, 150),
                    snapshot,
                    spectrum: self.spectrum,
                    peaks: self.peaks,
                    tick: None,
                })
            } else {
                None
            };
            self.fade = if animate {
                Some(fx::fade_from_fg(SURFACE, 150))
            } else {
                None
            };
            self.fade_tick = None;
        }
    }

    pub(super) fn render_outgoing(&mut self, frame: &mut Frame<'_>, plot: Rect, now: Instant) {
        if self.reduced_motion || self.ascii || self.frozen {
            self.outgoing = None;
        }
        let Some(outgoing) = &mut self.outgoing else {
            return;
        };
        let data = &outgoing.snapshot;
        let xy = &self.xy_stereo[..self.xy_len];
        let mut buffer = Buffer::empty(plot);
        match outgoing.mode {
            Visual::Vfd => {}
            Visual::Scope => spectrum::scope(
                &mut buffer,
                plot,
                &data.waveform,
                data.sample_rate,
                self.ascii,
                self.safe_glyphs,
                self.scale,
                None,
            ),
            Visual::Spectrum => {
                if self.channel.is_none() {
                    match self.spectrum_mode {
                        SpectrumMode::StereoSplit => spectrum::spectrum_split(
                            &mut buffer,
                            plot,
                            &self.split_lr.spectrum,
                            &self.split_lr.peaks,
                            data.sample_rate,
                            self.ascii,
                            self.spectrum_bands,
                        ),
                        SpectrumMode::Combined => {
                            let _ = spectrum::spectrum(
                                &mut buffer,
                                plot,
                                &outgoing.spectrum,
                                &outgoing.peaks,
                                None,
                                data.sample_rate,
                                self.ascii,
                                self.spectrum_bands,
                                None,
                            );
                        }
                    }
                } else {
                    let _ = spectrum::spectrum(
                        &mut buffer,
                        plot,
                        &outgoing.spectrum,
                        &outgoing.peaks,
                        None,
                        data.sample_rate,
                        self.ascii,
                        self.spectrum_bands,
                        None,
                    );
                }
            }
            Visual::OctaveRta => spectrum::rta(
                &mut buffer,
                plot,
                &self.rta_db,
                &self.rta_peaks,
                self.ascii,
                self.safe_glyphs,
            ),
            Visual::Spectrogram => spectrum::spectrogram(
                &mut buffer,
                plot,
                &data.history,
                data.history_seq,
                data.sample_rate,
                self.ascii,
                None,
            ),
            Visual::Levels => spectrum::levels_with_history(
                &mut buffer,
                plot,
                data.levels,
                &self.levels_history,
                self.levels_session_peak,
                self.levels_clip_count,
                self.levels_mode,
                self.ascii,
                self.safe_glyphs,
            ),
            Visual::Goniometer => spectrum::goniometer(
                &mut buffer,
                plot,
                xy,
                data.levels,
                self.ascii,
                self.safe_glyphs,
                None,
            ),
            Visual::NoteDots => spectrum::note_dots(
                &mut buffer,
                plot,
                &self.note_dots,
                self.reduced_motion,
                self.ascii,
                self.safe_glyphs,
            ),
            Visual::Keyboard | Visual::Chromagram | Visual::AnalogVu | Visual::Demoscene => {}
            Visual::Dash => render_dash(
                &mut buffer,
                plot,
                data,
                xy,
                &outgoing.spectrum,
                &outgoing.peaks,
                &self.rta_db,
                &self.rta_peaks,
                &self.levels_history,
                self.levels_session_peak,
                self.levels_clip_count,
                &self.note_dots,
                self.dash_panes,
                self.ascii,
                self.safe_glyphs,
                self.scale,
                self.spectrum_bands,
                self.reduced_motion,
                None,
            ),
        }
        let delta = outgoing
            .tick
            .map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
        outgoing.tick = Some(now);
        outgoing.effect.process(delta.into(), &mut buffer, plot);
        if outgoing.effect.done() {
            self.outgoing = None;
            return;
        }
        for y in plot.y..plot.bottom() {
            for x in plot.x..plot.right() {
                let Some(old) = buffer.cell((x, y)) else {
                    continue;
                };
                if old.symbol() != " "
                    && let Some(cell) = frame
                        .buffer_mut()
                        .cell_mut((x, y))
                        .filter(|cell| cell.symbol() == " ")
                {
                    cell.set_symbol(old.symbol()).set_fg(old.fg);
                }
            }
        }
    }

    pub fn render(
        &mut self,
        frame: &mut Frame<'_>,
        area: Rect,
        status: SignalStatus,
        transport: Transport,
        now: Instant,
    ) {
        if area.width == 0 || area.height == 0 {
            return;
        }
        let border = area.width >= 20 && area.height >= 4;
        let label = if self.frozen { " FROZEN" } else { "" };
        let mode_label = if area.width < 30 {
            match self.mode {
                Visual::Vfd => "VFD",
                Visual::Scope => "SCOPE",
                Visual::Spectrum => "SPECTRUM",
                Visual::OctaveRta => "RTA",
                Visual::Spectrogram => "SPECTRO",
                Visual::Levels => "LEVELS",
                Visual::Goniometer => "GONIO",
                Visual::NoteDots => "PITCH",
                Visual::Keyboard => "KEYS",
                Visual::Chromagram => "CHROMA",
                Visual::AnalogVu => "VU",
                Visual::Demoscene => "DEMO",
                Visual::Dash => "DASH",
            }
        } else {
            self.mode.label()
        };
        let block = Block::default()
            .borders(if border { Borders::ALL } else { Borders::NONE })
            .border_style(
                Style::default()
                    .fg(if self.ascii { Color::Reset } else { FOCUS })
                    .add_modifier(Modifier::BOLD),
            )
            .title(format!(" {mode_label}{label} "));
        let block = if self.ascii {
            block.border_set(ASCII_BORDER)
        } else {
            block.border_set(symbols::border::ROUNDED)
        };
        let body = block.inner(area);
        frame.render_widget(block, area);
        if body.height == 0 {
            return;
        }
        if status != SignalStatus::Playing {
            self.clear_transitions();
        }
        let show_gauges = self.show_gauges && area.height >= 4;
        if show_gauges {
            let gauges = Rect {
                y: body.bottom().saturating_sub(1),
                height: 1,
                ..body
            };
            spectrum::transport(frame.buffer_mut(), gauges, transport, self.ascii);
        }
        let plot = Rect {
            height: body.height.saturating_sub(u16::from(show_gauges)),
            ..body
        };
        self.render_active_plot(frame, plot, status, now, None);
    }

    pub(super) fn clear_transitions(&mut self) {
        self.outgoing = None;
        self.prior_spectrum = None;
    }

    pub(super) fn render_vfd_plot(
        &mut self,
        plot: Rect,
        telemetry: &vfd::VfdTelemetry<'_>,
        now: Instant,
        gfx: Option<&mut super::PixelTarget<'_>>,
    ) -> bool {
        let levels = self
            .snapshot
            .as_ref()
            .filter(|data| data.has_data && telemetry.status != SignalStatus::NoData)
            .map_or_else(Levels::default, |data| data.levels);
        let xy = if self.snapshot.is_some() && telemetry.status != SignalStatus::NoData {
            &self.xy_stereo[..self.xy_len]
        } else {
            &[][..]
        };
        if !self.frozen {
            self.vfd_ballistics
                .update(levels, &self.spectrum, xy, telemetry, now);
        }
        let waveform = self
            .snapshot
            .as_ref()
            .filter(|data| data.has_data && telemetry.status != SignalStatus::NoData)
            .map_or(&[][..], |data| data.waveform.as_slice());
        let Some(target) = gfx else {
            return false;
        };
        let frame = vfd::VfdFrame {
            bands: &self.spectrum,
            peaks: &self.peaks,
            waveform,
            levels,
            bal: &self.vfd_ballistics,
            tel: telemetry,
        };
        vfd::render_vfd(plot, &frame, target)
    }

    pub(crate) fn export_vfd_postcard_png(
        &self,
        telemetry: &vfd::VfdTelemetry<'_>,
        theme: crate::persistence::Theme,
        width: u32,
        height: u32,
        path: &std::path::Path,
    ) -> std::io::Result<()> {
        let levels = self
            .snapshot
            .as_ref()
            .filter(|data| data.has_data && telemetry.status != SignalStatus::NoData)
            .map_or_else(Levels::default, |data| data.levels);
        let waveform = self
            .snapshot
            .as_ref()
            .filter(|data| data.has_data && telemetry.status != SignalStatus::NoData)
            .map_or(&[][..], |data| data.waveform.as_slice());
        let frame = vfd::VfdFrame {
            bands: &self.spectrum,
            peaks: &self.peaks,
            waveform,
            levels,
            bal: &self.vfd_ballistics,
            tel: telemetry,
        };
        vfd::render_vfd_postcard_png(&frame, theme, width, height, path)
    }

    pub(super) fn render_active_plot(
        &mut self,
        frame: &mut Frame<'_>,
        plot: Rect,
        status: SignalStatus,
        now: Instant,
        gfx: Option<&mut super::PixelTarget<'_>>,
    ) {
        let Some(data) = self
            .snapshot
            .as_ref()
            .filter(|data| data.has_data && status != SignalStatus::NoData)
        else {
            return;
        };
        let xy = &self.xy_stereo[..self.xy_len];

        match self.mode {
            Visual::Vfd => {}
            Visual::Scope => spectrum::scope(
                frame.buffer_mut(),
                plot,
                &data.waveform,
                data.sample_rate,
                self.ascii,
                self.safe_glyphs,
                self.scale,
                gfx,
            ),
            Visual::Spectrum => {
                if self.channel.is_none() && self.spectrum_mode == SpectrumMode::StereoSplit {
                    spectrum::spectrum_split(
                        frame.buffer_mut(),
                        plot,
                        &self.split_lr.spectrum,
                        &self.split_lr.peaks,
                        data.sample_rate,
                        self.ascii,
                        self.spectrum_bands,
                    );
                } else {
                    if self.reduced_motion
                        || self.ascii
                        || self.frozen
                        || status != SignalStatus::Playing
                    {
                        self.prior_spectrum = None;
                    }
                    let trail = if let Some((previous, started)) = self.prior_spectrum {
                        let elapsed = now.saturating_duration_since(started);
                        if elapsed >= Duration::from_millis(150) {
                            self.prior_spectrum = None;
                            None
                        } else {
                            Some((previous, elapsed))
                        }
                    } else {
                        None
                    };
                    let trail_ref = trail.as_ref().map(|(prev, el)| (prev, *el));
                    let rendered_kitty = spectrum::spectrum(
                        frame.buffer_mut(),
                        plot,
                        &self.spectrum,
                        &self.peaks,
                        trail_ref,
                        data.sample_rate,
                        self.ascii,
                        self.spectrum_bands,
                        gfx,
                    );
                    if !rendered_kitty && let Some((previous, elapsed)) = trail {
                        spectrum::spectrum_trail(
                            frame.buffer_mut(),
                            plot,
                            &previous,
                            &self.spectrum,
                            elapsed,
                        );
                    }
                }
            }
            Visual::OctaveRta => spectrum::rta(
                frame.buffer_mut(),
                plot,
                &self.rta_db,
                &self.rta_peaks,
                self.ascii,
                self.safe_glyphs,
            ),
            Visual::Spectrogram => spectrum::spectrogram(
                frame.buffer_mut(),
                plot,
                self.channel_history(data),
                self.channel_history_seq(data),
                data.sample_rate,
                self.ascii,
                gfx,
            ),
            Visual::Levels => spectrum::levels_with_history(
                frame.buffer_mut(),
                plot,
                data.levels,
                &self.levels_history,
                self.levels_session_peak,
                self.levels_clip_count,
                self.levels_mode,
                self.ascii,
                self.safe_glyphs,
            ),
            Visual::Goniometer => spectrum::goniometer(
                frame.buffer_mut(),
                plot,
                xy,
                data.levels,
                self.ascii,
                self.safe_glyphs,
                gfx,
            ),
            Visual::NoteDots => {
                self.note_dots_cap = usize::from(plot.width).max(128);
                spectrum::note_dots(
                    frame.buffer_mut(),
                    plot,
                    &self.note_dots,
                    self.reduced_motion,
                    self.ascii,
                    self.safe_glyphs,
                );
            }
            Visual::Keyboard => {
                let latest: Vec<(u8, u8)> = self
                    .note_dots
                    .back()
                    .map(|row| row.iter().map(|&(ch, pitch, _)| (pitch, ch)).collect())
                    .unwrap_or_default();
                extras::render_keyboard(frame.buffer_mut(), plot, &latest, self.ascii);
            }
            Visual::Chromagram => {
                let chroma =
                    crate::analysis::chroma::chroma_from_bands_db(&self.spectrum, data.sample_rate);
                if !self.frozen {
                    self.key_tracker.push(&chroma);
                }
                let key_est = self.key_tracker.estimate();
                extras::render_chromagram(
                    frame.buffer_mut(),
                    plot,
                    &chroma,
                    key_est.as_deref(),
                    self.ascii,
                );
            }
            Visual::AnalogVu => {
                extras::render_analog_vu(
                    frame.buffer_mut(),
                    plot,
                    data.levels,
                    self.levels_session_peak,
                    self.ascii,
                );
            }
            Visual::Demoscene => {
                let phase = now.saturating_duration_since(self.demoscene_origin).as_secs_f32();
                extras::render_demoscene(
                    frame.buffer_mut(),
                    plot,
                    &self.spectrum,
                    data.levels,
                    phase,
                    self.reduced_motion,
                    self.ascii,
                );
            }
            Visual::Dash => render_dash(
                frame.buffer_mut(),
                plot,
                data,
                xy,
                &self.spectrum,
                &self.peaks,
                &self.rta_db,
                &self.rta_peaks,
                &self.levels_history,
                self.levels_session_peak,
                self.levels_clip_count,
                &self.note_dots,
                self.dash_panes,
                self.ascii,
                self.safe_glyphs,
                self.scale,
                self.spectrum_bands,
                self.reduced_motion,
                gfx,
            ),
        }

        if self.reduced_motion || self.ascii || self.frozen || status != SignalStatus::Playing {
            self.fade = None;
        }
        if let Some(effect) = &mut self.fade {
            let delta = self
                .fade_tick
                .map_or(Duration::ZERO, |last| now.saturating_duration_since(last));
            self.fade_tick = Some(now);
            frame.render_effect(effect, plot, delta.into());
            if effect.done() {
                self.fade = None;
            }
        }
        self.render_outgoing(frame, plot, now);
    }
}

/// Isolated channel trace; the caller supplies the engine's real channel tap.
pub(super) fn scope_mono(
    buf: &mut ratatui::buffer::Buffer,
    area: Rect,
    samples: &[f32],
    ascii: bool,
    safe_glyphs: bool,
    scale: u8,
) {
    spectrum::scope_mono(buf, area, samples, ascii, safe_glyphs, scale);
}

pub(super) fn midi_histogram(
    buf: &mut ratatui::buffer::Buffer,
    area: Rect,
    notes: &crate::audio::midi::score::midi::MidiTimeline,
    now_secs: f64,
    playing: bool,
    ascii: bool,
) {
    spectrum::midi_histogram(buf, area, notes, now_secs, playing, ascii);
}

pub(super) fn cell(
    buf: &mut ratatui::buffer::Buffer,
    area: Rect,
    x: u16,
    y: u16,
    symbol: &str,
    color: Color,
    ascii: bool,
) {
    if x < area.width
        && y < area.height
        && let Some(cell) = buf.cell_mut((area.x + x, area.y + y))
    {
        cell.set_symbol(symbol)
            .set_style(Style::default().fg(if ascii { Color::Reset } else { color }));
    }
}

pub(super) const fn intensity(value: f32) -> f32 {
    (value + 80.0) / 80.0
}
pub(super) const fn warning() -> Color {
    WARNING
}

pub(super) fn dash_header_hits(
    area: Rect,
    panes: [crate::persistence::DashPane; 4],
) -> Vec<(Rect, usize)> {
    let mut hits = Vec::with_capacity(4);
    if area.width < 50 || area.height < 10 {
        return hits;
    }
    let div_x = area.x + area.width / 2;
    if area.width < 80 || area.height < 16 {
        let left_w = div_x.saturating_sub(area.x);
        let right_w = area.right().saturating_sub(div_x + 1);
        let w0 = (panes[0].label().len() as u16).min(left_w.saturating_sub(1));
        let w1 = (panes[1].label().len() as u16).min(right_w.saturating_sub(1));
        hits.push((Rect::new(area.x + 1, area.y, w0, 1), 0));
        hits.push((Rect::new(div_x + 2, area.y, w1, 1), 1));
        return hits;
    }
    let div_y = area.y + area.height / 2;
    let lw = div_x.saturating_sub(area.x);
    let rw = area.right().saturating_sub(div_x + 1);
    hits.push((
        Rect::new(
            area.x + 1,
            area.y,
            (panes[0].label().len() as u16).min(lw.saturating_sub(2)),
            1,
        ),
        0,
    ));
    hits.push((
        Rect::new(
            div_x + 2,
            area.y,
            (panes[1].label().len() as u16).min(rw.saturating_sub(2)),
            1,
        ),
        1,
    ));
    let bl_lbl_w = (panes[2].label().len() as u16 + 2).min(lw.saturating_sub(2));
    let br_lbl_w = (panes[3].label().len() as u16 + 2).min(rw.saturating_sub(2));
    if lw >= bl_lbl_w + 2 {
        hits.push((Rect::new(area.x + 1, div_y, bl_lbl_w, 1), 2));
    }
    if rw >= br_lbl_w + 2 {
        hits.push((Rect::new(div_x + 2, div_y, br_lbl_w, 1), 3));
    }
    hits
}

#[allow(clippy::too_many_arguments)]
fn render_dash_pane(
    pane: crate::persistence::DashPane,
    buf: &mut Buffer,
    area: Rect,
    data: &VisualSnapshot,
    xy: &[[f32; 2]],
    spectrum_bands_db: &[f32; BANDS],
    spectrum_peaks_db: &[f32; BANDS],
    rta_db: &[f32; RTA_BANDS],
    rta_peaks: &[f32; RTA_BANDS],
    levels_history: &VecDeque<spectrum::LevelsSample>,
    levels_session_peak: [f32; 2],
    levels_clip_count: [u64; 2],
    note_dots: &VecDeque<Vec<(u8, u8, u8)>>,
    ascii: bool,
    safe_glyphs: bool,
    scale: u8,
    spectrum_bands: usize,
    reduced_motion: bool,
    gfx: Option<&mut super::PixelTarget<'_>>,
) {
    use crate::persistence::DashPane;
    match pane {
        DashPane::Scope => spectrum::scope(
            buf,
            area,
            &data.waveform,
            data.sample_rate,
            ascii,
            safe_glyphs,
            scale,
            gfx,
        ),
        DashPane::Spectrum => {
            let _ = spectrum::spectrum(
                buf,
                area,
                spectrum_bands_db,
                spectrum_peaks_db,
                None,
                data.sample_rate,
                ascii,
                spectrum_bands,
                gfx,
            );
        }
        DashPane::OctaveRta => spectrum::rta(buf, area, rta_db, rta_peaks, ascii, safe_glyphs),
        DashPane::Spectrogram => spectrum::spectrogram(
            buf,
            area,
            &data.history,
            data.history_seq,
            data.sample_rate,
            ascii,
            gfx,
        ),
        DashPane::Levels => spectrum::levels_with_history(
            buf,
            area,
            data.levels,
            levels_history,
            levels_session_peak,
            levels_clip_count,
            LevelsMode::Combined,
            ascii,
            safe_glyphs,
        ),
        DashPane::Goniometer => {
            spectrum::goniometer(buf, area, xy, data.levels, ascii, safe_glyphs, gfx);
        }
        DashPane::PitchRoll => {
            spectrum::note_dots(buf, area, note_dots, reduced_motion, ascii, safe_glyphs);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn render_dash(
    buf: &mut Buffer,
    area: Rect,
    data: &VisualSnapshot,
    xy: &[[f32; 2]],
    spectrum_bands_db: &[f32; BANDS],
    spectrum_peaks_db: &[f32; BANDS],
    rta_db: &[f32; RTA_BANDS],
    rta_peaks: &[f32; RTA_BANDS],
    levels_history: &VecDeque<spectrum::LevelsSample>,
    levels_session_peak: [f32; 2],
    levels_clip_count: [u64; 2],
    note_dots: &VecDeque<Vec<(u8, u8, u8)>>,
    panes: [crate::persistence::DashPane; 4],
    ascii: bool,
    safe_glyphs: bool,
    scale: u8,
    spectrum_bands: usize,
    reduced_motion: bool,
    mut gfx: Option<&mut super::PixelTarget<'_>>,
) {
    use super::GraphicSlot;
    const DASH_SLOTS: [GraphicSlot; 4] = [
        GraphicSlot::DashPane0,
        GraphicSlot::DashPane1,
        GraphicSlot::DashPane2,
        GraphicSlot::DashPane3,
    ];
    let allow_kitty = !ascii && gfx.as_ref().is_some_and(|t| t.kitty_support.is_kitty());
    let orig_slot = gfx.as_ref().map(|t| (t.slot, t.budget_div));
    if area.width < 50 || area.height < 10 {
        let msg = format!(
            "Terminal too small for Dashboard (need 50x10, got {}x{})",
            area.width, area.height
        );
        let x = area.x + area.width.saturating_sub(msg.len() as u16) / 2;
        let y = area.y + area.height / 2;
        buf.set_stringn(
            x,
            y,
            &msg,
            usize::from(area.width),
            Style::default().fg(if ascii { Color::Reset } else { MUTED }),
        );
        return;
    }
    let div_style = Style::default().fg(if ascii { Color::Reset } else { DIVIDER });
    let hdr_style = Style::default().fg(if ascii { Color::Reset } else { MUTED });
    let v_line = if ascii { "|" } else { "│" };
    let h_line = if ascii { "-" } else { "─" };
    let cross = if ascii { "+" } else { "┼" };
    let div_x = area.x + area.width / 2;

    let inset = |r: Rect, skip_top: u16| {
        let hpad = u16::from(r.width >= 6);
        Rect::new(
            r.x.saturating_add(hpad),
            r.y.saturating_add(skip_top),
            r.width.saturating_sub(hpad.saturating_mul(2)),
            r.height.saturating_sub(skip_top),
        )
    };

    if area.width < 80 || area.height < 16 {
        for y in area.y..area.bottom() {
            buf.set_stringn(div_x, y, v_line, 1, div_style);
        }
        let left = Rect::new(area.x, area.y, div_x - area.x, area.height);
        let right = Rect::new(
            div_x + 1,
            area.y,
            area.right().saturating_sub(div_x + 1),
            area.height,
        );
        buf.set_stringn(
            left.x + 1,
            left.y,
            panes[0].label(),
            usize::from(left.width.saturating_sub(2)),
            hdr_style,
        );
        buf.set_stringn(
            right.x + 1,
            right.y,
            panes[1].label(),
            usize::from(right.width.saturating_sub(2)),
            hdr_style,
        );
        for (idx, (pane, rect)) in [(panes[0], inset(left, 1)), (panes[1], inset(right, 1))]
            .into_iter()
            .enumerate()
        {
            let pane_gfx = if allow_kitty && let Some(t) = gfx.as_deref_mut() {
                t.slot = DASH_SLOTS[idx];
                t.budget_div = 2;
                Some(t)
            } else {
                None
            };
            render_dash_pane(
                pane,
                buf,
                rect,
                data,
                xy,
                spectrum_bands_db,
                spectrum_peaks_db,
                rta_db,
                rta_peaks,
                levels_history,
                levels_session_peak,
                levels_clip_count,
                note_dots,
                ascii,
                safe_glyphs,
                scale,
                spectrum_bands,
                reduced_motion,
                pane_gfx,
            );
        }
        if let (Some(t), Some((slot, div))) = (gfx, orig_slot) {
            t.slot = slot;
            t.budget_div = div;
        }
        return;
    }

    let div_y = area.y + area.height / 2;
    for y in area.y..area.bottom() {
        buf.set_stringn(div_x, y, v_line, 1, div_style);
    }
    for x in area.x..area.right() {
        let sym = if x == div_x { cross } else { h_line };
        buf.set_stringn(x, div_y, sym, 1, div_style);
    }
    let tl = Rect::new(area.x, area.y, div_x - area.x, div_y - area.y);
    let tr = Rect::new(
        div_x + 1,
        area.y,
        area.right().saturating_sub(div_x + 1),
        div_y - area.y,
    );
    let bl = Rect::new(
        area.x,
        div_y + 1,
        div_x - area.x,
        area.bottom().saturating_sub(div_y + 1),
    );
    let br = Rect::new(
        div_x + 1,
        div_y + 1,
        area.right().saturating_sub(div_x + 1),
        area.bottom().saturating_sub(div_y + 1),
    );

    buf.set_stringn(
        tl.x + 1,
        tl.y,
        panes[0].label(),
        usize::from(tl.width.saturating_sub(2)),
        hdr_style,
    );
    buf.set_stringn(
        tr.x + 1,
        tr.y,
        panes[1].label(),
        usize::from(tr.width.saturating_sub(2)),
        hdr_style,
    );
    // Embed bottom-row titles directly into the horizontal divider to avoid crowding the plots.
    let bl_lbl = format!(" {} ", panes[2].label());
    if bl.width >= bl_lbl.len() as u16 + 2 {
        buf.set_stringn(
            bl.x + 1,
            div_y,
            &bl_lbl,
            usize::from(bl.width.saturating_sub(2)),
            hdr_style,
        );
    }
    let br_lbl = format!(" {} ", panes[3].label());
    if br.width >= br_lbl.len() as u16 + 2 {
        buf.set_stringn(
            br.x + 1,
            div_y,
            &br_lbl,
            usize::from(br.width.saturating_sub(2)),
            hdr_style,
        );
    }

    for (idx, (pane, rect)) in [
        (panes[0], inset(tl, 1)),
        (panes[1], inset(tr, 1)),
        (panes[2], inset(bl, 0)),
        (panes[3], inset(br, 0)),
    ]
    .into_iter()
    .enumerate()
    {
        let pane_gfx = if allow_kitty && let Some(t) = gfx.as_deref_mut() {
            t.slot = DASH_SLOTS[idx];
            t.budget_div = 4;
            Some(t)
        } else {
            None
        };
        render_dash_pane(
            pane,
            buf,
            rect,
            data,
            xy,
            spectrum_bands_db,
            spectrum_peaks_db,
            rta_db,
            rta_peaks,
            levels_history,
            levels_session_peak,
            levels_clip_count,
            note_dots,
            ascii,
            safe_glyphs,
            scale,
            spectrum_bands,
            reduced_motion,
            pane_gfx,
        );
    }
    if let (Some(t), Some((slot, div))) = (gfx, orig_slot) {
        t.slot = slot;
        t.budget_div = div;
    }
}

fn decay_spectrum_bands<const N: usize>(
    src: &[f32; N],
    spectrum: &mut [f32; N],
    peaks: &mut [f32; N],
    peak_until: &mut [Option<Instant>; N],
    elapsed: Duration,
    now: Instant,
) {
    for band in 0..N {
        let value = src[band];
        spectrum[band] = value
            .max(spectrum[band] - 400.0 * elapsed.as_secs_f32())
            .max(-80.0);
        if value >= peaks[band] {
            peaks[band] = value;
            peak_until[band] = now.checked_add(Duration::from_millis(300));
        } else if peak_until[band].is_none_or(|until| now >= until) {
            peaks[band] = peaks[band].min(spectrum[band]).max(-80.0);
        }
    }
}
