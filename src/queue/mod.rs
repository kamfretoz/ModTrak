use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::Duration,
};

use crate::EntryId;

pub mod m3u_pls;
mod traversal;

pub const MAX_ENTRIES: usize = 10_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Availability {
    Available,
    Unavailable(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: EntryId,
    pub path: PathBuf,
    pub title: String,
    pub duration: Option<Duration>,
    pub availability: Availability,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Repeat {
    #[default]
    Off,
    One,
    All,
}

impl Repeat {
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::One,
            Self::One => Self::All,
            Self::All => Self::Off,
        }
    }

    pub const fn prev(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::One => Self::Off,
            Self::All => Self::One,
        }
    }

    pub const fn step(self, forward: bool) -> Self {
        if forward { self.next() } else { self.prev() }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackAction {
    None,
    Play(EntryId),
    Stop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum QueueError {
    #[error("playlist is full (10,000 entries)")]
    Full,
    #[error("entry ID space exhausted")]
    IdExhausted,
    #[error("playlist contains duplicate or invalid entry IDs")]
    InvalidIds,
}

#[derive(Debug, Clone)]
pub struct Queue {
    entries: Vec<Entry>,
    path_counts: HashMap<PathBuf, usize>,
    selected: Option<EntryId>,
    current: Option<EntryId>,
    repeat: Repeat,
    shuffle: bool,
    next_id: u64,
    remaining: Vec<EntryId>,
    history: Vec<EntryId>,
    cursor: usize,
    version: u64,
}

impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}

impl Queue {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            path_counts: HashMap::new(),
            selected: None,
            current: None,
            repeat: Repeat::Off,
            shuffle: false,
            next_id: 1,
            remaining: Vec::new(),
            history: Vec::new(),
            cursor: 0,
            version: 0,
        }
    }

    pub fn restore(
        entries: Vec<Entry>,
        selected: Option<EntryId>,
        current: Option<EntryId>,
        repeat: Repeat,
        shuffle: bool,
    ) -> Result<Self, QueueError> {
        if entries.len() > MAX_ENTRIES {
            return Err(QueueError::Full);
        }
        let mut ids = HashSet::with_capacity(entries.len());
        if entries.iter().any(|e| e.id.0 == 0 || !ids.insert(e.id)) {
            return Err(QueueError::InvalidIds);
        }
        let next_id = entries
            .iter()
            .map(|e| e.id.0)
            .max()
            .unwrap_or(0)
            .checked_add(1)
            .ok_or(QueueError::IdExhausted)?;
        let selected = selected.filter(|id| ids.contains(id));
        let current = current.filter(|id| ids.contains(id));
        let mut path_counts = HashMap::with_capacity(entries.len());
        for entry in &entries {
            if !entry.path.as_os_str().is_empty() {
                *path_counts.entry(entry.path.clone()).or_insert(0) += 1;
            }
        }
        let mut queue = Self {
            entries,
            path_counts,
            selected,
            current,
            repeat,
            shuffle,
            next_id,
            remaining: Vec::new(),
            history: Vec::new(),
            cursor: 0,
            version: 0,
        };
        if shuffle {
            queue.reset_remaining();
        }
        Ok(queue)
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }
    pub fn contains_path(&self, path: &Path) -> bool {
        !path.as_os_str().is_empty() && self.path_counts.get(path).copied().unwrap_or(0) > 0
    }
    pub const fn selected(&self) -> Option<EntryId> {
        self.selected
    }
    pub const fn current(&self) -> Option<EntryId> {
        self.current
    }
    pub const fn repeat(&self) -> Repeat {
        self.repeat
    }
    pub const fn shuffle(&self) -> bool {
        self.shuffle
    }
    pub const fn version(&self) -> u64 {
        self.version
    }
    pub(super) fn bump_version(&mut self) {
        self.version = self.version.wrapping_add(1);
    }


    pub fn select(&mut self, id: EntryId) -> bool {
        if self.entries.iter().any(|e| e.id == id) {
            if self.selected != Some(id) {
                self.selected = Some(id);
                self.bump_version();
            }
            true
        } else {
            false
        }
    }

    pub fn append(
        &mut self,
        path: PathBuf,
        title: String,
        duration: Option<Duration>,
    ) -> Result<EntryId, QueueError> {
        if self.entries.len() >= MAX_ENTRIES {
            return Err(QueueError::Full);
        }
        let next = self.next_id.checked_add(1).ok_or(QueueError::IdExhausted)?;
        let id = EntryId(self.next_id);
        self.next_id = next;
        if !path.as_os_str().is_empty() {
            *self.path_counts.entry(path.clone()).or_insert(0) += 1;
        }
        self.entries.push(Entry {
            id,
            path,
            title,
            duration,
            availability: Availability::Available,
        });
        if self.selected.is_none() {
            self.selected = Some(id);
        }
        if self.shuffle {
            let at = rand::Rng::random_range(&mut rand::rng(), 0..=self.remaining.len());
            self.remaining.insert(at, id);
        }
        self.bump_version();
        Ok(id)
    }

    pub fn play(&mut self, id: EntryId) -> PlaybackAction {
        if !self.select(id) {
            return PlaybackAction::None;
        }
        self.record(id);
        PlaybackAction::Play(id)
    }

    pub fn stop(&self) -> PlaybackAction {
        PlaybackAction::Stop
    }

    pub fn set_availability(&mut self, id: EntryId, availability: Availability) -> bool {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.availability = availability;
            self.bump_version();
            true
        } else {
            false
        }
    }

    pub fn set_duration(&mut self, id: EntryId, duration: Option<Duration>) -> bool {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.id == id) {
            entry.duration = duration;
            self.bump_version();
            true
        } else {
            false
        }
    }

    pub fn total_duration(&self) -> (Duration, usize, usize) {
        let mut sum = Duration::ZERO;
        let mut known = 0usize;
        for entry in &self.entries {
            if let Some(dur) = entry.duration {
                sum += dur;
                known += 1;
            }
        }
        (sum, known, self.entries.len())
    }

    pub fn unavailable_count(&self) -> usize {
        self.entries
            .iter()
            .filter(|e| matches!(e.availability, Availability::Unavailable(_)))
            .count()
    }

    pub fn current_position(&self) -> Option<(usize, usize)> {
        let id = self.current?;
        let pos = self.entries.iter().position(|e| e.id == id)?;
        Some((pos + 1, self.entries.len()))
    }

    pub fn set_repeat(&mut self, repeat: Repeat) {
        self.repeat = repeat;
        self.bump_version();
    }
    pub fn cycle_repeat(&mut self) {
        self.repeat = self.repeat.next();
        self.bump_version();
    }
    pub fn step_repeat(&mut self, forward: bool) {
        self.repeat = self.repeat.step(forward);
        self.bump_version();
    }

    pub fn set_shuffle(&mut self, enabled: bool) {
        if self.shuffle == enabled {
            return;
        }
        self.shuffle = enabled;
        self.remaining.clear();
        if enabled {
            self.reset_remaining();
        } else {
            self.history.truncate(self.cursor.saturating_add(1));
        }
        self.bump_version();
    }
    pub fn toggle_shuffle(&mut self) {
        self.set_shuffle(!self.shuffle);
    }

    pub fn move_by(&mut self, id: EntryId, direction: i8) -> bool {
        let Some(index) = self.entries.iter().position(|e| e.id == id) else {
            return false;
        };
        let target = match direction {
            -1 => index.checked_sub(1),
            1 => index.checked_add(1).filter(|&i| i < self.entries.len()),
            _ => None,
        };
        if let Some(target) = target {
            self.entries.swap(index, target);
            self.bump_version();
            true
        } else {
            false
        }
    }

    pub fn move_to(&mut self, id: EntryId, target_index: usize) -> bool {
        let Some(index) = self.entries.iter().position(|e| e.id == id) else {
            return false;
        };
        let target = target_index.min(self.entries.len().saturating_sub(1));
        if index == target {
            return false;
        }
        let entry = self.entries.remove(index);
        self.entries.insert(target, entry);
        self.bump_version();
        true
    }

    pub fn move_after_current(&mut self, id: EntryId) -> Option<usize> {
        if self.current == Some(id) {
            return None;
        }
        let index = self.entries.iter().position(|e| e.id == id)?;
        let target = match self
            .current
            .and_then(|cid| self.entries.iter().position(|e| e.id == cid))
        {
            Some(ci) => {
                if index < ci {
                    ci
                } else {
                    ci + 1
                }
            }
            None => 0,
        };
        if index == target {
            return None;
        }
        let entry = self.entries.remove(index);
        self.entries.insert(target, entry);
        self.bump_version();
        Some(target)
    }

    pub fn insert_entry(&mut self, index: usize, mut entry: Entry) -> Result<EntryId, QueueError> {
        if self.entries.len() >= MAX_ENTRIES {
            return Err(QueueError::Full);
        }
        if entry.id.0 == 0 || self.entries.iter().any(|e| e.id == entry.id) {
            let next = self.next_id.checked_add(1).ok_or(QueueError::IdExhausted)?;
            entry.id = EntryId(self.next_id);
            self.next_id = next;
        } else {
            self.next_id = self.next_id.max(entry.id.0.saturating_add(1));
        }
        if !entry.path.as_os_str().is_empty() {
            *self.path_counts.entry(entry.path.clone()).or_insert(0) += 1;
        }
        let id = entry.id;
        let pos = index.min(self.entries.len());
        self.entries.insert(pos, entry);
        self.selected = Some(id);
        if self.shuffle {
            let at = rand::Rng::random_range(&mut rand::rng(), 0..=self.remaining.len());
            self.remaining.insert(at, id);
        }
        self.bump_version();
        Ok(id)
    }

    pub fn remove_unavailable(&mut self) -> (Vec<(usize, Entry)>, PlaybackAction) {
        let targets: Vec<(usize, Entry)> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| matches!(e.availability, Availability::Unavailable(_)))
            .map(|(i, e)| (i, e.clone()))
            .collect();
        if targets.is_empty() {
            return (Vec::new(), PlaybackAction::None);
        }
        let mut action = PlaybackAction::None;
        for (_, entry) in &targets {
            if self.remove(entry.id) == PlaybackAction::Stop {
                action = PlaybackAction::Stop;
            }
        }
        (targets, action)
    }

    pub fn remove(&mut self, id: EntryId) -> PlaybackAction {
        let Some(index) = self.entries.iter().position(|e| e.id == id) else {
            return PlaybackAction::None;
        };
        let removed = self.entries.remove(index);
        if !removed.path.as_os_str().is_empty()
            && let Some(count) = self.path_counts.get_mut(&removed.path)
        {
            if *count <= 1 {
                self.path_counts.remove(&removed.path);
            } else {
                *count -= 1;
            }
        }
        self.remaining.retain(|&candidate| candidate != id);
        self.prune_history(id);
        if self.selected == Some(id) || self.current == Some(id) {
            self.selected = self
                .entries
                .get(index)
                .or_else(|| self.entries.last())
                .map(|e| e.id);
        }
        let res = if self.current == Some(id) {
            self.current = None;
            PlaybackAction::Stop
        } else {
            PlaybackAction::None
        };
        self.bump_version();
        res
    }

    pub fn clear(&mut self) -> PlaybackAction {
        let action = if self.current.is_some() {
            PlaybackAction::Stop
        } else {
            PlaybackAction::None
        };
        self.entries.clear();
        self.path_counts.clear();
        self.selected = None;
        self.current = None;
        self.remaining.clear();
        self.history.clear();
        self.cursor = 0;
        self.bump_version();
        action
    }
}
