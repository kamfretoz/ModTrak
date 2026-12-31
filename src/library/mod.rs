pub mod import;
pub mod scanner;

use std::{
    borrow::Cow,
    cell::Cell,
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::persistence::LibrarySource;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibrarySort {
    #[default]
    NameAsc,
    NameDesc,
    Format,
    Duration,
    Channels,
}

impl LibrarySort {
    pub const fn next(self) -> Self {
        match self {
            Self::NameAsc => Self::NameDesc,
            Self::NameDesc => Self::Format,
            Self::Format => Self::Duration,
            Self::Duration => Self::Channels,
            Self::Channels => Self::NameAsc,
        }
    }

    pub const fn label(self, ascii: bool) -> &'static str {
        match self {
            Self::NameAsc => {
                if ascii {
                    "A-Z"
                } else {
                    "A→Z"
                }
            }
            Self::NameDesc => {
                if ascii {
                    "Z-A"
                } else {
                    "Z→A"
                }
            }
            Self::Format => "FMT",
            Self::Duration => "TIME",
            Self::Channels => "CH",
        }
    }
}

pub const MAX_LIBRARY_ENTRIES: usize = 200_000;

#[derive(Debug, Clone, Default)]
pub struct LibraryStatsSummary {
    pub total_tracks: usize,
    pub played_tracks: usize,
    pub favorite_tracks: usize,
    pub total_duration_secs: u64,
    pub top_formats: Vec<(String, usize)>,
    pub duplicate_groups: usize,
    pub duplicate_files: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibraryGroup {
    #[default]
    All,
    ByFormat,
    Favorites,
    Recent,
}

impl LibraryGroup {
    pub const ALL: [Self; 4] = [Self::All, Self::ByFormat, Self::Favorites, Self::Recent];

    pub const fn next(self) -> Self {
        match self {
            Self::All => Self::ByFormat,
            Self::ByFormat => Self::Favorites,
            Self::Favorites => Self::Recent,
            Self::Recent => Self::All,
        }
    }

