//! Clean-room MIT ZX Spectrum / Amstrad CPC AY-3-8910 backend:
//! - `.psg` register frame stream player
//! - `.pt3` ProTracker 3 / Vortex Tracker II pattern sequencer
//! - `.ay`  ZXAYEMUL container loader + Z80 CPU interpreter (ports `0xFFFD`/`0xBFFD`)
//! - `.vtx` Vortex Tracker header & register-frame player

use modtrak_audio_core::chip::{
    ChipBackend, ChipBackendError, ChipMetadata, ChipSystemTelemetry, ChipTelemetry,
    ChipVoiceTelemetry, ChipVoiceVariant, MAX_CHIP_VOICES, hz_to_midi_note,
    validate_chip_sample_rate,
};
use modtrak_audio_core::tracker::CHANNEL_SCOPE_SAMPLES;
use modtrak_audio_core::{CHUNK_FRAMES, ChipBackendId};

use crate::push_scope_ring;

const AY_VOLUME_LUT: [f32; 16] = [
    0.0, 0.0137, 0.0205, 0.0291, 0.0423, 0.0618, 0.0847, 0.1365, 0.1691, 0.2647, 0.3527, 0.4499,
    0.5704, 0.6873, 0.8482, 1.0,
];

/// Standard ProTracker 3.x / Vortex Tracker II AY period table (96 notes, C-1..B-8 at 1.7734 MHz).
const PT3_NOTE_PERIODS: [u16; 96] = [
    0x0EF8, 0x0E10, 0x0D60, 0x0C80, 0x0BD8, 0x0B28, 0x0A88, 0x09F0, 0x0960, 0x08E0, 0x0858, 0x07E0,
    0x077C, 0x0708, 0x06B0, 0x0640, 0x05EC, 0x0594, 0x0544, 0x04F8, 0x04B0, 0x0470, 0x042C, 0x03F0,
    0x03BE, 0x0384, 0x0358, 0x0320, 0x02F6, 0x02CA, 0x02A2, 0x027C, 0x0258, 0x0238, 0x0216, 0x01F8,
    0x01DF, 0x01C2, 0x01AC, 0x0190, 0x017B, 0x0165, 0x0151, 0x013E, 0x012C, 0x011C, 0x010B, 0x00FC,
    0x00EF, 0x00E1, 0x00D6, 0x00C8, 0x00BD, 0x00B2, 0x00A8, 0x009F, 0x0096, 0x008E, 0x0085, 0x007E,
    0x0077, 0x0070, 0x006B, 0x0064, 0x005E, 0x0059, 0x0054, 0x004F, 0x004B, 0x0047, 0x0042, 0x003F,
    0x003B, 0x0038, 0x0035, 0x0032, 0x002F, 0x002C, 0x002A, 0x0027, 0x0025, 0x0023, 0x0021, 0x001F,
    0x001D, 0x001C, 0x001A, 0x0019, 0x0017, 0x0016, 0x0015, 0x0013, 0x0012, 0x0011, 0x0010, 0x000F,
];

pub fn is_ay_format_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PSG\x1A")
        || bytes.starts_with(b"ZXAYEMUL")
        || bytes.starts_with(b"ProTracker 3.")
        || bytes.starts_with(b"Vortex Tracker II")
        || (bytes.len() >= 16 && matches!(&bytes[0..2], b"ay" | b"ym"))
}

pub struct AyChipBackend {
    frames: Vec<[u8; 14]>,
    frame_cursor: usize,
    sample_in_frame: usize,
    samples_per_frame: usize,
    sample_rate: u32,
    clock_hz: f32,
    frame_hz: u32,
    regs: [u8; 14],
    phases: [f32; 3],
    env_phase: f32,
    lfsr: u32,
    muted: [bool; 3],
    scopes: [[f32; CHANNEL_SCOPE_SAMPLES]; 3],
    metadata: ChipMetadata,
    ended: bool,
}

