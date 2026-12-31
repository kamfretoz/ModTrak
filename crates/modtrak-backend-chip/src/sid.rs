use std::collections::VecDeque;

use mos6510::{Bus, Cpu, Model as CpuModel};
use mos6581::{Model as SidModel, Sid};

use modtrak_audio_core::chip::{
    ChipBackend, ChipBackendError, ChipMetadata, ChipSystemTelemetry, ChipTelemetry,
    ChipVoiceTelemetry, ChipVoiceVariant, VOICE_FLAG_FILTER, VOICE_FLAG_RING, VOICE_FLAG_SYNC,
    hz_to_midi_note, validate_chip_sample_rate,
};
use modtrak_audio_core::tracker::CHANNEL_SCOPE_SAMPLES;
use modtrak_audio_core::{CHUNK_FRAMES, ChipBackendId};

const HEADER_LEN_V1: usize = 0x76;
const HEADER_LEN_V2: usize = 0x7c;

const PORT_DDR: u8 = 0x2f;
const PORT_DATA: u8 = 0x37;
const PORT_PINS: u8 = 0x10;
const I_FLAG: u8 = 0x04;

const KERNAL_TIMER_A_PAL: u16 = 0x4025;
const KERNAL_TIMER_A_NTSC: u16 = 0x4295;
const PAL_CLOCK_HZ: f64 = 985_248.4;
const NTSC_CLOCK_HZ: f64 = 1_022_727.1;
const PAL_FRAME_CYCLES: u64 = 312 * 63;
const NTSC_FRAME_CYCLES: u64 = 263 * 65;

const KERNAL_IRQ: u16 = 0xea31;
const KERNAL_IRQ_END: u16 = 0xea7e;
const CINV: u16 = 0x0314;
const NMINV: u16 = 0x0318;
const NMI_VECTOR: u16 = 0xfffa;
const RESET_VECTOR: u16 = 0xfffc;
const IRQ_VECTOR: u16 = 0xfffe;
const STUB_SPAN: usize = 0x40;

// LDA $DC0D / PLA / TAY / PLA / TAX / PLA / RTI
const ACK_AND_RETURN: [u8; 9] = [0xad, 0x0d, 0xdc, 0x68, 0xa8, 0x68, 0xaa, 0x68, 0x40];
const NMI_ENTRY: [u8; 4] = [0x78, 0x6c, 0x18, 0x03];
const NMI_ACK: [u8; 6] = [0x48, 0xad, 0x0d, 0xdd, 0x68, 0x40];

#[derive(Clone, Debug)]
struct PsidHeader {
    version: u16,
    load_addr: u16,
    init_addr: u16,
    play_addr: u16,
    songs: usize,
    default_subsong: usize,
    speed_mask: u32,
    pal: bool,
    chip_label: &'static str,
    title: String,
    author: String,
    copyright: String,
    payload: Vec<u8>,
}

/// Decodes a PSID/RSID header string using Windows-1252 (superset of ISO-8859-1).
/// Bytes `0x80..=0x9F` map to standard CP1252 punctuation instead of C1 control chars.
fn decode_latin1(bytes: &[u8]) -> String {
    const CP1252_HIGH: [Option<char>; 32] = [
        Some('€'),
        None,
        Some('‚'),
        Some('ƒ'),
        Some('„'),
        Some('…'),
        Some('†'),
        Some('‡'),
        Some('ˆ'),
        Some('‰'),
        Some('Š'),
        Some('‹'),
        Some('Œ'),
        None,
        Some('Ž'),
        None,
        None,
        Some('‘'),
        Some('’'),
        Some('“'),
        Some('”'),
        Some('•'),
        Some('–'),
        Some('—'),
        Some('˜'),
        Some('™'),
        Some('š'),
        Some('›'),
        Some('œ'),
        None,
        Some('ž'),
        Some('Ÿ'),
    ];
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    let mut out = String::with_capacity(end);
    for &b in &bytes[..end] {
        match b {
            0x20..=0x7E | 0xA0..=0xFF => out.push(char::from(b)),
            0x80..=0x9F => {
                if let Some(ch) = CP1252_HIGH[usize::from(b - 0x80)] {
                    out.push(ch);
                }
            }
            _ => {}
        }
    }
    out.trim().to_owned()
}

