//! Pure-Rust converters from classic DOS game MIDI containers (`.mus`, `.xmi`, `.hmi`, `.hmp`,
//! and RIFF `.rmi`) into Standard MIDI File (SMF) byte streams.

use std::borrow::Cow;

use modtrak_audio_core::midi_export::push_vlq;

/// If `bytes` is a recognized non-SMF MIDI container (`.mus`, `.xmi`, `.hmi`, `.hmp`, `.rmi`),
/// converts it to a standard SMF byte stream. Otherwise returns `Cow::Borrowed(bytes)`.
pub fn normalize_to_smf(bytes: &[u8]) -> Cow<'_, [u8]> {
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"RMID"
        && let Some(smf) = extract_riff_rmid(bytes)
    {
        return Cow::Owned(smf);
    }
    if bytes.len() >= 16 && &bytes[0..4] == b"MUS\x1A"
        && let Some(smf) = convert_dmx_mus(bytes)
    {
        return Cow::Owned(smf);
    }
    if bytes.len() >= 12
        && (&bytes[0..4] == b"FORM" || &bytes[0..4] == b"CAT ")
        && bytes.windows(4).any(|w| w == b"XMID" || w == b"EVNT")
        && let Some(smf) = convert_xmi(bytes)
    {
        return Cow::Owned(smf);
    }
    if bytes.len() >= 32 && bytes.starts_with(b"HMIMIDIP")
        && let Some(smf) = convert_hmp(bytes)
    {
        return Cow::Owned(smf);
    }
    if bytes.len() >= 32 && bytes.starts_with(b"HMI-MIDISONG")
        && let Some(smf) = convert_hmi(bytes)
    {
        return Cow::Owned(smf);
    }
    Cow::Borrowed(bytes)
}

fn extract_riff_rmid(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut off = 12usize;
    while off + 8 <= bytes.len() {
        let id = &bytes[off..off + 4];
        let size = u32::from_le_bytes([
            bytes[off + 4],
            bytes[off + 5],
            bytes[off + 6],
            bytes[off + 7],
        ]) as usize;
        off += 8;
        if id == b"data" && off + size <= bytes.len() {
            return Some(bytes[off..off + size].to_vec());
        }
        off = off.saturating_add(size + (size & 1));
    }
    None
}

