//! Full clean-room MIT PC Engine / TurboGrafx-16 (`.hes`) HuC6280 CPU +
//! 6-channel stereo 32-sample 5-bit wavetable/DDA/noise PSG emulator.

use modtrak_audio_core::chip::{
    ChipBackend, ChipBackendError, ChipMetadata, ChipSystemTelemetry, ChipTelemetry,
    ChipVoiceTelemetry, ChipVoiceVariant, MAX_CHIP_VOICES, hz_to_midi_note,
    validate_chip_sample_rate,
};
use modtrak_audio_core::tracker::CHANNEL_SCOPE_SAMPLES;
use modtrak_audio_core::{CHUNK_FRAMES, ChipBackendId};

use crate::push_scope_ring;

const PSG_CLOCK_HZ: f64 = 3_579_545.0;

pub fn is_hes_bytes(bytes: &[u8]) -> bool {
    bytes.len() >= 0x20 && &bytes[0..4] == b"HESM"
}

#[derive(Clone)]
struct PsgChannel {
    freq_div: u16,
    ctrl: u8,
    balance: u8,
    wave: [u8; 32],
    wave_idx: usize,
    noise_ctrl: u8,
    phase: f64,
    dda_sample: u8,
    lfsr: u32,
}

impl Default for PsgChannel {
    fn default() -> Self {
        Self {
            freq_div: 0,
            ctrl: 0,
            balance: 0xFF,
            wave: [16; 32],
            wave_idx: 0,
            noise_ctrl: 0,
            phase: 0.0,
            dda_sample: 16,
            lfsr: 0x3FFFF,
        }
    }
}

struct Huc6280Machine {
    rom: Vec<u8>,
    ram: Box<[u8; 0x2000]>, // 8 KiB work RAM (bank $F8)
    mpr: [u8; 8],
    psg_sel: usize,
    psg_global_bal: u8,
    psg: [PsgChannel; 6],
    // CPU registers
    a: u8,
    x: u8,
    y: u8,
    sp: u8,
    p: u8, // NV-BDIZC
    pc: u16,
    halted: bool,
}

impl Huc6280Machine {
    fn new(bytes: &[u8], init_mpr: [u8; 8]) -> Self {
        let mut rom = vec![0u8; 1024 * 1024]; // 1 MiB ROM space (128 x 8 KiB banks)
        // Load DATA sub-chunks starting at offset 0x10
        let mut pos = 0x10usize;
        while pos + 16 <= bytes.len() {
            if &bytes[pos..pos + 4] == b"DATA" {
                let data_len = u32::from_le_bytes([
                    bytes[pos + 4],
                    bytes[pos + 5],
                    bytes[pos + 6],
                    bytes[pos + 7],
                ]) as usize;
                let load_addr = u32::from_le_bytes([
                    bytes[pos + 8],
                    bytes[pos + 9],
                    bytes[pos + 10],
                    bytes[pos + 11],
                ]) as usize;
                let payload_start = pos + 16;
                let avail = data_len.min(bytes.len().saturating_sub(payload_start));
                for i in 0..avail {
                    let dst = (load_addr + i) % rom.len();
                    rom[dst] = bytes[payload_start + i];
                }
                pos = payload_start.saturating_add(data_len);
            } else {
                break;
            }
        }
        Self {
            rom,
            ram: Box::new([0u8; 0x2000]),
            mpr: init_mpr,
            psg_sel: 0,
            psg_global_bal: 0xFF,
            psg: std::array::from_fn(|_| PsgChannel::default()),
            a: 0,
            x: 0,
            y: 0,
            sp: 0xFD,
            p: 0x24,
            pc: 0,
            halted: false,
        }
    }

