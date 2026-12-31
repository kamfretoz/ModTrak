use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

use ratatui::layout::Rect;

use super::{ActiveTab, App, Focus, Overlay};
use crate::{
    audio::midi::score::midi::MidiTimeline,
    audio::tracker::{TrackerCursor, TrackerRequest, TrackerViewport},
    audio::{Snapshot, State, Track},
    library::import::{is_chip_extension, is_midi_extension},
    persistence::{TrackBookmark, TrackLoopRegion},
    ui::timeline::{AudiblePosition, TimelineState},
};

#[derive(Default)]
pub struct TimelineUi {
    pub preview_path: Option<PathBuf>,
    pub state: TimelineState,
    pub notes: Option<Arc<MidiTimeline>>,
    pub viewport: Option<Arc<TrackerViewport>>,
    pub audible_cursor: Option<TrackerCursor>,
    pub assets: Option<Arc<modtrak_audio_core::assets::ModuleAssets>>,
    pub target: Option<(PathBuf, Option<u64>)>,
    pub error: Option<String>,
    pending: Option<(u64, PathBuf, Option<u64>)>,
    requested: Option<(TrackerRequest, Instant)>,
    pub(crate) viewport_cache: Vec<Arc<TrackerViewport>>,
    prefetched: Vec<(TrackerRequest, Instant)>,
    note_dots_pos: Option<(u64, usize, usize)>,
    note_dots_pos_at: Option<Instant>,
    note_dots_row_dur: Option<Duration>,
}

const VIEWPORT_CACHE_CAP: usize = 64;
const PREFETCH_RETRY: Duration = Duration::from_millis(200);

struct PrefetchContext {
    area: Rect,
    generation: u64,
    request: TrackerRequest,
    row_count: Option<usize>,
    orders: usize,
    channels: usize,
    now: Instant,
}

type NoteDotsRows<'a> = (
    usize,
    Vec<&'a [crate::audio::tracker::OrderRow]>,
    &'a [crate::audio::tracker::OrderRow],
    Vec<&'a [crate::audio::tracker::OrderRow]>,
);

const NOTE_DOTS_LOOKAHEAD_ROWS: usize = 160;
const NOTE_DOTS_PREFETCH_BACK: usize = 3;
const NOTE_DOTS_PREFETCH_AHEAD: usize = 4;

impl TimelineUi {
    pub fn retry_due(&self, now: Instant) -> bool {
        self.requested
            .is_some_and(|(_, at)| now.duration_since(at) >= Duration::from_millis(200))
    }

    /// Measures real inter-row duration from tracker cursor advances to return a smooth
    /// `0.0..1.0` fractional row offset for Pitch Roll scrolling.
    pub fn note_dots_row_frac(&mut self, snapshot: &Snapshot, now: Instant, playing: bool) -> f32 {
        let Some(pos) = snapshot.tracker_position else {
            return 0.0;
        };
        let (Ok(order), Ok(row)) = (usize::try_from(pos.order), usize::try_from(pos.row)) else {
            return 0.0;
        };
        let key = (snapshot.generation.0, order, row);
        if self.note_dots_pos != Some(key) {
            if let (Some((prev_gen, _, _)), Some(prev_at)) =
                (self.note_dots_pos, self.note_dots_pos_at)
                && prev_gen == key.0
                && playing
            {
                let dt = now.saturating_duration_since(prev_at);
                if dt >= Duration::from_millis(15) && dt <= Duration::from_millis(1000) {
                    let smoothed = match self.note_dots_row_dur {
                        Some(old) => Duration::from_secs_f32(
                            old.as_secs_f32() * 0.7 + dt.as_secs_f32() * 0.3,
                        ),
                        None => dt,
                    };
                    self.note_dots_row_dur = Some(smoothed);
                }
            } else {
                self.note_dots_row_dur = None;
            }
            self.note_dots_pos = Some(key);
            self.note_dots_pos_at = Some(now);
            return 0.0;
        }
        if !playing {
            return 0.0;
        }
        match (self.note_dots_pos_at, self.note_dots_row_dur) {
            (Some(at), Some(dur)) if !dur.is_zero() => {
                (now.saturating_duration_since(at).as_secs_f32() / dur.as_secs_f32())
                    .clamp(0.0, 0.99)
            }
            _ => 0.0,
        }
    }

    pub fn note_dots_rows(&self, snapshot: &Snapshot) -> Option<NoteDotsRows<'_>> {
        if !matches!(snapshot.track, Some(Track::Tracker { .. })) {
            return None;
        }
        let pos = snapshot.tracker_position?;
        let cur_order = usize::try_from(pos.order).ok()?;
        let cur_row = usize::try_from(pos.row).ok()?;
        let generation = snapshot.generation.0;
        let find_order = |order: usize| -> Option<&[crate::audio::tracker::OrderRow]> {
            if let Some(vp) = self.viewport.as_ref()
                && vp.generation == generation
                && vp.request.order == order
                && vp.request.first_row == 0
                && !vp.rows.is_empty()
            {
                return Some(&vp.rows);
            }
            self.viewport_cache
                .iter()
                .find(|vp| {
                    vp.generation == generation
                        && vp.request.order == order
                        && vp.request.first_row == 0
                        && !vp.rows.is_empty()
                })
                .map(|vp| vp.rows.as_slice())
        };
        let cur = find_order(cur_order)?;

        let mut prev_orders = Vec::new();
        let mut prev_rows = cur_row;
        let mut back = cur_order;
        while prev_rows < NOTE_DOTS_LOOKAHEAD_ROWS {
            let Some(o) = back.checked_sub(1) else {
                break;
            };
            back = o;
            let Some(rows) = find_order(o) else {
                break;
            };
            prev_rows += rows.len();
            prev_orders.push(rows);
            if prev_orders.len() >= NOTE_DOTS_PREFETCH_BACK {
                break;
            }
        }
        prev_orders.reverse();

        let mut next_orders = Vec::new();
        let mut next_rows = cur.len().saturating_sub(cur_row);
        let mut ahead = cur_order + 1;
        while next_rows < NOTE_DOTS_LOOKAHEAD_ROWS && next_orders.len() < NOTE_DOTS_PREFETCH_AHEAD {
            let Some(rows) = find_order(ahead) else {
                break;
            };
            next_rows += rows.len();
            next_orders.push(rows);
            ahead += 1;
        }
        Some((cur_row, prev_orders, cur, next_orders))
    }
}

