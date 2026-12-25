//! Game Boy / Game Boy Color (`.gbs`) sound driver backend using an in-tree LR35902 CPU
//! and the shared `DmgApu` synthesizer from `vgm.rs`.

use modtrak_audio_core::chip::{
    ChipBackend, ChipBackendError, ChipMetadata, ChipSystemTelemetry, ChipTelemetry,
    ChipVoiceTelemetry, ChipVoiceVariant, MAX_CHIP_VOICES, hz_to_midi_note,
    validate_chip_sample_rate,
};
use modtrak_audio_core::tracker::CHANNEL_SCOPE_SAMPLES;
use modtrak_audio_core::{CHUNK_FRAMES, ChipBackendId};

use crate::push_scope_ring;
use crate::vgm::DmgApu;

const DMG_CLOCK_HZ: u32 = 4_194_304;
const GBS_HEADER_LEN: usize = 0x70;
const STOP_SENTINEL: u16 = 0x0000; // RET sentinel address written with HALT or caught at SP pop
const CALL_SENTINEL: u16 = 0xFFFF;
const MAX_INIT_CYCLES: u64 = 2_000_000;
const MAX_PLAY_CYCLES: u64 = 200_000;

pub fn is_gbs_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= GBS_HEADER_LEN && &bytes[0..3] == b"GBS"
}

fn parse_ascii(slice: &[u8]) -> String {
    let end = slice.iter().position(|&b| b == 0).unwrap_or(slice.len());
    String::from_utf8_lossy(&slice[..end]).trim().to_owned()
}

#[derive(Clone)]
struct GbsHeader {
    num_songs: u8,
    first_song: u8,
    load_addr: u16,
    init_addr: u16,
    play_addr: u16,
    sp: u16,
    tma: u8,
    tac: u8,
    title: String,
    author: String,
    copyright: String,
}

fn parse_gbs_header(bytes: &[u8]) -> Result<GbsHeader, ChipBackendError> {
    if !is_gbs_bytes(bytes) {
        return Err(ChipBackendError::InvalidFile);
    }
    let num_songs = bytes[0x04].max(1);
    let first_song = bytes[0x05].clamp(1, num_songs);
    let load_addr = u16::from_le_bytes([bytes[0x06], bytes[0x07]]);
    let init_addr = u16::from_le_bytes([bytes[0x08], bytes[0x09]]);
    let play_addr = u16::from_le_bytes([bytes[0x0A], bytes[0x0B]]);
    let sp = u16::from_le_bytes([bytes[0x0C], bytes[0x0D]]);
    let tma = bytes[0x0E];
    let tac = bytes[0x0F];
    let title = parse_ascii(&bytes[0x10..0x30]);
    let author = parse_ascii(&bytes[0x30..0x50]);
    let copyright = parse_ascii(&bytes[0x50..0x70]);

    Ok(GbsHeader {
        num_songs,
        first_song,
        load_addr,
        init_addr,
        play_addr,
        sp,
        tma,
        tac,
        title,
        author,
        copyright,
    })
}

fn play_rate_hz(header: &GbsHeader) -> f64 {
    if (header.tac & 0x04) == 0 {
        // Default Game Boy VBlank rate (~59.7275 Hz)
        return 59.7275;
    }
    let base_div = match header.tac & 0x03 {
        0 => 1024.0, // 4096 Hz
        1 => 16.0,   // 262144 Hz
        2 => 64.0,   // 65536 Hz
        _ => 256.0,  // 16384 Hz
    };
    let timer_clock =
        (f64::from(DMG_CLOCK_HZ) / base_div) * if (header.tac & 0x80) != 0 { 2.0 } else { 1.0 };
    let steps = (256.0 - f64::from(header.tma)).max(1.0);
    (timer_clock / steps).clamp(1.0, 2000.0)
}

const FLAG_Z: u8 = 0x80;
const FLAG_N: u8 = 0x40;
const FLAG_H: u8 = 0x20;
const FLAG_C: u8 = 0x10;

struct Sm83Bus {
    rom: Vec<u8>,
    bank: usize,
    wram: [u8; 0x2000],
    eram: [u8; 0x2000],
    hram: [u8; 0x80],
    io: [u8; 0x80],
    apu: DmgApu,
}

impl Sm83Bus {
    fn new(rom_data: &[u8], load_addr: u16, sample_rate: u32) -> Self {
        let padded_len = (usize::from(load_addr) + rom_data.len()).max(0x8000);
        let mut rom = vec![0u8; padded_len];
        let start = usize::from(load_addr);
        let end = (start + rom_data.len()).min(rom.len());
        rom[start..end].copy_from_slice(&rom_data[..end - start]);
        Self {
            rom,
            bank: 1,
            wram: [0; 0x2000],
            eram: [0; 0x2000],
            hram: [0; 0x80],
            io: [0; 0x80],
            apu: DmgApu::new(DMG_CLOCK_HZ, sample_rate),
        }
    }

