//! Full Atari 8-bit POKEY (`.sap`) emulator powered by in-tree `mos6510` 6502 CPU
//! and a dual-POKEY (mono/stereo) polynomial + 16-bit divider synthesizer.

use mos6510::{Bus, Cpu, Model as CpuModel};

use modtrak_audio_core::chip::{
    ChipBackend, ChipBackendError, ChipMetadata, ChipSystemTelemetry, ChipTelemetry,
    ChipVoiceTelemetry, ChipVoiceVariant, MAX_CHIP_VOICES, hz_to_midi_note,
    validate_chip_sample_rate,
};
use modtrak_audio_core::tracker::CHANNEL_SCOPE_SAMPLES;
use modtrak_audio_core::{CHUNK_FRAMES, ChipBackendId};

use crate::push_scope_ring;

const PAL_POKEY_CLOCK: f64 = 1_773_447.0;
const NTSC_POKEY_CLOCK: f64 = 1_789_772.5;
const STUB_INIT: u16 = 0x0180;
const STUB_PLAY: u16 = 0x0188;
const STUB_HALT: u16 = 0x0190;

pub fn is_sap_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(b"SAP\r\n") || bytes.starts_with(b"SAP\n")
}

#[derive(Debug, Clone)]
struct SapHeader {
    name: String,
    author: String,
    date: String,
    songs: usize,
    defsong: usize,
    sap_type: char,
    init_addr: u16,
    player_addr: u16,
    music_addr: u16,
    fastplay: u16,
    ntsc: bool,
    stereo: bool,
    binary_offset: usize,
}

fn parse_hex_u16(s: &str) -> Option<u16> {
    let trimmed = s.trim().trim_start_matches('$').trim_start_matches("0x");
    u16::from_str_radix(trimmed, 16).ok()
}

fn parse_sap_header(bytes: &[u8]) -> Result<SapHeader, ChipBackendError> {
    if !is_sap_bytes(bytes) {
        return Err(ChipBackendError::InvalidFile);
    }
    let header_end = bytes
        .windows(2)
        .position(|w| w == [0xFF, 0xFF])
        .unwrap_or(bytes.len().min(4096));
    let text = String::from_utf8_lossy(&bytes[..header_end]);
    let mut hdr = SapHeader {
        name: String::new(),
        author: String::new(),
        date: String::new(),
        songs: 1,
        defsong: 0,
        sap_type: 'B',
        init_addr: 0,
        player_addr: 0,
        music_addr: 0,
        fastplay: 312,
        ntsc: false,
        stereo: false,
        binary_offset: header_end,
    };
    let mut fastplay_explicit = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("NAME ") {
            hdr.name = rest.trim_matches('"').to_owned();
        } else if let Some(rest) = trimmed.strip_prefix("AUTHOR ") {
            hdr.author = rest.trim_matches('"').to_owned();
        } else if let Some(rest) = trimmed.strip_prefix("DATE ") {
            hdr.date = rest.trim_matches('"').to_owned();
        } else if let Some(rest) = trimmed.strip_prefix("SONGS ") {
            if let Ok(n) = rest.trim().parse::<usize>() {
                hdr.songs = n.clamp(1, 256);
            }
        } else if let Some(rest) = trimmed.strip_prefix("DEFSONG ") {
            if let Ok(n) = rest.trim().parse::<usize>() {
                hdr.defsong = n;
            }
        } else if let Some(rest) = trimmed.strip_prefix("TYPE ") {
            if let Some(ch) = rest.trim().chars().next() {
                hdr.sap_type = ch.to_ascii_uppercase();
            }
        } else if let Some(rest) = trimmed.strip_prefix("INIT ") {
            if let Some(a) = parse_hex_u16(rest) {
                hdr.init_addr = a;
            }
        } else if let Some(rest) = trimmed.strip_prefix("PLAYER ") {
            if let Some(a) = parse_hex_u16(rest) {
                hdr.player_addr = a;
            }
        } else if let Some(rest) = trimmed.strip_prefix("MUSIC ") {
            if let Some(a) = parse_hex_u16(rest) {
                hdr.music_addr = a;
            }
        } else if let Some(rest) = trimmed.strip_prefix("FASTPLAY ") {
            if let Ok(n) = rest.trim().parse::<u16>() {
                hdr.fastplay = n.clamp(1, 312);
                fastplay_explicit = true;
            }
        } else if trimmed == "NTSC" {
            hdr.ntsc = true;
        } else if trimmed == "STEREO" {
            hdr.stereo = true;
        }
    }
    if hdr.ntsc && !fastplay_explicit {
        hdr.fastplay = 262;
    }
    if hdr.defsong >= hdr.songs {
        hdr.defsong = 0;
    }
    Ok(hdr)
}