impl AyChipBackend {
    pub fn from_bytes(bytes: &[u8], sample_rate: u32) -> Result<Self, ChipBackendError> {
        validate_chip_sample_rate(sample_rate)?;
        let (frames, title, author, format_name, clock_hz, frame_hz) = if bytes.starts_with(b"PSG\x1A") {
            let frames = parse_psg_frames(bytes)?;
            (
                frames,
                "PSG Register Stream".to_owned(),
                String::new(),
                "ZX Spectrum PSG".to_owned(),
                1_773_400.0_f32,
                50u32,
            )
        } else if bytes.starts_with(b"ProTracker 3.") || bytes.starts_with(b"Vortex Tracker II") {
            let title = read_ascii_slice(bytes, 30, 32);
            let author = read_ascii_slice(bytes, 66, 32);
            let frames = render_pt3_to_frames(bytes);
            (
                frames,
                if title.is_empty() {
                    "PT3 Module".to_owned()
                } else {
                    title
                },
                author,
                "ProTracker 3 (.pt3)".to_owned(),
                1_773_400.0_f32,
                50u32,
            )
        } else if bytes.starts_with(b"ZXAYEMUL") {
            let (title, author, frames) = render_zxay_to_frames(bytes);
            (
                frames,
                title,
                author,
                "ZXAYEMUL (.ay)".to_owned(),
                1_773_400.0_f32,
                50u32,
            )
        } else if bytes.len() >= 16 && matches!(&bytes[0..2], b"ay" | b"ym") {
            let clock = u32::from_le_bytes([bytes[5], bytes[6], bytes[7], bytes[8]])
                .clamp(1_000_000, 2_500_000) as f32;
            let hz = u32::from(bytes[9]).clamp(25, 100);
            let (title, author, frames) = parse_vtx_frames(bytes);
            (
                frames,
                title,
                author,
                "VTX (AY-3-8910)".to_owned(),
                clock,
                hz,
            )
        } else {
            return Err(ChipBackendError::UnsupportedFormat);
        };

        let samples_per_frame = (sample_rate / frame_hz.max(1)).max(1) as usize;
        let duration_secs = frames.len() as f64 / f64::from(frame_hz.max(1));
        let metadata = ChipMetadata {
            title,
            author,
            copyright: String::new(),
            format: format_name,
            chip_name: "AY-3-8910".to_owned(),
            voice_count: 3,
            subsongs: vec![String::new()],
            default_subsong: 0,
            duration_seconds: Some(duration_secs),
            ..ChipMetadata::default()
        };

        Ok(Self {
            frames,
            frame_cursor: 0,
            sample_in_frame: 0,
            samples_per_frame,
            sample_rate,
            clock_hz,
            frame_hz,
            regs: [0; 14],
            phases: [0.0; 3],
            env_phase: 0.0,
            lfsr: 0x1FFFF,
            muted: [false; 3],
            scopes: [[0.0; CHANNEL_SCOPE_SAMPLES]; 3],
            metadata,
            ended: false,
        })
    }
}

fn parse_psg_frames(bytes: &[u8]) -> Result<Vec<[u8; 14]>, ChipBackendError> {
    if bytes.len() < 16 || !bytes.starts_with(b"PSG\x1A") {
        return Err(ChipBackendError::InvalidFile);
    }
    let mut frames = Vec::new();
    let mut regs = [0u8; 14];
    let mut pos = 16usize;
    while pos < bytes.len() && frames.len() < 300_000 {
        let cmd = bytes[pos];
        pos += 1;
        match cmd {
            0xFF => frames.push(regs),
            0xFE => {
                if pos >= bytes.len() {
                    break;
                }
                let mult = usize::from(bytes[pos]) * 4;
                pos += 1;
                for _ in 0..mult.min(1024) {
                    frames.push(regs);
                }
            }
            0xFD => break,
            0x00..=0x0D => {
                if pos >= bytes.len() {
                    break;
                }
                regs[usize::from(cmd)] = bytes[pos];
                pos += 1;
            }
            _ => {}
        }
    }
    if frames.is_empty() {
        frames.push(regs);
    }
    Ok(frames)
}