impl App {
    fn timeline_target(&self) -> Option<(PathBuf, Option<u64>)> {
        if self.timeline_visible()
            && let Some(path) = &self.timeline.preview_path
        {
            return Some((path.clone(), None));
        }
        if self.waiting_bank
            && let Some(entry) = self
                .pending_entry
                .and_then(|id| self.queue.entries().iter().find(|entry| entry.id == id))
        {
            return Some((entry.path.clone(), None));
        }
        let snapshot = self
            .controller
            .as_ref()
            .map(|controller| controller.current());
        if let Some(snapshot) = snapshot.as_ref()
            && let Some(track) = &snapshot.track
        {
            return Some((track.path().to_path_buf(), Some(snapshot.generation.0)));
        }
        if let Some(entry) = self
            .pending_entry
            .and_then(|id| self.queue.entries().iter().find(|entry| entry.id == id))
        {
            return Some((entry.path.clone(), None));
        }
        if self.focus == Focus::Browser {
            if self.library_mode && self.is_files_focused() {
                if let Some(entry) = self.library.selected_entry() {
                    return Some((entry.path.clone(), None));
                }
            } else if let Some(entry) = self
                .browser
                .as_ref()
                .and_then(|browser| browser.selected())
                .filter(|entry| !entry.directory)
            {
                return Some((entry.path.clone(), None));
            }
        }
        self.queue
            .selected()
            .and_then(|id| self.queue.entries().iter().find(|entry| entry.id == id))
            .map(|entry| (entry.path.clone(), None))
    }

    pub fn open_timeline(&mut self) {
        self.set_tab(ActiveTab::Timeline);
    }

    pub fn close_timeline(&mut self) {
        self.timeline.preview_path = None;
        if self.active_tab == ActiveTab::Timeline {
            self.set_tab(self.last_library_tab);
        }
    }

    pub fn refresh_timeline(&mut self) {
        let target = self.timeline_target();
        if self.timeline.target == target {
            return;
        }
        let old_path = self.timeline.target.as_ref().map(|(path, _)| path).cloned();
        let new_path = target.as_ref().map(|(path, _)| path).cloned();
        let keep_notes = old_path == new_path && self.timeline.notes.is_some();
        if old_path != new_path {
            self.live_mix.reset_channel_mix();
            self.sync_live_mix();
            self.timeline.assets = None;
            let mut next_state = TimelineState::default();
            next_state.layout = self.timeline.state.layout;
            next_state.show_scopes = self.timeline.state.show_scopes;
            next_state.channel_fold = self.timeline.state.channel_fold;
            self.timeline.state = next_state;
        }
        if let Some(browser) = &mut self.browser {
            browser.cancel_timeline();
        }
        if !keep_notes {
            self.timeline.notes = None;
        }
        self.timeline.pending = None;
        self.timeline.viewport = None;
        self.timeline.audible_cursor = None;
        self.timeline.requested = None;
        self.timeline.viewport_cache.clear();
        self.timeline.prefetched.clear();
        self.timeline.error = None;
        self.timeline.target = target;
        let marker_path = self.timeline.target.as_ref().map(|(path, _)| path.clone());
        self.request_track_markers_for(marker_path);
        if let Some((path, generation)) = &self.timeline.target
            && is_midi_extension(path)
            && self.timeline.notes.is_none()
        {
            if let Some(browser) = &mut self.browser {
                let id = browser.index_timeline(path.clone());
                self.timeline.pending = Some((id, path.clone(), *generation));
            } else {
                self.timeline.error = Some("File browser unavailable".to_owned());
            }
        }
    }

    pub fn poll_timeline(&mut self) -> bool {
        let mut changed = self.poll_track_markers();
        let Some((id, path, result)) = self
            .browser
            .as_mut()
            .and_then(|browser| browser.timeline_result.take())
        else {
            return changed;
        };
        let Some((expected_id, expected_path, generation)) = self.timeline.pending.take() else {
            return changed;
        };
        if id != expected_id
            || path != expected_path
            || self.timeline.target.as_ref() != Some(&(path, generation))
        {
            return changed;
        }
        match result {
            Ok(notes) => {
                self.timeline.notes = Some(Arc::new(notes));
                self.timeline.error = None;
            }
            Err(error) => {
                self.timeline.notes = None;
                self.timeline.error = Some(error.to_string());
            }
        }
        changed = true;
        changed
    }

    pub fn timeline_audible(&self, snapshot: Option<&Snapshot>) -> Option<AudiblePosition> {
        let snapshot = snapshot?;
        let (path, generation) = self.timeline.target.as_ref()?;
        let track_path = snapshot.track.as_ref()?.path();
        if path != track_path
            || *generation != Some(snapshot.generation.0)
            || !matches!(
                snapshot.state,
                State::Playing | State::Paused | State::Stopped
            )
        {
            return None;
        }
        Some(AudiblePosition {
            generation: snapshot.generation.0,
            song_frame: snapshot.song_frame,
            sample_rate: snapshot.sample_rate,
        })
    }

    pub fn timeline_cursor(&self, snapshot: &Snapshot) -> Option<TrackerCursor> {
        let position = snapshot.tracker_position?;
        Some(TrackerCursor {
            generation: snapshot.generation.0,
            song_frame: snapshot.tracker_position_frame?,
            order: usize::try_from(position.order).ok()?,
            pattern: usize::try_from(position.pattern).ok()?,
            row: usize::try_from(position.row).ok()?,
        })
    }

    pub fn request_timeline_viewport(&mut self, area: Rect, snapshot: &Snapshot) {
        if !self.timeline_visible() || !matches!(snapshot.track, Some(Track::Tracker { .. })) {
            return;
        }
        let Some(metadata) = snapshot.metadata.as_ref() else {
            return;
        };
        if self.timeline.state.follow
            && let Some(cursor) = self.timeline_cursor(snapshot)
        {
            self.timeline.state.order = cursor.order;
            self.timeline.state.row = cursor.row;
        }
        let generation = snapshot.generation.0;
        let row_count = self
            .timeline
            .viewport
            .as_ref()
            .filter(|view| {
                view.generation == generation && view.request.order == self.timeline.state.order
            })
            .and_then(|view| view.row_count)
            .or_else(|| {
                self.timeline
                    .viewport_cache
                    .iter()
                    .find(|view| {
                        view.generation == generation
                            && view.request.order == self.timeline.state.order
                    })
                    .and_then(|view| view.row_count)
            });
        let request = self.timeline.state.tracker_request(
            area,
            metadata.orders,
            row_count,
            metadata.channels,
        );
        let now = Instant::now();
        let active_matches = self
            .timeline
            .viewport
            .as_ref()
            .is_some_and(|view| view.generation == generation && view.request == request);
        if !active_matches {
            if let Some(cached) = self
                .timeline
                .viewport_cache
                .iter()
                .find(|view| view.generation == generation && view.request == request)
                .cloned()
            {
                self.timeline.audible_cursor = self.timeline_cursor(snapshot);
                self.timeline.viewport = Some(cached);
                self.timeline.requested = None;
            } else if !self.timeline.requested.is_some_and(|(last, at)| {
                last == request && now.duration_since(at) < PREFETCH_RETRY
            }) && self
                .controller
                .as_ref()
                .is_some_and(|controller| controller.request_timeline_viewport(request))
            {
                self.timeline.requested = Some((request, now));
            }
        }
        if self.timeline.viewport.is_some() {
            self.prefetch_adjacent_viewports(PrefetchContext {
                area,
                generation,
                request,
                row_count,
                orders: metadata.orders,
                channels: metadata.channels,
                now,
            });
        }
    }