#[derive(Clone, Default)]
struct PokeyState {
    audf: [u8; 4],
    audc: [u8; 4],
    audctl: u8,
    phases: [f64; 4],
    poly17: u32,
    poly5: u8,
    poly4: u8,
}

impl PokeyState {
    fn new() -> Self {
        Self {
            poly17: 0x1FFFF,
            poly5: 0x1F,
            poly4: 0x0F,
            ..Self::default()
        }
    }

    fn write_reg(&mut self, reg: usize, val: u8) {
        match reg & 0x0F {
            0 => self.audf[0] = val,
            1 => self.audc[0] = val,
            2 => self.audf[1] = val,
            3 => self.audc[1] = val,
            4 => self.audf[2] = val,
            5 => self.audc[2] = val,
            6 => self.audf[3] = val,
            7 => self.audc[3] = val,
            8 => self.audctl = val,
            _ => {}
        }
    }

    fn channel_freq(&self, ch: usize, master_clock: f64) -> f64 {
        let base_div = if (self.audctl & 0x01) != 0 {
            114.0 // 15 kHz mode
        } else {
            28.0 // 64 kHz mode
        };
        let join12 = (self.audctl & 0x10) != 0;
        let join34 = (self.audctl & 0x08) != 0;
        let fast1 = (self.audctl & 0x40) != 0;
        let fast3 = (self.audctl & 0x20) != 0;

        match ch {
            0 => {
                let div = f64::from(self.audf[0]) + 1.0;
                let clk = if fast1 { master_clock } else { master_clock / base_div };
                clk / (2.0 * div)
            }
            1 => {
                if join12 {
                    let div16 = (u16::from(self.audf[0]) | (u16::from(self.audf[1]) << 8)) as f64 + 1.0;
                    let clk = if fast1 { master_clock } else { master_clock / base_div };
                    clk / (2.0 * div16)
                } else {
                    (master_clock / base_div) / (2.0 * (f64::from(self.audf[1]) + 1.0))
                }
            }
            2 => {
                let div = f64::from(self.audf[2]) + 1.0;
                let clk = if fast3 { master_clock } else { master_clock / base_div };
                clk / (2.0 * div)
            }
            _ => {
                if join34 {
                    let div16 = (u16::from(self.audf[2]) | (u16::from(self.audf[3]) << 8)) as f64 + 1.0;
                    let clk = if fast3 { master_clock } else { master_clock / base_div };
                    clk / (2.0 * div16)
                } else {
                    (master_clock / base_div) / (2.0 * (f64::from(self.audf[3]) + 1.0))
                }
            }
        }
    }