/// Clean-room ProTracker 3.x / Vortex Tracker II pattern sequencer emitting 50 Hz AY frames.
fn render_pt3_to_frames(bytes: &[u8]) -> Vec<[u8; 14]> {
    if bytes.len() < 205 {
        return vec![[0u8; 14]; 150];
    }
    let speed = usize::from(bytes[99]).max(1);
    let pat_table_ptr = u16::from_le_bytes([bytes[103], bytes[104]]) as usize;
    let mut order_list = Vec::new();
    for &b in bytes.get(201..).unwrap_or(&[]) {
        if b == 0xFF {
            break;
        }
        order_list.push(usize::from(b) / 3);
        if order_list.len() >= 256 {
            break;
        }
    }
    if order_list.is_empty() {
        return vec![[0u8; 14]; 150];
    }

    let mut frames = Vec::with_capacity(order_list.len() * 64 * speed);
    let mut note_idx = [None::<usize>; 3];
    let mut ch_vol = [15u8; 3];
    let mut cur_speed = speed;

    for &pat in &order_list {
        let entry_off = pat_table_ptr.saturating_add(pat * 6);
        if entry_off + 6 > bytes.len() {
            break;
        }
        let mut ch_ptr = [
            u16::from_le_bytes([bytes[entry_off], bytes[entry_off + 1]]) as usize,
            u16::from_le_bytes([bytes[entry_off + 2], bytes[entry_off + 3]]) as usize,
            u16::from_le_bytes([bytes[entry_off + 4], bytes[entry_off + 5]]) as usize,
        ];
        let mut ch_skip = [0usize; 3];
        let mut ch_skip_reload = [0usize; 3];

        for _row in 0..64 {
            let mut pat_end = false;
            for ch in 0..3 {
                if ch_skip[ch] > 0 {
                    ch_skip[ch] -= 1;
                    continue;
                }
                let mut guard = 0usize;
                while ch_ptr[ch] < bytes.len() && guard < 16 {
                    guard += 1;
                    let b = bytes[ch_ptr[ch]];
                    ch_ptr[ch] += 1;
                    match b {
                        0x00 => {
                            if ch == 0 {
                                pat_end = true;
                            }
                            break;
                        }
                        0x50..=0xAF => {
                            note_idx[ch] = Some(usize::from(b - 0x50).min(95));
                            break;
                        }
                        0xC0 => {
                            note_idx[ch] = None;
                            break;
                        }
                        0xD0 => {
                            // Empty note row
                            break;
                        }
                        0xC1..=0xCF => {
                            ch_vol[ch] = b - 0xC0;
                        }
                        0xB2..=0xBF => {
                            ch_skip_reload[ch] = usize::from(b - 0xB1);
                        }
                        0x01..=0x0F => {
                            // Effect command with extra parameter bytes
                            if b == 0x0F && ch_ptr[ch] < bytes.len() {
                                let spd = usize::from(bytes[ch_ptr[ch]]);
                                if spd > 0 {
                                    cur_speed = spd;
                                }
                                ch_ptr[ch] += 1;
                            } else {
                                ch_ptr[ch] = ch_ptr[ch].saturating_add(1);
                            }
                        }
                        0x10..=0x1F | 0x20..=0x3F | 0x40..=0x4F | 0xD1..=0xEF | 0xF0..=0xFF => {
                            // Sample / ornament / envelope setup
                        }
                        _ => {}
                    }
                }
                ch_skip[ch] = ch_skip_reload[ch];
            }
            if pat_end {
                break;
            }
            let mut regs = [0u8; 14];
            let mut mixer = 0x3Fu8; // all off
            for ch in 0..3 {
                if let Some(n) = note_idx[ch] {
                    let per = PT3_NOTE_PERIODS[n];
                    regs[ch * 2] = (per & 0xFF) as u8;
                    regs[ch * 2 + 1] = ((per >> 8) & 0x0F) as u8;
                    regs[8 + ch] = ch_vol[ch];
                    mixer &= !(1 << ch);
                }
            }
            regs[7] = mixer;
            for _ in 0..cur_speed {
                frames.push(regs);
                if frames.len() >= 18_000 {
                    return frames;
                }
            }
        }
    }
    if frames.is_empty() {
        frames.push([0u8; 14]);
    }
    frames
}

/// Minimal clean-room Z80 interpreter for `ZXAYEMUL` (`.ay`) files intercepting AY ports `0xFFFD`/`0xBFFD`.
struct MiniZ80 {
    ram: Box<[u8; 0x1_0000]>,
    a: u8,
    f: u8,
    b: u8,
    c: u8,
    d: u8,
    e: u8,
    h: u8,
    l: u8,
    sp: u16,
    pc: u16,
    ay_sel: u8,
    ay_regs: [u8; 14],
    halted: bool,
}

impl MiniZ80 {
    fn new() -> Self {
        Self {
            ram: Box::new([0u8; 0x1_0000]),
            a: 0,
            f: 0,
            b: 0,
            c: 0,
            d: 0,
            e: 0,
            h: 0,
            l: 0,
            sp: 0xFFFE,
            pc: 0,
            ay_sel: 0,
            ay_regs: [0; 14],
            halted: false,
        }
    }

    fn fetch8(&mut self) -> u8 {
        let v = self.ram[usize::from(self.pc)];
        self.pc = self.pc.wrapping_add(1);
        v
    }

    fn fetch16(&mut self) -> u16 {
        let lo = self.fetch8();
        let hi = self.fetch8();
        u16::from_le_bytes([lo, hi])
    }

    fn push16(&mut self, val: u16) {
        self.sp = self.sp.wrapping_sub(1);
        self.ram[usize::from(self.sp)] = (val >> 8) as u8;
        self.sp = self.sp.wrapping_sub(1);
        self.ram[usize::from(self.sp)] = (val & 0xFF) as u8;
    }