    fn prefetch_adjacent_viewports(&mut self, ctx: PrefetchContext) {
        self.timeline
            .prefetched
            .retain(|(_, at)| ctx.now.duration_since(*at) < PREFETCH_RETRY);
        if let Some(rc) = ctx.row_count
            && rc > ctx.request.rows
        {
            let next_row = self.timeline.state.row + 1;
            if next_row < rc {
                let next_row_req = self.timeline.state.tracker_request_at(
                    ctx.area,
                    ctx.request.order,
                    next_row,
                    ctx.orders,
                    Some(rc),
                    ctx.channels,
                );
                if next_row_req != ctx.request {
                    self.queue_prefetch(ctx.generation, next_row_req, ctx.now);
                }
            }
        }
        // Continuous cross-order scrolling needs enough cached rows both ahead and behind
        // to fill the viewport height (even when clamped at song start/end).
        const MAX_PREFETCH_SPAN: usize = 4;
        let need_rows = usize::from(ctx.area.height).max(32);

        let mut ahead_rows = 0usize;
        for step in 1..=MAX_PREFETCH_SPAN {
            let next_order = ctx.request.order + step;
            if next_order >= ctx.orders {
                break;
            }
            if let Some(cached_rc) = self.cached_full_order_rows(
                ctx.generation,
                next_order,
                ctx.request.first_channel,
                ctx.request.channels,
            ) {
                ahead_rows += cached_rc.saturating_add(1);
                if ahead_rows >= need_rows {
                    break;
                }
                continue;
            }
            let req = self.timeline.state.tracker_request_at(
                ctx.area,
                next_order,
                0,
                ctx.orders,
                None,
                ctx.channels,
            );
            self.queue_prefetch(ctx.generation, req, ctx.now);
            if ahead_rows > 0 {
                break;
            }
        }

        let mut behind_rows = 0usize;
        for step in 1..=MAX_PREFETCH_SPAN {
            let Some(prev_order) = ctx.request.order.checked_sub(step) else {
                break;
            };
            if let Some(cached_rc) = self.cached_full_order_rows(
                ctx.generation,
                prev_order,
                ctx.request.first_channel,
                ctx.request.channels,
            ) {
                behind_rows += cached_rc.saturating_add(1);
                if behind_rows >= need_rows {
                    break;
                }
                continue;
            }
            let req = self.timeline.state.tracker_request_at(
                ctx.area,
                prev_order,
                0,
                ctx.orders,
                None,
                ctx.channels,
            );
            self.queue_prefetch(ctx.generation, req, ctx.now);
            if behind_rows > 0 {
                break;
            }
        }
    }

    fn cached_full_order_rows(
        &self,
        generation: u64,
        order: usize,
        first_channel: usize,
        channels: usize,
    ) -> Option<usize> {
        self.timeline
            .viewport_cache
            .iter()
            .find(|v| {
                v.generation == generation
                    && v.request.order == order
                    && v.request.first_row == 0
                    && v.request.first_channel == first_channel
                    && v.request.channels >= channels
            })
            .and_then(|v| v.row_count)
    }

    fn queue_prefetch(&mut self, generation: u64, request: TrackerRequest, now: Instant) {
        if self
            .timeline
            .viewport_cache
            .iter()
            .any(|view| view.generation == generation && view.request == request)
        {
            return;
        }
        if self
            .timeline
            .requested
            .is_some_and(|(req, at)| req == request && now.duration_since(at) < PREFETCH_RETRY)
            || self
                .timeline
                .prefetched
                .iter()
                .any(|(req, _)| *req == request)
        {
            return;
        }
        if self
            .controller
            .as_ref()
            .is_some_and(|controller| controller.request_timeline_viewport(request))
        {
            self.timeline.prefetched.push((request, now));
        }
    }

    pub fn receive_viewport(&mut self, view: TrackerViewport) {
        let Some(snapshot) = self
            .controller
            .as_ref()
            .map(|controller| controller.current())
        else {
            return;
        };
        if view.generation != snapshot.generation.0
            || self
                .timeline
                .target
                .as_ref()
                .map(|(_, generation)| *generation)
                != Some(Some(view.generation))
        {
            return;
        }
        self.timeline.audible_cursor = self.timeline_cursor(&snapshot);
        let view = Arc::new(view);
        if let Some(pos) = self.timeline.viewport_cache.iter().position(|cached| {
            cached.generation == view.generation && cached.request == view.request
        }) {
            self.timeline.viewport_cache[pos] = Arc::clone(&view);
        } else {
            if self.timeline.viewport_cache.len() >= VIEWPORT_CACHE_CAP {
                self.timeline.viewport_cache.remove(0);
            }
            self.timeline.viewport_cache.push(Arc::clone(&view));
        }
        let is_requested = self
            .timeline
            .requested
            .is_some_and(|(req, _)| req == view.request);
        if is_requested {
            self.timeline.requested = None;
        }
        self.timeline
            .prefetched
            .retain(|(req, _)| *req != view.request);
        let stale_active = self.timeline.viewport.as_ref().is_some_and(|active| {
            active.request.order != self.timeline.state.order
                || active.request.first_channel != self.timeline.state.first_channel
        });
        if self.timeline.viewport.is_none() || is_requested || stale_active {
            self.timeline.viewport = Some(view);
        }
    }

    pub fn refresh_viewport_cursor(&mut self, snapshot: &Snapshot) {
        self.timeline.audible_cursor = self.timeline_cursor(snapshot);
    }

