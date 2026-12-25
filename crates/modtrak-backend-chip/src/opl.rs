use std::ptr::NonNull;

use modtrak_audio_core::chip::{
    ChipBackend, ChipBackendError, ChipMetadata, ChipSystemTelemetry, ChipTelemetry,
    ChipVoiceTelemetry, ChipVoiceVariant, FmOpParams, FmVoiceDetail, MAX_CHIP_VOICES,
    hz_to_midi_note, validate_chip_sample_rate,
};
use modtrak_audio_core::tracker::CHANNEL_SCOPE_SAMPLES;
use modtrak_audio_core::{CHUNK_FRAMES, ChipBackendId};

use crate::push_scope_ring;

const OPL_SAMPLE_RATE: u32 = 49_716;
const OPL_CHANNELS: usize = 9;
const OPL_OP_OFFSETS: [(usize, usize); OPL_CHANNELS] = [
    (0x00, 0x03),
    (0x01, 0x04),
    (0x02, 0x05),
    (0x08, 0x0B),
    (0x09, 0x0C),
    (0x0A, 0x0D),
    (0x10, 0x13),
    (0x11, 0x14),
    (0x12, 0x15),
];

#[repr(C)]
struct YmfmOpl3State {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn modtrak_ymfm_opl3_create(sample_rate: u32) -> *mut YmfmOpl3State;
    fn modtrak_ymfm_opl3_destroy(state: *mut YmfmOpl3State);
    fn modtrak_ymfm_opl3_reset(state: *mut YmfmOpl3State, sample_rate: u32);
    fn modtrak_ymfm_opl3_write(state: *mut YmfmOpl3State, reg: u16, val: u8);
    fn modtrak_ymfm_opl3_generate(state: *mut YmfmOpl3State, out_l: &mut i16, out_r: &mut i16);
    fn modtrak_ymfm_opl3_sample_channels(state: *mut YmfmOpl3State, out: *mut i16, count: i32);
}

pub(crate) struct YmfmOpl3Chip {
    ptr: NonNull<YmfmOpl3State>,
}

// SAFETY: `YmfmOpl3State` is self-contained with no shared or thread-local state.
unsafe impl Send for YmfmOpl3Chip {}

impl YmfmOpl3Chip {
    pub(crate) fn new(sample_rate: u32) -> Result<Self, ChipBackendError> {
        // SAFETY: Valid sample rate passed to `modtrak_ymfm_opl3_create`.
        let raw = unsafe { modtrak_ymfm_opl3_create(sample_rate) };
        let ptr = NonNull::new(raw).ok_or(ChipBackendError::InvalidFile)?;
        Ok(Self { ptr })
    }

    pub(crate) fn write_register_buffered(&mut self, reg: u16, val: u8) {
        // SAFETY: `self.ptr` is exclusively owned and live.
        unsafe { modtrak_ymfm_opl3_write(self.ptr.as_ptr(), reg, val) };
    }

    pub(crate) fn generate(&mut self, pair: &mut [i16; 2]) {
        let (left, right) = pair.split_at_mut(1);
        // SAFETY: `self.ptr` is live and `left[0]` / `right[0]` are valid mutable references.
        unsafe { modtrak_ymfm_opl3_generate(self.ptr.as_ptr(), &mut left[0], &mut right[0]) };
    }

    pub(crate) fn sample_channels(&mut self, out: &mut [i16]) {
        // SAFETY: `self.ptr` is live and `out` buffer length is passed accurately.
        unsafe {
            modtrak_ymfm_opl3_sample_channels(self.ptr.as_ptr(), out.as_mut_ptr(), out.len() as i32)
        };
    }

    pub(crate) fn reset(&mut self, sample_rate: u32) {
        // SAFETY: `self.ptr` is exclusively owned and live.
        unsafe { modtrak_ymfm_opl3_reset(self.ptr.as_ptr(), sample_rate) };
    }
}

impl Drop for YmfmOpl3Chip {
    fn drop(&mut self) {
        // SAFETY: `self.ptr` is exclusively owned and freed once.
        unsafe { modtrak_ymfm_opl3_destroy(self.ptr.as_ptr()) };
    }
}

#[derive(Debug, Clone, Copy)]
struct OplEvent {
    delay_samples: u32,
    bank: u8,
    reg: u8,
    val: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OplFormat {
    Dro,
    Imf,
    Cmf,
    Hsc,
    Rad,
}

impl OplFormat {
    fn label(self) -> &'static str {
        match self {
            Self::Dro => "DOSBox Raw OPL (DRO)",
            Self::Imf => "id Software Music Format (IMF)",
            Self::Cmf => "Creative Music File (CMF)",
            Self::Hsc => "HSC AdLib Composer (HSC)",
            Self::Rad => "Reality AdLib Tracker (RAD)",
        }
    }
}