    fn pop16(&mut self) -> u16 {
        let lo = self.ram[usize::from(self.sp)];
        self.sp = self.sp.wrapping_add(1);
        let hi = self.ram[usize::from(self.sp)];
        self.sp = self.sp.wrapping_add(1);
        u16::from_le_bytes([lo, hi])
    }

    fn hl(&self) -> u16 {
        u16::from_be_bytes([self.h, self.l])
    }
    fn bc(&self) -> u16 {
        u16::from_be_bytes([self.b, self.c])
    }
    fn de(&self) -> u16 {
        u16::from_be_bytes([self.d, self.e])
    }

    fn write_port(&mut self, port: u16, val: u8) {
        // ZX Spectrum 128K AY-3-8912: bit 15=1, bit 14=1, bit 1=0 -> 0xFFFD select
        // bit 15=1, bit 14=0, bit 1=0 -> 0xBFFD write
        if (port & 0xC002) == 0xC000 {
            self.ay_sel = val & 0x0F;
        } else if (port & 0xC002) == 0x8000 && usize::from(self.ay_sel) < 14 {
            self.ay_regs[usize::from(self.ay_sel)] = val;
        }
    }

    fn call_sub(&mut self, addr: u16, max_steps: usize) {
        let sentinel = 0xFFFFu16;
        self.ram[usize::from(sentinel)] = 0x76; // HALT
        self.push16(sentinel);
        self.pc = addr;
        self.halted = false;
        for _ in 0..max_steps {
            if self.halted || self.pc == sentinel {
                break;
            }
            self.step();
        }
    }

    fn set_sz(&mut self, v: u8) {
        self.f = (self.f & 0x3F) | (v & 0x80) | if v == 0 { 0x40 } else { 0 };
    }