/// Converts Doom / Heretic / Hexen DMX `.mus` (`MUS\x1A`) to SMF Type-0 (140 Hz tick rate).
fn convert_dmx_mus(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 16 || &bytes[0..4] != b"MUS\x1A" {
        return None;
    }
    let score_len = u16::from_le_bytes([bytes[4], bytes[5]]) as usize;
    let score_start = u16::from_le_bytes([bytes[6], bytes[7]]) as usize;
    if score_start >= bytes.len() {
        return None;
    }
    let score_end = score_start.saturating_add(score_len).min(bytes.len());
    let data = &bytes[score_start..score_end];

    let mut trk = Vec::with_capacity(data.len() * 2 + 32);
    // 140 Hz tick rate => 70 ticks per quarter at 120 BPM (500,000 us/quarter)
    push_vlq(&mut trk, 0);
    trk.extend_from_slice(&[0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20]);

    let mut channel_vol = [100u8; 16];
    let map_ch = |ch: u8| -> u8 {
        match ch & 0x0F {
            15 => 9, // MUS percussion -> GM channel 10 (index 9)
            9 => 15,
            c => c,
        }
    };

    let mut pos = 0usize;
    let mut pending_delta = 0u32;

    while pos < data.len() {
        let desc = data[pos];
        pos += 1;
        let last = (desc & 0x80) != 0;
        let ev_type = (desc >> 4) & 0x07;
        let ch = map_ch(desc & 0x0F);

        match ev_type {
            0 => {
                // Release Note
                if pos >= data.len() {
                    break;
                }
                let note = data[pos] & 0x7F;
                pos += 1;
                push_vlq(&mut trk, pending_delta);
                pending_delta = 0;
                trk.extend_from_slice(&[0x80 | ch, note, 64]);
            }
            1 => {
                // Play Note
                if pos >= data.len() {
                    break;
                }
                let b = data[pos];
                pos += 1;
                let note = b & 0x7F;
                let vol = if (b & 0x80) != 0 {
                    if pos >= data.len() {
                        break;
                    }
                    let v = data[pos] & 0x7F;
                    pos += 1;
                    channel_vol[usize::from(ch)] = v;
                    v
                } else {
                    channel_vol[usize::from(ch)]
                };
                push_vlq(&mut trk, pending_delta);
                pending_delta = 0;
                trk.extend_from_slice(&[0x90 | ch, note, vol]);
            }
            2 => {
                // Pitch Bend (8-bit unsigned centered at 128 -> 14-bit centered at 8192)
                if pos >= data.len() {
                    break;
                }
                let bend8 = u16::from(data[pos]);
                pos += 1;
                let bend14 = bend8 << 6;
                push_vlq(&mut trk, pending_delta);
                pending_delta = 0;
                trk.extend_from_slice(&[
                    0xE0 | ch,
                    (bend14 & 0x7F) as u8,
                    ((bend14 >> 7) & 0x7F) as u8,
                ]);
            }
            3 => {
                // System Event
                if pos >= data.len() {
                    break;
                }
                let sys = data[pos] & 0x7F;
                pos += 1;
                let cc = match sys {
                    10 => Some(120u8), // All Sounds Off
                    11 => Some(123u8), // All Notes Off
                    12 => Some(126u8), // Mono
                    13 => Some(127u8), // Poly
                    14 => Some(121u8), // Reset All Controllers
                    _ => None,
                };
                if let Some(cc_num) = cc {
                    push_vlq(&mut trk, pending_delta);
                    pending_delta = 0;
                    trk.extend_from_slice(&[0xB0 | ch, cc_num, 0]);
                }
            }
            4 => {
                // Controller / Program Change
                if pos + 1 >= data.len() {
                    break;
                }
                let ctrl = data[pos] & 0x7F;
                let val = data[pos + 1] & 0x7F;
                pos += 2;
                push_vlq(&mut trk, pending_delta);
                pending_delta = 0;
                if ctrl == 0 {
                    trk.extend_from_slice(&[0xC0 | ch, val]);
                } else {
                    let midi_cc = match ctrl {
                        1 => 0,  // Bank Select
                        2 => 1,  // Modulation
                        3 => 7,  // Volume
                        4 => 10, // Pan
                        5 => 11, // Expression
                        6 => 91, // Reverb
                        7 => 93, // Chorus
                        8 => 64, // Sustain
                        9 => 67, // Soft Pedal
                        _ => ctrl,
                    };
                    trk.extend_from_slice(&[0xB0 | ch, midi_cc, val]);
                }
            }
            6 => break, // Score End
            _ => {}
        }

        if last {
            let mut delay = 0u32;
            while pos < data.len() {
                let b = data[pos];
                pos += 1;
                delay = (delay << 7) | u32::from(b & 0x7F);
                if (b & 0x80) == 0 {
                    break;
                }
            }
            pending_delta = pending_delta.saturating_add(delay);
        }
    }

    push_vlq(&mut trk, pending_delta);
    trk.extend_from_slice(&[0xFF, 0x2F, 0x00]);
    Some(wrap_smf_single_track(70, &trk))
}