fn read_u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    bytes
        .get(off..off + 2)
        .map(|b| u16::from_le_bytes([b[0], b[1]]))
}

fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    bytes
        .get(off..off + 4)
        .map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_cstr(bytes: &[u8], off: usize) -> String {
    if off == 0 || off >= bytes.len() {
        return String::new();
    }
    let slice = &bytes[off..];
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).trim().to_owned()
}

fn ms_to_samples(ms: u32, sample_rate: u32) -> u32 {
    ((u64::from(ms) * u64::from(sample_rate)) / 1000) as u32
}

fn parse_dro(
    bytes: &[u8],
    sample_rate: u32,
) -> Result<(Vec<OplEvent>, String, String), ChipBackendError> {
    if bytes.len() < 16 || &bytes[0..8] != b"DBRAWOPL" {
        return Err(ChipBackendError::InvalidFile);
    }
    let ver_major = read_u16_le(bytes, 8).ok_or(ChipBackendError::InvalidFile)?;
    let ver_minor = read_u16_le(bytes, 10).ok_or(ChipBackendError::InvalidFile)?;

    let mut events = Vec::new();
    let mut bank: u8 = 0;

    if ver_major == 0 && ver_minor == 1 {
        let mut pos = 24usize;
        if bytes.len() < 24 {
            return Err(ChipBackendError::InvalidFile);
        }
        // Check if header is 24 bytes (v0.1: len_pairs u32, len_ms u32, hw_type u8 + 3 pad? No, hw_type can be u32 or u8)
        // Standard DOSBox DRO v0.1: 8 magic + 2+2 ver + 4 len_pairs + 4 len_ms + 1 hw_type (+ optional 3 zero pad = 24, or 21)
        if bytes.get(21..24) != Some(&[0, 0, 0]) {
            pos = 21;
        }
        let mut pending_delay = 0u32;
        while pos < bytes.len() {
            let cmd = bytes[pos];
            pos += 1;
            match cmd {
                0x00 => {
                    if let Some(&d) = bytes.get(pos) {
                        pos += 1;
                        pending_delay = pending_delay
                            .saturating_add(ms_to_samples(u32::from(d) + 1, sample_rate));
                    }
                }
                0x01 => {
                    if let Some(d) = read_u16_le(bytes, pos) {
                        pos += 2;
                        pending_delay = pending_delay
                            .saturating_add(ms_to_samples(u32::from(d) + 1, sample_rate));
                    } else {
                        break;
                    }
                }
                0x02 => bank = 0,
                0x03 => bank = 1,
                0x04 => {
                    let Some(&reg) = bytes.get(pos) else { break };
                    let Some(&val) = bytes.get(pos + 1) else {
                        break;
                    };
                    pos += 2;
                    events.push(OplEvent {
                        delay_samples: pending_delay,
                        bank,
                        reg,
                        val,
                    });
                    pending_delay = 0;
                }
                reg => {
                    let Some(&val) = bytes.get(pos) else { break };
                    pos += 1;
                    events.push(OplEvent {
                        delay_samples: pending_delay,
                        bank,
                        reg,
                        val,
                    });
                    pending_delay = 0;
                }
            }
        }
    } else if ver_major == 2 && ver_minor == 0 {
        if bytes.len() < 26 {
            return Err(ChipBackendError::InvalidFile);
        }
        let len_pairs = read_u32_le(bytes, 12).unwrap_or(0) as usize;
        let short_delay = bytes[23];
        let long_delay = bytes[24];
        let codemap_len = usize::from(bytes[25]);
        let codemap_end = 26 + codemap_len;
        let codemap = bytes
            .get(26..codemap_end)
            .ok_or(ChipBackendError::InvalidFile)?;
        let mut pos = codemap_end;
        let mut pending_delay = 0u32;
        for _ in 0..len_pairs {
            let Some(&code) = bytes.get(pos) else { break };
            let Some(&val) = bytes.get(pos + 1) else {
                break;
            };
            pos += 2;
            if code == short_delay {
                pending_delay =
                    pending_delay.saturating_add(ms_to_samples(u32::from(val) + 1, sample_rate));
            } else if code == long_delay {
                pending_delay = pending_delay
                    .saturating_add(ms_to_samples((u32::from(val) + 1) * 256, sample_rate));
            } else {
                let idx = usize::from(code & 0x7F);
                let Some(&reg) = codemap.get(idx) else {
                    continue;
                };
                let ev_bank = (code >> 7) & 1;
                events.push(OplEvent {
                    delay_samples: pending_delay,
                    bank: ev_bank,
                    reg,
                    val,
                });
                pending_delay = 0;
            }
        }
    } else {
        return Err(ChipBackendError::UnsupportedFormat);
    }

    if events.is_empty() {
        return Err(ChipBackendError::InvalidFile);
    }
    Ok((events, String::new(), String::new()))
}