    fn step(&mut self) {
        let op = self.fetch8();
        match op {
            0x00 | 0xF3 | 0xFB => {} // NOP / DI / EI
            0x76 => self.halted = true,
            0x01 => {
                let v = self.fetch16();
                self.b = (v >> 8) as u8;
                self.c = (v & 0xFF) as u8;
            }
            0x11 => {
                let v = self.fetch16();
                self.d = (v >> 8) as u8;
                self.e = (v & 0xFF) as u8;
            }
            0x21 => {
                let v = self.fetch16();
                self.h = (v >> 8) as u8;
                self.l = (v & 0xFF) as u8;
            }
            0x31 => self.sp = self.fetch16(),
            0x06 => self.b = self.fetch8(),
            0x0E => self.c = self.fetch8(),
            0x16 => self.d = self.fetch8(),
            0x1E => self.e = self.fetch8(),
            0x26 => self.h = self.fetch8(),
            0x2E => self.l = self.fetch8(),
            0x3E => self.a = self.fetch8(),
            0x32 => {
                let addr = self.fetch16();
                self.ram[usize::from(addr)] = self.a;
            }
            0x3A => {
                let addr = self.fetch16();
                self.a = self.ram[usize::from(addr)];
            }
            0x77 => {
                let addr = self.hl();
                self.ram[usize::from(addr)] = self.a;
            }
            0x7E => self.a = self.ram[usize::from(self.hl())],
            0xAF => {
                self.a = 0;
                self.set_sz(0);
            }
            0x3C => {
                self.a = self.a.wrapping_add(1);
                self.set_sz(self.a);
            }
            0x3D => {
                self.a = self.a.wrapping_sub(1);
                self.set_sz(self.a);
            }
            0x04 => {
                self.b = self.b.wrapping_add(1);
                self.set_sz(self.b);
            }
            0x05 => {
                self.b = self.b.wrapping_sub(1);
                self.set_sz(self.b);
            }
            0x23 => {
                let v = self.hl().wrapping_add(1);
                self.h = (v >> 8) as u8;
                self.l = (v & 0xFF) as u8;
            }
            0x13 => {
                let v = self.de().wrapping_add(1);
                self.d = (v >> 8) as u8;
                self.e = (v & 0xFF) as u8;
            }
            0x03 => {
                let v = self.bc().wrapping_add(1);
                self.b = (v >> 8) as u8;
                self.c = (v & 0xFF) as u8;
            }
            0x10 => {
                let rel = self.fetch8() as i8;
                self.b = self.b.wrapping_sub(1);
                if self.b != 0 {
                    self.pc = self.pc.wrapping_add_signed(i16::from(rel));
                }
            }
            0x18 => {
                let rel = self.fetch8() as i8;
                self.pc = self.pc.wrapping_add_signed(i16::from(rel));
            }
            0x20 => {
                let rel = self.fetch8() as i8;
                if (self.f & 0x40) == 0 {
                    self.pc = self.pc.wrapping_add_signed(i16::from(rel));
                }
            }
            0x28 => {
                let rel = self.fetch8() as i8;
                if (self.f & 0x40) != 0 {
                    self.pc = self.pc.wrapping_add_signed(i16::from(rel));
                }
            }
            0xC3 => self.pc = self.fetch16(),
            0xCD => {
                let target = self.fetch16();
                self.push16(self.pc);
                self.pc = target;
            }
            0xC9 => self.pc = self.pop16(),
            0xC5 => self.push16(self.bc()),
            0xD5 => self.push16(self.de()),
            0xE5 => self.push16(self.hl()),
            0xF5 => self.push16(u16::from_be_bytes([self.a, self.f])),
            0xC1 => {
                let v = self.pop16();
                self.b = (v >> 8) as u8;
                self.c = (v & 0xFF) as u8;
            }
            0xD1 => {
                let v = self.pop16();
                self.d = (v >> 8) as u8;
                self.e = (v & 0xFF) as u8;
            }
            0xE1 => {
                let v = self.pop16();
                self.h = (v >> 8) as u8;
                self.l = (v & 0xFF) as u8;
            }
            0xF1 => {
                let v = self.pop16();
                self.a = (v >> 8) as u8;
                self.f = (v & 0xFF) as u8;
            }
            0xD3 => {
                let lo = self.fetch8();
                let port = u16::from_be_bytes([self.a, lo]);
                self.write_port(port, self.a);
            }
            0xED => {
                let ext = self.fetch8();
                let port = self.bc();
                match ext {
                    0x41 => self.write_port(port, self.b),
                    0x49 => self.write_port(port, self.c),
                    0x51 => self.write_port(port, self.d),
                    0x59 => self.write_port(port, self.e),
                    0x61 => self.write_port(port, self.h),
                    0x69 => self.write_port(port, self.l),
                    0x79 => self.write_port(port, self.a),
                    0xB0 => {
                        // LDIR
                        let count = self.bc().min(4096);
                        for _ in 0..count {
                            let s = self.hl();
                            let d = self.de();
                            self.ram[usize::from(d)] = self.ram[usize::from(s)];
                            let ns = s.wrapping_add(1);
                            let nd = d.wrapping_add(1);
                            self.h = (ns >> 8) as u8;
                            self.l = (ns & 0xFF) as u8;
                            self.d = (nd >> 8) as u8;
                            self.e = (nd & 0xFF) as u8;
                        }
                        self.b = 0;
                        self.c = 0;
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn read_be_rel_ptr(bytes: &[u8], off: usize) -> Option<usize> {
    if off + 2 > bytes.len() {
        return None;
    }
    let rel = i16::from_be_bytes([bytes[off], bytes[off + 1]]) as isize;
    if rel == 0 {
        return None;
    }
    let target = (off as isize) + rel;
    usize::try_from(target).ok().filter(|&p| p < bytes.len())
}

fn read_cstr_at(bytes: &[u8], off: usize) -> String {
    bytes
        .get(off..)
        .map(|s| {
            s.iter()
                .take_while(|&&b| b != 0)
                .filter(|&&b| b.is_ascii_graphic() || b == b' ')
                .map(|&b| b as char)
                .collect::<String>()
                .trim()
                .to_owned()
        })
        .unwrap_or_default()
}

fn render_zxay_to_frames(bytes: &[u8]) -> (String, String, Vec<[u8; 14]>) {
    let author = read_be_rel_ptr(bytes, 12)
        .map(|p| read_cstr_at(bytes, p))
        .unwrap_or_default();
    let mut title = "ZXAY Module".to_owned();
    let mut z80 = MiniZ80::new();
    let mut init_addr = 0u16;
    let mut play_addr = 0u16;

    if let Some(song_struct) = read_be_rel_ptr(bytes, 18) {
        if let Some(name_ptr) = read_be_rel_ptr(bytes, song_struct) {
            let t = read_cstr_at(bytes, name_ptr);
            if !t.is_empty() {
                title = t;
            }
        }
        if let Some(song_data) = read_be_rel_ptr(bytes, song_struct + 2) {
            if let Some(points) = read_be_rel_ptr(bytes, song_data + 10)
                && points + 6 <= bytes.len()
            {
                z80.sp = u16::from_be_bytes([bytes[points], bytes[points + 1]]);
                init_addr = u16::from_be_bytes([bytes[points + 2], bytes[points + 3]]);
                play_addr = u16::from_be_bytes([bytes[points + 4], bytes[points + 5]]);
            }
            if let Some(mut blk) = read_be_rel_ptr(bytes, song_data + 12) {
                while blk + 6 <= bytes.len() {
                    let dest = u16::from_be_bytes([bytes[blk], bytes[blk + 1]]);
                    let len = u16::from_be_bytes([bytes[blk + 2], bytes[blk + 3]]) as usize;
                    if dest == 0 && len == 0 {
                        break;
                    }
                    if let Some(src) = read_be_rel_ptr(bytes, blk + 4) {
                        let avail = len.min(bytes.len().saturating_sub(src));
                        for i in 0..avail {
                            z80.ram[(usize::from(dest) + i) & 0xFFFF] = bytes[src + i];
                        }
                        if init_addr == 0 {
                            init_addr = dest;
                        }
                    }
                    blk += 6;
                }
            }
        }
    }

    if init_addr != 0 {
        z80.call_sub(init_addr, 20_000);
    }
    let mut frames = Vec::with_capacity(50 * 30);
    for _ in 0..(50 * 30) {
        if play_addr != 0 {
            z80.call_sub(play_addr, 10_000);
        }
        frames.push(z80.ay_regs);
    }
    (title, author, frames)
}

fn parse_vtx_frames(bytes: &[u8]) -> (String, String, Vec<[u8; 14]>) {
    // VTX header: 16 bytes fixed, then 5 NUL-terminated strings: title, author, program, tracker, comment
    let mut pos = 16usize;
    let mut strings = Vec::new();
    for _ in 0..5 {
        let s = read_cstr_at(bytes, pos);
        while pos < bytes.len() && bytes[pos] != 0 {
            pos += 1;
        }
        pos = pos.saturating_add(1);
        strings.push(s);
    }
    let title = strings
        .first()
        .filter(|s| !s.is_empty())
        .cloned()
        .unwrap_or_else(|| "VTX Module".to_owned());
    let author = strings.get(1).cloned().unwrap_or_default();
    let payload = bytes.get(pos..).unwrap_or(&[]);
    let frame_count = (payload.len() / 14).clamp(1, 30_000);
    let mut frames = Vec::with_capacity(frame_count);
    for f in 0..frame_count {
        let mut regs = [0u8; 14];
        for (r, slot) in regs.iter_mut().enumerate() {
            let idx = r * frame_count + f;
            if let Some(&v) = payload.get(idx) {
                *slot = v;
            }
        }
        frames.push(regs);
    }
    (title, author, frames)
}

fn read_ascii_slice(bytes: &[u8], start: usize, len: usize) -> String {
    let Some(slice) = bytes.get(start..start.saturating_add(len).min(bytes.len())) else {
        return String::new();
    };
    slice
        .iter()
        .take_while(|&&b| b != 0)
        .filter(|&&b| b.is_ascii_graphic() || b == b' ')
        .map(|&b| b as char)
        .collect::<String>()
        .trim()
        .to_owned()
}

impl ChipBackend for AyChipBackend {
    fn backend_id(&self) -> ChipBackendId {
        ChipBackendId::AyPsg
    }

    fn metadata(&self) -> &ChipMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        if self.ended || self.frames.is_empty() {
            return 0;
        }
        let sr = self.sample_rate.max(1) as f32;
        let mut ch_buf = [[0.0_f32; CHUNK_FRAMES]; 3];
        let mut rendered = 0usize;

        for i in 0..CHUNK_FRAMES {
            if self.frame_cursor >= self.frames.len() {
                self.ended = true;
                break;
            }
            if self.sample_in_frame == 0 {
                self.regs = self.frames[self.frame_cursor];
            }
            self.sample_in_frame += 1;
            if self.sample_in_frame >= self.samples_per_frame {
                self.sample_in_frame = 0;
                self.frame_cursor += 1;
            }

            let mixer = self.regs[7];
            let bit = (self.lfsr ^ (self.lfsr >> 3)) & 1;
            self.lfsr = (self.lfsr >> 1) | (bit << 16);
            let noise_val = if (self.lfsr & 1) != 0 { 0.5_f32 } else { -0.5_f32 };

            let env_period = (u16::from(self.regs[11]) | (u16::from(self.regs[12]) << 8)).max(1);
            let env_hz = self.clock_hz / (256.0 * f32::from(env_period));
            self.env_phase = (self.env_phase + (env_hz / sr).clamp(0.0, 0.49)).fract();
            let env_amp = 1.0 - self.env_phase;

            let mut out_l = 0.0_f32;
            let mut out_r = 0.0_f32;
            const PAN_L: [f32; 3] = [0.85, 0.70, 0.35];
            const PAN_R: [f32; 3] = [0.35, 0.70, 0.85];

            for ch in 0..3 {
                if self.muted[ch] {
                    ch_buf[ch][i] = 0.0;
                    continue;
                }
                let period = (u16::from(self.regs[ch * 2])
                    | (u16::from(self.regs[ch * 2 + 1] & 0x0F) << 8))
                    .max(1);
                let freq = self.clock_hz / (16.0 * f32::from(period));
                let step = (freq / sr).clamp(0.0, 0.49);
                let p = self.phases[ch];
                self.phases[ch] = (p + step).fract();

                let tone_on = (mixer & (1 << ch)) == 0;
                let noise_on = (mixer & (1 << (ch + 3))) == 0;
                let vol_reg = self.regs[8 + ch];
                let amp = if (vol_reg & 0x10) != 0 {
                    env_amp
                } else {
                    AY_VOLUME_LUT[usize::from(vol_reg & 0x0F)]
                };
                let mut sig = 0.0_f32;
                if tone_on {
                    sig += if p < 0.5 { 0.7 } else { -0.7 };
                }
                if noise_on {
                    sig += noise_val * 0.5;
                }
                let sample = (sig * amp * 0.45).clamp(-1.0, 1.0);
                ch_buf[ch][i] = sample;
                out_l += sample * PAN_L[ch];
                out_r += sample * PAN_R[ch];
            }
            left[i] = out_l.clamp(-1.0, 1.0);
            right[i] = out_r.clamp(-1.0, 1.0);
            rendered += 1;
        }

        if rendered > 0 {
            for ch in 0..3 {
                push_scope_ring(&mut self.scopes[ch], &ch_buf[ch][..rendered]);
            }
        }
        rendered
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, ChipBackendError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(ChipBackendError::InvalidSeek);
        }
        let target_frame = (seconds * f64::from(self.frame_hz.max(1))).round() as usize;
        self.frame_cursor = target_frame.min(self.frames.len());
        self.sample_in_frame = 0;
        self.ended = self.frame_cursor >= self.frames.len();
        Ok(self.frame_cursor as f64 / f64::from(self.frame_hz.max(1)))
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, ChipBackendError> {
        if index != 0 {
            return Err(ChipBackendError::InvalidSubsong(index));
        }
        self.seek(0.0)
    }

    fn position_seconds(&self) -> f64 {
        self.frame_cursor as f64 / f64::from(self.frame_hz.max(1))
    }

    fn duration_seconds(&self) -> Option<f64> {
        self.metadata.duration_seconds
    }

    fn set_voice_mute(&mut self, voice: usize, muted: bool) {
        if voice < 3 {
            self.muted[voice] = muted;
        }
    }

    fn copy_voice_scopes(&self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let n = out.len().min(3);
        out[..n].copy_from_slice(&self.scopes[..n]);
        n
    }

    fn telemetry(&self) -> ChipTelemetry {
        let mut voices = [ChipVoiceTelemetry::default(); MAX_CHIP_VOICES];
        let names = ["AY Ch A", "AY Ch B", "AY Ch C"];
        let mixer = self.regs[7];
        for (ch, slot) in voices.iter_mut().take(3).enumerate() {
            slot.set_name(names[ch]);
            let period = (u16::from(self.regs[ch * 2])
                | (u16::from(self.regs[ch * 2 + 1] & 0x0F) << 8))
                .max(1);
            let freq = self.clock_hz / (16.0 * f32::from(period));
            let vol = self.regs[8 + ch] & 0x0F;
            let tone_on = (mixer & (1 << ch)) == 0;
            let noise_on = (mixer & (1 << (ch + 3))) == 0;
            slot.set_waveform(match (tone_on, noise_on) {
                (true, true) => "Tone+Noise",
                (true, false) => "Square",
                (false, true) => "Noise",
                (false, false) => "---",
            });
            slot.freq_hz = if tone_on { freq } else { 0.0 };
            slot.midi_note = hz_to_midi_note(slot.freq_hz);
            slot.volume = vol;
            slot.gate = (tone_on || noise_on) && vol > 0;
            slot.muted = self.muted[ch];
            slot.variant = ChipVoiceVariant::Generic;
        }
        ChipTelemetry {
            chip_name: self.metadata.chip_name.clone(),
            clock_label: format!("{:.3} MHz / {} Hz", self.clock_hz / 1_000_000.0, self.frame_hz),
            voice_count: 3,
            voices,
            subsong: 0,
            subsong_count: 1,
            system: ChipSystemTelemetry::Generic,
            ..ChipTelemetry::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn psg_stream_parses_and_renders_audible_signal() {
        let mut psg = b"PSG\x1A\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00".to_vec();
        psg.extend_from_slice(&[0x00, 250, 0x01, 0x00, 0x07, 0xFE, 0x08, 12, 0xFF, 0xFF, 0xFF, 0xFF, 0xFD]);
        let Ok(mut backend) = AyChipBackend::from_bytes(&psg, 48_000) else {
            panic!("valid psg");
        };
        let mut l = [0.0_f32; CHUNK_FRAMES];
        let mut r = [0.0_f32; CHUNK_FRAMES];
        let n = backend.render(&mut l, &mut r);
        assert!(n > 0);
        assert!(l[..n].iter().fold(0.0_f32, |a, &b| a.max(b.abs())) > 0.05);
    }

    #[test]
    fn pt3_sequencer_renders_audible_notes() {
        let mut pt3 = vec![0u8; 256];
        pt3[0..13].copy_from_slice(b"ProTracker 3.");
        pt3[30..38].copy_from_slice(b"PT3 Demo");
        pt3[99] = 3; // speed 3
        // Pattern table at offset 210
        pt3[103..105].copy_from_slice(&210u16.to_le_bytes());
        // Order list at 201: pattern 0, then 0xFF
        pt3[201] = 0;
        pt3[202] = 0xFF;
        // Pattern 0 channel pointers at 210: Ch A = 220, Ch B = 230, Ch C = 230
        pt3[210..212].copy_from_slice(&220u16.to_le_bytes());
        pt3[212..214].copy_from_slice(&230u16.to_le_bytes());
        pt3[214..216].copy_from_slice(&230u16.to_le_bytes());
        // Ch A stream: vol 14 (0xCE), note C-4 (0x50 + 36 = 0x74), note E-4 (0x78), end (0x00)
        pt3[220] = 0xCE;
        pt3[221] = 0x74;
        pt3[222] = 0x78;
        pt3[223] = 0x00;
        // Ch B/C empty
        pt3[230] = 0xD0;
        pt3[231] = 0x00;

        let Ok(mut backend) = AyChipBackend::from_bytes(&pt3, 48_000) else {
            panic!("valid pt3");
        };
        assert_eq!(backend.metadata().title, "PT3 Demo");
        let mut l = [0.0_f32; CHUNK_FRAMES];
        let mut r = [0.0_f32; CHUNK_FRAMES];
        let n = backend.render(&mut l, &mut r);
        assert!(n > 0);
        assert!(l[..n].iter().fold(0.0_f32, |a, &b| a.max(b.abs())) > 0.05);
    }

    #[test]
    fn z80_ay_interpreter_writes_ay_ports_and_synthesizes() {
        let mut z80 = MiniZ80::new();
        // Z80 program at 0x8000:
        //   LD BC, 0xFFFD ; LD A, 0x00 ; OUT (C), A (select reg 0)
        //   LD BC, 0xBFFD ; LD A, 0xFA ; OUT (C), A (period lo = 250)
        //   LD BC, 0xFFFD ; LD A, 0x07 ; OUT (C), A (select mixer)
        //   LD BC, 0xBFFD ; LD A, 0xFE ; OUT (C), A (tone A on)
        //   LD BC, 0xFFFD ; LD A, 0x08 ; OUT (C), A (select vol A)
        //   LD BC, 0xBFFD ; LD A, 0x0E ; OUT (C), A (vol = 14)
        //   RET
        let code: &[u8] = &[
            0x01, 0xFD, 0xFF, 0x3E, 0x00, 0xED, 0x79,
            0x01, 0xFD, 0xBF, 0x3E, 0xFA, 0xED, 0x79,
            0x01, 0xFD, 0xFF, 0x3E, 0x07, 0xED, 0x79,
            0x01, 0xFD, 0xBF, 0x3E, 0xFE, 0xED, 0x79,
            0x01, 0xFD, 0xFF, 0x3E, 0x08, 0xED, 0x79,
            0x01, 0xFD, 0xBF, 0x3E, 0x0E, 0xED, 0x79,
            0xC9,
        ];
        z80.ram[0x8000..0x8000 + code.len()].copy_from_slice(code);
        z80.call_sub(0x8000, 200);
        assert_eq!(z80.ay_regs[0], 0xFA);
        assert_eq!(z80.ay_regs[7], 0xFE);
        assert_eq!(z80.ay_regs[8], 0x0E);
    }
}