    pub const fn prev(self) -> Self {
        match self {
            Self::All => Self::Recent,
            Self::ByFormat => Self::All,
            Self::Favorites => Self::ByFormat,
            Self::Recent => Self::Favorites,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::ByFormat => "Format",
            Self::Favorites => "Favorites",
            Self::Recent => "Recent",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryEntry {
    pub path: PathBuf,
    pub file_name: String,
    pub title: String,
    pub(crate) title_lower: String,
    pub format: String,
    pub channels: u16,
    pub duration: Option<Duration>,
    pub size: u64,
    pub mtime_secs: u64,
    pub favorite: bool,
    pub last_played_secs: u64,
    pub(crate) haystack_lower: String,
    pub(crate) char_mask: u64,
}

impl LibraryEntry {
    pub fn new(
        path: PathBuf,
        title: String,
        format: String,
        channels: u16,
        duration: Option<Duration>,
        size: u64,
        mtime_secs: u64,
    ) -> Self {
        let file_name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let display_title = if title.trim().is_empty() {
            file_name.clone()
        } else {
            title
        };
        let cleaned_title: String = display_title.chars().filter(|c| !c.is_control()).collect();
        let sort_base = cleaned_title.trim();
        let title_lower = if sort_base.is_empty() {
            file_name.to_lowercase()
        } else {
            sort_base.to_lowercase()
        };
        let haystack_lower = format!(
            "{}\0{}\0{}\0{}",
            file_name.to_lowercase(),
            title_lower,
            format.to_lowercase(),
            path.to_string_lossy().to_lowercase()
        );
        let char_mask = compute_char_mask(&haystack_lower);
        Self {
            path,
            file_name,
            title: display_title,
            title_lower,
            format,
            channels,
            duration,
            size,
            mtime_secs,
            favorite: false,
            last_played_secs: 0,
            haystack_lower,
            char_mask,
        }
    }

    /// Returns a concise canonical format tag (e.g. `MOD`, `XM`, `IT`, `MIDI`, `SID`)
    /// so versioned or verbose metadata strings group cleanly in format filters.
    pub fn format_tag(&self) -> Cow<'static, str> {
        canonical_format_tag(&self.format, &self.path)
    }
}

/// Normalizes a raw metadata format string (with file-extension fallback) into a
/// short uppercase format family tag.
pub fn canonical_format_tag(raw_format: &str, path: &Path) -> Cow<'static, str> {
    let trimmed = raw_format.trim();
    if !trimmed.is_empty() {
        let lower = trimmed.to_ascii_lowercase();
        const RULES: &[(&[&str], &str)] = &[
            (
                &["fasttracker 2", "fasttracker ii", "extended module"],
                "XM",
            ),
            (&["openmpt", "mptm"], "MPTM"),
            (&["impulse tracker"], "IT"),
            (&["scream tracker 3", "screamtracker 3"], "S3M"),
            (&["scream tracker 2", "screamtracker 2"], "STM"),
            (
                &[
                    "protracker",
                    "noisetracker",
                    "soundtracker",
                    "startrekker",
                    "fasttracker 1",
                    "taketracker",
                    "amiga mod",
                    "m.k.",
                    "flt4",
                    "flt8",
                    "octalyser",
                    "mod (",
                ],
                "MOD",
            ),
            (&["octamed", "mmd"], "MED"),
            (&["oktalyzer"], "OKT"),
            (&["multitracker"], "MTM"),
            (&["composer 669"], "669"),
            (&["farandole"], "FAR"),
            (&["ultratracker"], "ULT"),
            (&["polytracker"], "PTM"),
            (&["digibooster"], "DBM"),
            (&["madtracker"], "MT2"),
            (&["unreal"], "UMX"),
            (&["general digital music"], "GDM"),
            (&["imago orpheus"], "IMF"),
            (&["jazz jackrabbit"], "J2B"),
            (&["digitrakker"], "MDL"),
            (&["epic megagames", "protracker studio"], "PSM"),
            (&["real tracker"], "RTM"),
            (&["standard midi", "riff midi"], "MIDI"),
            (&["psid", "rsid", "sid"], "SID"),
            (&["sndh"], "SNDH"),
            (&["nsfe", "nsf"], "NSF"),
            (&["spc"], "SPC"),
            (&["gbs"], "GBS"),
            (&["vgm", "vgz"], "VGM"),
            (&["hively"], "HVL"),
            (&["dosbox"], "DRO"),
            (&["creative music"], "CMF"),
            (&["reality adlib"], "RAD"),
            (&["symmod"], "SYM"),
            (&["zsm", "commander x16", "vera"], "ZSM"),
            (&["furnace"], "FUR"),
            (&["atari sap", "sap ("], "SAP"),
            (&["pc engine", "turbografx"], "HES"),
            (&["zxay", "ay/ym", "ay-3-8910", "pro tracker 3"], "AY"),
            (&["doom mus", "dmx mus"], "MUS"),
            (&["extended midi", "xmidi"], "XMI"),
        ];
        for (needles, tag) in RULES {
            if needles.iter().any(|needle| lower.contains(needle)) {
                return Cow::Borrowed(tag);
            }
        }
        match lower.as_str() {
            "mid" | "midi" | "smf" | "rmi" => return Cow::Borrowed("MIDI"),
            "vgz" | "vgm" => return Cow::Borrowed("VGM"),
            "gbs" => return Cow::Borrowed("GBS"),
            "zsm" => return Cow::Borrowed("ZSM"),
            "fur" => return Cow::Borrowed("FUR"),
            "sap" => return Cow::Borrowed("SAP"),
            "hes" => return Cow::Borrowed("HES"),
            "ay" | "pt3" | "vtx" | "psg" | "ym" => return Cow::Borrowed("AY"),
            "mus" => return Cow::Borrowed("MUS"),
            "xmi" => return Cow::Borrowed("XMI"),
            _ => {}
        }
        if trimmed.len() <= 6 && !trimmed.contains(char::is_whitespace) {
            return Cow::Owned(trimmed.to_ascii_uppercase());
        }
    }

    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        let ext_lower = ext.to_ascii_lowercase();
        if !matches!(
            ext_lower.as_str(),
            "zip" | "gz" | "bz2" | "xz" | "lha" | "lzh" | "pp"
        ) {
            return match ext_lower.as_str() {
                "mid" | "midi" | "rmi" | "smf" => Cow::Borrowed("MIDI"),
                "vgz" => Cow::Borrowed("VGM"),
                _ => Cow::Owned(ext.to_ascii_uppercase()),
            };
        }
    }