pub fn looks_like_imago_orpheus_imf(bytes: &[u8]) -> bool {
    bytes.get(60..64) == Some(b"IM10")
}

fn parse_imf(
    bytes: &[u8],
    sample_rate: u32,
) -> Result<(Vec<OplEvent>, String, String), ChipBackendError> {
    if bytes.len() < 4 || looks_like_imago_orpheus_imf(bytes) {
        return Err(ChipBackendError::InvalidFile);
    }
    let header_len = usize::from(read_u16_le(bytes, 0).unwrap_or(0));
    let (mut pos, end) = if header_len > 0 && header_len + 2 <= bytes.len() && header_len % 4 == 0 {
        (2usize, 2 + header_len)
    } else {
        (0usize, bytes.len())
    };
    let mut events = Vec::new();
    let tick_hz = 560.0_f64;
    while pos + 4 <= end {
        let reg = bytes[pos];
        let val = bytes[pos + 1];
        let delay_ticks = read_u16_le(bytes, pos + 2).unwrap_or(0);
        pos += 4;
        let delay_samples =
            ((f64::from(delay_ticks) / tick_hz) * f64::from(sample_rate)).round() as u32;
        events.push(OplEvent {
            delay_samples,
            bank: 0,
            reg,
            val,
        });
    }
    if events.is_empty() {
        return Err(ChipBackendError::InvalidFile);
    }
    Ok((events, String::new(), String::new()))
}

fn read_vlq(bytes: &[u8], pos: &mut usize) -> Option<u32> {
    let mut val = 0u32;
    for _ in 0..4 {
        let b = *bytes.get(*pos)?;
        *pos += 1;
        val = (val << 7) | u32::from(b & 0x7F);
        if (b & 0x80) == 0 {
            return Some(val);
        }
    }
    Some(val)
}

const OPL_SLOT_MOD: [u8; 9] = [0x00, 0x01, 0x02, 0x08, 0x09, 0x0A, 0x10, 0x11, 0x12];
const OPL_SLOT_CAR: [u8; 9] = [0x03, 0x04, 0x05, 0x0B, 0x0C, 0x0D, 0x13, 0x14, 0x15];
const OPL_FNUMS: [u16; 12] = [343, 363, 385, 408, 432, 458, 485, 514, 544, 577, 611, 647];

fn midi_note_to_opl(note: u8) -> (u8, u16) {
    let clamped = note.clamp(12, 107);
    let octave = ((clamped - 12) / 12).min(7);
    let semi = usize::from((clamped - 12) % 12);
    (octave, OPL_FNUMS[semi])
}

fn push_opl_instrument(events: &mut Vec<OplEvent>, ch: usize, inst: &[u8]) {
    if inst.len() < 11 || ch >= OPL_CHANNELS {
        return;
    }
    let m = OPL_SLOT_MOD[ch];
    let c = OPL_SLOT_CAR[ch];
    let pairs = [
        (0x20 + m, inst[0]),
        (0x20 + c, inst[1]),
        (0x40 + m, inst[2]),
        (0x40 + c, inst[3]),
        (0x60 + m, inst[4]),
        (0x60 + c, inst[5]),
        (0x80 + m, inst[6]),
        (0x80 + c, inst[7]),
        (0xE0 + m, inst[8]),
        (0xE0 + c, inst[9]),
        (0xC0 + ch as u8, inst[10]),
    ];
    for (reg, val) in pairs {
        events.push(OplEvent {
            delay_samples: 0,
            bank: 0,
            reg,
            val,
        });
    }
}

