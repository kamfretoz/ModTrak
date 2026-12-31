use std::{
    fs::File,
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopMode {
    None,
    Forward,
    PingPong,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvelopePoint {
    pub tick: u16,
    pub value: i16,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Envelope {
    pub enabled: bool,
    pub sustain: Option<(usize, usize)>,
    pub loop_range: Option<(usize, usize)>,
    pub carry: bool,
    pub is_filter: bool,
    pub points: Vec<EnvelopePoint>,
}

#[derive(Debug, Clone)]
pub struct SampleAsset {
    pub index: usize,
    pub name: String,
    pub pcm_mono: Vec<f32>,
    pub orig_bits: u8,
    pub c5_speed: u32,
    pub finetune: i8,
    pub relative_note: i8,
    pub default_vol: u8,
    pub default_pan: Option<u8>,
    pub loop_mode: LoopMode,
    pub loop_start: usize,
    pub loop_end: usize,
    pub sustain_mode: LoopMode,
    pub sustain_start: usize,
    pub sustain_end: usize,
}

#[derive(Debug, Clone)]
pub struct InstrumentAsset {
    pub index: usize,
    pub name: String,
    pub fadeout: u16,
    pub nna: Option<u8>,
    pub filter_cutoff: Option<u8>,
    pub filter_q: Option<u8>,
    pub vol_env: Option<Envelope>,
    pub pan_env: Option<Envelope>,
    pub pitch_env: Option<Envelope>,
    /// Keymap entries for MIDI notes `0..120`: `(sample_index_1based, transpose)`.
    pub keymap: Vec<(u8, i8)>,
}

#[derive(Debug, Clone, Default)]
pub struct ModuleAssets {
    pub title: String,
    pub samples: Vec<SampleAsset>,
    pub instruments: Vec<InstrumentAsset>,
    pub song_message: String,
    pub sample_name_message: String,
}

/// Write a `SampleAsset` to a standard 16-bit mono PCM `.wav` file with optional RIFF `smpl` loop chunk.
pub fn write_sample_wav(sample: &SampleAsset, path: &Path) -> std::io::Result<()> {
    let sample_rate = sample.c5_speed.clamp(4_000, 192_000);
    let num_frames = sample.pcm_mono.len();
    let data_bytes = (num_frames * 2) as u32;
    let has_loop = sample.loop_mode != LoopMode::None && sample.loop_end > sample.loop_start;
    let smpl_chunk_total: u32 = if has_loop { 8 + 36 + 24 } else { 0 };
    let riff_size = 4 + (8 + 16) + (8 + data_bytes) + smpl_chunk_total;

    let file = File::create(path)?;
    let mut w = BufWriter::new(file);

    w.write_all(b"RIFF")?;
    w.write_all(&riff_size.to_le_bytes())?;
    w.write_all(b"WAVE")?;

    // fmt chunk
    w.write_all(b"fmt ")?;
    w.write_all(&16_u32.to_le_bytes())?;
    w.write_all(&1_u16.to_le_bytes())?; // PCM
    w.write_all(&1_u16.to_le_bytes())?; // mono
    w.write_all(&sample_rate.to_le_bytes())?;
    w.write_all(&(sample_rate * 2).to_le_bytes())?;
    w.write_all(&2_u16.to_le_bytes())?;
    w.write_all(&16_u16.to_le_bytes())?;

    // data chunk
    w.write_all(b"data")?;
    w.write_all(&data_bytes.to_le_bytes())?;
    for &s in &sample.pcm_mono {
        let clamped = s.clamp(-1.0, 1.0);
        let i16_val = (clamped * 32767.0).round() as i16;
        w.write_all(&i16_val.to_le_bytes())?;
    }

    if has_loop {
        w.write_all(b"smpl")?;
        w.write_all(&(36_u32 + 24).to_le_bytes())?;
        w.write_all(&[0_u8; 28])?; // manufacturer..midi_pitch_fraction
        w.write_all(&1_u32.to_le_bytes())?; // num_sample_loops
        w.write_all(&0_u32.to_le_bytes())?; // sampler_data
        w.write_all(&0_u32.to_le_bytes())?; // cue_point_id
        let loop_type: u32 = match sample.loop_mode {
            LoopMode::PingPong => 1,
            LoopMode::Forward | LoopMode::None => 0,
        };
        w.write_all(&loop_type.to_le_bytes())?;
        w.write_all(&(sample.loop_start as u32).to_le_bytes())?;
        w.write_all(&(sample.loop_end.saturating_sub(1) as u32).to_le_bytes())?;
        w.write_all(&0_u32.to_le_bytes())?; // fraction
        w.write_all(&0_u32.to_le_bytes())?; // play_count (0 = infinite)
    }
    w.flush()
}

/// Write DAW-ready `.sfz` instrument mappings alongside ripped `<stem>_smpNN.wav` files.
pub fn write_sfz_instruments(
    assets: &ModuleAssets,
    stem: &str,
    output_dir: &Path,
) -> std::io::Result<Vec<PathBuf>> {
    use std::fmt::Write as _;
    let mut written = Vec::new();
    let sample_filename = |idx_0based: usize| format!("{stem}_smp{:02}.wav", idx_0based + 1);

    let write_sample_region = |buf: &mut String, smp: &SampleAsset, lokey: u8, hikey: u8, transpose: i8| {
        let _ = writeln!(buf, "<region>");
        let _ = writeln!(buf, "sample={}", sample_filename(smp.index));
        let _ = writeln!(buf, "lokey={lokey} hikey={hikey}");
        let root = (60_i32 - i32::from(smp.relative_note) - i32::from(transpose)).clamp(0, 127);
        let _ = writeln!(buf, "pitch_keycenter={root}");
        if smp.finetune != 0 {
            let cents = (f32::from(smp.finetune) / 128.0 * 100.0).round() as i32;
            let _ = writeln!(buf, "tune={cents}");
        }
        if smp.loop_mode != LoopMode::None && smp.loop_end > smp.loop_start {
            let _ = writeln!(buf, "loop_mode=loop_continuous");
            let _ = writeln!(buf, "loop_start={}", smp.loop_start);
            let _ = writeln!(buf, "loop_end={}", smp.loop_end.saturating_sub(1));
        }
        let _ = writeln!(buf);
    };

    if !assets.instruments.is_empty() {
        for inst in &assets.instruments {
            if inst.keymap.is_empty() {
                continue;
            }
            let mut buf = String::new();
            let _ = writeln!(buf, "// ModTrak SFZ export: {}", inst.name.trim());
            let _ = writeln!(buf, "<group>\n");
            // Merge contiguous key ranges sharing the same (sample_1based, transpose).
            let mut region_count = 0usize;
            let mut note = 0usize;
            while note < inst.keymap.len().min(120) {
                let (smp_1, trans) = inst.keymap[note];
                let mut end = note;
                while end + 1 < inst.keymap.len().min(120) && inst.keymap[end + 1] == (smp_1, trans) {
                    end += 1;
                }
                if smp_1 > 0
                    && let Some(smp) = assets.samples.get(usize::from(smp_1 - 1))
                    && !smp.pcm_mono.is_empty()
                {
                    write_sample_region(&mut buf, smp, note as u8, end as u8, trans);
                    region_count += 1;
                }
                note = end + 1;
            }
            if region_count > 0 {
                let path = output_dir.join(format!("{stem}_inst{:02}.sfz", inst.index + 1));
                std::fs::write(&path, buf)?;
                written.push(path);
            }
        }
    }

    if written.is_empty() {
        for smp in &assets.samples {
            if smp.pcm_mono.is_empty() {
                continue;
            }
            let mut buf = String::new();
            let _ = writeln!(buf, "// ModTrak SFZ export: {}", smp.name.trim());
            let _ = writeln!(buf, "<group>\n");
            write_sample_region(&mut buf, smp, 0, 127, 0);
            let path = output_dir.join(format!("{stem}_smp{:02}.sfz", smp.index + 1));
            std::fs::write(&path, buf)?;
            written.push(path);
        }
    }

    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_sfz_instruments_emits_regions_and_loop_opcodes() {
        let dir = std::env::temp_dir().join(format!("modtrak_sfz_test_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let assets = ModuleAssets {
            title: "Test".to_owned(),
            samples: vec![SampleAsset {
                index: 0,
                name: "Lead".to_owned(),
                pcm_mono: vec![0.0, 0.5, -0.5, 0.0],
                orig_bits: 16,
                c5_speed: 8363,
                finetune: 0,
                relative_note: 0,
                default_vol: 64,
                default_pan: None,
                loop_mode: LoopMode::Forward,
                loop_start: 1,
                loop_end: 4,
                sustain_mode: LoopMode::None,
                sustain_start: 0,
                sustain_end: 0,
            }],
            instruments: Vec::new(),
            song_message: String::new(),
            sample_name_message: String::new(),
        };
        let files = write_sfz_instruments(&assets, "demo", &dir).unwrap_or_default();
        assert_eq!(files.len(), 1);
        let text = std::fs::read_to_string(&files[0]).unwrap_or_default();
        assert!(text.contains("sample=demo_smp01.wav"));
        assert!(text.contains("loop_mode=loop_continuous"));
        assert!(text.contains("loop_start=1"));
        assert!(text.contains("loop_end=3"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