    if !trimmed.is_empty() {
        let token = trimmed.split_whitespace().next().unwrap_or(trimmed);
        let clipped: String = token.chars().take(8).collect();
        return Cow::Owned(clipped.to_ascii_uppercase());
    }

    Cow::Borrowed("OTHER")
}

/// Computes a 64-bit ASCII character-presence bitmask for fast L1 pre-filtering.
/// Only maps ASCII alphanumerics and common path/name punctuation so non-ASCII
/// characters never cause false negatives.
pub fn compute_char_mask(lower_ascii: &str) -> u64 {
    let mut mask = 0_u64;
    for byte in lower_ascii.bytes() {
        let bit = match byte {
            b'a'..=b'z' => Some(u32::from(byte - b'a')),
            b'0'..=b'9' => Some(26 + u32::from(byte - b'0')),
            b'_' => Some(36),
            b'-' => Some(37),
            b'.' => Some(38),
            b'/' | b'\\' => Some(39),
            _ => None,
        };
        if let Some(shift) = bit {
            mask |= 1_u64 << shift;
        }
    }
    mask
}

pub fn mtime_to_secs(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn resolve_sources(sources: &[LibrarySource]) -> Vec<(PathBuf, bool)> {
    sources
        .iter()
        .filter_map(|src| {
            src.path
                .on_host(None)
                .ok()
                .flatten()
                .map(|root| (root, src.recursive))
        })
        .collect()
}

fn resolved_covers_path(resolved: &[(PathBuf, bool)], path: &Path) -> bool {
    resolved.iter().any(|(root, recursive)| {
        if *recursive {
            path.starts_with(root)
        } else {
            path.parent() == Some(root.as_path())
        }
    })
}

/// Prunes entries not covered by any active `LibrarySource`. Returns `true` if any entries were removed.
pub fn prune_entries_for_sources(
    entries: &mut Vec<LibraryEntry>,
    sources: &[LibrarySource],
) -> bool {
    let resolved = resolve_sources(sources);
    let before = entries.len();
    entries.retain(|entry| resolved_covers_path(&resolved, &entry.path));
    entries.len() != before
}

#[derive(Debug, Clone, Default)]
pub struct ScanStatus {
    pub active: bool,
    pub scanned: usize,
    pub generation: u64,
    pub error: Option<String>,
    pub dirty_rebuild: bool,
    pub last_scan_rebuild: Option<std::time::Instant>,
}

#[derive(Debug)]
pub struct LibraryIndex {
    entries: Vec<LibraryEntry>,
    by_path: HashMap<PathBuf, usize>,
    format_counts: Vec<(String, usize)>,
    format_counts_dirty: bool,
    filtered_indices: Vec<usize>,
    pub query: String,
    last_query: String,
    pub filter_active: bool,
    filter_snapshot: Option<String>,
    pub group: LibraryGroup,
    pub format_filter: Option<String>,
    pub sort: LibrarySort,
    pub show_filenames: bool,
    selected_path: Option<PathBuf>,
    pub page_size: Cell<usize>,
    pub scroll_offset: Cell<usize>,
    pub scan: ScanStatus,
}

impl Default for LibraryIndex {
    fn default() -> Self {
        Self::new()
    }
}

impl LibraryIndex {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            by_path: HashMap::new(),
            format_counts: Vec::new(),
            format_counts_dirty: false,
            filtered_indices: Vec::new(),
            query: String::new(),
            last_query: String::new(),
            filter_active: false,
            filter_snapshot: None,
            group: LibraryGroup::All,
            format_filter: None,
            sort: LibrarySort::NameAsc,
            show_filenames: false,
            selected_path: None,
            page_size: Cell::new(16),
            scroll_offset: Cell::new(0),
            scan: ScanStatus::default(),
        }
    }

    pub fn entries(&self) -> &[LibraryEntry] {
        &self.entries
    }