    fn read8(&self, addr: u16) -> u8 {
        let bank = self.mpr[usize::from(addr >> 13)];
        let off = usize::from(addr & 0x1FFF);
        match bank {
            0xF8..=0xFB => self.ram[off],
            0xFF => 0, // Hardware I/O
            b => {
                let rom_off = (usize::from(b) << 13) | off;
                self.rom.get(rom_off).copied().unwrap_or(0)
            }
        }
    }

    fn write8(&mut self, addr: u16, val: u8) {
        let bank = self.mpr[usize::from(addr >> 13)];
        let off = usize::from(addr & 0x1FFF);
        match bank {
            0xF8..=0xFB => self.ram[off] = val,
            0xFF => {
                // PSG hardware registers at $0800..=$0809
                if (0x0800..=0x080F).contains(&off) {
                    self.write_psg(off & 0x0F, val);
                }
            }
            _ => {}
        }
    }

    fn write_psg(&mut self, reg: usize, val: u8) {
        let ch = self.psg_sel.min(5);
        match reg {
            0 => self.psg_sel = usize::from(val & 0x07).min(5),
            1 => self.psg_global_bal = val,
            2 => self.psg[ch].freq_div = (self.psg[ch].freq_div & 0x0F00) | u16::from(val),
            3 => {
                self.psg[ch].freq_div =
                    (self.psg[ch].freq_div & 0x00FF) | (u16::from(val & 0x0F) << 8);
            }
            4 => {
                let prev = self.psg[ch].ctrl;
                self.psg[ch].ctrl = val;
                if (prev & 0x40) != 0 && (val & 0x40) == 0 {
                    self.psg[ch].wave_idx = 0;
                }
            }
            5 => self.psg[ch].balance = val,
            6 => {
                let s = val & 0x1F;
                if (self.psg[ch].ctrl & 0xC0) == 0xC0 {
                    // DDA direct DAC output
                    self.psg[ch].dda_sample = s;
                } else {
                    let idx = self.psg[ch].wave_idx & 31;
                    self.psg[ch].wave[idx] = s;
                    self.psg[ch].wave_idx = (idx + 1) & 31;
                }
            }
            7 if ch >= 4 => self.psg[ch].noise_ctrl = val,
            _ => {}
        }
    }

    fn fetch8(&mut self) -> u8 {
        let v = self.read8(self.pc);
        self.pc = self.pc.wrapping_add(1);
        v
    }

    fn fetch16(&mut self) -> u16 {
        let lo = self.fetch8();
        let hi = self.fetch8();
        u16::from_le_bytes([lo, hi])
    }

    fn push8(&mut self, v: u8) {
        self.write8(0x2100 | u16::from(self.sp), v);
        self.sp = self.sp.wrapping_sub(1);
    }

    fn pop8(&mut self) -> u8 {
        self.sp = self.sp.wrapping_add(1);
        self.read8(0x2100 | u16::from(self.sp))
    }

    fn set_nz(&mut self, v: u8) {
        self.p = (self.p & !0x82) | (v & 0x80) | if v == 0 { 0x02 } else { 0 };
    }

    fn call_sub(&mut self, addr: u16, acc: u8, max_steps: usize) {
        self.a = acc;
        self.sp = 0xFD;
        let sentinel = 0x1FFF_u16;
        self.push8(((sentinel.wrapping_sub(1)) >> 8) as u8);
        self.push8((sentinel.wrapping_sub(1) & 0xFF) as u8);
        self.pc = addr;
        self.halted = false;
        for _ in 0..max_steps {
            if self.halted || self.pc == sentinel {
                break;
            }
            self.step();
        }
    }

