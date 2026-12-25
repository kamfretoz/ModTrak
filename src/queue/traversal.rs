use rand::seq::SliceRandom;

use super::{Availability, PlaybackAction, Queue, Repeat};
use crate::EntryId;
use std::time::Duration;

impl Queue {
    pub(super) fn reset_remaining(&mut self) {
        self.remaining = self
            .entries
            .iter()
            .map(|e| e.id)
            .filter(|&id| Some(id) != self.current)
            .collect();
        self.remaining.shuffle(&mut rand::rng());
    }

    pub(super) fn record(&mut self, id: EntryId) {
        self.history.truncate(self.cursor.saturating_add(1));
        if self.history.last().copied() != Some(id) || self.current != Some(id) {
            self.history.push(id);
        }
        if self.history.len() > super::MAX_ENTRIES {
            self.history.remove(0);
        }
        self.cursor = self.history.len().saturating_sub(1);
        self.remaining.retain(|&candidate| candidate != id);
        self.current = Some(id);
        self.selected = Some(id);
        self.bump_version();
    }

    pub(super) fn prune_history(&mut self, id: EntryId) {
        let earlier = self.history[..self.cursor.min(self.history.len())]
            .iter()
            .filter(|&&item| item == id)
            .count();
        self.history.retain(|&item| item != id);
        self.cursor = self
            .cursor
            .saturating_sub(earlier)
            .min(self.history.len().saturating_sub(1));
    }

    fn available(&self, id: EntryId) -> bool {
        self.entries
            .iter()
            .any(|e| e.id == id && e.availability == Availability::Available)
    }

    pub fn manual_next(&mut self) -> PlaybackAction {
        self.advance(false)
    }

    pub fn finished(&mut self) -> PlaybackAction {
        if self.repeat == Repeat::One
            && let Some(id) = self.current.filter(|&id| self.available(id))
        {
            return PlaybackAction::Play(id);
        }
        self.advance(false)
    }

    pub fn load_failed(&mut self, id: EntryId, reason: String) -> PlaybackAction {
        if !self.set_availability(id, Availability::Unavailable(reason)) {
            return PlaybackAction::None;
        }
        if self.current == Some(id) {
            self.advance(true)
        } else {
            PlaybackAction::None
        }
    }

    pub fn previous(&mut self, elapsed: Duration) -> PlaybackAction {
        if elapsed >= Duration::from_secs(3) {
            return self
                .current
                .map_or(PlaybackAction::None, PlaybackAction::Play);
        }
        while self.cursor > 0 {
            self.cursor -= 1;
            let id = self.history[self.cursor];
            if self.available(id) {
                self.current = Some(id);
                self.selected = Some(id);
                self.bump_version();
                return PlaybackAction::Play(id);
            }
        }
        self.current
            .map_or(PlaybackAction::None, PlaybackAction::Play)
    }

    fn advance(&mut self, failed: bool) -> PlaybackAction {
        if self.entries.is_empty() {
            return PlaybackAction::Stop;
        }
        while self.cursor + 1 < self.history.len() {
            self.cursor += 1;
            let id = self.history[self.cursor];
            if self.available(id) {
                self.current = Some(id);
                self.selected = Some(id);
                self.bump_version();
                return PlaybackAction::Play(id);
            }
        }
        // At most one pass over the queue, including a repeat-all cycle of unavailable entries.
        for _ in 0..self.entries.len() {
            let candidate = if self.shuffle {
                self.next_shuffled()
            } else {
                self.next_ordered()
            };
            let Some(id) = candidate else {
                break;
            };
            if self.available(id) {
                self.record(id);
                return PlaybackAction::Play(id);
            }
            if !self.shuffle {
                self.current = Some(id);
                self.bump_version();
            }
        }
        if failed || self.current.is_some() {
            PlaybackAction::Stop
        } else {
            PlaybackAction::None
        }
    }

    fn next_ordered(&self) -> Option<EntryId> {
        let next = self
            .current
            .and_then(|id| self.entries.iter().position(|e| e.id == id).map(|i| i + 1))
            .unwrap_or(0);
        self.entries
            .get(next)
            .or_else(|| {
                (self.repeat == Repeat::All)
                    .then(|| self.entries.first())
                    .flatten()
            })
            .map(|e| e.id)
    }

    fn next_shuffled(&mut self) -> Option<EntryId> {
        if self.remaining.is_empty() {
            if self.repeat != Repeat::All {
                return None;
            }
            self.reset_remaining();
            if self.remaining.is_empty() {
                return self.current;
            }
        }
        self.remaining.pop()
    }
}