    fn step_sample(
        &mut self,
        sample_rate: f64,
        master_clock: f64,
        muted: &[bool; 4],
        ch_out: &mut [f32; 4],
    ) -> f32 {
        // Advance polynomial counters
        let b17 = ((self.poly17 >> 16) ^ (self.poly17 >> 11)) & 1;
        self.poly17 = ((self.poly17 << 1) | b17) & 0x1FFFF;
        let b5 = ((self.poly5 >> 4) ^ (self.poly5 >> 2)) & 1;
        self.poly5 = ((self.poly5 << 1) | b5) & 0x1F;
        let b4 = ((self.poly4 >> 3) ^ (self.poly4 >> 2)) & 1;
        self.poly4 = ((self.poly4 << 1) | b4) & 0x0F;

        let mut mix = 0.0_f32;
        for ch in 0..4 {
            if muted[ch] {
                ch_out[ch] = 0.0;
                continue;
            }
            let audc = self.audc[ch];
            let vol = f32::from(audc & 0x0F) / 15.0;
            if vol <= 0.0 {
                ch_out[ch] = 0.0;
                continue;
            }
            // Volume-only DAC mode (bit 4 set)
            if (audc & 0x10) != 0 {
                let s = (vol - 0.5) * 0.45;
                ch_out[ch] = s;
                mix += s;
                continue;
            }
            let freq = self.channel_freq(ch, master_clock);
            let step = (freq / sample_rate).clamp(0.0, 0.49);
            let p = self.phases[ch];
            self.phases[ch] = (p + step).fract();

            let dist = (audc >> 5) & 0x07;
            let wave = match dist {
                5 | 7 => {
                    // Pure square tone
                    if p < 0.5 { 1.0_f32 } else { -1.0_f32 }
                }
                4 => {
                    // 17-bit white noise gated by frequency
                    if (self.poly17 & 1) != 0 { 0.85 } else { -0.85 }
                }
                6 => {
                    // 4-bit poly metallic bass (classic Atari POKEY bass!)
                    let sq = if p < 0.5 { 1.0_f32 } else { -1.0_f32 };
                    if (self.poly4 & 1) != 0 { sq } else { -sq * 0.5 }
                }
                _ => {
                    // 5-bit + 17-bit gritty poly distortion
                    let sq = if p < 0.5 { 1.0_f32 } else { -1.0_f32 };
                    if (self.poly5 & 1) != 0 { sq } else { -sq * 0.35 }
                }
            };
            let s = wave * vol * 0.25;
            ch_out[ch] = s;
            mix += s;
        }
        mix.clamp(-1.0, 1.0)
    }
}

struct SapBus {
    ram: Box<[u8; 0x1_0000]>,
    pokey_l: PokeyState,
    pokey_r: PokeyState,
    stereo: bool,
    vcount: u8,
    rng: u32,
}

impl SapBus {
    fn new(stereo: bool) -> Self {
        Self {
            ram: Box::new([0u8; 0x1_0000]),
            pokey_l: PokeyState::new(),
            pokey_r: PokeyState::new(),
            stereo,
            vcount: 0,
            rng: 0xACE1,
        }
    }

    fn load_atari_segments(&mut self, data: &[u8]) {
        let mut pos = 0usize;
        while pos + 4 <= data.len() {
            if data[pos] == 0xFF && data[pos + 1] == 0xFF {
                pos += 2;
                if pos + 4 > data.len() {
                    break;
                }
            }
            let start = u16::from_le_bytes([data[pos], data[pos + 1]]) as usize;
            let end = u16::from_le_bytes([data[pos + 2], data[pos + 3]]) as usize;
            pos += 4;
            if end < start {
                break;
            }
            let len = end - start + 1;
            let avail = len.min(data.len().saturating_sub(pos));
            for i in 0..avail {
                self.ram[(start + i) & 0xFFFF] = data[pos + i];
            }
            pos += avail;
        }
    }

    fn install_call_stubs(&mut self, init_addr: u16, play_addr: u16) {
        let write_stub = |ram: &mut [u8; 0x1_0000], slot: u16, target: u16| {
            let s = usize::from(slot);
            ram[s] = 0x20; // JSR target
            ram[s + 1] = (target & 0xFF) as u8;
            ram[s + 2] = (target >> 8) as u8;
            ram[s + 3] = 0x4C; // JMP STUB_HALT
            ram[s + 4] = (STUB_HALT & 0xFF) as u8;
            ram[s + 5] = (STUB_HALT >> 8) as u8;
        };
        if init_addr != 0 {
            write_stub(&mut self.ram, STUB_INIT, init_addr);
        }
        if play_addr != 0 {
            write_stub(&mut self.ram, STUB_PLAY, play_addr);
        }
        let h = usize::from(STUB_HALT);
        self.ram[h] = 0x4C; // JMP STUB_HALT
        self.ram[h + 1] = (STUB_HALT & 0xFF) as u8;
        self.ram[h + 2] = (STUB_HALT >> 8) as u8;
    }
}