fn parse_cmf(
    bytes: &[u8],
    sample_rate: u32,
) -> Result<(Vec<OplEvent>, String, String), ChipBackendError> {
    if bytes.len() < 40 || &bytes[0..4] != b"CTMF" {
        return Err(ChipBackendError::InvalidFile);
    }
    let ver = read_u16_le(bytes, 4).unwrap_or(0x0100);
    let inst_off = usize::from(read_u16_le(bytes, 6).unwrap_or(0));
    let music_off = usize::from(read_u16_le(bytes, 8).unwrap_or(0));
    let ticks_per_sec = f64::from(read_u16_le(bytes, 12).unwrap_or(96).max(1));
    let title = read_cstr(bytes, usize::from(read_u16_le(bytes, 14).unwrap_or(0)));
    let author = read_cstr(bytes, usize::from(read_u16_le(bytes, 16).unwrap_or(0)));
    let inst_count = if ver >= 0x0101 {
        usize::from(read_u16_le(bytes, 36).unwrap_or(0))
    } else {
        usize::from(bytes[36])
    };

    let mut instruments = Vec::with_capacity(inst_count);
    for i in 0..inst_count {
        let off = inst_off + i * 16;
        if let Some(slice) = bytes.get(off..off + 16) {
            instruments.push(slice);
        }
    }

    let mut events = vec![
        OplEvent {
            delay_samples: 0,
            bank: 0,
            reg: 0x01,
            val: 0x20,
        }, // enable waveform select
    ];
    let mut ch_notes = [0u8; OPL_CHANNELS];
    let mut ch_program = [0usize; 16];
    let mut pos = music_off;
    let mut running_status = 0u8;

    while pos < bytes.len() {
        let Some(delta) = read_vlq(bytes, &mut pos) else {
            break;
        };
        let delay_samples =
            ((f64::from(delta) / ticks_per_sec) * f64::from(sample_rate)).round() as u32;
        if delay_samples > 0 {
            events.push(OplEvent {
                delay_samples,
                bank: 0,
                reg: 0x00,
                val: 0x00,
            });
        }
        let Some(&peek) = bytes.get(pos) else { break };
        let status = if (peek & 0x80) != 0 {
            pos += 1;
            running_status = peek;
            peek
        } else {
            running_status
        };
        if status == 0xFF {
            let meta = *bytes.get(pos).unwrap_or(&0x2F);
            pos += 1;
            let Some(len) = read_vlq(bytes, &mut pos) else {
                break;
            };
            pos = pos.saturating_add(len as usize);
            if meta == 0x2F {
                break;
            }
            continue;
        }
        let kind = status & 0xF0;
        let midi_ch = usize::from(status & 0x0F);
        let opl_ch = midi_ch % OPL_CHANNELS;
        match kind {
            0x80 => {
                let _note = *bytes.get(pos).unwrap_or(&0);
                let _vel = *bytes.get(pos + 1).unwrap_or(&0);
                pos += 2;
                let (oct, fnum) = midi_note_to_opl(ch_notes[opl_ch]);
                events.push(OplEvent {
                    delay_samples: 0,
                    bank: 0,
                    reg: 0xB0 + opl_ch as u8,
                    val: (oct << 2) | ((fnum >> 8) as u8 & 3),
                });
            }
            0x90 => {
                let note = *bytes.get(pos).unwrap_or(&0);
                let vel = *bytes.get(pos + 1).unwrap_or(&0);
                pos += 2;
                if vel == 0 {
                    let (oct, fnum) = midi_note_to_opl(ch_notes[opl_ch]);
                    events.push(OplEvent {
                        delay_samples: 0,
                        bank: 0,
                        reg: 0xB0 + opl_ch as u8,
                        val: (oct << 2) | ((fnum >> 8) as u8 & 3),
                    });
                } else {
                    if let Some(inst) = instruments.get(ch_program[midi_ch]) {
                        push_opl_instrument(&mut events, opl_ch, inst);
                    }
                    ch_notes[opl_ch] = note;
                    let (oct, fnum) = midi_note_to_opl(note);
                    events.push(OplEvent {
                        delay_samples: 0,
                        bank: 0,
                        reg: 0xA0 + opl_ch as u8,
                        val: (fnum & 0xFF) as u8,
                    });
                    events.push(OplEvent {
                        delay_samples: 0,
                        bank: 0,
                        reg: 0xB0 + opl_ch as u8,
                        val: 0x20 | (oct << 2) | ((fnum >> 8) as u8 & 3),
                    });
                }
            }
            0xC0 => {
                let prog = usize::from(*bytes.get(pos).unwrap_or(&0));
                pos += 1;
                ch_program[midi_ch] = prog;
            }
            0xD0 => pos += 1,
            0xA0 | 0xB0 | 0xE0 => pos += 2,
            _ => break,
        }
    }

    if events.len() <= 1 {
        return Err(ChipBackendError::InvalidFile);
    }
    Ok((events, title, author))
}