fn parse_psid(bytes: &[u8]) -> Result<PsidHeader, ChipBackendError> {
    if bytes.len() < HEADER_LEN_V1 || !matches!(&bytes[0..4], b"PSID" | b"RSID") {
        return Err(ChipBackendError::InvalidFile);
    }
    let u16be = |off: usize| -> u16 { u16::from_be_bytes([bytes[off], bytes[off + 1]]) };
    let u32be = |off: usize| -> u32 {
        u32::from_be_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
    };
    let version = u16be(0x04);
    if version == 0 || version > 4 {
        return Err(ChipBackendError::InvalidFile);
    }
    let min_header = if version >= 2 {
        HEADER_LEN_V2
    } else {
        HEADER_LEN_V1
    };
    if bytes.len() < min_header {
        return Err(ChipBackendError::InvalidFile);
    }
    let data_offset = usize::from(u16be(0x06));
    if data_offset < min_header || data_offset >= bytes.len() {
        return Err(ChipBackendError::InvalidFile);
    }

    let mut load_addr = u16be(0x08);
    let init_addr = u16be(0x0a);
    let play_addr = u16be(0x0c);
    let songs = usize::from(u16be(0x0e)).clamp(1, 256);
    let start_song = usize::from(u16be(0x10)).clamp(1, songs) - 1;
    let speed_mask = u32be(0x12);
    let title = decode_latin1(&bytes[0x16..0x36]);
    let author = decode_latin1(&bytes[0x36..0x56]);
    let copyright = decode_latin1(&bytes[0x56..0x76]);
    let flags = if version >= 2 { u16be(0x76) } else { 0 };

    let mut data = &bytes[data_offset..];
    if load_addr == 0 {
        if data.len() < 3 {
            return Err(ChipBackendError::InvalidFile);
        }
        load_addr = u16::from_le_bytes([data[0], data[1]]);
        data = &data[2..];
    }
    if data.is_empty() || usize::from(load_addr) + data.len() > 0x1_0000 {
        return Err(ChipBackendError::InvalidFile);
    }

    let pal = ((flags >> 2) & 0b11) != 2;
    let is_8580 = ((flags >> 4) & 0b11) == 2;
    let chip_label = if is_8580 {
        "MOS 8580 SID"
    } else {
        "MOS 6581 SID"
    };

    Ok(PsidHeader {
        version,
        load_addr,
        init_addr: if init_addr == 0 { load_addr } else { init_addr },
        play_addr,
        songs,
        default_subsong: start_song,
        speed_mask,
        pal,
        chip_label,
        title,
        author,
        copyright,
        payload: data.to_vec(),
    })
}

#[derive(Clone, Copy)]
struct Stubs {
    init: u16,
    play: u16,
    halt: u16,
    entry: u16,
    ack: u16,
    nmi_entry: u16,
    nmi_ack: u16,
    kernal_chain: bool,
}

fn place_stubs(load: u16, len: usize) -> Option<Stubs> {
    let lo = usize::from(load);
    let hi = lo + len;
    let kernal_chain = hi <= usize::from(KERNAL_IRQ) || lo > 0xea86;
    let mut page = 0x0400u16;
    while usize::from(page) + STUB_SPAN <= 0xd000 {
        let p = usize::from(page);
        if p + STUB_SPAN <= lo || p >= hi {
            return Some(Stubs {
                init: page,
                play: page + 8,
                halt: page + 16,
                entry: page + 24,
                ack: page + 32,
                nmi_entry: page + 48,
                nmi_ack: page + 56,
                kernal_chain,
            });
        }
        page = page.saturating_add(0x0100);
    }
    None
}

#[derive(Clone, Default)]
struct Cia {
    latch: u16,
    counter: u16,
    control: u8,
    flags: u8,
    mask: u8,
}

impl Cia {
    fn line(&self) -> bool {
        self.flags & self.mask != 0
    }

    fn kernal_timer_a(&mut self, pal: bool) {
        self.latch = if pal {
            KERNAL_TIMER_A_PAL
        } else {
            KERNAL_TIMER_A_NTSC
        };
        self.write_control(0x11);
        self.mask |= 0x01;
    }

    fn write_control(&mut self, value: u8) {
        self.control = value & 0xef;
        if value & 0x10 != 0 {
            self.counter = self.latch;
        }
    }

    fn tick(&mut self) -> bool {
        if self.control & 0x01 == 0 {
            return false;
        }
        if self.counter == 0 {
            self.flags |= 0x01;
            self.counter = self.latch;
            true
        } else {
            self.counter -= 1;
            false
        }
    }

    fn read_reg(&mut self, reg: usize) -> u8 {
        match reg {
            4 => (self.counter & 0xff) as u8,
            5 => (self.counter >> 8) as u8,
            0x0d => {
                let value = self.flags | 0x80;
                self.flags = 0;
                value
            }
            0x0e => self.control,
            _ => 0,
        }
    }

    fn write_reg(&mut self, reg: usize, value: u8) {
        match reg {
            4 => self.latch = (self.latch & 0xff00) | u16::from(value),
            5 => self.latch = (self.latch & 0x00ff) | (u16::from(value) << 8),
            0x0d => {
                if value & 0x80 != 0 {
                    self.mask |= value & 0x1f;
                } else {
                    self.mask &= !(value & 0x1f);
                }
            }
            0x0e => self.write_control(value),
            _ => {}
        }
    }
}

#[derive(Clone)]
struct Vic {
    line: u16,
    cycle: u16,
    lines: u16,
    cycles_per_line: u16,
    compare: u16,
    control: u8,
    latch: u8,
    enable: u8,
}

impl Vic {
    fn new(pal: bool) -> Self {
        let (lines, cycles_per_line) = if pal { (312, 63) } else { (263, 65) };
        Self {
            line: 0,
            cycle: 0,
            lines,
            cycles_per_line,
            compare: 0,
            control: 0,
            latch: 0,
            enable: 0,
        }
    }

    fn owns(addr: usize) -> bool {
        matches!(addr & 0x3f, 0x11 | 0x12 | 0x19 | 0x1a)
    }

    fn tick(&mut self) {
        self.cycle += 1;
        if self.cycle >= self.cycles_per_line {
            self.cycle = 0;
            self.line += 1;
            if self.line >= self.lines {
                self.line = 0;
            }
            if self.line == self.compare {
                self.latch |= 0x01;
            }
        }
    }

    fn line(&self) -> bool {
        self.latch & self.enable & 0x0f != 0
    }

    fn read(&self, reg: usize) -> u8 {
        match reg {
            0x11 => (self.control & 0x7f) | (((self.line >> 8) as u8) << 7),
            0x12 => (self.line & 0xff) as u8,
            0x19 => self.latch | 0x70 | if self.line() { 0x80 } else { 0 },
            0x1a => self.enable | 0xf0,
            _ => 0,
        }
    }