/// Converts Miles Sound System `.xmi` (IFF `EVNT` chunk, 120 Hz fixed tick rate) to SMF Type-0.
fn convert_xmi(bytes: &[u8]) -> Option<Vec<u8>> {
    let evnt_pos = bytes.windows(4).position(|w| w == b"EVNT")?;
    if evnt_pos + 8 > bytes.len() {
        return None;
    }
    let chunk_len = u32::from_be_bytes([
        bytes[evnt_pos + 4],
        bytes[evnt_pos + 5],
        bytes[evnt_pos + 6],
        bytes[evnt_pos + 7],
    ]) as usize;
    let start = evnt_pos + 8;
    let end = start.saturating_add(chunk_len).min(bytes.len());
    let data = &bytes[start..end];

    let mut events: Vec<(u32, Vec<u8>)> = Vec::new();
    let mut pos = 0usize;
    let mut cur_tick = 0u32;

    while pos < data.len() {
        let b = data[pos];
        if b < 0x80 {
            // XMI delay byte (sum consecutive < 0x80 bytes)
            cur_tick = cur_tick.saturating_add(u32::from(b));
            pos += 1;
            continue;
        }
        pos += 1;
        let kind = b & 0xF0;
        let ch = b & 0x0F;
        match kind {
            0x90 => {
                if pos + 1 >= data.len() {
                    break;
                }
                let note = data[pos] & 0x7F;
                let vel = data[pos + 1] & 0x7F;
                pos += 2;
                // Read inline duration VLQ
                let mut dur = 0u32;
                while pos < data.len() {
                    let db = data[pos];
                    pos += 1;
                    dur = (dur << 7) | u32::from(db & 0x7F);
                    if (db & 0x80) == 0 {
                        break;
                    }
                }
                events.push((cur_tick, vec![0x90 | ch, note, vel]));
                events.push((cur_tick.saturating_add(dur.max(1)), vec![0x80 | ch, note, 0]));
            }
            0x80 | 0xA0 | 0xB0 | 0xE0 => {
                if pos + 1 >= data.len() {
                    break;
                }
                events.push((cur_tick, vec![b, data[pos] & 0x7F, data[pos + 1] & 0x7F]));
                pos += 2;
            }
            0xC0 | 0xD0 => {
                if pos >= data.len() {
                    break;
                }
                events.push((cur_tick, vec![b, data[pos] & 0x7F]));
                pos += 1;
            }
            0xF0 if b == 0xFF => {
                if pos + 1 >= data.len() {
                    break;
                }
                let meta_type = data[pos];
                pos += 1;
                let mut len = 0usize;
                while pos < data.len() {
                    let lb = data[pos];
                    pos += 1;
                    len = (len << 7) | usize::from(lb & 0x7F);
                    if (lb & 0x80) == 0 {
                        break;
                    }
                }
                if meta_type == 0x2F {
                    break;
                }
                pos = pos.saturating_add(len);
            }
            _ => break,
        }
    }

    events.sort_by_key(|(tick, _)| *tick);
    let mut trk = Vec::with_capacity(events.len() * 4 + 32);
    // 120 Hz tick rate => 60 ticks per quarter at 120 BPM
    push_vlq(&mut trk, 0);
    trk.extend_from_slice(&[0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20]);
    let mut last_tick = 0u32;
    for (tick, msg) in events {
        push_vlq(&mut trk, tick.saturating_sub(last_tick));
        last_tick = tick;
        trk.extend_from_slice(&msg);
    }
    push_vlq(&mut trk, 0);
    trk.extend_from_slice(&[0xFF, 0x2F, 0x00]);
    Some(wrap_smf_single_track(60, &trk))
}

/// Converts HMI `.hmp` (`HMIMIDIP`) by translating inverted-MSB HMP VLQs into standard SMF.
fn convert_hmp(bytes: &[u8]) -> Option<Vec<u8>> {
    // Locate first track header (after 0x308 or 0x388 header depending on version)
    let start = if bytes.len() > 0x388 && bytes[8] == b'0' && bytes[9] == b'1' {
        0x388
    } else if bytes.len() > 0x308 {
        0x308
    } else {
        return None;
    };
    let mut trk = Vec::new();
    push_vlq(&mut trk, 0);
    trk.extend_from_slice(&[0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20]);

    let mut pos = start + 12; // skip 12-byte track header
    while pos < bytes.len() {
        // HMP VLQ: bit 7 SET means last byte
        let mut delta = 0u32;
        let mut shift = 0u32;
        while pos < bytes.len() {
            let b = bytes[pos];
            pos += 1;
            delta |= u32::from(b & 0x7F) << shift;
            shift += 7;
            if (b & 0x80) != 0 || shift >= 28 {
                break;
            }
        }
        if pos >= bytes.len() {
            break;
        }
        let status = bytes[pos];
        pos += 1;
        if status == 0xFF {
            if pos + 1 >= bytes.len() {
                break;
            }
            let meta = bytes[pos];
            let len = usize::from(bytes[pos + 1]);
            pos += 2 + len;
            if meta == 0x2F {
                break;
            }
            continue;
        }
        let kind = status & 0xF0;
        match kind {
            0x80 | 0x90 | 0xA0 | 0xB0 | 0xE0 => {
                if pos + 1 >= bytes.len() {
                    break;
                }
                push_vlq(&mut trk, delta);
                trk.extend_from_slice(&[status, bytes[pos] & 0x7F, bytes[pos + 1] & 0x7F]);
                pos += 2;
            }
            0xC0 | 0xD0 => {
                if pos >= bytes.len() {
                    break;
                }
                push_vlq(&mut trk, delta);
                trk.extend_from_slice(&[status, bytes[pos] & 0x7F]);
                pos += 1;
            }
            _ => break,
        }
    }
    push_vlq(&mut trk, 0);
    trk.extend_from_slice(&[0xFF, 0x2F, 0x00]);
    Some(wrap_smf_single_track(120, &trk))
}