    pub fn request_note_dots_viewport(&mut self, snapshot: &Snapshot) {
        if !matches!(snapshot.track, Some(Track::Tracker { .. })) {
            return;
        }
        let Some(metadata) = snapshot.metadata.as_ref() else {
            return;
        };
        let Some(cursor) = self.timeline_cursor(snapshot) else {
            return;
        };
        let generation = snapshot.generation.0;
        let now = Instant::now();
        let orders = metadata.orders;
        let channels = metadata.channels;
        let make_req = |order: usize| TrackerRequest {
            order,
            raw_pattern: None,
            order_start: order,
            order_len: 1,
            first_row: 0,
            rows: 256,
            first_channel: 0,
            channels,
            globals: false,
        };
        let cur_req = make_req(cursor.order);
        let active_matches = self
            .timeline
            .viewport
            .as_ref()
            .is_some_and(|view| view.generation == generation && view.request == cur_req);
        if !active_matches {
            if let Some(cached) = self
                .timeline
                .viewport_cache
                .iter()
                .find(|view| view.generation == generation && view.request == cur_req)
                .cloned()
            {
                self.timeline.audible_cursor = Some(cursor);
                self.timeline.viewport = Some(cached);
                self.timeline.requested = None;
            } else if !self.timeline.requested.is_some_and(|(last, at)| {
                last == cur_req && now.duration_since(at) < PREFETCH_RETRY
            }) && self
                .controller
                .as_ref()
                .is_some_and(|controller| controller.request_timeline_viewport(cur_req))
            {
                self.timeline.requested = Some((cur_req, now));
            }
        }
        // Prefetch multiple orders behind and ahead so wide viewports never hit an empty cliff.
        let mut adj_orders = Vec::with_capacity(NOTE_DOTS_PREFETCH_BACK + NOTE_DOTS_PREFETCH_AHEAD);
        for d in 1..=NOTE_DOTS_PREFETCH_AHEAD {
            if cursor.order + d < orders {
                adj_orders.push(cursor.order + d);
            }
        }
        for d in 1..=NOTE_DOTS_PREFETCH_BACK {
            if let Some(o) = cursor.order.checked_sub(d) {
                adj_orders.push(o);
            }
        }
        for adj in adj_orders {
            let adj_req = make_req(adj);
            let cached = self
                .timeline
                .viewport_cache
                .iter()
                .any(|view| view.generation == generation && view.request == adj_req);
            if !cached
                && !self
                    .timeline
                    .prefetched
                    .iter()
                    .any(|(req, at)| *req == adj_req && now.duration_since(*at) < PREFETCH_RETRY)
                && self
                    .controller
                    .as_ref()
                    .is_some_and(|controller| controller.request_timeline_viewport(adj_req))
            {
                self.timeline.prefetched.retain(|(req, _)| *req != adj_req);
                self.timeline.prefetched.push((adj_req, now));
                if self.timeline.prefetched.len() > 16 {
                    self.timeline.prefetched.remove(0);
                }
            }
        }
    }

    pub fn selected_file_path_for_info(&self) -> Option<std::path::PathBuf> {
        let browser_path = if self.library_mode {
            self.library.selected_entry().map(|e| e.path.clone())
        } else {
            self.browser
                .as_ref()
                .and_then(|b| b.selected())
                .filter(|e| !e.directory && !e.parent)
                .map(|e| e.path.clone())
        };
        let queue_path = self
            .queue
            .selected()
            .and_then(|id| self.queue.entries().iter().find(|e| e.id == id))
            .map(|e| e.path.clone());
        let timeline_path = self.timeline.target.as_ref().map(|(p, _)| p.clone());
        if self.timeline_visible() {
            timeline_path.or(queue_path).or(browser_path)
        } else {
            match self.focus {
                Focus::Browser => browser_path.or(queue_path).or(timeline_path),
                Focus::Queue => queue_path.or(browser_path).or(timeline_path),
            }
        }
    }

    pub fn poll_file_info(&mut self) -> bool {
        let mut changed = false;
        if let Some((id, path, result)) = self
            .browser
            .as_mut()
            .and_then(|b| b.file_info_result.take())
        {
            if self.file_info_cache.len() >= 64 {
                self.file_info_cache.clear();
            }
            self.file_info_cache.insert(path.clone(), result);
            if self
                .file_info_pending
                .as_ref()
                .is_some_and(|(pid, _)| *pid == id)
            {
                self.file_info_pending = None;
            }
            changed = true;
        }
        let need_info = self.info_panel || matches!(self.overlay, Overlay::Info { .. });
        if !need_info {
            return changed;
        }
        let Some(path) = self.selected_file_path_for_info() else {
            return changed;
        };
        if !crate::library::import::is_supported_extension(&path) {
            return changed;
        }
        let loaded_in_player = self.controller.as_ref().is_some_and(|c| {
            let snap = c.current();
            !matches!(snap.state, State::Loading | State::Seeking)
                && matches!(
                    &snap.track,
                    Some(
                        Track::Tracker { path: p, .. }
                        | Track::Midi { path: p, .. }
                        | Track::Chip { path: p, .. },
                    ) if p == &path
                )
        });
        if loaded_in_player && !crate::library::import::is_midi_extension(&path) {
            return changed;
        }
        if self.file_info_cache.contains_key(&path)
            || self
                .file_info_pending
                .as_ref()
                .is_some_and(|(_, p)| p == &path)
        {
            return changed;
        }
        if let Some(browser) = self.browser.as_mut() {
            let id = browser.request_file_info(path.clone(), self.tracker_engine);
            self.file_info_pending = Some((id, path));
        }
        changed
    }

    pub fn prepare_info(&mut self) {
        if matches!(self.overlay, Overlay::Info { .. }) {
            self.refresh_timeline();
        }
        self.poll_file_info();
    }
}

pub const SFX_DURATION_THRESHOLD_SECS: f64 = 4.0;

#[derive(Debug, Clone, PartialEq)]
pub struct SubsongEntry {
    pub index: usize,
    pub label: String,
    pub duration_secs: Option<f64>,
    pub is_sfx: bool,
}

/// Pure selector for `prev`/`next` subsong stepping with optional `<4.0s` SFX skip.
/// Returns `(target_index, skipped_count)` when a distinct target is chosen.
pub fn pick_next_subsong(
    entries: &[SubsongEntry],
    current: usize,
    forward: bool,
    skip_short_subsongs: bool,
) -> Option<(usize, usize)> {
    let count = entries.len();
    if count <= 1 || current >= count {
        return None;
    }
    let adjacent = if forward {
        (current + 1).min(count - 1)
    } else {
        current.saturating_sub(1)
    };
    if adjacent == current {
        return None;
    }
    if !skip_short_subsongs || entries.iter().all(|e| e.is_sfx) {
        return Some((adjacent, 0));
    }
    let mut skipped = 0usize;
    let mut cursor = adjacent;
    loop {
        if !entries[cursor].is_sfx {
            return Some((cursor, skipped));
        }
        skipped += 1;
        if forward {
            if cursor + 1 >= count {
                break;
            }
            cursor += 1;
        } else {
            if cursor == 0 {
                break;
            }
            cursor -= 1;
        }
    }
    Some((adjacent, 0))
}

pub fn filter_subsong_entries<'a>(
    entries: &'a [SubsongEntry],
    query: &str,
) -> Vec<&'a SubsongEntry> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return entries.iter().collect();
    }
    entries
        .iter()
        .filter(|entry| {
            let num = format!("{:02}", entry.index + 1);
            entry.label.to_ascii_lowercase().contains(&q)
                || num.contains(&q)
                || (entry.is_sfx && "sfx".contains(&q))
        })
        .collect()
}