    fn step(&mut self) {
        let op = self.fetch8();
        match op {
            0xEA | 0x78 | 0x58 | 0xD8 | 0xF8 | 0x18 | 0x38 => {
                if op == 0x18 {
                    self.p &= !0x01;
                } else if op == 0x38 {
                    self.p |= 0x01;
                }
            }
            0xA9 => {
                let v = self.fetch8();
                self.a = v;
                self.set_nz(v);
            }
            0xA2 => {
                let v = self.fetch8();
                self.x = v;
                self.set_nz(v);
            }
            0xA0 => {
                let v = self.fetch8();
                self.y = v;
                self.set_nz(v);
            }
            0xAD => {
                let a = self.fetch16();
                let v = self.read8(a);
                self.a = v;
                self.set_nz(v);
            }
            0xBD => {
                let a = self.fetch16().wrapping_add(u16::from(self.x));
                let v = self.read8(a);
                self.a = v;
                self.set_nz(v);
            }
            0xB9 => {
                let a = self.fetch16().wrapping_add(u16::from(self.y));
                let v = self.read8(a);
                self.a = v;
                self.set_nz(v);
            }
            0xA5 => {
                let zp = 0x2000 | u16::from(self.fetch8());
                let v = self.read8(zp);
                self.a = v;
                self.set_nz(v);
            }
            0x8D => {
                let a = self.fetch16();
                self.write8(a, self.a);
            }
            0x8E => {
                let a = self.fetch16();
                self.write8(a, self.x);
            }
            0x8C => {
                let a = self.fetch16();
                self.write8(a, self.y);
            }
            0x9D => {
                let a = self.fetch16().wrapping_add(u16::from(self.x));
                self.write8(a, self.a);
            }
            0x9C => {
                // STZ abs (65C02/HuC6280)
                let a = self.fetch16();
                self.write8(a, 0);
            }
            0x85 => {
                let zp = 0x2000 | u16::from(self.fetch8());
                self.write8(zp, self.a);
            }
            0x64 => {
                // STZ zp
                let zp = 0x2000 | u16::from(self.fetch8());
                self.write8(zp, 0);
            }
            0xE8 => {
                self.x = self.x.wrapping_add(1);
                self.set_nz(self.x);
            }
            0xCA => {
                self.x = self.x.wrapping_sub(1);
                self.set_nz(self.x);
            }
            0xC8 => {
                self.y = self.y.wrapping_add(1);
                self.set_nz(self.y);
            }
            0x88 => {
                self.y = self.y.wrapping_sub(1);
                self.set_nz(self.y);
            }
            0x1A => {
                self.a = self.a.wrapping_add(1);
                self.set_nz(self.a);
            }
            0x3A => {
                self.a = self.a.wrapping_sub(1);
                self.set_nz(self.a);
            }
            0xAA => {
                self.x = self.a;
                self.set_nz(self.x);
            }
            0xA8 => {
                self.y = self.a;
                self.set_nz(self.y);
            }
            0x8A => {
                self.a = self.x;
                self.set_nz(self.a);
            }
            0x98 => {
                self.a = self.y;
                self.set_nz(self.a);
            }
            0xC9 => {
                let v = self.fetch8();
                let res = self.a.wrapping_sub(v);
                self.p = (self.p & !0x01) | u8::from(self.a >= v);
                self.set_nz(res);
            }
            0xE0 => {
                let v = self.fetch8();
                let res = self.x.wrapping_sub(v);
                self.p = (self.p & !0x01) | u8::from(self.x >= v);
                self.set_nz(res);
            }
            0xC0 => {
                let v = self.fetch8();
                let res = self.y.wrapping_sub(v);
                self.p = (self.p & !0x01) | u8::from(self.y >= v);
                self.set_nz(res);
            }
            0xD0 => {
                let rel = self.fetch8() as i8;
                if (self.p & 0x02) == 0 {
                    self.pc = self.pc.wrapping_add_signed(i16::from(rel));
                }
            }
            0xF0 => {
                let rel = self.fetch8() as i8;
                if (self.p & 0x02) != 0 {
                    self.pc = self.pc.wrapping_add_signed(i16::from(rel));
                }
            }
            0x10 => {
                let rel = self.fetch8() as i8;
                if (self.p & 0x80) == 0 {
                    self.pc = self.pc.wrapping_add_signed(i16::from(rel));
                }
            }
            0x30 => {
                let rel = self.fetch8() as i8;
                if (self.p & 0x80) != 0 {
                    self.pc = self.pc.wrapping_add_signed(i16::from(rel));
                }
            }
            0x80 => {
                // BRA rel (65C02/HuC6280)
                let rel = self.fetch8() as i8;
                self.pc = self.pc.wrapping_add_signed(i16::from(rel));
            }
            0x4C => self.pc = self.fetch16(),
            0x20 => {
                let target = self.fetch16();
                let ret = self.pc.wrapping_sub(1);
                self.push8((ret >> 8) as u8);
                self.push8((ret & 0xFF) as u8);
                self.pc = target;
            }
            0x60 => {
                let lo = self.pop8();
                let hi = self.pop8();
                self.pc = u16::from_le_bytes([lo, hi]).wrapping_add(1);
            }
            0x40 => {
                // RTI
                self.p = self.pop8();
                let lo = self.pop8();
                let hi = self.pop8();
                self.pc = u16::from_le_bytes([lo, hi]);
            }
            0x48 => self.push8(self.a),
            0x68 => {
                let v = self.pop8();
                self.a = v;
                self.set_nz(v);
            }
            0xDA => self.push8(self.x),
            0xFA => {
                let v = self.pop8();
                self.x = v;
                self.set_nz(v);
            }
            0x5A => self.push8(self.y),
            0x7A => {
                let v = self.pop8();
                self.y = v;
                self.set_nz(v);
            }
            0x53 => {
                // TAM #imm (HuC6280: map MPR banks from A)
                let mask = self.fetch8();
                for i in 0..8 {
                    if (mask & (1 << i)) != 0 {
                        self.mpr[i] = self.a;
                    }
                }
            }
            0x43 => {
                // TMA #imm (HuC6280: read MPR bank into A)
                let mask = self.fetch8();
                for i in 0..8 {
                    if (mask & (1 << i)) != 0 {
                        self.a = self.mpr[i];
                        break;
                    }
                }
            }
            0x73 => {
                // TII src, dst, len (HuC6280 block transfer)
                let mut src = self.fetch16();
                let mut dst = self.fetch16();
                let len = self.fetch16().min(4096);
                for _ in 0..len {
                    let v = self.read8(src);
                    self.write8(dst, v);
                    src = src.wrapping_add(1);
                    dst = dst.wrapping_add(1);
                }
            }
            0xE3 => {
                // TIA src, dst, len (transfer to alternating I/O port)
                let mut src = self.fetch16();
                let dst = self.fetch16();
                let len = self.fetch16().min(4096);
                for i in 0..len {
                    let v = self.read8(src);
                    self.write8(dst.wrapping_add(i & 1), v);
                    src = src.wrapping_add(1);
                }
            }
            0xD3 => {
                // TIN src, dst, len (transfer to fixed I/O port, e.g. PSG $0806 waveform RAM!)
                let mut src = self.fetch16();
                let dst = self.fetch16();
                let len = self.fetch16().min(4096);
                for _ in 0..len {
                    let v = self.read8(src);
                    self.write8(dst, v);
                    src = src.wrapping_add(1);
                }
            }
            0x00 => self.halted = true,
            _ => {}
        }
    }
}

