//! Pure-Rust Standard MIDI File (SMF Type-1) exporter for tracker modules and chip scores.

use std::io;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MidiNoteEvent {
    pub tick: u32,
    pub duration_ticks: u32,
    pub channel: u8,
    pub pitch: u8,
    pub velocity: u8,
}

#[derive(Debug, Clone)]
pub struct MidiTrackExport {
    pub name: String,
    pub channel: u8,
    pub program: Option<u8>,
    pub notes: Vec<MidiNoteEvent>,
}

/// Encodes an unsigned 28-bit integer as MIDI Variable-Length Quantity (VLQ).
pub fn push_vlq(out: &mut Vec<u8>, mut value: u32) {
    let mut buf = [0u8; 4];
    let mut len = 0usize;
    buf[0] = (value & 0x7F) as u8;
    len += 1;
    value >>= 7;
    while value > 0 && len < 4 {
        buf[len] = ((value & 0x7F) as u8) | 0x80;
        len += 1;
        value >>= 7;
    }
    for i in (0..len).rev() {
        out.push(buf[i]);
    }
}

/// Builds a valid SMF Type-1 (`.mid`) byte stream from a title, initial BPM, ticks-per-quarter-note,
/// and per-channel note tracks.
pub fn build_smf_type1(
    title: &str,
    bpm: u16,
    tpqn: u16,
    tracks: &[MidiTrackExport],
) -> Vec<u8> {
    let tpqn = tpqn.max(24);
    let bpm = bpm.clamp(32, 300);
    let num_tracks = (1 + tracks.len()).min(u16::MAX as usize) as u16;

    let mut out = Vec::with_capacity(1024);
    // MThd header
    out.extend_from_slice(b"MThd");
    out.extend_from_slice(&6u32.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes()); // Type 1 (multi-track synchronous)
    out.extend_from_slice(&num_tracks.to_be_bytes());
    out.extend_from_slice(&tpqn.to_be_bytes());

    // Track 0: Tempo & Title meta track
    let mut t0 = Vec::new();
    let title_bytes = title.as_bytes();
    let title_len = title_bytes.len().min(127);
    push_vlq(&mut t0, 0);
    t0.extend_from_slice(&[0xFF, 0x03, title_len as u8]);
    t0.extend_from_slice(&title_bytes[..title_len]);

    let us_per_quarter = 60_000_000u32 / u32::from(bpm);
    push_vlq(&mut t0, 0);
    t0.extend_from_slice(&[
        0xFF,
        0x51,
        0x03,
        ((us_per_quarter >> 16) & 0xFF) as u8,
        ((us_per_quarter >> 8) & 0xFF) as u8,
        (us_per_quarter & 0xFF) as u8,
    ]);
    // End of track
    push_vlq(&mut t0, 0);
    t0.extend_from_slice(&[0xFF, 0x2F, 0x00]);
    write_track_chunk(&mut out, &t0);

    // Note tracks
    for trk in tracks.iter().take(usize::from(num_tracks.saturating_sub(1))) {
        let mut data = Vec::new();
        let name_bytes = trk.name.as_bytes();
        let name_len = name_bytes.len().min(127);
        if name_len > 0 {
            push_vlq(&mut data, 0);
            data.extend_from_slice(&[0xFF, 0x03, name_len as u8]);
            data.extend_from_slice(&name_bytes[..name_len]);
        }
        let ch = trk.channel & 0x0F;
        if let Some(prog) = trk.program {
            push_vlq(&mut data, 0);
            data.extend_from_slice(&[0xC0 | ch, prog & 0x7F]);
        }

        // Flatten notes into sorted (tick, is_note_on, pitch, velocity)
        // Put Note Off before Note On at identical ticks so re-triggers don't collide.
        let mut events: Vec<(u32, u8, u8, u8)> = Vec::with_capacity(trk.notes.len() * 2);
        for n in &trk.notes {
            let pitch = n.pitch.min(127);
            let vel = n.velocity.clamp(1, 127);
            let dur = n.duration_ticks.max(1);
            events.push((n.tick, 1, pitch, vel));
            events.push((n.tick.saturating_add(dur), 0, pitch, 0));
        }
        events.sort_by_key(|&(tick, kind, pitch, _)| (tick, kind, pitch));

        let mut last_tick = 0u32;
        for (tick, kind, pitch, vel) in events {
            let delta = tick.saturating_sub(last_tick);
            last_tick = tick;
            push_vlq(&mut data, delta);
            if kind == 1 {
                data.extend_from_slice(&[0x90 | ch, pitch, vel]);
            } else {
                data.extend_from_slice(&[0x80 | ch, pitch, 0]);
            }
        }
        push_vlq(&mut data, 0);
        data.extend_from_slice(&[0xFF, 0x2F, 0x00]);
        write_track_chunk(&mut out, &data);
    }

    out
}

fn write_track_chunk(out: &mut Vec<u8>, body: &[u8]) {
    out.extend_from_slice(b"MTrk");
    out.extend_from_slice(&(body.len() as u32).to_be_bytes());
    out.extend_from_slice(body);
}

/// Parses a tracker formatted note string (e.g. `"C-4"`, `"F#5"`, `"A-3"`) into a MIDI pitch (0..=127).
pub fn parse_tracker_note_to_midi(cell_prefix: &str) -> Option<u8> {
    let s = cell_prefix.trim();
    if s.len() < 3 {
        return None;
    }
    let bytes = s.as_bytes();
    let base: i32 = match bytes[0] {
        b'C' | b'c' => 0,
        b'D' | b'd' => 2,
        b'E' | b'e' => 4,
        b'F' | b'f' => 5,
        b'G' | b'g' => 7,
        b'A' | b'a' => 9,
        b'B' | b'b' => 11,
        _ => return None,
    };
    let sharp: i32 = match bytes[1] {
        b'-' | b'.' => 0,
        b'#' => 1,
        b'b' => -1,
        _ => return None,
    };
    let oct = i32::from(bytes[2].checked_sub(b'0')?);
    if oct > 9 {
        return None;
    }
    let midi = (oct + 1) * 12 + base + sharp;
    u8::try_from(midi).ok().filter(|&m| m <= 127)
}

pub fn write_smf_file(path: &std::path::Path, smf_bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, smf_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_valid_smf_type1_header_and_notes() {
        let track = MidiTrackExport {
            name: "Ch 01".to_owned(),
            channel: 0,
            program: Some(80),
            notes: vec![
                MidiNoteEvent {
                    tick: 0,
                    duration_ticks: 120,
                    channel: 0,
                    pitch: 60,
                    velocity: 100,
                },
                MidiNoteEvent {
                    tick: 120,
                    duration_ticks: 120,
                    channel: 0,
                    pitch: 64,
                    velocity: 100,
                },
            ],
        };
        let bytes = build_smf_type1("Test Song", 125, 480, &[track]);
        assert_eq!(&bytes[0..4], b"MThd");
        assert_eq!(u16::from_be_bytes([bytes[8], bytes[9]]), 1); // Type 1
        assert_eq!(u16::from_be_bytes([bytes[10], bytes[11]]), 2); // 2 tracks
        assert_eq!(&bytes[14..18], b"MTrk");
        assert_eq!(parse_tracker_note_to_midi("C-4"), Some(60));
        assert_eq!(parse_tracker_note_to_midi("F#5"), Some(78));
        assert_eq!(parse_tracker_note_to_midi("..."), None);
    }
}