impl App {
    pub fn subsong_entries(&self) -> Option<(usize, Vec<SubsongEntry>)> {
        let controller = self.controller.as_ref()?;
        let snapshot = controller.current();
        let entries: Vec<SubsongEntry> = match &snapshot.track {
            Some(Track::Tracker { .. }) => snapshot
                .metadata
                .as_ref()?
                .subsongs
                .iter()
                .enumerate()
                .map(|(index, label)| SubsongEntry {
                    index,
                    label: label.clone(),
                    duration_secs: None,
                    is_sfx: false,
                })
                .collect(),
            Some(Track::Chip { .. }) => {
                let meta = snapshot.chip_metadata.as_ref()?;
                meta.subsongs
                    .iter()
                    .enumerate()
                    .map(|(index, label)| {
                        let dur = meta.subsong_duration(index);
                        SubsongEntry {
                            index,
                            label: label.clone(),
                            duration_secs: dur,
                            is_sfx: dur.is_some_and(|d| d < SFX_DURATION_THRESHOLD_SECS),
                        }
                    })
                    .collect()
            }
            _ => return None,
        };
        Some((entries.len(), entries))
    }

    pub fn jump_to_subsong(&mut self, index: usize) {
        let Some(controller) = &mut self.controller else {
            self.message = "Load a tracker or chiptune to select subsongs".to_owned();
            return;
        };
        if index == self.subsong_index {
            return;
        }
        match controller.subsong(index) {
            Ok(generation) => {
                self.subsong_index = index;
                self.new_generation(generation);
            }
            Err(error) => self.message = format!("! ERROR {error}"),
        }
    }

    pub fn open_subsongs_overlay(&mut self) {
        let Some((count, entries)) = self.subsong_entries() else {
            self.message = "Load a tracker or chiptune to browse subsongs".to_owned();
            return;
        };
        if count <= 1 {
            self.message = "Current track has only 1 subsong".to_owned();
            return;
        }
        let selected = self.subsong_index.min(entries.len().saturating_sub(1));
        self.overlay = Overlay::Subsongs(crate::app::SubsongsUi {
            selected,
            ..Default::default()
        });
    }

    pub fn select_subsong(&mut self, forward: bool) {
        let Some((count, entries)) = self.subsong_entries() else {
            if self.controller.is_none() {
                self.message = "Load a tracker or chiptune to select subsongs".to_owned();
            } else {
                self.message =
                    "Subsongs are available only for loaded trackers or chiptunes".to_owned();
            }
            return;
        };
        if count <= 1 {
            self.message = "No other subsongs".to_owned();
            return;
        }
        let Some((next, skipped)) = pick_next_subsong(
            &entries,
            self.subsong_index,
            forward,
            self.skip_short_subsongs,
        ) else {
            return;
        };
        let Some(controller) = &mut self.controller else {
            return;
        };
        match controller.subsong(next) {
            Ok(generation) => {
                self.subsong_index = next;
                self.new_generation(generation);
                if skipped > 0 {
                    self.message = format!("Skipped {skipped} short SFX (<4s)");
                }
            }
            Err(error) => self.message = format!("! ERROR {error}"),
        }
    }

    pub fn ensure_module_assets(
        &mut self,
    ) -> Option<Arc<modtrak_audio_core::assets::ModuleAssets>> {
        if let Some(assets) = &self.timeline.assets {
            return Some(Arc::clone(assets));
        }
        let path = self.timeline.target.as_ref().map(|(p, _)| p.clone())?;
        if is_midi_extension(&path) || is_chip_extension(&path) {
            return None;
        }
        let bytes = crate::audio::read::read_bounded_regular(&path, 64 * 1024 * 1024).ok()?;
        let fname = path.file_name().and_then(|s| s.to_str());
        let depacked = crate::audio::registry::depack_module_bytes(&bytes, fname, 64 * 1024 * 1024);
        let raw = depacked.as_deref().unwrap_or(&bytes);
        let assets = if let Some(extracted) = crate::audio::registry::extract_module_assets(raw) {
            extracted
        } else {
            let snap_meta = self.controller.as_ref().and_then(|c| c.current().metadata);
            let fallback_meta = snap_meta
                .as_deref()
                .cloned()
                .or_else(|| crate::audio::registry::probe_tracker_metadata(raw))?;
            assets_from_metadata(&fallback_meta)
        };
        let assets = Arc::new(assets);
        self.timeline.assets = Some(Arc::clone(&assets));
        Some(assets)
    }

    pub fn audition_current_sample(&mut self, midi_note: u8) {
        let Some(assets) = self.ensure_module_assets() else {
            self.message = "Sample audition unavailable for this format".to_owned();
            return;
        };
        let sample_idx = match self.timeline.state.subview {
            crate::ui::timeline::TrackerSubView::Instruments => assets
                .instruments
                .get(self.timeline.state.selected_instrument)
                .and_then(|inst| {
                    inst.keymap
                        .get(usize::from(midi_note.min(119)))
                        .filter(|(s, _)| *s > 0)
                        .map(|(s, _)| usize::from(*s - 1))
                })
                .or_else(|| {
                    assets
                        .instruments
                        .get(self.timeline.state.selected_instrument)
                        .and_then(|inst| {
                            inst.keymap
                                .iter()
                                .find(|(s, _)| *s > 0)
                                .map(|(s, _)| usize::from(*s - 1))
                        })
                })
                .unwrap_or(self.timeline.state.selected_sample),
            _ => self.timeline.state.selected_sample,
        };
        let Some(sample) = assets.samples.get(sample_idx) else {
            self.message = "No sample selected to audition".to_owned();
            return;
        };
        if sample.pcm_mono.is_empty() {
            self.message = format!("Sample {:02} has no PCM data", sample.index);
            return;
        }
        let Some(controller) = &mut self.controller else {
            self.message = "Audio output unavailable".to_owned();
            return;
        };
        let rate = controller.current().sample_rate.max(8_000);
        let frames = crate::audio::audition::render_sample_audition(sample, midi_note, rate, 1.5);
        controller.push_audition(&frames);
        self.timeline.state.last_audition_note = Some(midi_note);
    }