    pub fn filtered_indices(&self) -> &[usize] {
        &self.filtered_indices
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn filtered_len(&self) -> usize {
        self.filtered_indices.len()
    }

    pub fn entry_at_filtered(&self, filtered_pos: usize) -> Option<&LibraryEntry> {
        self.filtered_indices
            .get(filtered_pos)
            .and_then(|&idx| self.entries.get(idx))
    }

    pub fn selected_filtered_index(&self) -> Option<usize> {
        if self.filtered_indices.is_empty() {
            return None;
        }
        if let Some(path) = &self.selected_path
            && let Some(pos) = self
                .filtered_indices
                .iter()
                .position(|&idx| self.entries.get(idx).is_some_and(|e| &e.path == path))
        {
            return Some(pos);
        }
        Some(0)
    }

    pub fn selected_entry(&self) -> Option<&LibraryEntry> {
        self.selected_filtered_index()
            .and_then(|pos| self.entry_at_filtered(pos))
    }

    pub fn select_filtered_index(&mut self, pos: usize) {
        if let Some(entry) = self.entry_at_filtered(pos) {
            self.selected_path = Some(entry.path.clone());
        } else {
            self.selected_path = None;
        }
    }

    pub fn move_selection(&mut self, delta: isize) {
        let len = self.filtered_indices.len();
        if len == 0 {
            self.selected_path = None;
            return;
        }
        let current = self.selected_filtered_index().unwrap_or(0);
        let next = if delta < 0 {
            current.saturating_sub(delta.unsigned_abs())
        } else {
            current.saturating_add(delta as usize).min(len - 1)
        };
        self.select_filtered_index(next);
    }

    pub fn select_first(&mut self) {
        self.select_filtered_index(0);
    }

    pub fn select_last(&mut self) {
        if !self.filtered_indices.is_empty() {
            self.select_filtered_index(self.filtered_indices.len() - 1);
        }
    }

    pub fn toggle_show_filenames(&mut self) -> bool {
        self.show_filenames = !self.show_filenames;
        self.rebuild_filtered(true);
        self.show_filenames
    }

    pub fn set_group(&mut self, group: LibraryGroup) {
        if self.group != group {
            self.group = group;
            if group != LibraryGroup::ByFormat {
                self.format_filter = None;
            }
            self.rebuild_filtered(true);
        }
    }

    pub fn format_counts(&self) -> &[(String, usize)] {
        &self.format_counts
    }

    fn rebuild_format_counts(&mut self) {
        let mut counts: HashMap<Cow<'static, str>, usize> = HashMap::new();
        for entry in &self.entries {
            *counts.entry(entry.format_tag()).or_insert(0) += 1;
        }
        self.format_counts.clear();
        self.format_counts
            .extend(counts.into_iter().map(|(fmt, count)| (fmt.into_owned(), count)));
        self.format_counts
            .sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        self.format_counts_dirty = false;
    }

    pub fn set_format_filter(&mut self, fmt: Option<String>) {
        let normalized = fmt
            .map(|f| f.trim().to_uppercase())
            .filter(|f| !f.is_empty());
        if self.format_filter != normalized {
            self.format_filter = normalized;
            self.rebuild_filtered(true);
        }
    }

    pub fn step_format_filter(&mut self, forward: bool) {
        if self.group != LibraryGroup::ByFormat {
            return;
        }
        let formats = self.format_counts();
        if formats.is_empty() {
            self.set_format_filter(None);
            return;
        }
        let next = match &self.format_filter {
            None => {
                if forward {
                    Some(formats[0].0.clone())
                } else {
                    Some(formats[formats.len() - 1].0.clone())
                }
            }
            Some(cur) => {
                let idx = formats
                    .iter()
                    .position(|(f, _)| f.eq_ignore_ascii_case(cur));
                match idx {
                    None => Some(formats[0].0.clone()),
                    Some(i) => {
                        if forward {
                            if i + 1 < formats.len() {
                                Some(formats[i + 1].0.clone())
                            } else {
                                None
                            }
                        } else if i == 0 {
                            None
                        } else {
                            Some(formats[i - 1].0.clone())
                        }
                    }
                }
            }
        };
        self.set_format_filter(next);
    }

    pub fn cycle_group(&mut self, forward: bool) {
        let next = if forward {
            self.group.next()
        } else {
            self.group.prev()
        };
        self.set_group(next);
    }

    pub fn cycle_sort(&mut self) {
        self.sort = self.sort.next();
        self.rebuild_filtered(true);
    }

    pub fn start_filter(&mut self) {
        self.filter_snapshot = Some(self.query.clone());
        self.filter_active = true;
    }

    pub fn apply_filter(&mut self) {
        self.filter_active = false;
        self.filter_snapshot = None;
    }

    pub fn cancel_filter(&mut self) {
        if let Some(snapshot) = self.filter_snapshot.take() {
            self.query = snapshot;
        }
        self.filter_active = false;
        self.rebuild_filtered(true);
    }

    pub fn clear_filter(&mut self) {
        self.query.clear();
        self.filter_active = false;
        self.filter_snapshot = None;
        self.rebuild_filtered(true);
    }

    pub fn set_query(&mut self, query: String) {
        let incremental = !self.last_query.is_empty()
            && query.starts_with(&self.last_query)
            && self.group != LibraryGroup::Recent;
        self.query = query;
        self.rebuild_filtered(!incremental);
    }

    pub fn toggle_favorite_selected(&mut self) -> Option<(PathBuf, bool)> {
        let path = self.selected_entry()?.path.clone();
        let &idx = self.by_path.get(&path)?;
        let entry = self.entries.get_mut(idx)?;
        entry.favorite = !entry.favorite;
        let state = entry.favorite;
        if self.group == LibraryGroup::Favorites {
            self.rebuild_filtered(true);
        }
        Some((path, state))
    }

    pub fn set_favorite(&mut self, path: &Path, favorite: bool) {
        if let Some(&idx) = self.by_path.get(path)
            && let Some(entry) = self.entries.get_mut(idx)
        {
            entry.favorite = favorite;
            if self.group == LibraryGroup::Favorites {
                self.rebuild_filtered(true);
            }
        }
    }

    pub fn mark_played(&mut self, path: &Path) -> u64 {
        let secs = mtime_to_secs(SystemTime::now()).max(1);
        if let Some(&idx) = self.by_path.get(path)
            && let Some(entry) = self.entries.get_mut(idx)
        {
            entry.last_played_secs = secs;
            if self.group == LibraryGroup::Recent {
                self.rebuild_filtered(true);
            }
        }
        secs
    }

    pub fn apply_user_data(&mut self, user_data: &HashMap<PathBuf, (bool, u64)>) {
        if user_data.is_empty() || self.entries.is_empty() {
            return;
        }
        let mut changed = false;
        for entry in &mut self.entries {
            if let Some(&(fav, played)) = user_data.get(&entry.path)
                && (entry.favorite != fav || entry.last_played_secs != played)
            {
                entry.favorite = fav;
                entry.last_played_secs = played;
                changed = true;
            }
        }
        if changed {
            self.rebuild_filtered(true);
        }
    }

    pub fn upsert_batch_deferred(&mut self, batch: Vec<LibraryEntry>) -> bool {
        if batch.is_empty() {
            return false;
        }
        for mut incoming in batch {
            if let Some(&idx) = self.by_path.get(&incoming.path)
                && let Some(existing) = self.entries.get_mut(idx)
            {
                incoming.favorite = existing.favorite || incoming.favorite;
                incoming.last_played_secs =
                    existing.last_played_secs.max(incoming.last_played_secs);
                *existing = incoming;
            } else if self.entries.len() < MAX_LIBRARY_ENTRIES {
                let idx = self.entries.len();
                self.by_path.insert(incoming.path.clone(), idx);
                self.entries.push(incoming);
            }
        }
        self.format_counts_dirty = true;
        true
    }

    /// Prunes entries no longer covered by any active `LibrarySource` or missing from `seen_paths`.
    pub fn retain_covered(
        &mut self,
        sources: &[LibrarySource],
        seen_paths: Option<&HashSet<PathBuf>>,
    ) {
        let resolved = resolve_sources(sources);
        let before = self.entries.len();
        self.entries.retain(|entry| {
            let covered = resolved_covers_path(&resolved, &entry.path);
            let seen = seen_paths.is_none_or(|set| set.contains(&entry.path));
            covered && seen
        });
        if self.entries.len() != before {
            self.format_counts_dirty = true;
            self.reindex_map();
            self.rebuild_filtered(true);
        }
    }

    pub fn existing_metadata_map(&self) -> HashMap<PathBuf, (u64, u64)> {
        self.entries
            .iter()
            .map(|entry| (entry.path.clone(), (entry.size, entry.mtime_secs)))
            .collect()
    }

    /// Computes summary stats and duplicate `(filename, size)` groups for the Stats overlay.
    pub fn stats_summary(&self) -> LibraryStatsSummary {
        let mut by_format: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        let mut dup_counts: HashMap<(String, u64), usize> = HashMap::new();
        let mut favorites = 0usize;
        let mut played = 0usize;
        let mut total_secs = 0u64;
        for e in &self.entries {
            *by_format.entry(e.format_tag().into_owned()).or_insert(0) += 1;
            *dup_counts
                .entry((e.file_name.to_ascii_lowercase(), e.size))
                .or_insert(0) += 1;
            if e.favorite {
                favorites += 1;
            }
            if e.last_played_secs > 0 {
                played += 1;
            }
            if let Some(d) = e.duration {
                total_secs = total_secs.saturating_add(d.as_secs());
            }
        }
        let mut top_formats: Vec<(String, usize)> = by_format.into_iter().collect();
        top_formats.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let duplicate_groups = dup_counts.values().filter(|&&c| c > 1).count();
        let duplicate_files: usize = dup_counts
            .values()
            .filter(|&&c| c > 1)
            .map(|&c| c - 1)
            .sum();
        LibraryStatsSummary {
            total_tracks: self.entries.len(),
            played_tracks: played,
            favorite_tracks: favorites,
            total_duration_secs: total_secs,
            top_formats,
            duplicate_groups,
            duplicate_files,
        }
    }

    fn reindex_map(&mut self) {
        self.by_path.clear();
        for (idx, entry) in self.entries.iter().enumerate() {
            self.by_path.insert(entry.path.clone(), idx);
        }
    }

    pub fn rebuild_filtered(&mut self, full_rescan: bool) {
        if self.format_counts_dirty {
            self.rebuild_format_counts();
        }
        let tokens: Vec<String> = self
            .query
            .split_whitespace()
            .map(|token| token.to_lowercase())
            .collect();
        let query_mask = tokens
            .iter()
            .fold(0_u64, |acc, token| acc | compute_char_mask(token));

        let mut dup_keys: Option<HashSet<(String, u64)>> = None;
        if tokens.iter().any(|t| t == "dup:yes" || t == "dup:true") {
            let mut counts: HashMap<(String, u64), usize> = HashMap::new();
            for e in &self.entries {
                *counts
                    .entry((e.file_name.to_ascii_lowercase(), e.size))
                    .or_insert(0) += 1;
            }
            dup_keys = Some(
                counts
                    .into_iter()
                    .filter(|(_, c)| *c > 1)
                    .map(|(k, _)| k)
                    .collect(),
            );
        }

        let matches = |entry: &LibraryEntry| -> bool {
            let group_ok = match self.group {
                LibraryGroup::All => true,
                LibraryGroup::ByFormat => match &self.format_filter {
                    None => true,
                    Some(fmt) => entry.format_tag().eq_ignore_ascii_case(fmt),
                },
                LibraryGroup::Favorites => entry.favorite,
                LibraryGroup::Recent => entry.last_played_secs > 0,
            };
            if !group_ok {
                return false;
            }
            if tokens.is_empty() {
                return true;
            }
            for token in &tokens {
                if let Some((prefix, val)) = token.split_once(':') {
                    match prefix {
                        "fmt" | "format" | "chip" => {
                            if !entry.format_tag().to_ascii_lowercase().contains(val) {
                                return false;
                            }
                            continue;
                        }
                        "ch" | "channels" => {
                            let ok = if let Some(n) = val.strip_prefix('>').and_then(|s| s.parse::<u16>().ok()) {
                                entry.channels > n
                            } else if let Some(n) = val.strip_prefix('<').and_then(|s| s.parse::<u16>().ok()) {
                                entry.channels < n
                            } else if let Ok(n) = val.parse::<u16>() {
                                entry.channels == n
                            } else {
                                true
                            };
                            if !ok {
                                return false;
                            }
                            continue;
                        }
                        "fav" | "star" => {
                            let want = matches!(val, "1" | "yes" | "true");
                            if entry.favorite != want {
                                return false;
                            }
                            continue;
                        }
                        "unplayed" => {
                            let want = matches!(val, "1" | "yes" | "true");
                            if (entry.last_played_secs == 0) != want {
                                return false;
                            }
                            continue;
                        }
                        "dup" => {
                            if let Some(ref dups) = dup_keys
                                && !dups.contains(&(entry.file_name.to_ascii_lowercase(), entry.size))
                            {
                                return false;
                            }
                            continue;
                        }
                        "author" | "sample" | "msg" | "tag" => {
                            if !val.is_empty() && !entry.haystack_lower.contains(val) {
                                return false;
                            }
                            continue;
                        }
                        _ => {}
                    }
                }
                if !entry.haystack_lower.contains(token.as_str()) {
                    return false;
                }
            }
            let _ = query_mask;
            true
        };

        let did_full_rebuild =
            full_rescan || self.filtered_indices.is_empty() && self.last_query.is_empty();
        if did_full_rebuild {
            self.filtered_indices.clear();
            for (idx, entry) in self.entries.iter().enumerate() {
                if matches(entry) {
                    self.filtered_indices.push(idx);
                }
            }
        } else {
            let entries = &self.entries;
            self.filtered_indices
                .retain(|&idx| entries.get(idx).is_some_and(matches));
        }

        self.last_query = self.query.clone();

        // Incremental `retain` preserves the existing sort order.
        if did_full_rebuild {
            let entries = &self.entries;
            let sort = self.sort;
            let group = self.group;
            let show_filenames = self.show_filenames;
            let cmp_name = |ea: &LibraryEntry, eb: &LibraryEntry| {
                if show_filenames {
                    cmp_ascii_ci(&ea.file_name, &eb.file_name)
                        .then_with(|| ea.file_name.cmp(&eb.file_name))
                } else {
                    ea.title_lower
                        .cmp(&eb.title_lower)
                        .then_with(|| ea.file_name.cmp(&eb.file_name))
                }
            };
            if group == LibraryGroup::ByFormat
                || (matches!(group, LibraryGroup::All | LibraryGroup::Favorites)
                    && sort == LibrarySort::Format)
            {
                let mut keyed: Vec<(usize, Cow<'static, str>)> = self
                    .filtered_indices
                    .iter()
                    .map(|&idx| (idx, entries[idx].format_tag()))
                    .collect();
                keyed.sort_by(|(a, tag_a), (b, tag_b)| {
                    tag_a
                        .cmp(tag_b)
                        .then_with(|| cmp_name(&entries[*a], &entries[*b]))
                });
                self.filtered_indices.clear();
                self.filtered_indices
                    .extend(keyed.into_iter().map(|(idx, _)| idx));
            } else {
                self.filtered_indices.sort_by(|&a, &b| {
                    let ea = &entries[a];
                    let eb = &entries[b];
                    match group {
                        LibraryGroup::Recent => eb
                            .last_played_secs
                            .cmp(&ea.last_played_secs)
                            .then_with(|| cmp_name(ea, eb)),
                        _ => match sort {
                            LibrarySort::NameAsc => cmp_name(ea, eb),
                            LibrarySort::NameDesc => cmp_name(eb, ea),
                            LibrarySort::Duration => eb
                                .duration
                                .cmp(&ea.duration)
                                .then_with(|| cmp_name(ea, eb)),
                            LibrarySort::Channels => eb
                                .channels
                                .cmp(&ea.channels)
                                .then_with(|| cmp_name(ea, eb)),
                            LibrarySort::Format => unreachable!(),
                        },
                    }
                });
            }
        }

        if self.selected_filtered_index().is_none() {
            self.selected_path = None;
        } else if self.selected_path.is_none() {
            self.select_filtered_index(0);
        }
    }

    pub fn apply_loaded_cache(&mut self, loaded: Vec<LibraryEntry>) {
        self.entries = loaded;
        self.format_counts_dirty = true;
        self.reindex_map();
        self.rebuild_filtered(true);
    }
}

fn cmp_ascii_ci(a: &str, b: &str) -> std::cmp::Ordering {
    for (ba, bb) in a.bytes().zip(b.bytes()) {
        let ord = ba.to_ascii_lowercase().cmp(&bb.to_ascii_lowercase());
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
    }
    a.len().cmp(&b.len())
}