    fn write(&mut self, reg: usize, value: u8) {
        match reg {
            0x11 => {
                self.control = value;
                self.compare = (self.compare & 0xff) | (u16::from(value >> 7) << 8);
            }
            0x12 => self.compare = (self.compare & 0x100) | u16::from(value),
            0x19 => self.latch &= !(value & 0x0f),
            0x1a => self.enable = value & 0x0f,
            _ => {}
        }
    }
}

struct SidMachine {
    ram: Box<[u8; 0x1_0000]>,
    sid: Sid,
    cia1: Cia,
    cia2: Cia,
    vic: Vic,
    shadow_regs: [u8; 32],
    voice_muted: [bool; 3],
    filter_enabled: bool,
}

impl SidMachine {
    fn new(model: SidModel, pal: bool, sample_rate: u32) -> Self {
        Self {
            ram: Box::new([0u8; 0x1_0000]),
            sid: Sid::new(model, f64::from(sample_rate)),
            cia1: Cia::default(),
            cia2: Cia::default(),
            vic: Vic::new(pal),
            shadow_regs: [0u8; 32],
            voice_muted: [false; 3],
            filter_enabled: true,
        }
    }

    fn set_filter_enabled(&mut self, enabled: bool) {
        if self.filter_enabled == enabled {
            return;
        }
        self.filter_enabled = enabled;
        let raw = self.shadow_regs[23];
        self.sid.write(23, if enabled { raw } else { raw & 0xF0 });
    }

    fn set_voice_mute(&mut self, voice: usize, muted: bool) {
        if voice >= 3 || self.voice_muted[voice] == muted {
            return;
        }
        self.voice_muted[voice] = muted;
        let ctrl_reg = voice * 7 + 4;
        if muted {
            self.sid.write(ctrl_reg, 0);
        } else {
            self.sid.write(ctrl_reg, self.shadow_regs[ctrl_reg]);
        }
    }
}

impl Bus for SidMachine {
    fn read(&mut self, addr: u16) -> u8 {
        let a = usize::from(addr);
        match a {
            0xd400..=0xd7ff => self.sid.read(a & 0x1f),
            0xd000..=0xd3ff if Vic::owns(a) => self.vic.read(a & 0x3f),
            0xdc00..=0xdc0f => self.cia1.read_reg(a & 0x0f),
            0xdd00..=0xdd0f => self.cia2.read_reg(a & 0x0f),
            _ => self.ram[a],
        }
    }

    fn write(&mut self, addr: u16, value: u8) {
        let a = usize::from(addr);
        match a {
            0xd400..=0xd7ff => {
                let reg = a & 0x1f;
                self.shadow_regs[reg] = value;
                if let Some(voice) = match reg {
                    4 => Some(0),
                    11 => Some(1),
                    18 => Some(2),
                    _ => None,
                } && self.voice_muted[voice]
                {
                    self.sid.write(reg, 0);
                } else if reg == 23 && !self.filter_enabled {
                    self.sid.write(reg, value & 0xF0);
                } else {
                    self.sid.write(reg, value);
                }
            }
            0xd000..=0xd3ff if Vic::owns(a) => self.vic.write(a & 0x3f, value),
            0xdc00..=0xdc0f => self.cia1.write_reg(a & 0x0f, value),
            0xdd00..=0xdd0f => self.cia2.write_reg(a & 0x0f, value),
            _ => self.ram[a] = value,
        }
    }
}

fn write_call_stub(ram: &mut [u8; 0x1_0000], slot: u16, entry: u16, halt: u16) {
    let s = usize::from(slot);
    ram[s] = 0x20;
    ram[s + 1] = (entry & 0xff) as u8;
    ram[s + 2] = (entry >> 8) as u8;
    ram[s + 3] = 0x4c;
    ram[s + 4] = (halt & 0xff) as u8;
    ram[s + 5] = (halt >> 8) as u8;
}

fn write_halt_loop(ram: &mut [u8; 0x1_0000], halt: u16) {
    let s = usize::from(halt);
    ram[s] = 0x4c;
    ram[s + 1] = (halt & 0xff) as u8;
    ram[s + 2] = (halt >> 8) as u8;
}

const KEYFRAME_INTERVAL_SECS: u64 = 15;
const MAX_SID_KEYFRAMES: usize = 24;

#[derive(Clone)]
struct SidKeyframe {
    rendered_frames: u64,
    ram: Box<[u8; 0x1_0000]>,
    cia1: Cia,
    cia2: Cia,
    vic: Vic,
    shadow_regs: [u8; 32],
    cpu: Cpu,
    cia_clock: bool,
    frame_clock: bool,
    frame_cycles: u64,
    frame_due: bool,
    seen_audio: bool,
    silent_frames: u64,
    prev_master_vol: u8,
    voice_phases: [f32; 3],
    voice_env: [f32; 3],
    lfsr: u32,
}

pub struct SidChipBackend {
    header: PsidHeader,
    metadata: ChipMetadata,
    sample_rate: u32,
    subsong: usize,
    duration_override: Option<f64>,
    silence_timeout_secs: Option<f64>,
    seen_audio: bool,
    silent_frames: u64,
    prev_master_vol: u8,
    stubs: Stubs,
    machine: SidMachine,
    cpu: Cpu,
    cia_clock: bool,
    frame_clock: bool,
    frame_cycles: u64,
    frame_period: u64,
    frame_due: bool,
    rendered_frames: u64,
    keyframes: VecDeque<SidKeyframe>,
    next_keyframe_frame: u64,
    audio_scratch: Vec<f32>,
    voice_phases: [f32; 3],
    voice_env: [f32; 3],
    voice_scopes: [[f32; CHANNEL_SCOPE_SAMPLES]; 3],
    lfsr: u32,
}