    fn reset(&mut self) {
        self.bank = 1;
        self.wram.fill(0);
        self.eram.fill(0);
        self.hram.fill(0);
        self.io.fill(0);
        self.apu.reset();
        // Power-on defaults expected by many GBS drivers.
        self.apu.write(0x14, 0x77); // NR50
        self.apu.write(0x15, 0xF3); // NR51
        self.apu.write(0x16, 0x80); // NR52 sound on
    }

    fn read(&self, addr: u16) -> u8 {
        match addr {
            0x0000..=0x3FFF => self.rom.get(usize::from(addr)).copied().unwrap_or(0),
            0x4000..=0x7FFF => {
                let off = self.bank.saturating_mul(0x4000) + usize::from(addr - 0x4000);
                self.rom.get(off).copied().unwrap_or(0)
            }
            0xA000..=0xBFFF => self.eram[usize::from(addr - 0xA000)],
            0xC000..=0xDFFF => self.wram[usize::from(addr - 0xC000)],
            0xE000..=0xFDFF => self.wram[usize::from(addr - 0xE000)],
            0xFF10..=0xFF3F => self.apu.regs[usize::from(addr - 0xFF10)],
            0xFF00..=0xFF7F => self.io[usize::from(addr - 0xFF00)],
            0xFF80..=0xFFFE => self.hram[usize::from(addr - 0xFF80)],
            0xFFFF => self.hram[0x7F],
            _ => 0,
        }
    }

    fn write(&mut self, addr: u16, val: u8) {
        match addr {
            0x2000..=0x3FFF => {
                let next = usize::from(val & 0x7F).max(1);
                let max_bank = (self.rom.len().saturating_sub(1)) / 0x4000;
                self.bank = if max_bank > 0 { next.min(max_bank) } else { 1 };
            }
            0xA000..=0xBFFF => self.eram[usize::from(addr - 0xA000)] = val,
            0xC000..=0xDFFF => self.wram[usize::from(addr - 0xC000)] = val,
            0xE000..=0xFDFF => self.wram[usize::from(addr - 0xE000)] = val,
            0xFF10..=0xFF3F => self.apu.write((addr - 0xFF10) as u8, val),
            0xFF00..=0xFF7F => self.io[usize::from(addr - 0xFF00)] = val,
            0xFF80..=0xFFFE => self.hram[usize::from(addr - 0xFF80)] = val,
            0xFFFF => self.hram[0x7F] = val,
            _ => {}
        }
    }
}

struct Sm83Cpu {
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
    halted: bool,
}

impl Sm83Cpu {
    fn new(sp: u16) -> Self {
        Self {
            a: 0,
            f: 0,
            b: 0,
            c: 0,
            d: 0,
            e: 0,
            h: 0,
            l: 0,
            sp,
            pc: STOP_SENTINEL,
            halted: false,
        }
    }

    fn bc(&self) -> u16 {
        u16::from_be_bytes([self.b, self.c])
    }
    fn de(&self) -> u16 {
        u16::from_be_bytes([self.d, self.e])
    }
    fn hl(&self) -> u16 {
        u16::from_be_bytes([self.h, self.l])
    }
    fn set_bc(&mut self, v: u16) {
        let [hi, lo] = v.to_be_bytes();
        self.b = hi;
        self.c = lo;
    }
    fn set_de(&mut self, v: u16) {
        let [hi, lo] = v.to_be_bytes();
        self.d = hi;
        self.e = lo;
    }
    fn set_hl(&mut self, v: u16) {
        let [hi, lo] = v.to_be_bytes();
        self.h = hi;
        self.l = lo;
    }

    fn get_r8(&self, bus: &Sm83Bus, idx: u8) -> u8 {
        match idx & 7 {
            0 => self.b,
            1 => self.c,
            2 => self.d,
            3 => self.e,
            4 => self.h,
            5 => self.l,
            6 => bus.read(self.hl()),
            _ => self.a,
        }
    }

    fn set_r8(&mut self, bus: &mut Sm83Bus, idx: u8, val: u8) {
        match idx & 7 {
            0 => self.b = val,
            1 => self.c = val,
            2 => self.d = val,
            3 => self.e = val,
            4 => self.h = val,
            5 => self.l = val,
            6 => bus.write(self.hl(), val),
            _ => self.a = val,
        }
    }