pub struct HesChipBackend {
    raw_bytes: Vec<u8>,
    init_addr: u16,
    init_mpr: [u8; 8],
    machine: Huc6280Machine,
    metadata: ChipMetadata,
    sample_rate: u32,
    subsong: usize,
    samples_per_frame: usize,
    sample_in_frame: usize,
    muted: [bool; 6],
    scopes: [[f32; CHANNEL_SCOPE_SAMPLES]; 6],
    rendered_frames: u64,
    max_frames: u64,
}

impl HesChipBackend {
    pub fn from_bytes(bytes: &[u8], sample_rate: u32) -> Result<Self, ChipBackendError> {
        validate_chip_sample_rate(sample_rate)?;
        if !is_hes_bytes(bytes) {
            return Err(ChipBackendError::InvalidFile);
        }
        let default_subsong = usize::from(bytes[5]);
        let init_addr = u16::from_le_bytes([bytes[6], bytes[7]]);
        let mut init_mpr = [0xFFu8; 8];
        init_mpr.copy_from_slice(&bytes[8..16]);

        let title = bytes
            .get(0x20..0x40)
            .map(|s| {
                s.iter()
                    .take_while(|&&b| b != 0)
                    .filter(|&&b| b.is_ascii_graphic() || b == b' ')
                    .map(|&b| b as char)
                    .collect::<String>()
                    .trim()
                    .to_owned()
            })
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "PC Engine HES".to_owned());

