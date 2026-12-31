use std::{
    fs::{self, File},
    io::{self, BufWriter, Seek, SeekFrom, Write},
    num::{NonZeroU8, NonZeroU32},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

use flacenc::{
    bitsink::ByteSink,
    component::{BitRepr, Stream as FlacStream},
    config::Encoder as FlacEncoderConfig,
    error::Verify,
    source::{
        Context as FlacContext, FrameBuf as FlacFrameBuf, MemSource as FlacMemSource,
        Source as FlacSource,
    },
};
use opus_pure::{
    Application as OpusApplication, MAX_PACKET_BYTES, OggOpusWriter, OpusEncoder, OpusHead,
};
use vorbis_enc::{
    BitrateManagementStrategy, Encoder as VorbisEncoder, EncoderBuilder as VorbisBuilder,
};

use crate::{
    audio::{
        MidiBackendId, MidiEngineChoice, TrackerEngineChoice,
        chip::ChipPlayback,
        midi::{MidiPlayback, MidiSynthSpec, YmfMidiConfig},
        registry,
        tracker::{CHUNK_FRAMES, Tracker},
    },
    library::import::{is_chip_extension, is_midi_extension},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ExportFormat {
    #[default]
    Wav16,
    Wav32f,
    Flac,
    OggVorbis,
    Opus,
    Raw16,
    Raw32f,
}

impl ExportFormat {
    pub const fn next(self) -> Self {
        match self {
            Self::Wav16 => Self::Wav32f,
            Self::Wav32f => Self::Flac,
            Self::Flac => Self::OggVorbis,
            Self::OggVorbis => Self::Opus,
            Self::Opus | Self::Raw16 | Self::Raw32f => Self::Wav16,
        }
    }

    pub const fn extension(self) -> &'static str {
        match self {
            Self::Wav16 | Self::Wav32f => "wav",
            Self::Flac => "flac",
            Self::OggVorbis => "ogg",
            Self::Opus => "opus",
            Self::Raw16 | Self::Raw32f => "raw",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Wav16 => "WAV 16-bit PCM",
            Self::Wav32f => "WAV 32-bit float",
            Self::Flac => "FLAC 16-bit lossless",
            Self::OggVorbis => "Ogg Vorbis",
            Self::Opus => "Opus (48 kHz)",
            Self::Raw16 => "Raw 16-bit PCM (LE)",
            Self::Raw32f => "Raw 32-bit float PCM (LE)",
        }
    }

    pub const fn effective_sample_rate(self, requested: u32) -> u32 {
        match self {
            Self::Opus => 48_000,
            _ => requested,
        }
    }

    pub const fn as_bit_depth(self) -> WavBitDepth {
        match self {
            Self::Wav32f | Self::Raw32f => WavBitDepth::Float32,
            _ => WavBitDepth::Pcm16,
        }
    }

    pub fn from_extension(path: &Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        match ext.as_str() {
            "wav" | "wave" => Some(Self::Wav16),
            "flac" => Some(Self::Flac),
            "ogg" | "oga" => Some(Self::OggVorbis),
            "opus" => Some(Self::Opus),
            "raw" | "pcm" => Some(Self::Raw16),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WavBitDepth {
    #[default]
    Pcm16,
    Float32,
}

#[derive(Debug, Clone)]
pub struct WavExportConfig {
    pub input: PathBuf,
    pub output: PathBuf,
    pub soundfont: Option<PathBuf>,
    pub tracker_engine: TrackerEngineChoice,
    pub midi_engine: MidiEngineChoice,
    pub opl_bank: u16,
    pub custom_opl_bank: Option<PathBuf>,
    pub sample_rate: u32,
    pub subsong: usize,
    pub all_subsongs: bool,
    pub mute_mask: u64,
    pub bit_depth: WavBitDepth,
    pub max_duration: Option<f64>,
    pub stems: bool,
    pub order_range: Option<(usize, usize)>,
    pub loop_count: i32,
    pub fadeout_secs: Option<f64>,
    pub dsp: Option<modtrak_audio_core::dsp::TrackerDspConfig>,
    pub format: Option<ExportFormat>,
    pub vorbis_quality: Option<f32>,
    pub opus_bitrate_kbps: Option<u32>,
}

impl WavExportConfig {
    pub fn resolved_format(&self) -> ExportFormat {
        self.format.unwrap_or(match self.bit_depth {
            WavBitDepth::Pcm16 => ExportFormat::Wav16,
            WavBitDepth::Float32 => ExportFormat::Wav32f,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WavExportProgress {
    pub rendered_frames: u64,
    pub estimated_total_frames: Option<u64>,
    pub sample_rate: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WavExportSummary {
    pub total_frames: u64,
    pub sample_rate: u32,
    pub data_bytes: u64,
}

fn write_wav_header(
    writer: &mut impl Write,
    sample_rate: u32,
    bit_depth: WavBitDepth,
    data_bytes: u32,
) -> io::Result<()> {
    let channels: u16 = 2;
    let (format_tag, bits_per_sample): (u16, u16) = match bit_depth {
        WavBitDepth::Pcm16 => (1, 16),
        WavBitDepth::Float32 => (3, 32),
    };
    let block_align = channels * (bits_per_sample / 8);
    let byte_rate = sample_rate * u32::from(block_align);
    let riff_size = 36_u32.saturating_add(data_bytes);

    writer.write_all(b"RIFF")?;
    writer.write_all(&riff_size.to_le_bytes())?;
    writer.write_all(b"WAVE")?;
    writer.write_all(b"fmt ")?;
    writer.write_all(&16_u32.to_le_bytes())?;
    writer.write_all(&format_tag.to_le_bytes())?;
    writer.write_all(&channels.to_le_bytes())?;
    writer.write_all(&sample_rate.to_le_bytes())?;
    writer.write_all(&byte_rate.to_le_bytes())?;
    writer.write_all(&block_align.to_le_bytes())?;
    writer.write_all(&bits_per_sample.to_le_bytes())?;
    writer.write_all(b"data")?;
    writer.write_all(&data_bytes.to_le_bytes())?;
    Ok(())
}

fn write_wav_samples(
    writer: &mut impl Write,
    left: &[f32],
    right: &[f32],
    bit_depth: WavBitDepth,
    dither_mode: modtrak_audio_core::DitherMode,
    dither: &mut modtrak_audio_core::TpdfDither,
) -> io::Result<u64> {
    let frames_total = left.len().min(right.len());
    let mut written = 0_u64;
    let mut offset = 0;

    match bit_depth {
        WavBitDepth::Pcm16 => {
            let mut frames = [[0.0_f32; 2]; CHUNK_FRAMES];
            let mut pcm16 = [0_i16; CHUNK_FRAMES * 2];
            #[cfg(not(target_endian = "little"))]
            let mut bytes = [0_u8; CHUNK_FRAMES * 4];
            while offset < frames_total {
                let n = (frames_total - offset).min(CHUNK_FRAMES);
                if dither_mode == modtrak_audio_core::DitherMode::None {
                    for (dst, (&l, &r)) in frames[..n].iter_mut().zip(
                        left[offset..offset + n]
                            .iter()
                            .zip(&right[offset..offset + n]),
                    ) {
                        dst[0] = modtrak_audio_core::simd::sanitize_sample(l);
                        dst[1] = modtrak_audio_core::simd::sanitize_sample(r);
                    }
                    crate::audio::output::simd::write_stereo_i16(&frames[..n], &mut pcm16[..n * 2]);
                } else {
                    for (i, (&l, &r)) in left[offset..offset + n]
                        .iter()
                        .zip(&right[offset..offset + n])
                        .enumerate()
                    {
                        pcm16[i * 2] = dither.quantize_i16(l, dither_mode);
                        pcm16[i * 2 + 1] = dither.quantize_i16(r, dither_mode);
                    }
                }
                #[cfg(target_endian = "little")]
                {
                    let raw: Vec<u8> = pcm16[..n * 2]
                        .iter()
                        .flat_map(|s| s.to_le_bytes())
                        .collect();
                    writer.write_all(&raw)?;
                }
                #[cfg(not(target_endian = "little"))]
                {
                    let (dst_pairs, _) = bytes[..n * 4].as_chunks_mut::<2>();
                    for (dst, &sample) in dst_pairs.iter_mut().zip(&pcm16[..n * 2]) {
                        *dst = sample.to_le_bytes();
                    }
                    writer.write_all(&bytes[..n * 4])?;
                }
                written += (n * 4) as u64;
                offset += n;
            }
        }
        WavBitDepth::Float32 => {
            #[cfg(target_endian = "little")]
            let mut interleaved = [0.0_f32; CHUNK_FRAMES * 2];
            #[cfg(not(target_endian = "little"))]
            let mut bytes = [0_u8; CHUNK_FRAMES * 8];
            while offset < frames_total {
                let n = (frames_total - offset).min(CHUNK_FRAMES);
                #[cfg(target_endian = "little")]
                {
                    let (dst_pairs, _) = interleaved[..n * 2].as_chunks_mut::<2>();
                    for ([dl, dr], (&l, &r)) in dst_pairs.iter_mut().zip(
                        left[offset..offset + n]
                            .iter()
                            .zip(&right[offset..offset + n]),
                    ) {
                        *dl = if l.is_finite() { l } else { 0.0 };
                        *dr = if r.is_finite() { r } else { 0.0 };
                    }
                    let raw: Vec<u8> = interleaved[..n * 2]
                        .iter()
                        .flat_map(|s| s.to_le_bytes())
                        .collect();
                    writer.write_all(&raw)?;
                }
                #[cfg(not(target_endian = "little"))]
                {
                    let (dst_frames, _) = bytes[..n * 8].as_chunks_mut::<8>();
                    for (dst, (&l, &r)) in dst_frames.iter_mut().zip(
                        left[offset..offset + n]
                            .iter()
                            .zip(&right[offset..offset + n]),
                    ) {
                        let lf = if l.is_finite() { l } else { 0.0 };
                        let rf = if r.is_finite() { r } else { 0.0 };
                        dst[0..4].copy_from_slice(&lf.to_le_bytes());
                        dst[4..8].copy_from_slice(&rf.to_le_bytes());
                    }
                    writer.write_all(&bytes[..n * 8])?;
                }
                written += (n * 8) as u64;
                offset += n;
            }
        }
    }
    Ok(written)
}

pub(crate) fn open_offline_midi(
    input: &Path,
    soundfont: Option<&Path>,
    midi_engine: MidiEngineChoice,
    opl_bank: u16,
    custom_opl_bank: Option<&Path>,
    sample_rate: u32,
) -> anyhow::Result<MidiPlayback> {
    let resolved = registry::resolve_midi_engine(midi_engine, soundfont.is_some())?;
    let spec = match resolved {
        MidiBackendId::SoundFont => {
            let bank = soundfont.ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "SoundFont requires a SoundFont (.sf2/.sf3) (or use ymfmidi/Auto)",
                )
            })?;
            MidiSynthSpec::SoundFont {
                bank_path: bank.to_path_buf(),
            }
        }
        MidiBackendId::YmfMidi => {
            let custom_bank_bytes = match custom_opl_bank {
                Some(path) => {
                    let bytes = crate::audio::read::read_bounded_regular(path, 4 * 1024 * 1024)?;
                    Some(std::sync::Arc::from(bytes))
                }
                None => None,
            };
            MidiSynthSpec::YmfMidi(YmfMidiConfig {
                bank_id: opl_bank,
                num_chips: 4,
                custom_bank_bytes,
            })
        }
        MidiBackendId::Hardware => {
            return Err(anyhow::anyhow!(
                "hardware MIDI out cannot be rendered offline; select SoundFont or ymfmidi"
            ));
        }
    };
    Ok(MidiPlayback::open_with_spec(input, &spec, sample_rate)?)
}

fn estimated_frames(
    duration_secs: Option<f64>,
    max_frames: Option<u64>,
    sample_rate: u32,
) -> Option<u64> {
    let song_frames = duration_secs
        .filter(|secs| secs.is_finite() && *secs > 0.0)
        .map(|secs| (secs * f64::from(sample_rate)).round() as u64);
    match (song_frames, max_frames) {
        (Some(song), Some(cap)) => Some(song.min(cap)),
        (Some(song), None) => Some(song),
        (None, Some(cap)) => Some(cap),
        (None, None) => None,
    }
}

pub fn export_wav(
    config: &WavExportConfig,
    cancel: Option<&AtomicBool>,
    mut on_progress: impl FnMut(WavExportProgress),
) -> anyhow::Result<WavExportSummary> {
    let format = config.resolved_format();
    let effective_rate = format.effective_sample_rate(config.sample_rate);
    let max_frames = match config.max_duration {
        Some(secs) => {
            if !secs.is_finite() || secs <= 0.0 {
                anyhow::bail!("max duration must be a positive finite number of seconds");
            }
            Some((secs * f64::from(effective_rate)).round() as u64)
        }
        None => None,
    };

    if config.stems {
        let (channels, reentrant) = if is_chip_extension(&config.input) {
            let chip = ChipPlayback::open_file(&config.input, effective_rate, None, None)?;
            (chip.metadata().voice_count.clamp(1, 64), false)
        } else if is_midi_extension(&config.input) {
            (16, true)
        } else {
            let probe =
                Tracker::load_with_engine(&config.input, effective_rate, config.tracker_engine)?;
            let channels = probe.metadata().channels.clamp(1, 64);
            // The engine actually opened for this file decides reentrancy: the standalone
            // replayer backends are single-instance, so concurrent stems would hit `Busy`.
            let reentrant = matches!(
                probe.backend_id(),
                modtrak_audio_core::TrackerBackendId::OpenMpt
                    | modtrak_audio_core::TrackerBackendId::LibXmp
            );
            (channels, reentrant)
        };

        let is_dir = config.output.is_dir() || config.output.extension().is_none();
        if is_dir {
            fs::create_dir_all(&config.output)?;
        } else if let Some(parent) = config.output.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let stem_base = if is_dir {
            config
                .input
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("module")
        } else {
            config
                .output
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("stem")
        };
        let out_dir = if is_dir {
            config.output.as_path()
        } else {
            config.output.parent().unwrap_or_else(|| Path::new("."))
        };
        let ext = format.extension();

        let workers = if reentrant {
            std::thread::available_parallelism()
                .map_or(2, |n| n.get())
                .clamp(1, 4)
                .min(channels)
        } else {
            1
        };

        if workers <= 1 {
            let mut agg = WavExportSummary {
                total_frames: 0,
                sample_rate: effective_rate,
                data_bytes: 0,
            };
            for ch in 0..channels {
                let mut ch_cfg = config.clone();
                ch_cfg.stems = false;
                ch_cfg.output = out_dir.join(format!("{stem_base}_ch{:02}.{ext}", ch + 1));
                let res = export_wav_inner(&ch_cfg, max_frames, Some(ch), cancel, &mut on_progress);
                if res.is_err() {
                    let _ = fs::remove_file(&ch_cfg.output);
                    return res;
                }
                if let Ok(sum) = res {
                    agg.total_frames = agg.total_frames.max(sum.total_frames);
                    agg.data_bytes += sum.data_bytes;
                }
            }
            return Ok(agg);
        }

        let next_ch = AtomicUsize::new(0);
        let agg = Mutex::new(WavExportSummary {
            total_frames: 0,
            sample_rate: effective_rate,
            data_bytes: 0,
        });
        let first_err: Mutex<Option<anyhow::Error>> = Mutex::new(None);
        let stem_paths: Vec<PathBuf> = (0..channels)
            .map(|ch| out_dir.join(format!("{stem_base}_ch{:02}.{ext}", ch + 1)))
            .collect();
        std::thread::scope(|scope| {
            for _ in 0..workers {
                scope.spawn(|| {
                    loop {
                        if first_err.lock().is_ok_and(|g| g.is_some())
                            || cancel.is_some_and(|flag| flag.load(Ordering::Relaxed))
                        {
                            break;
                        }
                        let ch = next_ch.fetch_add(1, Ordering::Relaxed);
                        if ch >= channels {
                            break;
                        }
                        let mut ch_cfg = config.clone();
                        ch_cfg.stems = false;
                        ch_cfg.output = stem_paths[ch].clone();
                        match export_wav_inner(&ch_cfg, max_frames, Some(ch), cancel, &mut |_| {}) {
                            Ok(sum) => {
                                if let Ok(mut guard) = agg.lock() {
                                    guard.total_frames = guard.total_frames.max(sum.total_frames);
                                    guard.data_bytes += sum.data_bytes;
                                }
                            }
                            Err(err) => {
                                let _ = fs::remove_file(&ch_cfg.output);
                                if let Ok(mut guard) = first_err.lock()
                                    && guard.is_none()
                                {
                                    *guard = Some(err);
                                }
                                break;
                            }
                        }
                    }
                });
            }
        });
        if let Ok(mut guard) = first_err.lock()
            && let Some(err) = guard.take()
        {
            for path in &stem_paths {
                let _ = fs::remove_file(path);
            }
            return Err(err);
        }
        return Ok(agg.into_inner().unwrap_or(WavExportSummary {
            total_frames: 0,
            sample_rate: effective_rate,
            data_bytes: 0,
        }));
    }

    if config.all_subsongs {
        if config.output == Path::new("-") {
            anyhow::bail!("--all-subsongs cannot be used with stdout output (-o -)");
        }
        let subsong_count = if is_chip_extension(&config.input) {
            let chip = ChipPlayback::open_file(&config.input, effective_rate, None, None)?;
            chip.metadata().subsongs.len().max(1)
        } else if is_midi_extension(&config.input) {
            1
        } else {
            let song =
                Tracker::load_with_engine(&config.input, effective_rate, config.tracker_engine)?;
            song.metadata().subsongs.len().max(1)
        };
        let parent = config.output.parent().unwrap_or_else(|| Path::new("."));
        let stem = config
            .output
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("track");
        let ext = config
            .output
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or_else(|| config.resolved_format().extension());
        let mut agg = WavExportSummary {
            total_frames: 0,
            sample_rate: effective_rate,
            data_bytes: 0,
        };
        for sub in 0..subsong_count {
            if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                anyhow::bail!("Audio export cancelled");
            }
            let mut sub_cfg = config.clone();
            sub_cfg.all_subsongs = false;
            sub_cfg.subsong = sub;
            sub_cfg.output = parent.join(format!("{stem}_sub{:02}.{ext}", sub + 1));
            let summary = export_wav_inner(&sub_cfg, max_frames, None, cancel, &mut on_progress);
            if summary.is_err() {
                let _ = fs::remove_file(&sub_cfg.output);
            }
            let summary = summary?;
            agg.total_frames += summary.total_frames;
            agg.data_bytes += summary.data_bytes;
        }
        return Ok(agg);
    }

    let result = export_wav_inner(config, max_frames, None, cancel, &mut on_progress);
    if result.is_err() {
        let _ = fs::remove_file(&config.output);
    }
    result
}

pub fn rip_module_samples_with_sfz(
    input: &Path,
    output_dir: &Path,
    write_sfz: bool,
) -> anyhow::Result<Vec<PathBuf>> {
    let raw = crate::audio::read::read_bounded_regular(input, 64 * 1024 * 1024)?;
    #[cfg(feature = "backend-chip")]
    if modtrak_backend_chip::is_spc_bytes(&raw) {
        let samples = modtrak_backend_chip::extract_spc_brr_samples(&raw)
            .map_err(|e| anyhow::anyhow!("SPC BRR extraction failed: {e}"))?;
        if samples.is_empty() {
            anyhow::bail!("No decodable BRR samples found in {}", input.display());
        }
        fs::create_dir_all(output_dir)?;
        let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("spc");
        let mut written = Vec::with_capacity(samples.len());
        for smp in &samples {
            let out_path = output_dir.join(format!("{stem}_brr{:02x}.wav", smp.index));
            modtrak_audio_core::assets::write_sample_wav(smp, &out_path)?;
            written.push(out_path);
        }
        return Ok(written);
    }
    let fname = input.file_name().and_then(|s| s.to_str());
    let depacked = registry::depack_module_bytes(&raw, fname, 64 * 1024 * 1024);
    let bytes = depacked.as_deref().unwrap_or(&raw);
    let assets = registry::extract_module_assets(bytes)
        .ok_or_else(|| anyhow::anyhow!("Sample extraction unavailable for {}", input.display()))?;
    fs::create_dir_all(output_dir)?;
    let stem = input
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("module");
    let mut written = Vec::new();
    for smp in &assets.samples {
        if smp.pcm_mono.is_empty() {
            continue;
        }
        let out_path = output_dir.join(format!("{stem}_smp{:02}.wav", smp.index + 1));
        modtrak_audio_core::assets::write_sample_wav(smp, &out_path)?;
        written.push(out_path);
    }
    if write_sfz {
        let sfz_files = modtrak_audio_core::assets::write_sfz_instruments(&assets, stem, output_dir)?;
        written.extend(sfz_files);
    }
    Ok(written)
}

trait AudioSink {
    fn write_chunk(&mut self, left: &[f32], right: &[f32]) -> anyhow::Result<()>;
    fn finish(self: Box<Self>) -> anyhow::Result<u64>;
}

struct WavSink {
    writer: BufWriter<File>,
    bit_depth: WavBitDepth,
    dither_mode: modtrak_audio_core::DitherMode,
    dither: modtrak_audio_core::TpdfDither,
    data_bytes: u64,
}

impl WavSink {
    fn create(
        output: &Path,
        sample_rate: u32,
        bit_depth: WavBitDepth,
        dither_mode: modtrak_audio_core::DitherMode,
    ) -> anyhow::Result<Self> {
        let mut writer = BufWriter::new(File::create(output)?);
        write_wav_header(&mut writer, sample_rate, bit_depth, 0)?;
        Ok(Self {
            writer,
            bit_depth,
            dither_mode,
            dither: modtrak_audio_core::TpdfDither::default(),
            data_bytes: 0,
        })
    }
}

impl AudioSink for WavSink {
    fn write_chunk(&mut self, left: &[f32], right: &[f32]) -> anyhow::Result<()> {
        self.data_bytes += write_wav_samples(
            &mut self.writer,
            left,
            right,
            self.bit_depth,
            self.dither_mode,
            &mut self.dither,
        )?;
        if self.data_bytes > u64::from(u32::MAX - 36) {
            anyhow::bail!("WAV output exceeds 4 GiB RIFF limit");
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> anyhow::Result<u64> {
        self.writer.flush()?;
        let mut inner = self.writer.into_inner()?;
        let data_u32 = anyhow::Context::context(
            u32::try_from(self.data_bytes),
            "WAV output exceeds 4 GiB RIFF limit",
        )?;
        let riff_u32 = 36_u32.saturating_add(data_u32);
        inner.seek(SeekFrom::Start(4))?;
        inner.write_all(&riff_u32.to_le_bytes())?;
        inner.seek(SeekFrom::Start(40))?;
        inner.write_all(&data_u32.to_le_bytes())?;
        inner.flush()?;
        Ok(self.data_bytes)
    }
}

struct FlacSink {
    writer: BufWriter<File>,
    config: flacenc::error::Verified<FlacEncoderConfig>,
    stream: FlacStream,
    fb_ctx: (FlacFrameBuf, FlacContext),
    sample_rate: usize,
    block_size: usize,
    pending_i32: Vec<i32>,
    dither_mode: modtrak_audio_core::DitherMode,
    dither: modtrak_audio_core::TpdfDither,
    bytes_written: u64,
}

impl FlacSink {
    fn create(
        output: &Path,
        sample_rate: u32,
        dither_mode: modtrak_audio_core::DitherMode,
    ) -> anyhow::Result<Self> {
        let config = FlacEncoderConfig::default()
            .into_verified()
            .map_err(|(_, err)| anyhow::anyhow!("FLAC encoder config invalid: {err:?}"))?;
        let block_size = config.block_size.max(1);
        let rate = sample_rate as usize;
        let mut stream = FlacStream::new(rate, 2, 16)
            .map_err(|err| anyhow::anyhow!("FLAC stream init failed: {err:?}"))?;
        stream
            .stream_info_mut()
            .set_block_sizes(block_size, block_size)
            .map_err(|err| anyhow::anyhow!("FLAC block size setup failed: {err:?}"))?;
        let fb = FlacFrameBuf::with_size(2, block_size)
            .map_err(|err| anyhow::anyhow!("FLAC frame buffer init failed: {err:?}"))?;
        let ctx = FlacContext::new(16, 2);
        let mut header_sink = ByteSink::new();
        stream
            .write(&mut header_sink)
            .map_err(|err| anyhow::anyhow!("FLAC header encode failed: {err:?}"))?;
        let mut writer = BufWriter::new(File::create(output)?);
        writer.write_all(header_sink.as_slice())?;
        let bytes_written = header_sink.as_slice().len() as u64;
        Ok(Self {
            writer,
            config,
            stream,
            fb_ctx: (fb, ctx),
            sample_rate: rate,
            block_size,
            pending_i32: Vec::with_capacity(block_size * 4),
            dither_mode,
            dither: modtrak_audio_core::TpdfDither::default(),
            bytes_written,
        })
    }

    fn flush_block(&mut self, frame_count: usize) -> anyhow::Result<()> {
        if frame_count == 0 {
            return Ok(());
        }
        let sample_count = frame_count * 2;
        let mut source =
            FlacMemSource::from_samples(&self.pending_i32[..sample_count], 2, 16, self.sample_rate);
        source
            .read_samples(frame_count, &mut self.fb_ctx)
            .map_err(|err| anyhow::anyhow!("FLAC read_samples failed: {err:?}"))?;
        let frame_num = self
            .fb_ctx
            .1
            .current_frame_number()
            .ok_or_else(|| anyhow::anyhow!("FLAC frame count overflow"))?;
        let frame = flacenc::encode_fixed_size_frame(
            &self.config,
            &self.fb_ctx.0,
            frame_num,
            self.stream.stream_info(),
        )
        .map_err(|err| anyhow::anyhow!("FLAC frame encode failed: {err:?}"))?;
        let mut bs = ByteSink::new();
        frame
            .write(&mut bs)
            .map_err(|err| anyhow::anyhow!("FLAC frame write failed: {err:?}"))?;
        self.writer.write_all(bs.as_slice())?;
        self.bytes_written += bs.as_slice().len() as u64;
        self.pending_i32.drain(..sample_count);
        Ok(())
    }
}

impl AudioSink for FlacSink {
    fn write_chunk(&mut self, left: &[f32], right: &[f32]) -> anyhow::Result<()> {
        for (&l, &r) in left.iter().zip(right.iter()) {
            let li = i32::from(self.dither.quantize_i16(l, self.dither_mode));
            let ri = i32::from(self.dither.quantize_i16(r, self.dither_mode));
            self.pending_i32.push(li);
            self.pending_i32.push(ri);
        }
        while self.pending_i32.len() >= self.block_size * 2 {
            self.flush_block(self.block_size)?;
        }
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> anyhow::Result<u64> {
        let rem_frames = self.pending_i32.len() / 2;
        if rem_frames > 0 {
            self.flush_block(rem_frames)?;
        }
        let digest = self.fb_ctx.1.md5_digest();
        let total_samples = self.fb_ctx.1.total_samples();
        self.stream.stream_info_mut().set_md5_digest(&digest);
        self.stream
            .stream_info_mut()
            .set_total_samples(total_samples);
        let mut header_sink = ByteSink::new();
        self.stream
            .write(&mut header_sink)
            .map_err(|err| anyhow::anyhow!("FLAC final header encode failed: {err:?}"))?;
        self.writer.flush()?;
        let mut inner = self.writer.into_inner()?;
        inner.seek(SeekFrom::Start(0))?;
        inner.write_all(header_sink.as_slice())?;
        inner.flush()?;
        Ok(self.bytes_written)
    }
}

struct VorbisSink {
    encoder: VorbisEncoder<BufWriter<File>>,
}

impl VorbisSink {
    fn create(output: &Path, sample_rate: u32, quality: f32) -> anyhow::Result<Self> {
        let rate = NonZeroU32::new(sample_rate)
            .ok_or_else(|| anyhow::anyhow!("sample rate must be nonzero"))?;
        let channels =
            NonZeroU8::new(2).ok_or_else(|| anyhow::anyhow!("channel count must be nonzero"))?;
        let file = BufWriter::new(File::create(output)?);
        let target_quality = if quality.is_finite() {
            quality.clamp(-0.1, 1.0)
        } else {
            0.6
        };
        let encoder = VorbisBuilder::new(rate, channels, file)
            .bitrate_management_strategy(BitrateManagementStrategy::QualityVbr { target_quality })
            .build()
            .map_err(|err| anyhow::anyhow!("Ogg Vorbis encoder init failed: {err}"))?;
        Ok(Self { encoder })
    }
}

impl AudioSink for VorbisSink {
    fn write_chunk(&mut self, left: &[f32], right: &[f32]) -> anyhow::Result<()> {
        if left.is_empty() {
            return Ok(());
        }
        self.encoder
            .encode_audio_block([left, right])
            .map_err(|err| anyhow::anyhow!("Ogg Vorbis encode failed: {err}"))?;
        Ok(())
    }

    fn finish(self: Box<Self>) -> anyhow::Result<u64> {
        let mut writer = self
            .encoder
            .finish()
            .map_err(|err| anyhow::anyhow!("Ogg Vorbis finish failed: {err}"))?;
        writer.flush()?;
        Ok(writer.get_ref().metadata()?.len())
    }
}

const OPUS_FRAME_SAMPLES: usize = 960;

struct OpusSink {
    encoder: OpusEncoder,
    writer: OggOpusWriter<BufWriter<File>>,
    packet: Vec<u8>,
    pending: Vec<f32>,
}

impl OpusSink {
    fn create(output: &Path, bitrate_kbps: u32) -> anyhow::Result<Self> {
        let mut encoder = OpusEncoder::new(48_000, 2, OpusApplication::Audio)
            .map_err(|err| anyhow::anyhow!("Opus encoder init failed: {err}"))?;
        let kbps = bitrate_kbps.clamp(16, 510);
        encoder.bitrate_bps = (kbps * 1000) as i32;
        let head = OpusHead::for_encoder(&encoder, 48_000);
        let file = BufWriter::new(File::create(output)?);
        let writer = OggOpusWriter::new(file, head)
            .map_err(|err| anyhow::anyhow!("Ogg Opus header write failed: {err}"))?;
        Ok(Self {
            encoder,
            writer,
            packet: vec![0u8; MAX_PACKET_BYTES],
            pending: Vec::with_capacity(OPUS_FRAME_SAMPLES * 4),
        })
    }

    fn drain_full_frames(&mut self) -> anyhow::Result<()> {
        let block_len = OPUS_FRAME_SAMPLES * 2;
        while self.pending.len() >= block_len {
            let n = self
                .encoder
                .encode(
                    &self.pending[..block_len],
                    OPUS_FRAME_SAMPLES,
                    &mut self.packet,
                )
                .map_err(|err| anyhow::anyhow!("Opus frame encode failed: {err}"))?;
            self.writer
                .write_packet(&self.packet[..n])
                .map_err(|err| anyhow::anyhow!("Ogg Opus packet write failed: {err}"))?;
            self.pending.drain(..block_len);
        }
        Ok(())
    }
}

impl AudioSink for OpusSink {
    fn write_chunk(&mut self, left: &[f32], right: &[f32]) -> anyhow::Result<()> {
        for (&l, &r) in left.iter().zip(right.iter()) {
            self.pending.push(l);
            self.pending.push(r);
        }
        self.drain_full_frames()
    }

    fn finish(mut self: Box<Self>) -> anyhow::Result<u64> {
        if !self.pending.is_empty() {
            let block_len = OPUS_FRAME_SAMPLES * 2;
            self.pending.resize(block_len, 0.0);
            self.drain_full_frames()?;
        }
        let mut writer = self
            .writer
            .finish()
            .map_err(|err| anyhow::anyhow!("Ogg Opus finish failed: {err}"))?;
        writer.flush()?;
        Ok(writer.get_ref().metadata()?.len())
    }
}

struct RawPcmSink<W: Write> {
    writer: BufWriter<W>,
    bit_depth: WavBitDepth,
    dither_mode: modtrak_audio_core::DitherMode,
    dither: modtrak_audio_core::TpdfDither,
    bytes_written: u64,
}

impl<W: Write> RawPcmSink<W> {
    fn new(
        writer: W,
        bit_depth: WavBitDepth,
        dither_mode: modtrak_audio_core::DitherMode,
    ) -> Self {
        Self {
            writer: BufWriter::new(writer),
            bit_depth,
            dither_mode,
            dither: modtrak_audio_core::TpdfDither::default(),
            bytes_written: 0,
        }
    }
}

impl<W: Write + Send> AudioSink for RawPcmSink<W> {
    fn write_chunk(&mut self, left: &[f32], right: &[f32]) -> anyhow::Result<()> {
        self.bytes_written += write_wav_samples(
            &mut self.writer,
            left,
            right,
            self.bit_depth,
            self.dither_mode,
            &mut self.dither,
        )?;
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> anyhow::Result<u64> {
        self.writer.flush()?;
        Ok(self.bytes_written)
    }
}

fn create_sink(
    config: &WavExportConfig,
    effective_rate: u32,
) -> anyhow::Result<Box<dyn AudioSink>> {
    let dither_mode = config
        .dsp
        .as_ref()
        .map_or(modtrak_audio_core::DitherMode::Auto, |d| d.dither);
    let to_stdout = config.output == Path::new("-");
    if to_stdout {
        if config.stems {
            anyhow::bail!("--stems cannot be used with stdout output (-o -)");
        }
        return match config.resolved_format() {
            ExportFormat::Raw16 => Ok(Box::new(RawPcmSink::new(
                io::stdout(),
                WavBitDepth::Pcm16,
                dither_mode,
            ))),
            ExportFormat::Raw32f => Ok(Box::new(RawPcmSink::new(
                io::stdout(),
                WavBitDepth::Float32,
                dither_mode,
            ))),
            other => anyhow::bail!(
                "{} cannot stream to stdout (-o -); use --format raw16 or --format raw32f",
                other.label()
            ),
        };
    }
    match config.resolved_format() {
        ExportFormat::Wav16 => Ok(Box::new(WavSink::create(
            &config.output,
            effective_rate,
            WavBitDepth::Pcm16,
            dither_mode,
        )?)),
        ExportFormat::Wav32f => Ok(Box::new(WavSink::create(
            &config.output,
            effective_rate,
            WavBitDepth::Float32,
            dither_mode,
        )?)),
        ExportFormat::Flac => Ok(Box::new(FlacSink::create(
            &config.output,
            effective_rate,
            dither_mode,
        )?)),
        ExportFormat::OggVorbis => Ok(Box::new(VorbisSink::create(
            &config.output,
            effective_rate,
            config.vorbis_quality.unwrap_or(0.6),
        )?)),
        ExportFormat::Opus => Ok(Box::new(OpusSink::create(
            &config.output,
            config.opus_bitrate_kbps.unwrap_or(128),
        )?)),
        ExportFormat::Raw16 => Ok(Box::new(RawPcmSink::new(
            File::create(&config.output)?,
            WavBitDepth::Pcm16,
            dither_mode,
        ))),
        ExportFormat::Raw32f => Ok(Box::new(RawPcmSink::new(
            File::create(&config.output)?,
            WavBitDepth::Float32,
            dither_mode,
        ))),
    }
}

fn export_wav_inner(
    config: &WavExportConfig,
    max_frames: Option<u64>,
    solo_channel: Option<usize>,
    cancel: Option<&AtomicBool>,
    on_progress: &mut impl FnMut(WavExportProgress),
) -> anyhow::Result<WavExportSummary> {
    let effective_rate = config
        .resolved_format()
        .effective_sample_rate(config.sample_rate);
    let mut sink = create_sink(config, effective_rate)?;

    let mut total_frames = 0_u64;
    let mut left = [0.0_f32; CHUNK_FRAMES];
    let mut right = [0.0_f32; CHUNK_FRAMES];
    let mut last_reported_frames = 0_u64;
    let report_step = u64::from(effective_rate / 10).max(CHUNK_FRAMES as u64);

    let is_cancelled = || cancel.is_some_and(|flag| flag.load(Ordering::Relaxed));

    if is_chip_extension(&config.input) {
        let mut chip = ChipPlayback::open_file(&config.input, effective_rate, None, None)?;
        if config.subsong > 0 {
            let _ = chip.select_subsong(config.subsong);
        }
        if let Some(ch) = solo_channel {
            let voice_count = chip.metadata().voice_count.min(64);
            for v in 0..voice_count {
                chip.set_voice_mute(v, v != ch);
            }
        } else if config.mute_mask != 0 {
            let voice_count = chip.metadata().voice_count.min(64);
            for v in 0..voice_count {
                chip.set_voice_mute(v, (config.mute_mask & (1_u64 << v)) != 0);
            }
        }
        let default_cap = chip.duration_seconds().unwrap_or(180.0);
        let cap_frames = max_frames
            .or_else(|| Some((default_cap * f64::from(effective_rate)).round().max(1.0) as u64));
        let estimated = estimated_frames(Some(default_cap), cap_frames, effective_rate);
        on_progress(WavExportProgress {
            rendered_frames: 0,
            estimated_total_frames: estimated,
            sample_rate: effective_rate,
        });
        loop {
            if is_cancelled() {
                anyhow::bail!("Audio export cancelled");
            }
            let remaining = cap_frames.map_or(CHUNK_FRAMES, |cap| {
                cap.saturating_sub(total_frames).min(CHUNK_FRAMES as u64) as usize
            });
            if remaining == 0 {
                break;
            }
            let count = chip.render(&mut left, &mut right).min(remaining);
            if count == 0 {
                break;
            }
            total_frames += count as u64;
            sink.write_chunk(&left[..count], &right[..count])?;
            if total_frames.saturating_sub(last_reported_frames) >= report_step {
                last_reported_frames = total_frames;
                on_progress(WavExportProgress {
                    rendered_frames: total_frames,
                    estimated_total_frames: estimated,
                    sample_rate: effective_rate,
                });
            }
        }
    } else if is_midi_extension(&config.input) {
        let mut playback = open_offline_midi(
            &config.input,
            config.soundfont.as_deref(),
            config.midi_engine,
            config.opl_bank,
            config.custom_opl_bank.as_deref(),
            effective_rate,
        )?;
        if let Some(ch) = solo_channel.filter(|&c| c < 16) {
            playback.set_muted_mask(!(1_u16 << ch));
        } else if config.mute_mask != 0 {
            playback.set_muted_mask((config.mute_mask & 0xFFFF) as u16);
        }
        let estimated = estimated_frames(
            Some(playback.duration_seconds() + 2.0),
            max_frames,
            effective_rate,
        );
        on_progress(WavExportProgress {
            rendered_frames: 0,
            estimated_total_frames: estimated,
            sample_rate: effective_rate,
        });
        while !playback.is_ended() {
            if is_cancelled() {
                anyhow::bail!("Audio export cancelled");
            }
            let remaining = max_frames.map_or(CHUNK_FRAMES, |cap| {
                cap.saturating_sub(total_frames).min(CHUNK_FRAMES as u64) as usize
            });
            if remaining == 0 {
                break;
            }
            let count = playback.render(&mut left[..remaining], &mut right[..remaining])?;
            if count == 0 {
                break;
            }
            total_frames += count as u64;
            sink.write_chunk(&left[..count], &right[..count])?;
            if total_frames.saturating_sub(last_reported_frames) >= report_step {
                last_reported_frames = total_frames;
                on_progress(WavExportProgress {
                    rendered_frames: total_frames,
                    estimated_total_frames: estimated,
                    sample_rate: effective_rate,
                });
            }
        }
    } else {
        let mut song =
            Tracker::load_with_engine(&config.input, effective_rate, config.tracker_engine)?;
        if config.subsong > 0 {
            song.select_subsong(config.subsong)?;
        }
        let _ = song.set_repeat_count(config.loop_count);
        let mut mix = modtrak_audio_core::tracker::LiveMixState::default();
        if let Some(ref dsp) = config.dsp {
            mix.dsp = dsp.clone();
        }
        if let Some(ch) = solo_channel.filter(|&c| c < 64) {
            mix.solo_mask = 1_u64 << ch;
        } else if config.mute_mask != 0 {
            for (ch, slot) in mix.channels.iter_mut().enumerate().take(64) {
                if (config.mute_mask & (1_u64 << ch)) != 0 {
                    slot.muted = true;
                }
            }
        }
        song.apply_live_mix(&mix);
        if let Some((start_ord, _)) = config.order_range {
            let _ = song.seek_order_row(start_ord, 0);
        }
        let estimated = estimated_frames(song.duration_seconds(), max_frames, effective_rate);
        on_progress(WavExportProgress {
            rendered_frames: 0,
            estimated_total_frames: estimated,
            sample_rate: effective_rate,
        });
        let mut prev_l = [0.0_f32; CHUNK_FRAMES];
        let mut prev_r = [0.0_f32; CHUNK_FRAMES];
        let mut prev_count = 0usize;
        let fadeout_frames = config
            .fadeout_secs
            .filter(|s| s.is_finite() && *s > 0.0)
            .map(|s| (s * f64::from(effective_rate)).round() as u64);
        loop {
            if is_cancelled() {
                anyhow::bail!("Audio export cancelled");
            }
            if let Some((_, end_ord)) = config.order_range {
                let ord = song.position().order;
                if ord >= 0 && (ord as usize) > end_ord {
                    if prev_count > 0 {
                        sink.write_chunk(&prev_l[..prev_count], &prev_r[..prev_count])?;
                    }
                    break;
                }
            }
            let remaining = max_frames.map_or(CHUNK_FRAMES, |cap| {
                cap.saturating_sub(total_frames).min(CHUNK_FRAMES as u64) as usize
            });
            let count = if remaining == 0 {
                0
            } else {
                song.render(&mut left, &mut right).min(remaining)
            };
            if count == 0 {
                if prev_count > 0 {
                    let fade = prev_count.min((effective_rate / 200).max(1) as usize);
                    let start = prev_count - fade;
                    for i in 0..fade {
                        let gain = (fade - 1 - i) as f32 / fade as f32;
                        prev_l[start + i] *= gain;
                        prev_r[start + i] *= gain;
                    }
                    sink.write_chunk(&prev_l[..prev_count], &prev_r[..prev_count])?;
                }
                break;
            }
            if let (Some(max_f), Some(fade_f)) = (max_frames, fadeout_frames) {
                let fade_start = max_f.saturating_sub(fade_f);
                if total_frames + count as u64 > fade_start && fade_f > 0 {
                    for i in 0..count {
                        let frame_idx = total_frames + i as u64;
                        if frame_idx >= fade_start {
                            let rem = max_f.saturating_sub(frame_idx) as f32;
                            let gain = (rem / fade_f as f32).clamp(0.0, 1.0);
                            left[i] *= gain;
                            right[i] *= gain;
                        }
                    }
                }
            }
            if prev_count > 0 {
                sink.write_chunk(&prev_l[..prev_count], &prev_r[..prev_count])?;
            }
            prev_l[..count].copy_from_slice(&left[..count]);
            prev_r[..count].copy_from_slice(&right[..count]);
            prev_count = count;
            total_frames += count as u64;
            if total_frames.saturating_sub(last_reported_frames) >= report_step {
                last_reported_frames = total_frames;
                on_progress(WavExportProgress {
                    rendered_frames: total_frames,
                    estimated_total_frames: estimated,
                    sample_rate: effective_rate,
                });
            }
        }
    }

    let data_bytes = sink.finish()?;
    Ok(WavExportSummary {
        total_frames,
        sample_rate: effective_rate,
        data_bytes,
    })
}

/// Formats a frame offset into standard CDDA CUE `MM:SS:FF` (75 frames/sec).
pub fn format_cue_timestamp(frames: u64, sample_rate: u32) -> String {
    let sr = u64::from(sample_rate.max(1));
    let total_cdda_frames = (frames.saturating_mul(75)) / sr;
    let ff = total_cdda_frames % 75;
    let total_secs = total_cdda_frames / 75;
    let ss = total_secs % 60;
    let mm = total_secs / 60;
    format!("{mm:02}:{ss:02}:{ff:02}")
}

/// Render an ordered list of `(path, title)` tracks into one gapless mixtape file plus a `.cue` sheet.
pub fn export_playlist_mixtape(
    playlist_name: &str,
    tracks: &[(PathBuf, String)],
    template: &WavExportConfig,
    cue_path: &Path,
) -> anyhow::Result<WavExportSummary> {
    if tracks.is_empty() {
        anyhow::bail!("playlist '{playlist_name}' has no playable tracks");
    }
    let effective_rate = template
        .resolved_format()
        .effective_sample_rate(template.sample_rate);
    let mut sink = create_sink(template, effective_rate)?;
    let mut left = [0.0_f32; CHUNK_FRAMES];
    let mut right = [0.0_f32; CHUNK_FRAMES];
    let mut total_frames = 0_u64;
    let mut cue_entries: Vec<(String, u64)> = Vec::with_capacity(tracks.len());

    for (path, title) in tracks {
        cue_entries.push((title.clone(), total_frames));
        if is_chip_extension(path) {
            let mut chip = ChipPlayback::open_file(path, effective_rate, None, None)?;
            loop {
                let count = chip.render(&mut left, &mut right);
                if count == 0 {
                    break;
                }
                sink.write_chunk(&left[..count], &right[..count])?;
                total_frames += count as u64;
            }
        } else if is_midi_extension(path) {
            let mut playback = open_offline_midi(
                path,
                template.soundfont.as_deref(),
                template.midi_engine,
                template.opl_bank,
                template.custom_opl_bank.as_deref(),
                effective_rate,
            )?;
            while !playback.is_ended() {
                let count = playback.render(&mut left, &mut right)?;
                if count == 0 {
                    break;
                }
                sink.write_chunk(&left[..count], &right[..count])?;
                total_frames += count as u64;
            }
        } else {
            let mut song = Tracker::load_with_engine(path, effective_rate, template.tracker_engine)?;
            let _ = song.set_repeat_count(0);
            if let Some(ref dsp) = template.dsp {
                let mix = modtrak_audio_core::tracker::LiveMixState {
                    dsp: dsp.clone(),
                    ..Default::default()
                };
                song.apply_live_mix(&mix);
            }
            loop {
                let count = song.render(&mut left, &mut right);
                if count == 0 {
                    break;
                }
                sink.write_chunk(&left[..count], &right[..count])?;
                total_frames += count as u64;
            }
        }
    }

    let data_bytes = sink.finish()?;
    let audio_filename = template
        .output
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("mixtape.wav");
    let file_type = match template.resolved_format() {
        ExportFormat::Wav16 | ExportFormat::Wav32f => "WAVE",
        _ => "BINARY",
    };
    let mut cue = String::new();
    let esc = |s: &str| s.replace('"', "'");
    let _ = std::fmt::Write::write_fmt(
        &mut cue,
        format_args!(
            "TITLE \"{}\"\nFILE \"{}\" {file_type}\n",
            esc(playlist_name),
            esc(audio_filename)
        ),
    );
    for (idx, (title, start_frame)) in cue_entries.iter().enumerate() {
        let ts = format_cue_timestamp(*start_frame, effective_rate);
        let _ = std::fmt::Write::write_fmt(
            &mut cue,
            format_args!(
                "  TRACK {:02} AUDIO\n    TITLE \"{}\"\n    INDEX 01 {ts}\n",
                idx + 1,
                esc(title)
            ),
        );
    }
    fs::write(cue_path, cue)?;
    Ok(WavExportSummary {
        total_frames,
        sample_rate: effective_rate,
        data_bytes,
    })
}

/// Lock-free post-DSP live WAV recorder backed by a dedicated writer thread.
pub struct LiveRecorder {
    tx: std::sync::mpsc::SyncSender<Vec<[f32; 2]>>,
    handle: Option<std::thread::JoinHandle<io::Result<u64>>>,
}

impl LiveRecorder {
    pub fn start(path: PathBuf, sample_rate: u32) -> io::Result<Self> {
        let file = File::create(&path)?;
        let mut writer = BufWriter::new(file);
        write_wav_header(&mut writer, sample_rate, WavBitDepth::Pcm16, 0)?;
        let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<[f32; 2]>>(128);
        let handle = std::thread::Builder::new()
            .name("modtrak-rec".to_owned())
            .spawn(move || -> io::Result<u64> {
                let mut dither = modtrak_audio_core::TpdfDither::default();
                let mut data_bytes = 0_u64;
                let mut raw = Vec::with_capacity(CHUNK_FRAMES * 4);
                while let Ok(frames) = rx.recv() {
                    raw.clear();
                    for [l, r] in frames {
                        let li = dither.quantize_i16(l, modtrak_audio_core::DitherMode::Auto);
                        let ri = dither.quantize_i16(r, modtrak_audio_core::DitherMode::Auto);
                        raw.extend_from_slice(&li.to_le_bytes());
                        raw.extend_from_slice(&ri.to_le_bytes());
                    }
                    if data_bytes.saturating_add(raw.len() as u64) > u64::from(u32::MAX - 36) {
                        break;
                    }
                    writer.write_all(&raw)?;
                    data_bytes += raw.len() as u64;
                }
                writer.flush()?;
                let mut inner = writer.into_inner()?;
                let data_u32 = u32::try_from(data_bytes).unwrap_or(u32::MAX - 36);
                let riff_u32 = 36_u32.saturating_add(data_u32);
                inner.seek(SeekFrom::Start(4))?;
                inner.write_all(&riff_u32.to_le_bytes())?;
                inner.seek(SeekFrom::Start(40))?;
                inner.write_all(&data_u32.to_le_bytes())?;
                inner.flush()?;
                Ok(data_bytes)
            })?;
        Ok(Self {
            tx,
            handle: Some(handle),
        })
    }

    pub fn push_planar(&self, left: &[f32], right: &[f32]) {
        let n = left.len().min(right.len());
        if n == 0 {
            return;
        }
        let mut buf = Vec::with_capacity(n);
        for (&l, &r) in left[..n].iter().zip(&right[..n]) {
            buf.push([l, r]);
        }
        let _ = self.tx.try_send(buf);
    }

    pub fn finish(mut self) -> io::Result<u64> {
        drop(self.tx);
        if let Some(handle) = self.handle.take() {
            match handle.join() {
                Ok(res) => res,
                Err(_) => Err(io::Error::other("recorder thread panicked")),
            }
        } else {
            Ok(0)
        }
    }
}

/// Measure integrated LUFS and sample peak (dBFS) for a tracker module (bounded at 90s).
pub fn measure_file_loudness(
    input: &Path,
    tracker_engine: TrackerEngineChoice,
    sample_rate: u32,
) -> anyhow::Result<(f64, f64)> {
    let rate = sample_rate.clamp(16_000, 96_000);
    let mut song = Tracker::load_with_engine(input, rate, tracker_engine)?;
    let _ = song.set_repeat_count(0);
    let mut meter = modtrak_audio_core::EbuR128Meter::new(rate);
    let mut left = [0.0_f32; CHUNK_FRAMES];
    let mut right = [0.0_f32; CHUNK_FRAMES];
    let max_frames = u64::from(rate) * 90;
    let mut total = 0_u64;
    loop {
        if total >= max_frames {
            break;
        }
        let count = song.render(&mut left, &mut right);
        if count == 0 {
            break;
        }
        meter.feed_stereo(&left[..count], &right[..count]);
        total += count as u64;
    }
    Ok(meter.finish())
}

/// Fast cancellable background peak-envelope scan for tracker modules (16 kHz, capped at 10 min).
pub fn scan_tracker_waveform(
    input: &Path,
    tracker_engine: TrackerEngineChoice,
    subsong: usize,
    duration_secs: f64,
    buckets: usize,
    cancel: &std::sync::atomic::AtomicBool,
) -> Option<Vec<u8>> {
    if buckets == 0 || !duration_secs.is_finite() || duration_secs <= 0.0 || duration_secs > 600.0 {
        return None;
    }
    let rate = 16_000_u32;
    // Authentic C replayers (pt2/ft2/st3/it2) are single-instance and locked by live playback;
    // scan with a reentrant multi-instance engine so background waveform analysis never contends.
    let scan_engine = match tracker_engine {
        TrackerEngineChoice::LibXmp if cfg!(feature = "backend-xmp") => TrackerEngineChoice::LibXmp,
        _ if cfg!(feature = "backend-openmpt") => TrackerEngineChoice::OpenMpt,
        _ if cfg!(feature = "backend-xmp") => TrackerEngineChoice::LibXmp,
        other => other,
    };
    let mut song = Tracker::load_with_engine(input, rate, scan_engine).ok()?;
    if subsong > 0 {
        let _ = song.select_subsong(subsong);
    }
    let _ = song.set_repeat_count(0);
    let total_frames = ((duration_secs * f64::from(rate)).round() as u64).max(1);
    let mut peaks = vec![0.0_f32; buckets];
    let mut left = [0.0_f32; CHUNK_FRAMES];
    let mut right = [0.0_f32; CHUNK_FRAMES];
    let mut frame_pos = 0_u64;
    let mut global_peak = 0.0_f32;
    while frame_pos < total_frames {
        if cancel.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        let count = song.render(&mut left, &mut right);
        if count == 0 {
            break;
        }
        let mut chunk_peak = 0.0_f32;
        for i in 0..count {
            chunk_peak = chunk_peak.max(left[i].abs()).max(right[i].abs());
        }
        let b0 = ((frame_pos as u128 * buckets as u128) / total_frames as u128)
            .min((buckets - 1) as u128) as usize;
        let b1 = (((frame_pos + count as u64).saturating_sub(1) as u128 * buckets as u128)
            / total_frames as u128)
            .min((buckets - 1) as u128) as usize;
        for slot in &mut peaks[b0..=b1] {
            if chunk_peak > *slot {
                *slot = chunk_peak;
            }
        }
        global_peak = global_peak.max(chunk_peak);
        frame_pos = frame_pos.saturating_add(count as u64);
    }
    if cancel.load(std::sync::atomic::Ordering::Relaxed) || global_peak <= 1e-6 {
        return None;
    }
    let norm = 1.0 / global_peak.max(0.25);
    Some(
        peaks
            .into_iter()
            .map(|p| ((p * norm).clamp(0.0, 1.0) * 255.0).round() as u8)
            .collect(),
    )
}

#[cfg(test)]
mod mixtape_tests {
    use super::*;

    #[test]
    fn cue_timestamp_formats_mm_ss_ff() {
        assert_eq!(format_cue_timestamp(0, 48_000), "00:00:00");
        assert_eq!(format_cue_timestamp(48_000 * 65, 48_000), "01:05:00");
        assert_eq!(format_cue_timestamp(48_000 / 2, 48_000), "00:00:37");
    }

    #[test]
    fn live_recorder_writes_valid_wav_header() {
        let path = std::env::temp_dir().join(format!("modtrak_rec_test_{}.wav", std::process::id()));
        let rec = LiveRecorder::start(path.clone(), 48_000);
        assert!(rec.is_ok());
        if let Ok(rec) = rec {
            rec.push_planar(&[0.25, -0.25, 0.5, -0.5], &[0.1, -0.1, 0.2, -0.2]);
            let bytes = rec.finish().unwrap_or(0);
            assert_eq!(bytes, 16);
            let data = std::fs::read(&path).unwrap_or_default();
            assert_eq!(&data[0..4], b"RIFF");
            assert_eq!(&data[8..12], b"WAVE");
            assert_eq!(data.len(), 44 + 16);
        }
        let _ = std::fs::remove_file(&path);
    }
}
