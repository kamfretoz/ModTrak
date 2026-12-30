use std::{borrow::Cow, path::Path, time::Duration};

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

#[inline]
fn is_unsafe_text_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{200e}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}

pub(in crate::ui) fn safe_text(text: &str) -> Cow<'_, str> {
    if text.bytes().all(|b| b.is_ascii() && !b.is_ascii_control())
        || !text.chars().any(is_unsafe_text_char)
    {
        return Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if is_unsafe_text_char(c) {
            for esc in c.escape_default() {
                out.push(esc);
            }
        } else {
            out.push(c);
        }
    }
    Cow::Owned(out)
}

#[inline]
pub(in crate::ui) fn display_width(text: &str) -> usize {
    if text.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        text.len()
    } else {
        UnicodeWidthStr::width(text)
    }
}

pub(in crate::ui) fn clip_cells(text: &str, max_cells: usize) -> &str {
    if max_cells == 0 {
        return "";
    }
    if text.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        return &text[..text.len().min(max_cells)];
    }
    let mut end = 0usize;
    let mut used = 0usize;
    for (idx, ch) in text.char_indices() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > max_cells {
            break;
        }
        used += w;
        end = idx + ch.len_utf8();
    }
    &text[..end]
}

pub(in crate::ui) fn clip_ellipsis(text: &str, max_cells: usize, ascii: bool) -> Cow<'_, str> {
    if display_width(text) <= max_cells {
        return Cow::Borrowed(text);
    }
    if max_cells == 0 {
        return Cow::Borrowed("");
    }
    let ell = if ascii { "..." } else { "…" };
    let ell_w = display_width(ell);
    if max_cells <= ell_w {
        return Cow::Borrowed(clip_cells(ell, max_cells));
    }
    let prefix = clip_cells(text, max_cells - ell_w);
    let mut out = String::with_capacity(prefix.len() + ell.len());
    out.push_str(prefix);
    out.push_str(ell);
    Cow::Owned(out)
}

pub(in crate::ui) fn safe_clip_ellipsis(text: &str, max_cells: usize, ascii: bool) -> Cow<'_, str> {
    match safe_text(text) {
        Cow::Borrowed(clean) => clip_ellipsis(clean, max_cells, ascii),
        Cow::Owned(escaped) => Cow::Owned(clip_ellipsis(&escaped, max_cells, ascii).into_owned()),
    }
}

pub(in crate::ui) fn safe_tail_clip(text: &str, max_cells: usize, ascii: bool) -> Cow<'_, str> {
    match safe_text(text) {
        Cow::Borrowed(clean) => tail_clip(clean, max_cells, ascii),
        Cow::Owned(escaped) => Cow::Owned(tail_clip(&escaped, max_cells, ascii).into_owned()),
    }
}

pub(in crate::ui) fn tail_clip(text: &str, max_cells: usize, ascii: bool) -> Cow<'_, str> {
    if display_width(text) <= max_cells {
        return Cow::Borrowed(text);
    }
    let ellipsis = if ascii { "..." } else { "…" };
    let ell_w = display_width(ellipsis);
    if max_cells <= ell_w {
        return Cow::Borrowed("");
    }
    let budget = max_cells - ell_w;
    if text.bytes().all(|b| (0x20..0x7f).contains(&b)) {
        let start = text.len().saturating_sub(budget);
        return Cow::Owned(format!("{ellipsis}{}", &text[start..]));
    }
    let mut used = 0usize;
    let mut start = text.len();
    for (idx, ch) in text.char_indices().rev() {
        let w = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + w > budget {
            break;
        }
        used += w;
        start = idx;
    }
    Cow::Owned(format!("{ellipsis}{}", &text[start..]))
}

pub(in crate::ui) fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    }
}