fn parse_hsc(
    bytes: &[u8],
    sample_rate: u32,
) -> Result<(Vec<OplEvent>, String, String), ChipBackendError> {
    const INST_TABLE_LEN: usize = 128 * 12;
    const ORDER_LEN: usize = 51;
    const PAT_BYTES: usize = 64 * 9 * 2;
    if bytes.len() < INST_TABLE_LEN + ORDER_LEN + PAT_BYTES {
        return Err(ChipBackendError::InvalidFile);
    }
    let mut events = vec![OplEvent {
        delay_samples: 0,
        bank: 0,
        reg: 0x01,
        val: 0x20,
    }];
    let mut speed = 2u32;
    let tick_samples = ((sample_rate as f64) / 18.2).round() as u32;
    let mut ch_inst = [0usize; OPL_CHANNELS];
    let mut ch_notes = [0u8; OPL_CHANNELS];

    for ord_idx in 0..ORDER_LEN {
        let pat = bytes[INST_TABLE_LEN + ord_idx];
        if pat == 0xFF || (pat & 0x80) != 0 {
            break;
        }
        let pat_off = INST_TABLE_LEN + ORDER_LEN + usize::from(pat) * PAT_BYTES;
        if pat_off + PAT_BYTES > bytes.len() {
            break;
        }
        let mut pat_break = false;
        for row in 0..64 {
            for ch in 0..OPL_CHANNELS {
                let cell_off = pat_off + (row * 9 + ch) * 2;
                let note = bytes[cell_off];
                let fx = bytes[cell_off + 1];
                if note == 0x80 {
                    let inst_idx = usize::from(fx & 0x7F);
                    ch_inst[ch] = inst_idx;
                    let ioff = inst_idx * 12;
                    if let Some(inst) = bytes.get(ioff..ioff + 11) {
                        push_opl_instrument(&mut events, ch, inst);
                    }
                    continue;
                }
                if note == 0x7F {
                    let (oct, fnum) = midi_note_to_opl(ch_notes[ch]);
                    events.push(OplEvent {
                        delay_samples: 0,
                        bank: 0,
                        reg: 0xB0 + ch as u8,
                        val: (oct << 2) | ((fnum >> 8) as u8 & 3),
                    });
                } else if note > 0 && note < 96 {
                    if ch_inst[ch] < 128 {
                        let ioff = ch_inst[ch] * 12;
                        if let Some(inst) = bytes.get(ioff..ioff + 11) {
                            push_opl_instrument(&mut events, ch, inst);
                        }
                    }
                    let midi_n = note.saturating_add(12);
                    ch_notes[ch] = midi_n;
                    let (oct, fnum) = midi_note_to_opl(midi_n);
                    events.push(OplEvent {
                        delay_samples: 0,
                        bank: 0,
                        reg: 0xB0 + ch as u8,
                        val: (oct << 2) | ((fnum >> 8) as u8 & 3),
                    });
                    events.push(OplEvent {
                        delay_samples: 0,
                        bank: 0,
                        reg: 0xA0 + ch as u8,
                        val: (fnum & 0xFF) as u8,
                    });
                    events.push(OplEvent {
                        delay_samples: 0,
                        bank: 0,
                        reg: 0xB0 + ch as u8,
                        val: 0x20 | (oct << 2) | ((fnum >> 8) as u8 & 3),
                    });
                }
                if (fx & 0xF0) == 0xF0 {
                    speed = u32::from(fx & 0x0F).max(1);
                } else if fx == 0x01 {
                    pat_break = true;
                }
            }
            events.push(OplEvent {
                delay_samples: tick_samples.saturating_mul(speed),
                bank: 0,
                reg: 0x00,
                val: 0x00,
            });
            if pat_break {
                break;
            }
        }
    }

    Ok((events, String::new(), String::new()))
}