impl Bus for SapBus {
    fn read(&mut self, addr: u16) -> u8 {
        match addr {
            0xD20A | 0xD21A => {
                // POKEY RANDOM register
                let bit = ((self.rng >> 15) ^ (self.rng >> 13) ^ (self.rng >> 12) ^ (self.rng >> 10)) & 1;
                self.rng = (self.rng >> 1) | (bit << 15);
                (self.rng & 0xFF) as u8
            }
            0xD40B => {
                // ANTIC VCOUNT
                self.vcount = self.vcount.wrapping_add(1);
                self.vcount
            }
            _ => self.ram[usize::from(addr)],
        }
    }

    fn write(&mut self, addr: u16, value: u8) {
        match addr {
            0xD200..=0xD20F => self.pokey_l.write_reg(usize::from(addr & 0x0F), value),
            0xD210..=0xD21F if self.stereo => {
                self.pokey_r.write_reg(usize::from(addr & 0x0F), value);
            }
            _ => self.ram[usize::from(addr)] = value,
        }
    }
}

pub struct SapChipBackend {
    header: SapHeader,
    raw_binary: Vec<u8>,
    metadata: ChipMetadata,
    sample_rate: u32,
    subsong: usize,
    cpu: Cpu,
    bus: SapBus,
    samples_per_tick: usize,
    sample_in_tick: usize,
    muted: [bool; 4],
    scopes: [[f32; CHANNEL_SCOPE_SAMPLES]; 4],
    rendered_frames: u64,
    max_frames: u64,
}

impl SapChipBackend {
    pub fn from_bytes(bytes: &[u8], sample_rate: u32) -> Result<Self, ChipBackendError> {
        validate_chip_sample_rate(sample_rate)?;
        let header = parse_sap_header(bytes)?;
        let raw_binary = bytes.get(header.binary_offset..).unwrap_or(&[]).to_vec();
        let clock_label = if header.ntsc {
            "NTSC 1.79 MHz"
        } else {
            "PAL 1.77 MHz"
        };
        let subsongs = (0..header.songs)
            .map(|i| {
                if i == 0 {
                    String::new()
                } else {
                    format!("Subsong {}", i + 1)
                }
            })
            .collect();
        let metadata = ChipMetadata {
            title: if header.name.is_empty() {
                "Atari SAP".to_owned()
            } else {
                header.name.clone()
            },
            author: header.author.clone(),
            copyright: header.date.clone(),
            format: if header.stereo {
                format!("SAP Type {} (Stereo POKEY)", header.sap_type)
            } else {
                format!("SAP Type {} (POKEY)", header.sap_type)
            },
            chip_name: format!("POKEY ({clock_label})"),
            voice_count: 4,
            subsongs,
            default_subsong: header.defsong,
            duration_seconds: Some(180.0),
            ..ChipMetadata::default()
        };

        let base_hz = if header.ntsc { 60.0 } else { 50.0 };
        let scanlines = if header.ntsc { 262.0 } else { 312.0 };
        let tick_hz = base_hz * (scanlines / f64::from(header.fastplay.max(1)));
        let samples_per_tick = ((f64::from(sample_rate) / tick_hz).round() as usize).max(16);

        let mut backend = Self {
            subsong: header.defsong,
            header,
            raw_binary,
            metadata,
            sample_rate,
            cpu: Cpu::new(CpuModel::Mos6510),
            bus: SapBus::new(false),
            samples_per_tick,
            sample_in_tick: 0,
            muted: [false; 4],
            scopes: [[0.0; CHANNEL_SCOPE_SAMPLES]; 4],
            rendered_frames: 0,
            max_frames: u64::from(sample_rate) * 180,
        };
        backend.reset_subsong(backend.subsong);
        Ok(backend)
    }