    fn fetch8(&mut self, bus: &Sm83Bus) -> u8 {
        let v = bus.read(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    fn fetch16(&mut self, bus: &Sm83Bus) -> u16 {
        let lo = self.fetch8(bus);
        let hi = self.fetch8(bus);
        u16::from_le_bytes([lo, hi])
    }

    fn push16(&mut self, bus: &mut Sm83Bus, val: u16) {
        let [hi, lo] = val.to_be_bytes();
        self.sp = self.sp.wrapping_sub(1);
        bus.write(self.sp, hi);
        self.sp = self.sp.wrapping_sub(1);
        bus.write(self.sp, lo);
    }

    fn pop16(&mut self, bus: &Sm83Bus) -> u16 {
        let lo = bus.read(self.sp);
        self.sp = self.sp.wrapping_add(1);
        let hi = bus.read(self.sp);
        self.sp = self.sp.wrapping_add(1);
        u16::from_le_bytes([lo, hi])
    }

    fn cond(&self, cc: u8) -> bool {
        match cc & 3 {
            0 => (self.f & FLAG_Z) == 0,
            1 => (self.f & FLAG_Z) != 0,
            2 => (self.f & FLAG_C) == 0,
            _ => (self.f & FLAG_C) != 0,
        }
    }

    fn call_routine(&mut self, bus: &mut Sm83Bus, addr: u16, sp: u16, max_cycles: u64) {
        self.sp = sp;
        self.halted = false;
        self.push16(bus, CALL_SENTINEL);
        self.pc = addr;
        let mut cycles = 0u64;
        while cycles < max_cycles && !self.halted && self.pc != CALL_SENTINEL {
            cycles += u64::from(self.step(bus));
        }
    }

    fn inc8(&mut self, v: u8) -> u8 {
        let r = v.wrapping_add(1);
        let c = self.f & FLAG_C;
        self.f = c | if r == 0 { FLAG_Z } else { 0 } | if (v & 0x0F) == 0x0F { FLAG_H } else { 0 };
        r
    }

    fn dec8(&mut self, v: u8) -> u8 {
        let r = v.wrapping_sub(1);
        let c = self.f & FLAG_C;
        self.f =
            c | FLAG_N | if r == 0 { FLAG_Z } else { 0 } | if (v & 0x0F) == 0 { FLAG_H } else { 0 };
        r
    }

    fn add8(&mut self, v: u8, carry: bool) -> u8 {
        let cy = u8::from(carry);
        let sum = u16::from(self.a) + u16::from(v) + u16::from(cy);
        let r = sum as u8;
        self.f = if r == 0 { FLAG_Z } else { 0 }
            | if (self.a & 0x0F) + (v & 0x0F) + cy > 0x0F {
                FLAG_H
            } else {
                0
            }
            | if sum > 0xFF { FLAG_C } else { 0 };
        r
    }

    fn sub8(&mut self, v: u8, carry: bool) -> u8 {
        let cy = u8::from(carry);
        let diff = i16::from(self.a) - i16::from(v) - i16::from(cy);
        let r = diff as u8;
        self.f = FLAG_N
            | if r == 0 { FLAG_Z } else { 0 }
            | if (self.a & 0x0F) < (v & 0x0F) + cy {
                FLAG_H
            } else {
                0
            }
            | if diff < 0 { FLAG_C } else { 0 };
        r
    }

    fn alu(&mut self, op: u8, v: u8) {
        match op & 7 {
            0 => self.a = self.add8(v, false),
            1 => {
                let c = (self.f & FLAG_C) != 0;
                self.a = self.add8(v, c);
            }
            2 => self.a = self.sub8(v, false),
            3 => {
                let c = (self.f & FLAG_C) != 0;
                self.a = self.sub8(v, c);
            }
            4 => {
                self.a &= v;
                self.f = FLAG_H | if self.a == 0 { FLAG_Z } else { 0 };
            }
            5 => {
                self.a ^= v;
                self.f = if self.a == 0 { FLAG_Z } else { 0 };
            }
            6 => {
                self.a |= v;
                self.f = if self.a == 0 { FLAG_Z } else { 0 };
            }
            _ => {
                let _ = self.sub8(v, false);
            }
        }
    }

    fn add_hl(&mut self, v: u16) {
        let hl = self.hl();
        let sum = u32::from(hl) + u32::from(v);
        let z = self.f & FLAG_Z;
        self.f =
            z | if (hl & 0x0FFF) + (v & 0x0FFF) > 0x0FFF {
                FLAG_H
            } else {
                0
            } | if sum > 0xFFFF { FLAG_C } else { 0 };
        self.set_hl(sum as u16);
    }

    fn step_cb(&mut self, bus: &mut Sm83Bus) -> u8 {
        let op = self.fetch8(bus);
        let r = op & 7;
        let bit = (op >> 3) & 7;
        let v = self.get_r8(bus, r);
        match op >> 6 {
            0 => {
                let res = match bit {
                    0 => {
                        let c = v >> 7;
                        let o = (v << 1) | c;
                        self.f = if o == 0 { FLAG_Z } else { 0 } | if c != 0 { FLAG_C } else { 0 };
                        o
                    }
                    1 => {
                        let c = v & 1;
                        let o = (v >> 1) | (c << 7);
                        self.f = if o == 0 { FLAG_Z } else { 0 } | if c != 0 { FLAG_C } else { 0 };
                        o
                    }
                    2 => {
                        let c_in = u8::from((self.f & FLAG_C) != 0);
                        let c = v >> 7;
                        let o = (v << 1) | c_in;
                        self.f = if o == 0 { FLAG_Z } else { 0 } | if c != 0 { FLAG_C } else { 0 };
                        o
                    }
                    3 => {
                        let c_in = u8::from((self.f & FLAG_C) != 0);
                        let c = v & 1;
                        let o = (v >> 1) | (c_in << 7);
                        self.f = if o == 0 { FLAG_Z } else { 0 } | if c != 0 { FLAG_C } else { 0 };
                        o
                    }
                    4 => {
                        let c = v >> 7;
                        let o = v << 1;
                        self.f = if o == 0 { FLAG_Z } else { 0 } | if c != 0 { FLAG_C } else { 0 };
                        o
                    }
                    5 => {
                        let c = v & 1;
                        let o = (v >> 1) | (v & 0x80);
                        self.f = if o == 0 { FLAG_Z } else { 0 } | if c != 0 { FLAG_C } else { 0 };
                        o
                    }
                    6 => {
                        let o = v.rotate_right(4);
                        self.f = if o == 0 { FLAG_Z } else { 0 };
                        o
                    }
                    _ => {
                        let c = v & 1;
                        let o = v >> 1;
                        self.f = if o == 0 { FLAG_Z } else { 0 } | if c != 0 { FLAG_C } else { 0 };
                        o
                    }
                };
                self.set_r8(bus, r, res);
            }
            1 => {
                let c = self.f & FLAG_C;
                self.f = c | FLAG_H | if (v & (1 << bit)) == 0 { FLAG_Z } else { 0 };
            }
            2 => self.set_r8(bus, r, v & !(1 << bit)),
            _ => self.set_r8(bus, r, v | (1 << bit)),
        }
        if r == 6 { 12 } else { 8 }
    }

    fn step(&mut self, bus: &mut Sm83Bus) -> u8 {
        let op = self.fetch8(bus);
        match op {
            0x00 | 0x10 | 0xF3 | 0xFB => 4, // NOP, STOP, DI, EI
            0x76 => {
                self.halted = true;
                4
            }
            0x01 => {
                let v = self.fetch16(bus);
                self.set_bc(v);
                12
            }
            0x11 => {
                let v = self.fetch16(bus);
                self.set_de(v);
                12
            }
            0x21 => {
                let v = self.fetch16(bus);
                self.set_hl(v);
                12
            }
            0x31 => {
                self.sp = self.fetch16(bus);
                12
            }
            0x02 => {
                bus.write(self.bc(), self.a);
                8
            }
            0x12 => {
                bus.write(self.de(), self.a);
                8
            }
            0x22 => {
                let hl = self.hl();
                bus.write(hl, self.a);
                self.set_hl(hl.wrapping_add(1));
                8
            }
            0x32 => {
                let hl = self.hl();
                bus.write(hl, self.a);
                self.set_hl(hl.wrapping_sub(1));
                8
            }
            0x0A => {
                self.a = bus.read(self.bc());
                8
            }
            0x1A => {
                self.a = bus.read(self.de());
                8
            }
            0x2A => {
                let hl = self.hl();
                self.a = bus.read(hl);
                self.set_hl(hl.wrapping_add(1));
                8
            }
            0x3A => {
                let hl = self.hl();
                self.a = bus.read(hl);
                self.set_hl(hl.wrapping_sub(1));
                8
            }
            0x03 => {
                self.set_bc(self.bc().wrapping_add(1));
                8
            }
            0x13 => {
                self.set_de(self.de().wrapping_add(1));
                8
            }
            0x23 => {
                self.set_hl(self.hl().wrapping_add(1));
                8
            }
            0x33 => {
                self.sp = self.sp.wrapping_add(1);
                8
            }
            0x0B => {
                self.set_bc(self.bc().wrapping_sub(1));
                8
            }
            0x1B => {
                self.set_de(self.de().wrapping_sub(1));
                8
            }
            0x2B => {
                self.set_hl(self.hl().wrapping_sub(1));
                8
            }
            0x3B => {
                self.sp = self.sp.wrapping_sub(1);
                8
            }
            0x09 => {
                self.add_hl(self.bc());
                8
            }
            0x19 => {
                self.add_hl(self.de());
                8
            }
            0x29 => {
                self.add_hl(self.hl());
                8
            }
            0x39 => {
                self.add_hl(self.sp);
                8
            }
            0x08 => {
                let addr = self.fetch16(bus);
                let [lo, hi] = self.sp.to_le_bytes();
                bus.write(addr, lo);
                bus.write(addr.wrapping_add(1), hi);
                20
            }
            0x04 | 0x0C | 0x14 | 0x1C | 0x24 | 0x2C | 0x34 | 0x3C => {
                let r = (op >> 3) & 7;
                let v = self.get_r8(bus, r);
                let res = self.inc8(v);
                self.set_r8(bus, r, res);
                if r == 6 { 12 } else { 4 }
            }
            0x05 | 0x0D | 0x15 | 0x1D | 0x25 | 0x2D | 0x35 | 0x3D => {
                let r = (op >> 3) & 7;
                let v = self.get_r8(bus, r);
                let res = self.dec8(v);
                self.set_r8(bus, r, res);
                if r == 6 { 12 } else { 4 }
            }
            0x06 | 0x0E | 0x16 | 0x1E | 0x26 | 0x2E | 0x36 | 0x3E => {
                let r = (op >> 3) & 7;
                let v = self.fetch8(bus);
                self.set_r8(bus, r, v);
                if r == 6 { 12 } else { 8 }
            }
            0x07 => {
                let c = self.a >> 7;
                self.a = (self.a << 1) | c;
                self.f = if c != 0 { FLAG_C } else { 0 };
                4
            }
            0x0F => {
                let c = self.a & 1;
                self.a = (self.a >> 1) | (c << 7);
                self.f = if c != 0 { FLAG_C } else { 0 };
                4
            }
            0x17 => {
                let cin = u8::from((self.f & FLAG_C) != 0);
                let c = self.a >> 7;
                self.a = (self.a << 1) | cin;
                self.f = if c != 0 { FLAG_C } else { 0 };
                4
            }
            0x1F => {
                let cin = u8::from((self.f & FLAG_C) != 0);
                let c = self.a & 1;
                self.a = (self.a >> 1) | (cin << 7);
                self.f = if c != 0 { FLAG_C } else { 0 };
                4
            }
            0x27 => {
                let mut adj = 0u8;
                let mut carry = (self.f & FLAG_C) != 0;
                if (self.f & FLAG_N) == 0 {
                    if (self.f & FLAG_H) != 0 || (self.a & 0x0F) > 0x09 {
                        adj |= 0x06;
                    }
                    if carry || self.a > 0x99 {
                        adj |= 0x60;
                        carry = true;
                    }
                    self.a = self.a.wrapping_add(adj);
                } else {
                    if (self.f & FLAG_H) != 0 {
                        adj |= 0x06;
                    }
                    if carry {
                        adj |= 0x60;
                    }
                    self.a = self.a.wrapping_sub(adj);
                }
                self.f = (self.f & FLAG_N)
                    | if self.a == 0 { FLAG_Z } else { 0 }
                    | if carry { FLAG_C } else { 0 };
                4
            }
            0x2F => {
                self.a = !self.a;
                self.f |= FLAG_N | FLAG_H;
                4
            }
            0x37 => {
                self.f = (self.f & FLAG_Z) | FLAG_C;
                4
            }
            0x3F => {
                let c = (self.f & FLAG_C) == 0;
                self.f = (self.f & FLAG_Z) | if c { FLAG_C } else { 0 };
                4
            }
            0x18 => {
                let off = self.fetch8(bus) as i8;
                self.pc = self.pc.wrapping_add_signed(i16::from(off));
                12
            }
            0x20 | 0x28 | 0x30 | 0x38 => {
                let off = self.fetch8(bus) as i8;
                if self.cond((op >> 3) & 3) {
                    self.pc = self.pc.wrapping_add_signed(i16::from(off));
                    12
                } else {
                    8
                }
            }
            0x40..=0x7F => {
                let dst = (op >> 3) & 7;
                let src = op & 7;
                let v = self.get_r8(bus, src);
                self.set_r8(bus, dst, v);
                if src == 6 || dst == 6 { 8 } else { 4 }
            }
            0x80..=0xBF => {
                let src = op & 7;
                let v = self.get_r8(bus, src);
                self.alu((op >> 3) & 7, v);
                if src == 6 { 8 } else { 4 }
            }
            0xC6 | 0xCE | 0xD6 | 0xDE | 0xE6 | 0xEE | 0xF6 | 0xFE => {
                let v = self.fetch8(bus);
                self.alu((op >> 3) & 7, v);
                8
            }
            0xC0 | 0xC8 | 0xD0 | 0xD8 => {
                if self.cond((op >> 3) & 3) {
                    self.pc = self.pop16(bus);
                    20
                } else {
                    8
                }
            }
            0xC9 | 0xD9 => {
                self.pc = self.pop16(bus);
                16
            }
            0xC2 | 0xCA | 0xD2 | 0xDA => {
                let addr = self.fetch16(bus);
                if self.cond((op >> 3) & 3) {
                    self.pc = addr;
                    16
                } else {
                    12
                }
            }
            0xC3 => {
                self.pc = self.fetch16(bus);
                16
            }
            0xE9 => {
                self.pc = self.hl();
                4
            }
            0xC4 | 0xCC | 0xD4 | 0xDC => {
                let addr = self.fetch16(bus);
                if self.cond((op >> 3) & 3) {
                    self.push16(bus, self.pc);
                    self.pc = addr;
                    24
                } else {
                    12
                }
            }
            0xCD => {
                let addr = self.fetch16(bus);
                self.push16(bus, self.pc);
                self.pc = addr;
                24
            }
            0xC7 | 0xCF | 0xD7 | 0xDF | 0xE7 | 0xEF | 0xF7 | 0xFF => {
                self.push16(bus, self.pc);
                self.pc = u16::from(op & 0x38);
                16
            }
            0xC1 => {
                let v = self.pop16(bus);
                self.set_bc(v);
                12
            }
            0xD1 => {
                let v = self.pop16(bus);
                self.set_de(v);
                12
            }
            0xE1 => {
                let v = self.pop16(bus);
                self.set_hl(v);
                12
            }
            0xF1 => {
                let v = self.pop16(bus);
                let [a, f] = v.to_be_bytes();
                self.a = a;
                self.f = f & 0xF0;
                12
            }
            0xC5 => {
                self.push16(bus, self.bc());
                16
            }
            0xD5 => {
                self.push16(bus, self.de());
                16
            }
            0xE5 => {
                self.push16(bus, self.hl());
                16
            }
            0xF5 => {
                self.push16(bus, u16::from_be_bytes([self.a, self.f & 0xF0]));
                16
            }
            0xCB => self.step_cb(bus),
            0xE0 => {
                let off = self.fetch8(bus);
                bus.write(0xFF00 | u16::from(off), self.a);
                12
            }
            0xF0 => {
                let off = self.fetch8(bus);
                self.a = bus.read(0xFF00 | u16::from(off));
                12
            }
            0xE2 => {
                bus.write(0xFF00 | u16::from(self.c), self.a);
                8
            }
            0xF2 => {
                self.a = bus.read(0xFF00 | u16::from(self.c));
                8
            }
            0xEA => {
                let addr = self.fetch16(bus);
                bus.write(addr, self.a);
                16
            }
            0xFA => {
                let addr = self.fetch16(bus);
                self.a = bus.read(addr);
                16
            }
            0xE8 => {
                let imm = self.fetch8(bus) as i8;
                let imm_u = imm as u8 as u16;
                let sp = self.sp;
                self.f = if (sp & 0x0F) + (imm_u & 0x0F) > 0x0F {
                    FLAG_H
                } else {
                    0
                } | if (sp & 0xFF) + (imm_u & 0xFF) > 0xFF {
                    FLAG_C
                } else {
                    0
                };
                self.sp = sp.wrapping_add_signed(i16::from(imm));
                16
            }
            0xF8 => {
                let imm = self.fetch8(bus) as i8;
                let imm_u = imm as u8 as u16;
                let sp = self.sp;
                self.f = if (sp & 0x0F) + (imm_u & 0x0F) > 0x0F {
                    FLAG_H
                } else {
                    0
                } | if (sp & 0xFF) + (imm_u & 0xFF) > 0xFF {
                    FLAG_C
                } else {
                    0
                };
                self.set_hl(sp.wrapping_add_signed(i16::from(imm)));
                12
            }
            0xF9 => {
                self.sp = self.hl();
                8
            }
            _ => {
                self.halted = true;
                4
            }
        }
    }
}

pub struct GbsChipBackend {
    header: GbsHeader,
    metadata: ChipMetadata,
    sample_rate: u32,
    subsong: usize,
    cpu: Sm83Cpu,
    bus: Box<Sm83Bus>,
    play_rate_hz: f64,
    play_phase: f64,
    rendered_frames: u64,
    voice_scopes: Box<[[f32; CHANNEL_SCOPE_SAMPLES]; 4]>,
}

impl GbsChipBackend {
    pub fn from_bytes(bytes: &[u8], sample_rate: u32) -> Result<Self, ChipBackendError> {
        validate_chip_sample_rate(sample_rate)?;
        let header = parse_gbs_header(bytes)?;
        let rom_data = &bytes[GBS_HEADER_LEN..];
        let bus = Box::new(Sm83Bus::new(rom_data, header.load_addr, sample_rate));
        let cpu = Sm83Cpu::new(header.sp);
        let default_subsong = usize::from(header.first_song.saturating_sub(1));
        let song_count = usize::from(header.num_songs);
        let subsongs: Vec<String> = (0..song_count)
            .map(|i| format!("Track {}", i + 1))
            .collect();
        let subsong_durations = vec![None; song_count];
        let metadata = ChipMetadata {
            title: header.title.clone(),
            author: header.author.clone(),
            title_jp: None,
            author_jp: None,
            copyright: header.copyright.clone(),
            format: "GBS".to_owned(),
            chip_name: "Game Boy LR35902 DMG".to_owned(),
            subsongs,
            subsong_durations,
            default_subsong,
            duration_seconds: Some(120.0),
            voice_count: 4,
        };
        let play_rate_hz = play_rate_hz(&header);
        let mut backend = Self {
            header,
            metadata,
            sample_rate,
            subsong: default_subsong,
            cpu,
            bus,
            play_rate_hz,
            play_phase: 0.0,
            rendered_frames: 0,
            voice_scopes: Box::new([[0.0; CHANNEL_SCOPE_SAMPLES]; 4]),
        };
        backend.start_subsong(default_subsong);
        Ok(backend)
    }

    fn start_subsong(&mut self, index: usize) {
        self.subsong = index;
        self.bus.reset();
        self.cpu = Sm83Cpu::new(self.header.sp);
        self.cpu.a = index as u8;
        self.cpu.call_routine(
            &mut self.bus,
            self.header.init_addr,
            self.header.sp,
            MAX_INIT_CYCLES,
        );
        self.play_phase = 0.0;
        self.rendered_frames = 0;
        for s in self.voice_scopes.iter_mut() {
            s.fill(0.0);
        }
    }
}

impl ChipBackend for GbsChipBackend {
    fn backend_id(&self) -> ChipBackendId {
        ChipBackendId::Gbs
    }

    fn metadata(&self) -> &ChipMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        let mut temp_scopes = [[0.0f32; CHUNK_FRAMES]; 4];
        let mut ch_pcm = [0.0f32; 4];
        let max_frames = self
            .metadata
            .duration_seconds
            .map(|d| (d * f64::from(self.sample_rate)).round() as u64);
        let step = self.play_rate_hz / f64::from(self.sample_rate.max(1));
        let mut rendered = 0usize;

        for i in 0..CHUNK_FRAMES {
            if max_frames.is_some_and(|cap| self.rendered_frames + rendered as u64 >= cap) {
                break;
            }
            self.play_phase += step;
            while self.play_phase >= 1.0 {
                self.play_phase -= 1.0;
                self.cpu.call_routine(
                    &mut self.bus,
                    self.header.play_addr,
                    self.header.sp,
                    MAX_PLAY_CYCLES,
                );
            }
            let (l, r) = self.bus.apu.step_sample(&mut ch_pcm);
            left[i] = l.clamp(-1.0, 1.0);
            right[i] = r.clamp(-1.0, 1.0);
            for ch in 0..4 {
                temp_scopes[ch][i] = ch_pcm[ch];
            }
            rendered += 1;
        }
        if rendered < CHUNK_FRAMES {
            left[rendered..].fill(0.0);
            right[rendered..].fill(0.0);
        }
        for (ch, dst) in self.voice_scopes.iter_mut().enumerate() {
            push_scope_ring(dst, &temp_scopes[ch][..rendered]);
        }
        self.rendered_frames = self.rendered_frames.saturating_add(rendered as u64);
        rendered
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, ChipBackendError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(ChipBackendError::InvalidSeek);
        }
        let clamped = self
            .duration_seconds()
            .map_or(seconds, |dur| seconds.min(dur.max(0.0)));
        let target_frames = (clamped * f64::from(self.sample_rate)).round() as u64;
        self.start_subsong(self.subsong);
        let step = self.play_rate_hz / f64::from(self.sample_rate.max(1));
        let mut ch_pcm = [0.0f32; 4];
        for _ in 0..target_frames {
            self.play_phase += step;
            while self.play_phase >= 1.0 {
                self.play_phase -= 1.0;
                self.cpu.call_routine(
                    &mut self.bus,
                    self.header.play_addr,
                    self.header.sp,
                    MAX_PLAY_CYCLES,
                );
            }
            let _ = self.bus.apu.step_sample(&mut ch_pcm);
        }
        self.rendered_frames = target_frames;
        Ok(self.position_seconds())
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, ChipBackendError> {
        if index >= self.metadata.subsongs.len() {
            return Err(ChipBackendError::InvalidSubsong(index));
        }
        self.start_subsong(index);
        Ok(0.0)
    }

    fn position_seconds(&self) -> f64 {
        self.rendered_frames as f64 / f64::from(self.sample_rate.max(1))
    }

    fn duration_seconds(&self) -> Option<f64> {
        self.metadata.duration_seconds
    }

    fn set_voice_mute(&mut self, voice: usize, muted: bool) {
        if voice < 4 {
            self.bus.apu.muted[voice] = muted;
        }
    }

    fn telemetry(&self) -> ChipTelemetry {
        let mut voices = [ChipVoiceTelemetry::default(); MAX_CHIP_VOICES];
        const NAMES: [&str; 4] = ["DMG PU1", "DMG PU2", "DMG WAVE", "DMG LFSR"];
        for (ch, slot) in voices.iter_mut().take(4).enumerate() {
            slot.set_name(NAMES[ch]);
            slot.muted = self.bus.apu.muted[ch];
            match ch {
                0 | 1 => {
                    let (lo, hi, env, duty) = if ch == 0 {
                        (0x03, 0x04, 0x02, 0x01)
                    } else {
                        (0x08, 0x09, 0x07, 0x06)
                    };
                    let freq = self.bus.apu.pulse_freq(lo, hi);
                    let vol = (self.bus.apu.regs[env] >> 4) & 0x0F;
                    slot.freq_hz = freq;
                    slot.midi_note = hz_to_midi_note(freq);
                    slot.volume = if slot.muted { 0 } else { vol };
                    slot.gate = !slot.muted && vol > 0 && freq > 0.0;
                    slot.set_waveform(match (self.bus.apu.regs[duty] >> 6) & 3 {
                        0 => "12.5%",
                        1 => "25%",
                        2 => "50%",
                        _ => "75%",
                    });
                    slot.variant = ChipVoiceVariant::Pulse {
                        sweep: ch == 0 && (self.bus.apu.regs[0x00] & 0x70) != 0,
                    };
                }
                2 => {
                    let freq = self.bus.apu.wave_freq();
                    let active = (self.bus.apu.regs[0x0A] & 0x80) != 0;
                    let vol_code = (self.bus.apu.regs[0x0C] >> 5) & 3;
                    let vol = match vol_code {
                        1 => 15,
                        2 => 8,
                        3 => 4,
                        _ => 0,
                    };
                    slot.freq_hz = freq;
                    slot.midi_note = hz_to_midi_note(freq);
                    slot.volume = if slot.muted || !active { 0 } else { vol };
                    slot.gate = !slot.muted && active && vol > 0 && freq > 0.0;
                    slot.set_waveform("Wave");
                    slot.variant = ChipVoiceVariant::Generic;
                }
                _ => {
                    let vol = (self.bus.apu.regs[0x11] >> 4) & 0x0F;
                    let width7 = (self.bus.apu.regs[0x12] & 0x08) != 0;
                    slot.volume = if slot.muted { 0 } else { vol };
                    slot.gate = !slot.muted && vol > 0;
                    slot.set_waveform(if width7 { "7-bit" } else { "15-bit" });
                    slot.variant = ChipVoiceVariant::Noise;
                }
            }
        }
        ChipTelemetry {
            chip_name: self.metadata.chip_name.clone(),
            clock_label: format!(
                "LR35902 DMG {:.2} MHz",
                f64::from(DMG_CLOCK_HZ) / 1_000_000.0
            ),
            filter_summary: format!("GBS | {:.2} Hz play", self.play_rate_hz),
            subsong: self.subsong,
            subsong_count: self.metadata.subsongs.len(),
            voice_count: 4,
            voices,
            fm_details: Vec::new(),
            system: ChipSystemTelemetry::GameBoy {
                wave_active: (self.bus.apu.regs[0x0A] & 0x80) != 0,
            },
        }
    }

    fn copy_voice_scopes(&self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let count = out.len().min(4);
        for (dst, src) in out.iter_mut().take(count).zip(self.voice_scopes.iter()) {
            dst.copy_from_slice(src);
        }
        count
    }
}