/// Converts HMI `.hmi` (`HMI-MIDISONG`) by extracting embedded `HMI-MIDITRACK` chunks.
fn convert_hmi(bytes: &[u8]) -> Option<Vec<u8>> {
    let pos = bytes.windows(13).position(|w| w == b"HMI-MIDITRACK")?;
    let data = bytes.get(pos + 0x57..)?;
    let mut trk = Vec::new();
    push_vlq(&mut trk, 0);
    trk.extend_from_slice(&[0xFF, 0x51, 0x03, 0x07, 0xA1, 0x20]);
    trk.extend_from_slice(data);
    push_vlq(&mut trk, 0);
    trk.extend_from_slice(&[0xFF, 0x2F, 0x00]);
    Some(wrap_smf_single_track(120, &trk))
}

fn wrap_smf_single_track(tpqn: u16, track_body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(22 + track_body.len());
    out.extend_from_slice(b"MThd");
    out.extend_from_slice(&6u32.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes()); // Type 0
    out.extend_from_slice(&1u16.to_be_bytes()); // 1 track
    out.extend_from_slice(&tpqn.to_be_bytes());
    out.extend_from_slice(b"MTrk");
    out.extend_from_slice(&(track_body.len() as u32).to_be_bytes());
    out.extend_from_slice(track_body);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_minimal_dmx_mus_to_valid_smf() {
        // Minimal MUS header (16 bytes) + 1 Note On (C4), delay 10, Note Off (C4), Score End
        let score: &[u8] = &[
            0x90, 60, // Play note 60 ch 0, last=true
            10,       // delay 10 ticks
            0x00, 60, // Release note 60 ch 0
            0x60,     // Score End
        ];
        let mut mus = Vec::new();
        mus.extend_from_slice(b"MUS\x1A");
        mus.extend_from_slice(&(score.len() as u16).to_le_bytes());
        mus.extend_from_slice(&16u16.to_le_bytes()); // score_start = 16
        mus.extend_from_slice(&[0u8; 8]); // remaining header fields
        mus.extend_from_slice(score);

        let smf = normalize_to_smf(&mus);
        assert_eq!(&smf[0..4], b"MThd");
        assert!(crate::audio::midi::smf::preflight(&smf).is_ok());
    }

    #[test]
    fn converts_minimal_xmi_to_valid_smf() {
        let evnt: &[u8] = &[
            0x90, 60, 100, 24, // Note On C4 vel 100, duration 24 ticks
            24,                // wait 24 ticks
            0xFF, 0x2F, 0x00,  // end of track
        ];
        let mut xmi = Vec::new();
        xmi.extend_from_slice(b"FORM\0\0\0\x20XMIDEVNT");
        xmi.extend_from_slice(&(evnt.len() as u32).to_be_bytes());
        xmi.extend_from_slice(evnt);

        let smf = normalize_to_smf(&xmi);
        assert_eq!(&smf[0..4], b"MThd");
        assert!(crate::audio::midi::smf::preflight(&smf).is_ok());
    }
}