fn parse_rad(
    bytes: &[u8],
    sample_rate: u32,
) -> Result<(Vec<OplEvent>, String, String), ChipBackendError> {
    if bytes.len() < 20 || &bytes[0..16] != b"RAD by REALiTY!!" || bytes[16] != 0x10 {
        return Err(ChipBackendError::InvalidFile);
    }
    let flags = bytes[17];
    let mut speed = u32::from(flags & 0x1F).max(1);
    let mut pos = 18usize;
    if (flags & 0x40) != 0 {
        while pos < bytes.len() && bytes[pos] != 0 {
            pos += 1;
        }
        pos = pos.saturating_add(1);
    }
    let mut instruments = [[0u8; 11]; 32];
    while pos < bytes.len() {
        let idx = usize::from(bytes[pos]);
        pos += 1;
        if idx == 0 || pos + 11 > bytes.len() {
            break;
        }
        if idx < 32 {
            instruments[idx].copy_from_slice(&bytes[pos..pos + 11]);
        }
        pos += 11;
    }
    let order_len = usize::from(*bytes.get(pos).ok_or(ChipBackendError::InvalidFile)?);
    pos += 1;
    let orders = bytes
        .get(pos..pos + order_len)
        .ok_or(ChipBackendError::InvalidFile)?;
    pos += order_len;
    if pos + 64 > bytes.len() {
        return Err(ChipBackendError::InvalidFile);
    }
    let mut pat_offs = [0usize; 32];
    for (i, slot) in pat_offs.iter_mut().enumerate() {
        *slot = usize::from(read_u16_le(bytes, pos + i * 2).unwrap_or(0));
    }

    let mut events = vec![OplEvent {
        delay_samples: 0,
        bank: 0,
        reg: 0x01,
        val: 0x20,
    }];
    let tick_hz = if (flags & 0x80) != 0 { 18.2 } else { 50.0 };
    let tick_samples = ((sample_rate as f64) / tick_hz).round() as u32;
    let mut ch_notes = [0u8; OPL_CHANNELS];

    for &ord in orders {
        if (ord & 0x80) != 0 {
            break;
        }
        let mut p = pat_offs[usize::from(ord & 0x1F)];
        if p == 0 || p >= bytes.len() {
            continue;
        }
        for _ in 0..64 {
            if p >= bytes.len() {
                break;
            }
            let row_hdr = bytes[p];
            p += 1;
            let last_row = (row_hdr & 0x80) != 0;
            loop {
                if p >= bytes.len() {
                    break;
                }
                let ch_hdr = bytes[p];
                p += 1;
                let last_ch = (ch_hdr & 0x80) != 0;
                let ch = usize::from(ch_hdr & 0x0F);
                let b1 = *bytes.get(p).unwrap_or(&0);
                let b2 = *bytes.get(p + 1).unwrap_or(&0);
                p += 2;
                let has_param = (b2 & 0x0F) != 0;
                let param = if has_param {
                    let v = *bytes.get(p).unwrap_or(&0);
                    p += 1;
                    v
                } else {
                    0
                };
                if ch < OPL_CHANNELS {
                    let inst = usize::from(((b1 & 0x80) >> 3) | ((b2 & 0xF0) >> 4));
                    if inst > 0 && inst < 32 {
                        push_opl_instrument(&mut events, ch, &instruments[inst]);
                    }
                    let oct = (b1 >> 4) & 0x07;
                    let note = b1 & 0x0F;
                    if note == 15 {
                        let (co, cf) = midi_note_to_opl(ch_notes[ch]);
                        events.push(OplEvent {
                            delay_samples: 0,
                            bank: 0,
                            reg: 0xB0 + ch as u8,
                            val: (co << 2) | ((cf >> 8) as u8 & 3),
                        });
                    } else if (1..=12).contains(&note) {
                        let midi_n = (oct + 1) * 12 + (note - 1);
                        ch_notes[ch] = midi_n;
                        let (co, cf) = midi_note_to_opl(midi_n);
                        events.push(OplEvent {
                            delay_samples: 0,
                            bank: 0,
                            reg: 0xB0 + ch as u8,
                            val: (co << 2) | ((cf >> 8) as u8 & 3),
                        });
                        events.push(OplEvent {
                            delay_samples: 0,
                            bank: 0,
                            reg: 0xA0 + ch as u8,
                            val: (cf & 0xFF) as u8,
                        });
                        events.push(OplEvent {
                            delay_samples: 0,
                            bank: 0,
                            reg: 0xB0 + ch as u8,
                            val: 0x20 | (co << 2) | ((cf >> 8) as u8 & 3),
                        });
                    }
                    if (b2 & 0x0F) == 0x0F && param > 0 {
                        speed = u32::from(param);
                    }
                }
                if last_ch {
                    break;
                }
            }
            events.push(OplEvent {
                delay_samples: tick_samples.saturating_mul(speed),
                bank: 0,
                reg: 0x00,
                val: 0x00,
            });
            if last_row {
                break;
            }
        }
    }

    Ok((events, String::new(), String::new()))
}

pub struct OplChipBackend {
    chip: YmfmOpl3Chip,
    events: Vec<OplEvent>,
    event_idx: usize,
    wait_samples: u32,
    delay_armed: bool,
    total_samples: u64,
    rendered_samples: u64,
    sample_rate: u32,
    metadata: ChipMetadata,
    regs: [u8; 256],
    muted: [bool; OPL_CHANNELS],
    scopes: [[f32; CHANNEL_SCOPE_SAMPLES]; OPL_CHANNELS],
    phases: [f32; OPL_CHANNELS],
}

impl OplChipBackend {
    pub fn from_bytes(ext: &str, bytes: &[u8], sample_rate: u32) -> Result<Self, ChipBackendError> {
        validate_chip_sample_rate(sample_rate)?;
        let (fmt, (events, title, author)) = match ext {
            "dro" => (OplFormat::Dro, parse_dro(bytes, sample_rate)?),
            "imf" | "wlf" => (OplFormat::Imf, parse_imf(bytes, sample_rate)?),
            "cmf" => (OplFormat::Cmf, parse_cmf(bytes, sample_rate)?),
            "hsc" => (OplFormat::Hsc, parse_hsc(bytes, sample_rate)?),
            "rad" => (OplFormat::Rad, parse_rad(bytes, sample_rate)?),
            _ => return Err(ChipBackendError::UnsupportedFormat),
        };
        let total_samples: u64 = events.iter().map(|e| u64::from(e.delay_samples)).sum();
        let duration_seconds = (total_samples as f64 / f64::from(sample_rate)).max(1.0);
        let chip = YmfmOpl3Chip::new(sample_rate)?;
        let metadata = ChipMetadata {
            title,
            author,
            title_jp: None,
            author_jp: None,
            copyright: String::new(),
            format: fmt.label().to_owned(),
            chip_name: "Yamaha YMF262 OPL3 (ymfm)".to_owned(),
            subsongs: vec!["Main".to_owned()],
            subsong_durations: vec![Some(duration_seconds)],
            default_subsong: 0,
            duration_seconds: Some(duration_seconds),
            voice_count: OPL_CHANNELS,
        };
        Ok(Self {
            chip,
            events,
            event_idx: 0,
            wait_samples: 0,
            delay_armed: false,
            total_samples,
            rendered_samples: 0,
            sample_rate,
            metadata,
            regs: [0; 256],
            muted: [false; OPL_CHANNELS],
            scopes: [[0.0; CHANNEL_SCOPE_SAMPLES]; OPL_CHANNELS],
            phases: [0.0; OPL_CHANNELS],
        })
    }