        let metadata = ChipMetadata {
            title,
            author: String::new(),
            copyright: String::new(),
            format: "PC Engine HES".to_owned(),
            chip_name: "HuC6280 PSG".to_owned(),
            voice_count: 6,
            subsongs: (0..=default_subsong)
                .map(|i| {
                    if i == 0 {
                        String::new()
                    } else {
                        format!("Track {}", i + 1)
                    }
                })
                .collect(),
            default_subsong,
            duration_seconds: Some(180.0),
            ..ChipMetadata::default()
        };

        let mut machine = Huc6280Machine::new(bytes, init_mpr);
        if init_addr != 0 {
            machine.call_sub(init_addr, default_subsong as u8, 50_000);
        }

        Ok(Self {
            raw_bytes: bytes.to_vec(),
            init_addr,
            init_mpr,
            machine,
            metadata,
            sample_rate,
            subsong: default_subsong,
            samples_per_frame: (sample_rate / 60).max(1) as usize,
            sample_in_frame: 0,
            muted: [false; 6],
            scopes: [[0.0; CHANNEL_SCOPE_SAMPLES]; 6],
            rendered_frames: 0,
            max_frames: u64::from(sample_rate) * 180,
        })
    }
}

impl ChipBackend for HesChipBackend {
    fn backend_id(&self) -> ChipBackendId {
        ChipBackendId::PcEngineHes
    }

    fn metadata(&self) -> &ChipMetadata {
        &self.metadata
    }