    fn run_cpu_subroutine(&mut self, stub_addr: u16, acc: u8, max_cycles: u32) {
        self.cpu.a = acc;
        self.cpu.x = 0;
        self.cpu.y = 0;
        self.cpu.s = 0xFD;
        self.cpu.jump(stub_addr);
        for _ in 0..max_cycles {
            if self.cpu.at_instruction_boundary() && self.cpu.pc == STUB_HALT {
                break;
            }
            self.cpu.tick(&mut self.bus);
        }
    }

    fn reset_subsong(&mut self, subsong: usize) {
        self.subsong = subsong;
        self.bus = SapBus::new(self.header.stereo);
        self.bus.load_atari_segments(&self.raw_binary);
        let init_addr = match self.header.sap_type {
            'C' if self.header.player_addr != 0 => self.header.player_addr,
            _ => self.header.init_addr,
        };
        let play_addr = match self.header.sap_type {
            'C' if self.header.player_addr != 0 => self.header.player_addr.wrapping_add(6),
            _ => self.header.player_addr,
        };
        self.bus.install_call_stubs(init_addr, play_addr);
        self.cpu = Cpu::new(CpuModel::Mos6510);
        if init_addr != 0 {
            if self.header.sap_type == 'C' {
                // Type C (CMC): A = 0x70, X = music_lo, Y = music_hi, then A = 0x00, X = subsong
                self.cpu.x = (self.header.music_addr & 0xFF) as u8;
                self.cpu.y = (self.header.music_addr >> 8) as u8;
                self.run_cpu_subroutine(STUB_INIT, 0x70, 50_000);
                self.cpu.x = subsong as u8;
                self.run_cpu_subroutine(STUB_INIT, 0x00, 50_000);
            } else {
                self.run_cpu_subroutine(STUB_INIT, subsong as u8, 100_000);
            }
        }
        self.sample_in_tick = 0;
        self.rendered_frames = 0;
    }
}

impl ChipBackend for SapChipBackend {
    fn backend_id(&self) -> ChipBackendId {
        ChipBackendId::PokeySap
    }

    fn metadata(&self) -> &ChipMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        if self.rendered_frames >= self.max_frames {
            return 0;
        }
        let sr = f64::from(self.sample_rate.max(1));
        let master_clock = if self.header.ntsc {
            NTSC_POKEY_CLOCK
        } else {
            PAL_POKEY_CLOCK
        };
        let has_player = self.header.player_addr != 0;
        let to_render = CHUNK_FRAMES.min((self.max_frames - self.rendered_frames) as usize);
        let mut ch_buf = [[0.0_f32; CHUNK_FRAMES]; 4];