// SAFETY CHECK: All fields (`PsidHeader`, `ChipMetadata`, `SidMachine`, `Cpu`, `Vec<f32>`, primitives) are `Send`.
pub fn probe_sid_bytes(bytes: &[u8]) -> Result<ChipMetadata, ChipBackendError> {
    let header = parse_psid(bytes)?;
    let mut subsongs = Vec::with_capacity(header.songs);
    for i in 0..header.songs {
        subsongs.push(format!("Subsong {}", i + 1));
    }
    Ok(ChipMetadata {
        title: header.title,
        author: header.author,
        title_jp: None,
        author_jp: None,
        copyright: header.copyright,
        format: format!("SID (PSID v{})", header.version),
        chip_name: header.chip_label.to_string(),
        subsongs,
        subsong_durations: Vec::new(),
        default_subsong: header.default_subsong,
        duration_seconds: None,
        voice_count: 3,
    })
}

impl SidChipBackend {
    pub fn from_bytes(
        bytes: &[u8],
        sample_rate: u32,
        duration_override: Option<f64>,
        silence_timeout_secs: Option<f64>,
    ) -> Result<Self, ChipBackendError> {
        validate_chip_sample_rate(sample_rate)?;
        let header = parse_psid(bytes)?;
        let stubs = place_stubs(header.load_addr, header.payload.len())
            .ok_or(ChipBackendError::InvalidFile)?;

        let mut subsongs = Vec::with_capacity(header.songs);
        for i in 0..header.songs {
            subsongs.push(format!("Subsong {}", i + 1));
        }
        let metadata = ChipMetadata {
            title: header.title.clone(),
            author: header.author.clone(),
            title_jp: None,
            author_jp: None,
            copyright: header.copyright.clone(),
            format: format!("SID (PSID v{})", header.version),
            chip_name: header.chip_label.to_string(),
            subsongs,
            subsong_durations: Vec::new(),
            default_subsong: header.default_subsong,
            duration_seconds: duration_override,
            voice_count: 3,
        };

        let model = if header.pal {
            SidModel::Pal
        } else {
            SidModel::Ntsc
        };
        let mut backend = Self {
            subsong: header.default_subsong,
            sample_rate,
            duration_override,
            silence_timeout_secs: silence_timeout_secs.filter(|s| s.is_finite() && *s > 0.0),
            seen_audio: false,
            silent_frames: 0,
            prev_master_vol: 0,
            stubs,
            frame_period: if header.pal {
                PAL_FRAME_CYCLES
            } else {
                NTSC_FRAME_CYCLES
            },
            machine: SidMachine::new(model, header.pal, sample_rate),
            cpu: Cpu::new(CpuModel::Mos6510),
            cia_clock: false,
            frame_clock: false,
            frame_cycles: 0,
            frame_due: false,
            rendered_frames: 0,
            keyframes: VecDeque::with_capacity(MAX_SID_KEYFRAMES),
            next_keyframe_frame: KEYFRAME_INTERVAL_SECS * u64::from(sample_rate),
            audio_scratch: Vec::with_capacity(CHUNK_FRAMES * 2),
            voice_phases: [0.0; 3],
            voice_env: [0.0; 3],
            voice_scopes: [[0.0; CHANNEL_SCOPE_SAMPLES]; 3],
            lfsr: 0x7fffff,
            header,
            metadata,
        };
        backend.reset_subsong(backend.subsong)?;
        Ok(backend)
    }