    fn channel_freq_hz(&self, ch: usize) -> (f32, bool) {
        let lo = u16::from(self.regs[0xA0 + ch]);
        let hi_reg = self.regs[0xB0 + ch];
        let fnum = lo | (u16::from(hi_reg & 0x03) << 8);
        let block = (hi_reg >> 2) & 0x07;
        let key_on = (hi_reg & 0x20) != 0;
        let freq =
            f32::from(fnum) * (OPL_SAMPLE_RATE as f32) / (1u32 << (20 - u32::from(block))) as f32;
        (freq, key_on)
    }

    fn decode_op(&self, slot: usize) -> FmOpParams {
        let r20 = self.regs[0x20 + slot];
        let r40 = self.regs[0x40 + slot];
        let r60 = self.regs[0x60 + slot];
        let r80 = self.regs[0x80 + slot];
        let re0 = self.regs[0xE0 + slot];
        FmOpParams {
            mult: r20 & 0x0F,
            tl: r40 & 0x3F,
            ar: (r60 >> 4) & 0x0F,
            dr: r60 & 0x0F,
            sl: (r80 >> 4) & 0x0F,
            rr: r80 & 0x0F,
            waveform: re0 & 0x07,
            am: (r20 & 0x80) != 0,
            vib: (r20 & 0x40) != 0,
            eg_typ: (r20 & 0x20) != 0,
            ksr: (r20 & 0x10) != 0,
            ksl: (r40 >> 6) & 0x03,
            dt: 0,
            raw_regs: [r20, r40, r60, r80, re0, 0],
        }
    }

    fn channel_fm_detail(&self, ch: usize) -> FmVoiceDetail {
        let (mod_slot, car_slot) = OPL_OP_OFFSETS[ch];
        let rc0 = self.regs[0xC0 + ch];
        let algorithm = rc0 & 0x01;
        let feedback = (rc0 >> 1) & 0x07;
        let pan = match (rc0 >> 4) & 0x03 {
            0 => 3, // OPL2 compatibility: pan=0 means stereo center
            p => p,
        };
        FmVoiceDetail {
            op_count: 2,
            algorithm,
            feedback,
            pan,
            ops: [
                self.decode_op(mod_slot),
                self.decode_op(car_slot),
                FmOpParams::default(),
                FmOpParams::default(),
            ],
        }
    }

    fn apply_event(&mut self, ev: OplEvent) {
        if ev.bank == 0 {
            self.regs[usize::from(ev.reg)] = ev.val;
        }
        let mut val = ev.val;
        if ev.bank == 0 && (0xB0..=0xB8).contains(&ev.reg) {
            let ch = usize::from(ev.reg - 0xB0);
            if self.muted[ch] {
                val &= !0x20;
            }
        }
        let reg16 = u16::from(ev.reg) | (u16::from(ev.bank) << 8);
        self.chip.write_register_buffered(reg16, val);
    }

    fn update_scopes(&mut self, frames: usize) {
        let sr = self.sample_rate.max(1) as f32;
        let mut scratch = [0.0f32; CHUNK_FRAMES];
        let n = frames.min(CHUNK_FRAMES);
        for ch in 0..OPL_CHANNELS {
            if self.muted[ch] {
                scratch[..n].fill(0.0);
                push_scope_ring(&mut self.scopes[ch], &scratch[..n]);
                continue;
            }
            let (freq, key_on) = self.channel_freq_hz(ch);
            if !key_on || freq < 15.0 {
                scratch[..n].fill(0.0);
                push_scope_ring(&mut self.scopes[ch], &scratch[..n]);
                continue;
            }
            let step = (freq / sr).clamp(0.0, 0.49);
            for slot in &mut scratch[..n] {
                let p = self.phases[ch];
                self.phases[ch] = (p + step).fract();
                *slot = (p * std::f32::consts::TAU).sin() * 0.65;
            }
            push_scope_ring(&mut self.scopes[ch], &scratch[..n]);
        }
    }
}

impl ChipBackend for OplChipBackend {
    fn backend_id(&self) -> ChipBackendId {
        ChipBackendId::AdLibOpl
    }