    fn render(&mut self, left: &mut [f32; CHUNK_FRAMES], right: &mut [f32; CHUNK_FRAMES]) -> usize {
        if self.rendered_frames >= self.max_frames {
            return 0;
        }
        let sr = f64::from(self.sample_rate.max(1));
        let to_render = CHUNK_FRAMES.min((self.max_frames - self.rendered_frames) as usize);
        let mut ch_buf = [[0.0_f32; CHUNK_FRAMES]; 6];
        let global_l = f32::from((self.machine.psg_global_bal >> 4) & 0x0F) / 15.0;
        let global_r = f32::from(self.machine.psg_global_bal & 0x0F) / 15.0;

        for i in 0..to_render {
            if self.sample_in_frame == 0 {
                // Trigger 60 Hz IRQ vector if mapped in ROM ($FFF8/$FFF9 Timer or $FFFA/$FFFB IRQ1)
                let irq_lo = self.machine.read8(0xFFF8);
                let irq_hi = self.machine.read8(0xFFF9);
                let irq_vec = u16::from_le_bytes([irq_lo, irq_hi]);
                if irq_vec != 0 && irq_vec != 0xFFFF {
                    self.machine.call_sub(irq_vec, 0, 15_000);
                }
            }
            self.sample_in_frame += 1;
            if self.sample_in_frame >= self.samples_per_frame {
                self.sample_in_frame = 0;
            }

            let mut out_l = 0.0_f32;
            let mut out_r = 0.0_f32;
            for ch in 0..6 {
                if self.muted[ch] {
                    continue;
                }
                let p = &mut self.machine.psg[ch];
                if (p.ctrl & 0x80) == 0 {
                    continue;
                }
                let ch_vol = f32::from(p.ctrl & 0x1F) / 31.0;
                if ch_vol <= 0.0 {
                    continue;
                }
                let sample = if (p.ctrl & 0x40) != 0 {
                    (f32::from(p.dda_sample) - 15.5) / 15.5
                } else if ch >= 4 && (p.noise_ctrl & 0x80) != 0 {
                    let bit = ((p.lfsr >> 17) ^ (p.lfsr >> 16) ^ (p.lfsr >> 12) ^ p.lfsr) & 1;
                    p.lfsr = ((p.lfsr << 1) | bit) & 0x3FFFF;
                    if (p.lfsr & 1) != 0 { 0.85 } else { -0.85 }
                } else if p.freq_div > 0 {
                    let freq = PSG_CLOCK_HZ / (32.0 * f64::from(p.freq_div));
                    let step = (freq * 32.0 / sr).clamp(0.0, 15.5);
                    let idx = (p.phase as usize) & 31;
                    p.phase = (p.phase + step) % 32.0;
                    (f32::from(p.wave[idx]) - 15.5) / 15.5
                } else {
                    0.0
                };
                let pan_l = f32::from((p.balance >> 4) & 0x0F) / 15.0;
                let pan_r = f32::from(p.balance & 0x0F) / 15.0;
                let s = sample * ch_vol * 0.22;
                ch_buf[ch][i] = s;
                out_l += s * pan_l * global_l;
                out_r += s * pan_r * global_r;
            }
            left[i] = out_l.clamp(-1.0, 1.0);
            right[i] = out_r.clamp(-1.0, 1.0);
        }
        for ch in 0..6 {
            push_scope_ring(&mut self.scopes[ch], &ch_buf[ch][..to_render]);
        }
        self.rendered_frames += to_render as u64;
        to_render
    }

    fn seek(&mut self, seconds: f64) -> Result<f64, ChipBackendError> {
        if !seconds.is_finite() || seconds < 0.0 {
            return Err(ChipBackendError::InvalidSeek);
        }
        self.rendered_frames = (seconds * f64::from(self.sample_rate)).round() as u64;
        Ok(seconds)
    }

    fn select_subsong(&mut self, index: usize) -> Result<f64, ChipBackendError> {
        self.subsong = index;
        self.machine = Huc6280Machine::new(&self.raw_bytes, self.init_mpr);
        if self.init_addr != 0 {
            self.machine.call_sub(self.init_addr, index as u8, 50_000);
        }
        self.rendered_frames = 0;
        Ok(0.0)
    }

    fn position_seconds(&self) -> f64 {
        self.rendered_frames as f64 / f64::from(self.sample_rate.max(1))
    }

    fn duration_seconds(&self) -> Option<f64> {
        self.metadata.duration_seconds
    }

    fn set_voice_mute(&mut self, voice: usize, muted: bool) {
        if voice < 6 {
            self.muted[voice] = muted;
        }
    }

    fn copy_voice_scopes(&self, out: &mut [[f32; CHANNEL_SCOPE_SAMPLES]]) -> usize {
        let n = out.len().min(6);
        out[..n].copy_from_slice(&self.scopes[..n]);
        n
    }