    fn reset_subsong(&mut self, subsong: usize) -> Result<(), ChipBackendError> {
        if subsong >= self.header.songs {
            return Err(ChipBackendError::InvalidSubsong(subsong));
        }
        let muted = self.machine.voice_muted;
        let model = if self.header.pal {
            SidModel::Pal
        } else {
            SidModel::Ntsc
        };
        self.machine = SidMachine::new(model, self.header.pal, self.sample_rate);
        self.machine.voice_muted = muted;

        let load = usize::from(self.header.load_addr);
        let payload = &self.header.payload;
        self.machine.ram[load..load + payload.len()].copy_from_slice(payload);

        let stubs = self.stubs;
        write_call_stub(
            &mut self.machine.ram,
            stubs.init,
            self.header.init_addr,
            stubs.halt,
        );
        if self.header.play_addr != 0 {
            write_call_stub(
                &mut self.machine.ram,
                stubs.play,
                self.header.play_addr,
                stubs.halt,
            );
        }
        write_halt_loop(&mut self.machine.ram, stubs.halt);

        self.machine.cia1.kernal_timer_a(self.header.pal);
        let entry_s = usize::from(stubs.entry);
        self.machine.ram[entry_s..entry_s + 8]
            .copy_from_slice(&[0x48, 0x8a, 0x48, 0x98, 0x48, 0x6c, 0x14, 0x03]);
        let ack_s = usize::from(stubs.ack);
        self.machine.ram[ack_s..ack_s + ACK_AND_RETURN.len()].copy_from_slice(&ACK_AND_RETURN);
        if stubs.kernal_chain {
            let ks = usize::from(KERNAL_IRQ);
            self.machine.ram[ks..ks + 3].copy_from_slice(&[
                0x4c,
                (KERNAL_IRQ_END & 0xff) as u8,
                (KERNAL_IRQ_END >> 8) as u8,
            ]);
            let ke = usize::from(KERNAL_IRQ_END);
            self.machine.ram[ke..ke + ACK_AND_RETURN.len()].copy_from_slice(&ACK_AND_RETURN);
        }
        self.machine.ram[usize::from(CINV)] = (stubs.ack & 0xff) as u8;
        self.machine.ram[usize::from(CINV + 1)] = (stubs.ack >> 8) as u8;
        self.machine.ram[usize::from(IRQ_VECTOR)] = (stubs.entry & 0xff) as u8;
        self.machine.ram[usize::from(IRQ_VECTOR + 1)] = (stubs.entry >> 8) as u8;

        let ne = usize::from(stubs.nmi_entry);
        self.machine.ram[ne..ne + NMI_ENTRY.len()].copy_from_slice(&NMI_ENTRY);
        let na = usize::from(stubs.nmi_ack);
        self.machine.ram[na..na + NMI_ACK.len()].copy_from_slice(&NMI_ACK);
        self.machine.ram[usize::from(NMINV)] = (stubs.nmi_ack & 0xff) as u8;
        self.machine.ram[usize::from(NMINV + 1)] = (stubs.nmi_ack >> 8) as u8;
        self.machine.ram[usize::from(NMI_VECTOR)] = (stubs.nmi_entry & 0xff) as u8;
        self.machine.ram[usize::from(NMI_VECTOR + 1)] = (stubs.nmi_entry >> 8) as u8;
        self.machine.ram[usize::from(RESET_VECTOR)] = (stubs.halt & 0xff) as u8;
        self.machine.ram[usize::from(RESET_VECTOR + 1)] = (stubs.halt >> 8) as u8;

        let bit = subsong.min(31);
        self.cia_clock = ((self.header.speed_mask >> bit) & 1) != 0;
        self.frame_clock = false;
        self.frame_cycles = 0;
        self.frame_due = false;
        self.rendered_frames = 0;
        self.keyframes.clear();
        self.next_keyframe_frame = KEYFRAME_INTERVAL_SECS * u64::from(self.sample_rate);
        self.seen_audio = false;
        self.silent_frames = 0;
        self.prev_master_vol = 0;
        self.subsong = subsong;
        self.voice_phases = [0.0; 3];
        self.voice_env = [0.0; 3];
        self.voice_scopes = [[0.0; CHANNEL_SCOPE_SAMPLES]; 3];

        self.cpu = Cpu::new(CpuModel::Mos6510);
        self.cpu.set_port_registers(PORT_DDR, PORT_DATA);
        self.cpu.set_port_input(PORT_PINS);
        self.cpu.s = 0xfd;
        self.cpu.a = subsong as u8;
        self.cpu.p |= I_FLAG;
        self.cpu.jump(stubs.init);

        let mut budget = 10_000_000u64;
        self.audio_scratch.clear();
        while budget > 0 {
            if self.cpu.at_instruction_boundary() && self.cpu.pc == stubs.halt && self.cpu.s == 0xfd
            {
                break;
            }
            if self.cpu.jammed() {
                break;
            }
            self.step_cycle(false);
            budget -= 1;
        }
        self.frame_clock = self.header.play_addr != 0;
        self.audio_scratch.clear();
        Ok(())
    }

    fn keyframe_interval_frames(&self) -> u64 {
        KEYFRAME_INTERVAL_SECS * u64::from(self.sample_rate)
    }

    fn capture_keyframe(&mut self) {
        if self.keyframes.len() >= MAX_SID_KEYFRAMES {
            self.keyframes.pop_front();
        }
        self.keyframes.push_back(SidKeyframe {
            rendered_frames: self.rendered_frames,
            ram: self.machine.ram.clone(),
            cia1: self.machine.cia1.clone(),
            cia2: self.machine.cia2.clone(),
            vic: self.machine.vic.clone(),
            shadow_regs: self.machine.shadow_regs,
            cpu: self.cpu.clone(),
            cia_clock: self.cia_clock,
            frame_clock: self.frame_clock,
            frame_cycles: self.frame_cycles,
            frame_due: self.frame_due,
            seen_audio: self.seen_audio,
            silent_frames: self.silent_frames,
            prev_master_vol: self.prev_master_vol,
            voice_phases: self.voice_phases,
            voice_env: self.voice_env,
            lfsr: self.lfsr,
        });
        self.next_keyframe_frame = self
            .rendered_frames
            .saturating_add(self.keyframe_interval_frames());
    }

    fn restore_keyframe(&mut self, kf: &SidKeyframe) {
        let model = if self.header.pal {
            SidModel::Pal
        } else {
            SidModel::Ntsc
        };
        let mut sid = Sid::new(model, f64::from(self.sample_rate));
        for (reg, &val) in kf.shadow_regs.iter().enumerate() {
            let muted_ctrl = match reg {
                4 => self.machine.voice_muted[0],
                11 => self.machine.voice_muted[1],
                18 => self.machine.voice_muted[2],
                _ => false,
            };
            sid.write(reg, if muted_ctrl { 0 } else { val });
        }
        self.audio_scratch.clear();
        sid.render_cycles(64, &mut self.audio_scratch);
        self.audio_scratch.clear();

        self.machine.ram = kf.ram.clone();
        self.machine.sid = sid;
        self.machine.cia1 = kf.cia1.clone();
        self.machine.cia2 = kf.cia2.clone();
        self.machine.vic = kf.vic.clone();
        self.machine.shadow_regs = kf.shadow_regs;
        self.cpu = kf.cpu.clone();
        self.cia_clock = kf.cia_clock;
        self.frame_clock = kf.frame_clock;
        self.frame_cycles = kf.frame_cycles;
        self.frame_due = kf.frame_due;
        self.rendered_frames = kf.rendered_frames;
        self.seen_audio = kf.seen_audio;
        self.silent_frames = kf.silent_frames;
        self.prev_master_vol = kf.prev_master_vol;
        self.voice_phases = kf.voice_phases;
        self.voice_env = kf.voice_env;
        self.lfsr = kf.lfsr;
        self.voice_scopes = [[0.0; CHANNEL_SCOPE_SAMPLES]; 3];
        self.next_keyframe_frame = kf
            .rendered_frames
            .saturating_add(self.keyframe_interval_frames());
    }