    fn metadata(&self) -> &ChipMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        let n = CHUNK_FRAMES;
        let mut pair = [0i16; 2];
        let mut produced = 0usize;
        while produced < n {
            if self.event_idx >= self.events.len() {
                break;
            }
            while self.wait_samples == 0 && self.event_idx < self.events.len() {
                let ev = self.events[self.event_idx];
                if !self.delay_armed && ev.delay_samples > 0 {
                    self.wait_samples = ev.delay_samples;
                    self.delay_armed = true;
                    break;
                }
                self.delay_armed = false;
                self.apply_event(ev);
                self.event_idx += 1;
            }
            self.chip.generate(&mut pair);
            left[produced] = f32::from(pair[0]) / 32768.0;
            right[produced] = f32::from(pair[1]) / 32768.0;
            produced += 1;
            self.rendered_samples = self.rendered_samples.saturating_add(1);
            if self.wait_samples > 0 {
                self.wait_samples -= 1;
                if self.wait_samples == 0 {
                    self.delay_armed = false;
                    let ev = self.events[self.event_idx];
                    self.apply_event(ev);
                    self.event_idx += 1;
                }
            }
        }
        if produced < n {
            left[produced..n].fill(0.0);
            right[produced..n].fill(0.0);
        }
        self.update_scopes(produced.max(1));
        produced
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, ChipBackendError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(ChipBackendError::InvalidSeek);
        }
        let target = (seconds * f64::from(self.sample_rate)).round() as u64;
        self.chip.reset(self.sample_rate);
        self.regs.fill(0);
        self.event_idx = 0;
        self.wait_samples = 0;
        self.delay_armed = false;
        self.rendered_samples = 0;
        let mut elapsed = 0u64;
        while self.event_idx < self.events.len() && elapsed < target {
            let ev = self.events[self.event_idx];
            elapsed = elapsed.saturating_add(u64::from(ev.delay_samples));
            self.apply_event(ev);
            self.event_idx += 1;
        }
        self.rendered_samples = target.min(self.total_samples);
        Ok(self.position_seconds())
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, ChipBackendError> {
        if index != 0 {
            return Err(ChipBackendError::InvalidSubsong(index));
        }
        self.seek(0.0)
    }

    fn position_seconds(&self) -> f64 {
        self.rendered_samples as f64 / f64::from(self.sample_rate.max(1))
    }

    fn duration_seconds(&self) -> Option<f64> {
        self.metadata.duration_seconds
    }

    fn set_voice_mute(&mut self, voice: usize, muted: bool) {
        if voice < OPL_CHANNELS {
            self.muted[voice] = muted;
            if muted {
                let val = self.regs[0xB0 + voice] & !0x20;
                self.chip.write_register_buffered(0xB0 + voice as u16, val);
            }
        }
    }

    fn telemetry(&self) -> ChipTelemetry {
        let mut voices = [ChipVoiceTelemetry::default(); MAX_CHIP_VOICES];
        let mut fm_details = Vec::with_capacity(OPL_CHANNELS);
        for (ch, slot) in voices.iter_mut().take(OPL_CHANNELS).enumerate() {
            let detail = self.channel_fm_detail(ch);
            fm_details.push(detail);
            slot.set_name(&format!("OPL Ch {}", ch + 1));
            let (freq_hz, key_on) = self.channel_freq_hz(ch);
            slot.freq_hz = freq_hz;
            slot.midi_note = if key_on && freq_hz > 15.0 {
                hz_to_midi_note(freq_hz)
            } else {
                0
            };
            slot.gate = key_on && !self.muted[ch];
            slot.volume = if slot.gate {
                ((63_u8.saturating_sub(detail.ops[1].tl)) / 4).max(1)
            } else {
                0
            };
            slot.muted = self.muted[ch];
            slot.set_waveform(if slot.gate {
                if detail.algorithm == 1 {
                    "ADD-2Op"
                } else {
                    "FM-2Op"
                }
            } else {
                "---"
            });
            slot.variant = ChipVoiceVariant::Fm {
                operators: 2,
                algorithm: detail.algorithm,
                feedback: detail.feedback,
            };
        }
        ChipTelemetry {
            chip_name: self.metadata.chip_name.clone(),
            clock_label: "14.32 MHz".to_owned(),
            filter_summary: "OPL3 2-Op FM".to_owned(),
            voice_count: OPL_CHANNELS,
            subsong: 0,
            subsong_count: 1,
            voices,
            system: ChipSystemTelemetry::Opl { ops_per_voice: 2 },
            fm_details,
        }
    }

    fn copy_voice_scopes(&self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let count = out.len().min(OPL_CHANNELS);
        out[..count].copy_from_slice(&self.scopes[..count]);
        count
    }
}