    pub fn rip_selected_sample(&mut self) {
        let Some(assets) = self.ensure_module_assets() else {
            self.message = "Sample rip unavailable for this format".to_owned();
            return;
        };
        let Some(sample) = assets.samples.get(self.timeline.state.selected_sample) else {
            self.message = "No sample selected".to_owned();
            return;
        };
        if sample.pcm_mono.is_empty() {
            self.message = format!("Sample {:02} is empty", sample.index);
            return;
        }
        let Some((track_path, _)) = &self.timeline.target else {
            return;
        };
        let stem = track_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("module");
        let dir = track_path
            .parent()
            .unwrap_or_else(|| std::path::Path::new("."));
        let out_path = dir.join(format!("{stem}_smp{:02}.wav", sample.index));
        match modtrak_audio_core::assets::write_sample_wav(sample, &out_path) {
            Ok(()) => self.message = format!("Saved {}", out_path.display()),
            Err(error) => self.message = format!("! ERROR saving WAV: {error}"),
        }
    }

    pub fn dump_selected_fm_patch(&mut self) {
        let Some(tele) = self.timeline.state.last_chip_tele.as_ref() else {
            self.message = "FM patch dump unavailable (no active chip telemetry)".to_owned();
            return;
        };
        if tele.fm_details.is_empty() {
            self.message = "Selected chip has no FM operator parameters".to_owned();
            return;
        }
        let ch = self
            .timeline
            .state
            .selected_channel
            .min(tele.fm_details.len().saturating_sub(1));
        let detail = tele.fm_details[ch];
        let Some((track_path, _)) = &self.timeline.target else {
            return;
        };
        let (dir, stem) = if let Some((archive, member)) =
            crate::audio::archive::split_virtual_path(track_path)
        {
            let dir = archive
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .to_path_buf();
            let member_stem = std::path::Path::new(&member)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("chip")
                .to_owned();
            (dir, member_stem)
        } else {
            let dir = track_path
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .to_path_buf();
            let stem = track_path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("chip")
                .to_owned();
            (dir, stem)
        };
        let voice_name = tele
            .voices
            .get(ch)
            .map(|v| v.name_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("FM");
        let ext = if detail.op_count >= 4 { "opm" } else { "sbi" };
        let bin_path = dir.join(format!("{stem}_fm{:02}.{ext}", ch + 1));
        let toml_path = dir.join(format!("{stem}_fm{:02}.toml", ch + 1));
        let bin_res = if detail.op_count >= 4 {
            std::fs::write(
                &bin_path,
                modtrak_audio_core::chip::encode_opm_patch(voice_name, ch, &detail),
            )
        } else {
            std::fs::write(
                &bin_path,
                modtrak_audio_core::chip::encode_sbi_patch(voice_name, &detail),
            )
        };
        let toml_text =
            modtrak_audio_core::chip::encode_fm_toml(voice_name, ch, &tele.chip_name, &detail);
        match (bin_res, std::fs::write(&toml_path, toml_text)) {
            (Ok(()), Ok(())) => {
                let bin_name = bin_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("patch");
                let toml_name = toml_path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("dump.toml");
                self.message = format!("Saved {bin_name} + {toml_name}");
            }
            (Err(err), _) | (_, Err(err)) => {
                self.message = format!("! ERROR saving FM patch: {err}");
            }
        }
    }

    pub fn toggle_instrument_mute(&mut self, idx: usize) {
        if idx >= 128 {
            return;
        }
        if self.live_mix.muted_instruments.len() <= idx {
            self.live_mix.muted_instruments.resize(idx + 1, false);
        }
        self.live_mix.muted_instruments[idx] = !self.live_mix.muted_instruments[idx];
        self.sync_live_mix();
    }

    pub(crate) fn active_marker_path(&self) -> Option<PathBuf> {
        self.controller
            .as_ref()
            .and_then(|controller| {
                controller
                    .current()
                    .track
                    .as_ref()
                    .map(|t| t.path().to_path_buf())
            })
            .or_else(|| self.timeline_target().map(|(path, _)| path))
    }

    fn next_track_markers_id(&mut self, path: PathBuf) -> u64 {
        self.track_markers_seq = self.track_markers_seq.wrapping_add(1);
        let id = self.track_markers_seq;
        self.track_markers_req = Some((id, path));
        id
    }

    pub(crate) fn request_track_markers_for(&mut self, path: Option<PathBuf>) {
        let Some(path) = path else {
            self.track_markers_path = None;
            self.track_bookmarks.clear();
            self.track_loop_regions.clear();
            self.track_preferred_engine = None;
            self.track_markers_req = None;
            self.preferred_engine_applied_path = None;
            self.overrides_applied_path = None;
            if self.track_override_active {
                self.restore_global_baseline();
            }
            if self.live_mix.track_loudness_lufs.is_some() {
                self.live_mix.track_loudness_lufs = None;
                self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
                self.sync_live_mix();
            }
            return;
        };
        if self.track_markers_path.as_ref() == Some(&path) {
            return;
        }
        self.track_markers_path = Some(path.clone());
        self.track_bookmarks.clear();
        self.track_loop_regions.clear();
        self.track_preferred_engine = None;
        self.preferred_engine_applied_path = None;
        self.overrides_applied_path = None;
        if self.live_mix.track_loudness_lufs.is_some() {
            self.live_mix.track_loudness_lufs = None;
            self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
            self.sync_live_mix();
        }
        let id = self.next_track_markers_id(path.clone());
        if let Some(browser) = &self.browser {
            browser.load_track_markers(
                id,
                path,
                self.master_dsp.loudness_norm,
                self.tracker_engine,
            );
        }
    }

    pub fn request_current_loudness_refresh(&mut self) {
        let Some(path) = self.active_marker_path() else {
            return;
        };
        let id = self.next_track_markers_id(path.clone());
        if let Some(browser) = &self.browser {
            browser.load_track_markers(
                id,
                path,
                self.master_dsp.loudness_norm,
                self.tracker_engine,
            );
        }
    }

    pub fn poll_track_markers(&mut self) -> bool {
        let Some((
            id,
            path,
            bookmarks,
            loop_regions,
            preferred_engine,
            overrides_toml,
            loudness_lufs,
            error,
        )) = self
            .browser
            .as_mut()
            .and_then(|browser| browser.track_markers.take())
        else {
            return false;
        };
        let matches_req = self
            .track_markers_req
            .as_ref()
            .is_some_and(|(req_id, req_path)| *req_id == id && req_path == &path);
        let matches_path =
            self.track_markers_req.is_none() && self.track_markers_path.as_ref() == Some(&path);
        if !matches_req && !matches_path {
            return false;
        }
        self.track_bookmarks = bookmarks;
        self.track_loop_regions = loop_regions;
        self.track_preferred_engine = preferred_engine.clone();
        if loudness_lufs.is_some() && self.live_mix.track_loudness_lufs != loudness_lufs {
            self.live_mix.track_loudness_lufs = loudness_lufs;
            self.live_mix.revision = self.live_mix.revision.wrapping_add(1);
            self.sync_live_mix();
        }
        if let Some(err) = error {
            self.message = format!("! {err}");
        } else {
            if self.overrides_applied_path.as_ref() != Some(&path) {
                self.overrides_applied_path = Some(path.clone());
                let parsed = overrides_toml
                    .as_deref()
                    .and_then(|raw| crate::persistence::TrackOverrides::from_toml(raw).ok());
                self.apply_track_overrides(path.clone(), parsed);
            }
            if !self.engine_ab.enabled && self.preferred_engine_applied_path.as_ref() != Some(&path)
            {
                self.preferred_engine_applied_path = Some(path);
                if let Some(slug) = preferred_engine.as_deref()
                    && let Some(choice) = crate::audio::TrackerEngineChoice::from_slug(slug)
                    && crate::audio::registry::available_tracker_engines().contains(&choice)
                    && self.tracker_engine != choice
                {
                    self.tracker_engine = choice;
                    let _ = self.reload_current_for_engine_change(true);
                }
            }
        }
        true
    }

    pub fn open_bookmarks_overlay(&mut self) {
        let path = self.active_marker_path();
        self.request_track_markers_for(path);
        self.overlay = Overlay::Bookmarks { selected: 0 };
    }

    pub fn toggle_bookmark_at_cursor(&mut self) {
        let Some(path) = self.active_marker_path() else {
            self.message = "No active track to bookmark".to_owned();
            return;
        };
        self.request_track_markers_for(Some(path.clone()));
        let snapshot = self.controller.as_ref().map(|c| c.current());
        let is_midi = is_midi_extension(&path)
            || snapshot
                .as_ref()
                .is_some_and(|s| matches!(s.track, Some(Track::Midi { .. })));
        if !is_midi {
            let (order, row) = if self.timeline.state.follow {
                snapshot
                    .as_ref()
                    .and_then(|s| self.timeline_cursor(s))
                    .map_or((self.timeline.state.order, self.timeline.state.row), |c| {
                        (c.order, c.row)
                    })
            } else {
                (self.timeline.state.order, self.timeline.state.row)
            };
            if let Some(pos) = self
                .track_bookmarks
                .iter()
                .position(|bm| bm.order == Some(order) && bm.row == Some(row))
            {
                let removed = self.track_bookmarks.remove(pos);
                let id = self.next_track_markers_id(path.clone());
                if let Some(browser) = &self.browser
                    && removed.id > 0
                {
                    browser.delete_track_bookmark(id, path, removed.id);
                }
                self.message = format!("Removed bookmark {}", removed.label);
                return;
            }
            let seconds = self
                .timeline_audible(snapshot.as_ref())
                .and_then(AudiblePosition::seconds);
            let label = format!("O{order:02}:R{row:03}");
            let bookmark = TrackBookmark {
                id: 0,
                slot: None,
                label: label.clone(),
                order: Some(order),
                row: Some(row),
                seconds,
                created_at: 0,
            };
            self.track_bookmarks.push(bookmark.clone());
            let id = self.next_track_markers_id(path.clone());
            if let Some(browser) = &self.browser {
                browser.save_track_bookmark(id, path, bookmark);
            }
            self.message = format!("Bookmarked {label}");
        } else {
            let secs = if self.timeline.state.follow {
                self.timeline_audible(snapshot.as_ref())
                    .and_then(AudiblePosition::seconds)
                    .unwrap_or(self.timeline.state.start_seconds)
            } else {
                (self.timeline.state.start_seconds + self.timeline.state.window_seconds() / 2.0)
                    .max(0.0)
            };
            if let Some(pos) = self
                .track_bookmarks
                .iter()
                .position(|bm| bm.seconds.is_some_and(|s| (s - secs).abs() < 0.5))
            {
                let removed = self.track_bookmarks.remove(pos);
                let id = self.next_track_markers_id(path.clone());
                if let Some(browser) = &self.browser
                    && removed.id > 0
                {
                    browser.delete_track_bookmark(id, path, removed.id);
                }
                self.message = format!("Removed bookmark {}", removed.label);
                return;
            }
            let label = format_mmss(secs);
            let bookmark = TrackBookmark {
                id: 0,
                slot: None,
                label: label.clone(),
                order: None,
                row: None,
                seconds: Some(secs),
                created_at: 0,
            };
            self.track_bookmarks.push(bookmark.clone());
            let id = self.next_track_markers_id(path.clone());
            if let Some(browser) = &self.browser {
                browser.save_track_bookmark(id, path, bookmark);
            }
            self.message = format!("Bookmarked {label}");
        }
    }

    pub fn jump_to_bookmark(&mut self, bookmark: &TrackBookmark) {
        if let (Some(order), Some(row)) = (bookmark.order, bookmark.row) {
            if let Some(controller) = &mut self.controller
                && let Ok(generation) = controller.seek_order_row(order, row)
            {
                self.new_generation(generation);
                self.timeline.state.order = order;
                self.timeline.state.row = row;
                self.timeline.state.follow = true;
                self.message = format!("Jumped to {}", bookmark.label);
                return;
            }
            if let Some(secs) = bookmark.seconds
                && self.seek_to(secs)
            {
                self.timeline.state.order = order;
                self.timeline.state.row = row;
                self.message = format!("Jumped to {}", bookmark.label);
                return;
            }
            self.timeline.state.order = order;
            self.timeline.state.row = row;
            self.timeline.state.follow = false;
            self.message = format!("Positioned at {}", bookmark.label);
        } else if let Some(secs) = bookmark.seconds {
            let _ = self.seek_to(secs);
            self.timeline.state.start_seconds =
                (secs - self.timeline.state.window_seconds() / 2.0).max(0.0);
            self.message = format!("Jumped to {}", bookmark.label);
        }
    }

    pub fn step_bookmark(&mut self, forward: bool) {
        if self.track_bookmarks.is_empty() {
            self.message = "No bookmarks for current track".to_owned();
            return;
        }
        let snapshot = self.controller.as_ref().map(|c| c.current());
        let is_midi = self
            .active_marker_path()
            .is_some_and(|p| is_midi_extension(&p))
            || snapshot
                .as_ref()
                .is_some_and(|s| matches!(s.track, Some(Track::Midi { .. })));
        let target = if !is_midi {
            let cur = if self.timeline.state.follow {
                snapshot
                    .as_ref()
                    .and_then(|s| self.timeline_cursor(s))
                    .map_or((self.timeline.state.order, self.timeline.state.row), |c| {
                        (c.order, c.row)
                    })
            } else {
                (self.timeline.state.order, self.timeline.state.row)
            };
            if forward {
                self.track_bookmarks
                    .iter()
                    .filter(|bm| (bm.order.unwrap_or(0), bm.row.unwrap_or(0)) > cur)
                    .min_by_key(|bm| (bm.order.unwrap_or(0), bm.row.unwrap_or(0)))
                    .or_else(|| {
                        self.track_bookmarks
                            .iter()
                            .min_by_key(|bm| (bm.order.unwrap_or(0), bm.row.unwrap_or(0)))
                    })
                    .cloned()
            } else {
                self.track_bookmarks
                    .iter()
                    .filter(|bm| (bm.order.unwrap_or(0), bm.row.unwrap_or(0)) < cur)
                    .max_by_key(|bm| (bm.order.unwrap_or(0), bm.row.unwrap_or(0)))
                    .or_else(|| {
                        self.track_bookmarks
                            .iter()
                            .max_by_key(|bm| (bm.order.unwrap_or(0), bm.row.unwrap_or(0)))
                    })
                    .cloned()
            }
        } else {
            let cur = self
                .timeline_audible(snapshot.as_ref())
                .and_then(AudiblePosition::seconds)
                .unwrap_or(self.timeline.state.start_seconds);
            if forward {
                self.track_bookmarks
                    .iter()
                    .filter(|bm| bm.seconds.is_some_and(|s| s > cur + 0.05))
                    .min_by(|a, b| {
                        a.seconds
                            .unwrap_or(0.0)
                            .total_cmp(&b.seconds.unwrap_or(0.0))
                    })
                    .or_else(|| self.track_bookmarks.first())
                    .cloned()
            } else {
                self.track_bookmarks
                    .iter()
                    .filter(|bm| bm.seconds.is_some_and(|s| s < cur - 0.5))
                    .max_by(|a, b| {
                        a.seconds
                            .unwrap_or(0.0)
                            .total_cmp(&b.seconds.unwrap_or(0.0))
                    })
                    .or_else(|| self.track_bookmarks.last())
                    .cloned()
            }
        };
        if let Some(bm) = target {
            self.jump_to_bookmark(&bm);
        }
    }

    pub fn save_current_loop_region(&mut self) {
        let Some(path) = self.active_marker_path() else {
            self.message = "No active track".to_owned();
            return;
        };
        self.request_track_markers_for(Some(path.clone()));
        let region = if let (Some(a), Some(b)) = self.ab_loop {
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            TrackLoopRegion {
                id: 0,
                label: format!("Loop {} - {}", format_mmss(lo), format_mmss(hi)),
                start_order: None,
                start_row: None,
                end_order: None,
                end_row: None,
                start_secs: Some(lo),
                end_secs: Some(hi),
                created_at: 0,
            }
        } else if let Some((ord, secs)) = self.order_loop {
            TrackLoopRegion {
                id: 0,
                label: format!("Order {ord:02} Loop"),
                start_order: Some(ord),
                start_row: Some(0),
                end_order: Some(ord),
                end_row: None,
                start_secs: Some(secs),
                end_secs: None,
                created_at: 0,
            }
        } else {
            self.message = "Set A-B loop ([ / ]) or Order loop (O) first".to_owned();
            return;
        };
        let label = region.label.clone();
        self.track_loop_regions.push(region.clone());
        let id = self.next_track_markers_id(path.clone());
        if let Some(browser) = &self.browser {
            browser.save_track_loop_region(id, path, region);
        }
        self.message = format!("Saved loop region: {label}");
    }

    pub fn activate_loop_region(&mut self, region: &TrackLoopRegion) {
        if let (Some(a), Some(b)) = (region.start_secs, region.end_secs) {
            let (lo, hi) = if a <= b { (a, b) } else { (b, a) };
            self.order_loop = None;
            self.ab_loop = (Some(lo), Some(hi));
            self.ab_loop_seek_gen = None;
            let _ = self.seek_to(lo);
            self.message = format!("Active loop: {}", region.label);
        } else if let Some(ord) = region.start_order {
            let row = region.start_row.unwrap_or(0);
            if let Some(controller) = &mut self.controller
                && let Ok(generation) = controller.seek_order_row(ord, row)
            {
                self.new_generation(generation);
            }
            self.ab_loop = (None, None);
            self.order_loop = Some((ord, region.start_secs.unwrap_or(0.0)));
            self.ab_loop_seek_gen = None;
            self.message = format!("Active loop: {}", region.label);
        }
    }

    pub fn delete_bookmark_or_loop_at(&mut self, index: usize) {
        let Some(path) = self.active_marker_path() else {
            return;
        };
        let bm_len = self.track_bookmarks.len();
        if index < bm_len {
            let removed = self.track_bookmarks.remove(index);
            let id = self.next_track_markers_id(path.clone());
            if let Some(browser) = &self.browser
                && removed.id > 0
            {
                browser.delete_track_bookmark(id, path, removed.id);
            }
            self.message = format!("Deleted bookmark {}", removed.label);
        } else if let Some(loop_idx) = index.checked_sub(bm_len)
            && loop_idx < self.track_loop_regions.len()
        {
            let removed = self.track_loop_regions.remove(loop_idx);
            let id = self.next_track_markers_id(path.clone());
            if let Some(browser) = &self.browser
                && removed.id > 0
            {
                browser.delete_track_loop_region(id, path, removed.id);
            }
            self.message = format!("Deleted loop {}", removed.label);
        }
    }
}

fn format_mmss(seconds: f64) -> String {
    let total = seconds.max(0.0).round() as u64;
    format!("{:02}:{:02}", total / 60, total % 60)
}

fn assets_from_metadata(
    meta: &modtrak_audio_core::tracker::TrackerMetadata,
) -> modtrak_audio_core::assets::ModuleAssets {
    use modtrak_audio_core::assets::{InstrumentAsset, LoopMode, ModuleAssets, SampleAsset};
    let samples = meta
        .samples
        .iter()
        .enumerate()
        .map(|(index, name)| SampleAsset {
            index,
            name: name.clone(),
            pcm_mono: Vec::new(),
            orig_bits: 16,
            c5_speed: 8363,
            finetune: 0,
            relative_note: 0,
            default_vol: 64,
            default_pan: None,
            loop_mode: LoopMode::None,
            loop_start: 0,
            loop_end: 0,
            sustain_mode: LoopMode::None,
            sustain_start: 0,
            sustain_end: 0,
        })
        .collect::<Vec<_>>();
    let instruments = meta
        .instruments
        .iter()
        .enumerate()
        .map(|(index, name)| InstrumentAsset {
            index,
            name: name.clone(),
            fadeout: 0,
            nna: None,
            filter_cutoff: None,
            filter_q: None,
            vol_env: None,
            pan_env: None,
            pitch_env: None,
            keymap: Vec::new(),
        })
        .collect::<Vec<_>>();
    let sample_name_message = meta
        .samples
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    ModuleAssets {
        title: meta.title.clone(),
        samples,
        instruments,
        song_message: meta.extra.message.clone(),
        sample_name_message,
    }
}