    fn step_cycle(&mut self, render_audio: bool) {
        self.machine.vic.tick();
        self.machine.cia2.tick();
        let cia_underflow = self.machine.cia1.tick();
        self.cpu.set_nmi(self.machine.cia2.line());

        if self.frame_clock {
            let tick = if self.cia_clock {
                cia_underflow
            } else {
                self.frame_cycles += 1;
                if self.frame_cycles >= self.frame_period {
                    self.frame_cycles -= self.frame_period;
                    true
                } else {
                    false
                }
            };
            self.frame_due |= tick;
            if self.frame_due
                && self.cpu.at_instruction_boundary()
                && self.cpu.pc == self.stubs.halt
            {
                self.frame_due = false;
                if self.cia_clock {
                    self.machine.cia1.flags &= !0x01;
                }
                self.cpu.jump(self.stubs.play);
            }
            self.cpu.set_irq(false);
        } else {
            let irq = self.machine.cia1.line() || self.machine.vic.line();
            self.cpu.set_irq(irq);
        }

        self.cpu.tick(&mut self.machine);
        if render_audio {
            self.machine.sid.render_cycles(1, &mut self.audio_scratch);
        }
    }

    fn clock_hz(&self) -> f64 {
        if self.header.pal {
            PAL_CLOCK_HZ
        } else {
            NTSC_CLOCK_HZ
        }
    }

    fn next_noise(&mut self) -> f32 {
        let bit0 = self.lfsr & 1;
        let bit5 = (self.lfsr >> 5) & 1;
        let xor = bit0 ^ bit5;
        self.lfsr = (self.lfsr >> 1) | (xor << 22);
        ((self.lfsr & 0xffff) as f32 / 32767.5) - 1.0
    }

    fn update_voice_scopes(&mut self, frames: usize) {
        let clock = self.clock_hz() as f32;
        let sr = self.sample_rate.max(1) as f32;
        let master = f32::from(self.machine.shadow_regs[24] & 0x0f) / 15.0;

        for voice in 0..3 {
            let base = voice * 7;
            let freq_reg = u16::from_le_bytes([
                self.machine.shadow_regs[base],
                self.machine.shadow_regs[base + 1],
            ]);
            let pw = f32::from(
                u16::from_le_bytes([
                    self.machine.shadow_regs[base + 2],
                    self.machine.shadow_regs[base + 3] & 0x0f,
                ])
                .max(1),
            ) / 4096.0;
            let ctrl = self.machine.shadow_regs[base + 4];
            let sustain = f32::from((self.machine.shadow_regs[base + 6] >> 4) & 0x0f) / 15.0;
            let gate = (ctrl & 0x01) != 0 && (ctrl & 0xf0) != 0;
            let target = if self.machine.voice_muted[voice] {
                0.0
            } else if gate {
                (0.25 + 0.75 * sustain) * master
            } else {
                0.0
            };
            self.voice_env[voice] = if target > self.voice_env[voice] {
                self.voice_env[voice] + (target - self.voice_env[voice]) * 0.45
            } else {
                self.voice_env[voice] * 0.82
            };

            let freq_hz = (f32::from(freq_reg) * clock) / 16_777_216.0;
            let phase_step = (freq_hz / sr).clamp(0.0, 0.49);
            let amp = self.voice_env[voice];

            let mut latest = [0.0f32; CHANNEL_SCOPE_SAMPLES];
            let push_count = frames.min(CHANNEL_SCOPE_SAMPLES);
            for sample_slot in latest.iter_mut().take(push_count) {
                let p = self.voice_phases[voice];
                self.voice_phases[voice] = (p + phase_step).fract();
                let raw = if ctrl & 0x80 != 0 {
                    self.next_noise()
                } else if ctrl & 0x40 != 0 {
                    if p < pw { 0.9 } else { -0.9 }
                } else if ctrl & 0x20 != 0 {
                    2.0 * p - 1.0
                } else if ctrl & 0x10 != 0 {
                    1.0 - 4.0 * (p - 0.5).abs()
                } else {
                    0.0
                };
                *sample_slot = (raw * amp).clamp(-1.0, 1.0);
            }
            if push_count < CHANNEL_SCOPE_SAMPLES {
                let keep = CHANNEL_SCOPE_SAMPLES - push_count;
                self.voice_scopes[voice].copy_within(push_count.., 0);
                self.voice_scopes[voice][keep..].copy_from_slice(&latest[..push_count]);
            } else {
                self.voice_scopes[voice].copy_from_slice(&latest);
            }
        }
    }
}

impl ChipBackend for SidChipBackend {
    fn backend_id(&self) -> ChipBackendId {
        ChipBackendId::SidPlay
    }