        for i in 0..to_render {
            if self.sample_in_tick == 0 && has_player {
                self.run_cpu_subroutine(STUB_PLAY, 0, 20_000);
            }
            self.sample_in_tick += 1;
            if self.sample_in_tick >= self.samples_per_tick {
                self.sample_in_tick = 0;
            }
            let mut ch_l = [0.0_f32; 4];
            let l_val = self
                .bus
                .pokey_l
                .step_sample(sr, master_clock, &self.muted, &mut ch_l);
            let r_val = if self.header.stereo {
                let mut ch_r = [0.0_f32; 4];
                self.bus
                    .pokey_r
                    .step_sample(sr, master_clock, &self.muted, &mut ch_r)
            } else {
                l_val
            };
            for ch in 0..4 {
                ch_buf[ch][i] = ch_l[ch];
            }
            left[i] = l_val;
            right[i] = r_val;
        }
        for ch in 0..4 {
            push_scope_ring(&mut self.scopes[ch], &ch_buf[ch][..to_render]);
        }
        self.rendered_frames += to_render as u64;
        to_render
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, ChipBackendError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(ChipBackendError::InvalidSeek);
        }
        let target_frames = (seconds * f64::from(self.sample_rate)).round() as u64;
        if target_frames < self.rendered_frames {
            self.reset_subsong(self.subsong);
        }
        let remaining_ticks =
            (target_frames.saturating_sub(self.rendered_frames) as usize) / self.samples_per_tick.max(1);
        if self.header.player_addr != 0 {
            for _ in 0..remaining_ticks.min(30_000) {
                self.run_cpu_subroutine(STUB_PLAY, 0, 20_000);
            }
        }
        self.rendered_frames = target_frames;
        Ok(seconds)
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, ChipBackendError> {
        if index >= self.metadata.subsongs.len() {
            return Err(ChipBackendError::InvalidSubsong(index));
        }
        self.reset_subsong(index);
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
            self.muted[voice] = muted;
        }
    }

    fn copy_voice_scopes(&self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let n = out.len().min(4);
        out[..n].copy_from_slice(&self.scopes[..n]);
        n
    }

    fn telemetry(&self) -> ChipTelemetry {
        let master_clock = if self.header.ntsc {
            NTSC_POKEY_CLOCK
        } else {
            PAL_POKEY_CLOCK
        };
        let mut voices = [ChipVoiceTelemetry::default(); MAX_CHIP_VOICES];
        for (ch, slot) in voices.iter_mut().take(4).enumerate() {
            slot.set_name(&format!("POKEY {}", ch + 1));
            let vol = self.bus.pokey_l.audc[ch] & 0x0F;
            let dist = (self.bus.pokey_l.audc[ch] >> 5) & 0x07;
            let freq = self.bus.pokey_l.channel_freq(ch, master_clock) as f32;
            slot.freq_hz = if vol > 0 { freq } else { 0.0 };
            slot.midi_note = hz_to_midi_note(slot.freq_hz);
            slot.volume = vol;
            slot.gate = vol > 0;
            slot.muted = self.muted[ch];
            slot.set_waveform(match dist {
                5 | 7 => "Square",
                4 => "Noise17",
                6 => "Poly4 Bass",
                _ => "Poly5",
            });
            slot.variant = ChipVoiceVariant::Generic;
        }
        ChipTelemetry {
            chip_name: self.metadata.chip_name.clone(),
            clock_label: if self.header.ntsc {
                "NTSC 1.79 MHz".to_owned()
            } else {
                "PAL 1.77 MHz".to_owned()
            },
            voice_count: 4,
            voices,
            subsong: self.subsong,
            subsong_count: self.metadata.subsongs.len(),
            system: ChipSystemTelemetry::Generic,
            ..ChipTelemetry::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sap_runs_real_6502_init_and_renders_audible_pokey_audio() {
        // 6502 routine at $2000:
        //   LDA #$48 ; STA $D200 (AUDF1 = 72 -> ~440 Hz)
        //   LDA #$AC ; STA $D201 (AUDC1 = pure square, vol 12)
        //   RTS
        let code: [u8; 11] = [
            0xA9, 0x48, 0x8D, 0x00, 0xD2,
            0xA9, 0xAC, 0x8D, 0x01, 0xD2,
            0x60,
        ];
        let end = 0x2000u16 + (code.len() as u16) - 1;
        let mut sap = b"SAP\r\nAUTHOR \"ModTrak\"\r\nNAME \"POKEY Test\"\r\nTYPE B\r\nINIT 2000\r\nPLAYER 200A\r\nSONGS 2\r\nDEFSONG 0\r\n".to_vec();
        sap.extend_from_slice(&[0xFF, 0xFF]);
        sap.extend_from_slice(&0x2000u16.to_le_bytes());
        sap.extend_from_slice(&end.to_le_bytes());
        sap.extend_from_slice(&code);

        let Ok(mut backend) = SapChipBackend::from_bytes(&sap, 48_000) else {
            panic!("valid sap");
        };
        assert_eq!(backend.metadata().title, "POKEY Test");
        assert_eq!(backend.metadata().subsongs.len(), 2);

        let mut l = [0.0_f32; CHUNK_FRAMES];
        let mut r = [0.0_f32; CHUNK_FRAMES];
        let n = backend.render(&mut l, &mut r);
        assert_eq!(n, CHUNK_FRAMES);
        let peak = l.iter().fold(0.0_f32, |a, &b| a.max(b.abs()));
        assert!(peak > 0.1, "expected audible POKEY signal from 6502 INIT, got {peak}");
    }
}