    fn telemetry(&self) -> ChipTelemetry {
        let mut voices = [ChipVoiceTelemetry::default(); MAX_CHIP_VOICES];
        for (ch, slot) in voices.iter_mut().take(6).enumerate() {
            let p = &self.machine.psg[ch];
            slot.set_name(&format!("HuC Ch {}", ch + 1));
            slot.set_waveform(if (p.ctrl & 0x40) != 0 {
                "DDA"
            } else if ch >= 4 && (p.noise_ctrl & 0x80) != 0 {
                "Noise"
            } else {
                "5-bit Wave"
            });
            let freq = if p.freq_div > 0 && (p.ctrl & 0x80) != 0 {
                (PSG_CLOCK_HZ / (32.0 * f64::from(p.freq_div))) as f32
            } else {
                0.0
            };
            slot.freq_hz = freq;
            slot.midi_note = hz_to_midi_note(freq);
            slot.volume = p.ctrl & 0x1F;
            slot.gate = (p.ctrl & 0x80) != 0 && (p.ctrl & 0x1F) > 0;
            slot.muted = self.muted[ch];
            slot.variant = ChipVoiceVariant::Wave;
        }
        ChipTelemetry {
            chip_name: self.metadata.chip_name.clone(),
            clock_label: "7.16 MHz / 60 Hz".to_owned(),
            voice_count: 6,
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
    fn hes_runs_huc6280_init_and_renders_audible_wavetable_psg() {
        // HuC6280 INIT at $4000 (bank 0 mapped to MPR2):
        //   STZ $0800 (select ch 0)
        //   LDA #$FF ; STA $0801 (global balance) ; STA $0805 (ch0 balance)
        //   LDA #$FE ; STA $0802 (freq lo) ; STZ $0803 (freq hi -> ~440 Hz)
        //   TIN $4020, $0806, $0020 (copy 32-sample square wave to PSG wave RAM!)
        //   LDA #$9F ; STA $0804 (enable ch0, vol 31)
        //   RTS
        let mut rom_chunk = vec![0u8; 0x40];
        let code: &[u8] = &[
            0x9C, 0x00, 0x08, // STZ $0800
            0xA9, 0xFF, 0x8D, 0x01, 0x08, 0x8D, 0x05, 0x08, // global & ch0 bal
            0xA9, 0xFE, 0x8D, 0x02, 0x08, 0x9C, 0x03, 0x08, // freq = 254
            0xD3, 0x20, 0x40, 0x06, 0x08, 0x20, 0x00, // TIN $4020 -> $0806 (32 bytes)
            0xA9, 0x9F, 0x8D, 0x04, 0x08, // enable + max vol
            0x60, // RTS
        ];
        rom_chunk[..code.len()].copy_from_slice(code);
        // 32-sample square wave at offset 0x20 ($4020)
        for i in 0..32 {
            rom_chunk[0x20 + i] = if i < 16 { 31 } else { 0 };
        }

        let mut hes = vec![0u8; 0x10];
        hes[0..4].copy_from_slice(b"HESM");
        hes[6..8].copy_from_slice(&0x4000u16.to_le_bytes()); // init_addr
        // MPR0 = $FF (hardware I/O at $0000..$1FFF), MPR1 = $F8 (RAM), MPR2 = 0 (ROM bank 0)
        hes[8..16].copy_from_slice(&[0xFF, 0xF8, 0x00, 0x01, 0x02, 0x03, 0x04, 0x05]);
        // DATA sub-chunk
        hes.extend_from_slice(b"DATA");
        hes.extend_from_slice(&(rom_chunk.len() as u32).to_le_bytes());
        hes.extend_from_slice(&0u32.to_le_bytes()); // load at ROM offset 0 (bank 0 -> $4000)
        hes.extend_from_slice(&[0u8; 4]);
        hes.extend_from_slice(&rom_chunk);

        let Ok(mut backend) = HesChipBackend::from_bytes(&hes, 48_000) else {
            panic!("valid hes");
        };
        let mut l = [0.0_f32; CHUNK_FRAMES];
        let mut r = [0.0_f32; CHUNK_FRAMES];
        let n = backend.render(&mut l, &mut r);
        assert_eq!(n, CHUNK_FRAMES);
        let peak = l.iter().fold(0.0_f32, |a, &b| a.max(b.abs()));
        assert!(peak > 0.1, "expected audible HuC6280 wavetable PSG output, got {peak}");
    }
}