    fn metadata(&self) -> &ChipMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        if self.duration_override.is_none()
            && let Some(timeout_secs) = self.silence_timeout_secs
        {
            let silence_limit = (timeout_secs * f64::from(self.sample_rate)).round() as u64;
            if self.seen_audio && self.silent_frames >= silence_limit {
                left.fill(0.0);
                right.fill(0.0);
                return 0;
            }
        }
        let want = if let Some(dur) = self.duration_seconds() {
            let limit = (dur.max(0.0) * f64::from(self.sample_rate)).round() as u64;
            let remaining = limit.saturating_sub(self.rendered_frames);
            if remaining == 0 {
                left.fill(0.0);
                right.fill(0.0);
                return 0;
            }
            CHUNK_FRAMES.min(usize::try_from(remaining).unwrap_or(CHUNK_FRAMES))
        } else {
            CHUNK_FRAMES
        };

        self.audio_scratch.clear();
        let mut safety_cycles = 0usize;
        let max_cycles = want * 64;
        while self.audio_scratch.len() < want && safety_cycles < max_cycles {
            self.step_cycle(true);
            safety_cycles += 1;
        }
        let count = self.audio_scratch.len().min(want);
        for i in 0..count {
            let s = self.audio_scratch[i].clamp(-1.0, 1.0);
            left[i] = s;
            right[i] = s;
        }
        if count < CHUNK_FRAMES {
            left[count..].fill(0.0);
            right[count..].fill(0.0);
        }
        if self.audio_scratch.len() > count {
            self.audio_scratch.drain(..count);
        } else {
            self.audio_scratch.clear();
        }
        self.rendered_frames = self.rendered_frames.saturating_add(count as u64);
        if self.rendered_frames >= self.next_keyframe_frame {
            self.capture_keyframe();
        }
        self.update_voice_scopes(count);
        if count > 0 && self.duration_override.is_none() && self.silence_timeout_secs.is_some() {
            let regs = self.machine.shadow_regs;
            let audible = sid_frame_audible(&regs, self.prev_master_vol);
            self.prev_master_vol = regs[24] & 0x0f;
            if audible {
                self.seen_audio = true;
                self.silent_frames = 0;
            } else if self.seen_audio {
                self.silent_frames = self.silent_frames.saturating_add(count as u64);
            }
        }
        count
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, ChipBackendError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(ChipBackendError::InvalidSeek);
        }
        let clamped = self
            .duration_seconds()
            .map_or(seconds, |dur| seconds.min(dur.max(0.0)));
        let target_frames = (clamped * f64::from(self.sample_rate)).round() as u64;
        if target_frames < self.rendered_frames {
            if let Some(kf) = self
                .keyframes
                .iter()
                .rfind(|kf| kf.rendered_frames <= target_frames)
                .cloned()
            {
                self.restore_keyframe(&kf);
                self.keyframes
                    .retain(|entry| entry.rendered_frames <= kf.rendered_frames);
            } else {
                self.reset_subsong(self.subsong)?;
            }
        }
        let remaining_frames = target_frames.saturating_sub(self.rendered_frames);
        let cycles_per_sample = (self.clock_hz() / f64::from(self.sample_rate)).max(1.0);
        let mut cycles_left = (remaining_frames as f64 * cycles_per_sample).round() as u64;
        while cycles_left > 0 {
            if !self.cia_clock
                && !self.frame_due
                && self.cpu.at_instruction_boundary()
                && self.cpu.pc == self.stubs.halt
            {
                let to_frame = self.frame_period.saturating_sub(self.frame_cycles).max(1);
                let skip = to_frame.min(cycles_left);
                self.frame_cycles += skip;
                if self.frame_cycles >= self.frame_period {
                    self.frame_cycles -= self.frame_period;
                    self.frame_due = true;
                }
                cycles_left -= skip;
            } else {
                self.step_cycle(false);
                cycles_left -= 1;
            }
        }
        self.machine.sid.render_cycles(64, &mut self.audio_scratch);
        self.audio_scratch.clear();
        self.rendered_frames = target_frames;
        if self.rendered_frames >= self.next_keyframe_frame {
            self.capture_keyframe();
        }
        self.silent_frames = 0;
        self.prev_master_vol = self.machine.shadow_regs[24] & 0x0f;
        Ok(self.position_seconds())
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, ChipBackendError> {
        self.reset_subsong(index)?;
        if let Some(&dur) = self.metadata.subsong_durations.get(index)
            && self.duration_override.is_none()
        {
            self.metadata.duration_seconds = dur;
        }
        Ok(0.0)
    }

    fn position_seconds(&self) -> f64 {
        self.rendered_frames as f64 / f64::from(self.sample_rate)
    }

    fn duration_seconds(&self) -> Option<f64> {
        self.duration_override.or(self.metadata.duration_seconds)
    }

    fn set_voice_mute(&mut self, voice: usize, muted: bool) {
        self.machine.set_voice_mute(voice, muted);
    }

    fn telemetry(&self) -> ChipTelemetry {
        let mut voices = [ChipVoiceTelemetry::default(); modtrak_audio_core::chip::MAX_CHIP_VOICES];
        let clock = self.clock_hz();
        let master_vol = self.machine.shadow_regs[24] & 0x0f;
        let res_filt = self.machine.shadow_regs[23];
        for (idx, slot) in voices.iter_mut().take(3).enumerate() {
            let base = idx * 7;
            slot.set_name(&format!("SID Voice {}", idx + 1));
            let freq_reg = u16::from_le_bytes([
                self.machine.shadow_regs[base],
                self.machine.shadow_regs[base + 1],
            ]);
            let pw = u16::from_le_bytes([
                self.machine.shadow_regs[base + 2],
                self.machine.shadow_regs[base + 3],
            ]) & 0x0fff;
            let adsr = (u16::from(self.machine.shadow_regs[base + 5]) << 8)
                | u16::from(self.machine.shadow_regs[base + 6]);
            let freq_hz = ((f64::from(freq_reg) * clock) / 16_777_216.0) as f32;
            let ctrl = self.machine.shadow_regs[base + 4];
            let gate = (ctrl & 0x01) != 0;
            let sustain = (self.machine.shadow_regs[base + 6] >> 4) & 0x0f;
            let wave = match ctrl & 0xf0 {
                w if w & 0x80 != 0 => "Noise",
                w if w & 0x40 != 0 => "Pulse",
                w if w & 0x20 != 0 => "Sawtooth",
                w if w & 0x10 != 0 => "Triangle",
                _ => "---",
            };
            slot.set_waveform(wave);
            slot.freq_hz = freq_hz;
            slot.midi_note = if freq_hz > 10.0 && (ctrl & 0xf0) != 0 {
                hz_to_midi_note(freq_hz)
            } else {
                0
            };
            slot.gate = gate;
            slot.muted = self.machine.voice_muted[idx];
            let mut flags = 0u8;
            if (ctrl & 0x02) != 0 {
                flags |= VOICE_FLAG_SYNC;
            }
            if (ctrl & 0x04) != 0 {
                flags |= VOICE_FLAG_RING;
            }
            if (res_filt & (1 << idx)) != 0 {
                flags |= VOICE_FLAG_FILTER;
            }
            slot.variant = ChipVoiceVariant::Sid {
                pulse_width: pw,
                adsr,
                flags,
            };
            slot.volume = if slot.muted {
                0
            } else if gate {
                ((u16::from(sustain.max(6)) * u16::from(master_vol)) / 15) as u8
            } else if master_vol > 0 && (ctrl & 0xf0) != 0 {
                let peak = self.voice_scopes[idx]
                    .iter()
                    .fold(0.0_f32, |m, &s| m.max(s.abs()));
                (peak * 24.0).round().clamp(0.0, 15.0) as u8
            } else {
                0
            };
        }

        let filter_bits = self.machine.shadow_regs[24] >> 4;
        let filter_mode = match filter_bits & 0x07 {
            0x01 => "LP",
            0x02 => "BP",
            0x04 => "HP",
            0x03 => "LP+BP",
            0x05 => "Notch",
            _ => "Bypass",
        };
        let cutoff = (u16::from(self.machine.shadow_regs[22]) << 3)
            | u16::from(self.machine.shadow_regs[21] & 0x07);

        ChipTelemetry {
            chip_name: self.header.chip_label.to_string(),
            clock_label: if self.header.pal {
                "PAL 985 kHz".to_string()
            } else {
                "NTSC 1.02 MHz".to_string()
            },
            filter_summary: format!("Filter {filter_mode} @{cutoff} Vol {master_vol}"),
            subsong: self.subsong,
            subsong_count: self.header.songs,
            voice_count: 3,
            voices,
            fm_details: Vec::new(),
            system: ChipSystemTelemetry::Sid {
                filter_cutoff: cutoff,
                filter_resonance: (res_filt >> 4) & 0x0f,
                filter_mode_bits: filter_bits & 0x07,
            },
        }
    }

    fn copy_voice_scopes(&self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let count = out.len().min(3);
        for (dst, src) in out.iter_mut().take(count).zip(&self.voice_scopes) {
            dst.copy_from_slice(src);
        }
        count
    }

    fn apply_chip_dsp(&mut self, config: &modtrak_audio_core::ChipDspConfig) {
        self.machine.set_filter_enabled(config.sid_filter);
        let target_pal = match config.sid_clock {
            modtrak_audio_core::ChipClockOverride::Auto => self.header.pal,
            modtrak_audio_core::ChipClockOverride::Pal => true,
            modtrak_audio_core::ChipClockOverride::Ntsc => false,
        };
        if target_pal != self.header.pal {
            self.header.pal = target_pal;
            let _ = self.reset_subsong(self.subsong);
            self.machine.set_filter_enabled(config.sid_filter);
        }
    }
}