pub(in crate::ui) fn format_ext(path: &Path) -> Cow<'static, str> {
    const PREFIXES: [(&str, &str); 6] = [
        ("mod.", "MOD"),
        ("xm.", "XM"),
        ("s3m.", "S3M"),
        ("it.", "IT"),
        ("med.", "MED"),
        ("okt.", "OKT"),
    ];
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        for (prefix, label) in PREFIXES {
            if name.len() > prefix.len()
                && name
                    .get(..prefix.len())
                    .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
            {
                return Cow::Borrowed(label);
            }
        }
    }
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return Cow::Borrowed("--");
    };
    if ext.eq_ignore_ascii_case("mid") {
        Cow::Borrowed("MIDI")
    } else {
        Cow::Owned(ext.to_ascii_uppercase())
    }
}

pub(in crate::ui) fn short_parent_dir(path: &Path) -> String {
    let Some(parent) = path.parent() else {
        return String::new();
    };
    let mut parts: Vec<_> = parent.iter().rev().take(2).collect();
    parts.reverse();
    let mut out = String::new();
    for (idx, part) in parts.into_iter().enumerate() {
        if idx > 0 {
            out.push('/');
        }
        out.push_str(&safe_text(&part.to_string_lossy()));
    }
    out
}

pub(in crate::ui) fn format_mmss(duration: Duration) -> String {
    let secs = duration.as_secs();
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

pub(in crate::ui) fn format_total_duration(duration: Duration) -> String {
    let secs = duration.as_secs();
    let hours = secs / 3600;
    if hours > 0 {
        format!("{}:{:02}:{:02}", hours, (secs % 3600) / 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

pub(in crate::ui) fn format_seconds_mmss(seconds: f64) -> String {
    format_mmss(Duration::from_secs(seconds.max(0.0) as u64))
}

pub(in crate::ui) fn format_midi_note(pitch: u8) -> String {
    const NAMES: [&str; 12] = [
        "C-", "C#", "D-", "D#", "E-", "F-", "F#", "G-", "G#", "A-", "A#", "B-",
    ];
    let name = NAMES[usize::from(pitch % 12)];
    let oct = i32::from(pitch / 12) - 1;
    format!("{name}{oct}")
}

pub(in crate::ui) fn parse_tracker_note(note: &str) -> Option<u8> {
    let bytes = note.as_bytes();
    if bytes.len() < 3 {
        return None;
    }
    let semitone = match (bytes[0], bytes[1]) {
        (b'C', b'-') => 0,
        (b'C', b'#') | (b'D', b'b') => 1,
        (b'D', b'-') => 2,
        (b'D', b'#') | (b'E', b'b') => 3,
        (b'E', b'-') => 4,
        (b'F', b'-') => 5,
        (b'F', b'#') | (b'G', b'b') => 6,
        (b'G', b'-') => 7,
        (b'G', b'#') | (b'A', b'b') => 8,
        (b'A', b'-') => 9,
        (b'A', b'#') | (b'B', b'b') => 10,
        (b'B', b'-') => 11,
        _ => return None,
    };
    let oct = (bytes[2] as char).to_digit(10)?;
    u8::try_from((oct + 1) * 12 + semitone)
        .ok()
        .filter(|&p| p <= 127)
}

pub(in crate::ui) const MAX_FOLDER_COL_WIDTH: usize = 32;

/// Chooses the `Folder` column width from the visible rows, prioritizing `Title` first.
/// Grows beyond `MAX_FOLDER_COL_WIDTH` when `Title` already fits with extra space to spare.
pub(in crate::ui) fn auto_fit_folder_width(
    avail: usize,
    title_max: usize,
    folder_max: usize,
    min_folder: usize,
    fallback_folder: usize,
) -> u16 {
    let dynamic_cap = MAX_FOLDER_COL_WIDTH.max(avail.saturating_sub(title_max));
    let desired_folder = folder_max.clamp(min_folder, dynamic_cap);
    let min_title = 12usize;
    let max_for_folder = avail.saturating_sub(min_title).max(min_folder);
    let w = if title_max.saturating_add(desired_folder) <= avail {
        desired_folder
    } else if title_max <= avail.saturating_sub(min_folder) {
        avail
            .saturating_sub(title_max)
            .clamp(min_folder, desired_folder)
    } else {
        desired_folder
            .min(fallback_folder)
            .min(max_for_folder)
            .max(min_folder)
    };
    u16::try_from(w).unwrap_or(u16::MAX)
}