fn sid_frame_audible(regs: &[u8; 32], prev_master_vol: u8) -> bool {
    let master_vol = regs[24] & 0x0f;
    if master_vol != prev_master_vol {
        return true;
    }
    if master_vol == 0 {
        return false;
    }
    (0..3).any(|voice| {
        let base = voice * 7;
        let freq = u16::from_le_bytes([regs[base], regs[base + 1]]);
        let ctrl = regs[base + 4];
        let gate = (ctrl & 0x01) != 0;
        let wave = (ctrl & 0xf0) != 0;
        let test_bit = (ctrl & 0x08) != 0;
        freq > 0 && gate && wave && !test_bit
    })
}

impl SidChipBackend {
    pub fn apply_hvsc_songlengths(&mut self, durations: &[Option<f64>]) {
        if durations.is_empty() {
            return;
        }
        let subsong_count = self.metadata.subsongs.len().max(1);
        let mut normalized = durations
            .iter()
            .copied()
            .take(subsong_count)
            .collect::<Vec<_>>();
        while normalized.len() < subsong_count {
            normalized.push(None);
        }
        self.metadata.subsong_durations = normalized;
        if self.duration_override.is_none()
            && let Some(dur) = self
                .metadata
                .subsong_durations
                .get(self.subsong)
                .copied()
                .flatten()
        {
            self.metadata.duration_seconds = Some(dur);
        }
    }
}
