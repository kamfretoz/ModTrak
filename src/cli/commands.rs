use std::{
    env,
    fmt::Write as _,
    io,
    path::{Path, PathBuf},
};

use clap::CommandFactory;

use crate::{
    audio::midi::smf::{self, MIDI_LIMIT},
    audio::{
        ChipMetadata, MidiEngineChoice, TrackerEngineChoice,
        chip::ChipPlayback,
        export::{
            ExportFormat, WavBitDepth, WavExportConfig, export_wav,
            open_offline_midi as open_cli_midi,
        },
        output, read, registry,
        tracker::{CHUNK_FRAMES, Tracker},
    },
    library::import::{is_chip_extension, is_midi_extension},
    persistence,
    platform::ipc::{self, IpcCommand},
};

use super::{BitDepthArg, Cli, Command, ExportFormatArg, PlaylistCommand, ShellArg};

const TRACKER_LIMIT: u64 = 64 * 1024 * 1024;
const BANK_LIMIT: u64 = 512 * 1024 * 1024;

fn load_cli_settings_defaults() -> persistence::Settings {
    persistence::locations()
        .and_then(|(config_dir, _)| {
            persistence::load_settings(&config_dir.join("settings.toml")).ok()
        })
        .unwrap_or_default()
}

pub fn execute(command: Command) -> anyhow::Result<()> {
    match command {
        Command::Info {
            files,
            samples,
            instruments,
            tracker_engine,
            json,
        } => {
            let cfg = load_cli_settings_defaults();
            cmd_info(
                &files,
                samples,
                instruments,
                tracker_engine.map_or(cfg.tracker_engine, Into::into),
                json,
            )
        }
        Command::Probe {
            file,
            soundfont,
            tracker_engine,
            midi_engine,
            opl_bank,
            opl_bank_file,
            sample_rate,
            json,
        } => {
            let cfg = load_cli_settings_defaults();
            let sf = soundfont.or_else(|| {
                cfg.soundfont
                    .as_ref()
                    .and_then(|np| np.on_host(None).ok().flatten())
                    .filter(|p| p.is_file())
            });
            let custom_opl = opl_bank_file.or_else(|| {
                cfg.custom_opl_bank
                    .as_ref()
                    .and_then(|np| np.on_host(None).ok().flatten())
                    .filter(|p| p.is_file())
            });
            cmd_probe(
                &file,
                sf.as_deref(),
                tracker_engine.map_or(cfg.tracker_engine, Into::into),
                midi_engine.map_or(cfg.midi_engine, Into::into),
                opl_bank.unwrap_or(cfg.opl_bank),
                custom_opl.as_deref(),
                sample_rate,
                json,
            )
        }
        Command::Playlist { action } => cmd_playlist(action),
        Command::Paths { json } => cmd_paths(json),
        Command::Devices { json } => cmd_devices(json),
        Command::Render {
            inputs,
            output,
            recursive,
            jobs,
            soundfont,
            tracker_engine,
            midi_engine,
            opl_bank,
            opl_bank_file,
            sample_rate,
            subsong,
            all_subsongs,
            mute_mask,
            bit_depth,
            format,
            quality,
            bitrate,
            max_duration,
            stems,
            order_range,
            loop_count,
            fadeout,
            stereo_separation,
        } => {
            let cfg = load_cli_settings_defaults();
            let sf = soundfont.or_else(|| {
                cfg.soundfont
                    .as_ref()
                    .and_then(|np| np.on_host(None).ok().flatten())
                    .filter(|p| p.is_file())
            });
            let custom_opl = opl_bank_file.or_else(|| {
                cfg.custom_opl_bank
                    .as_ref()
                    .and_then(|np| np.on_host(None).ok().flatten())
                    .filter(|p| p.is_file())
            });
            let parsed_range = order_range.as_deref().map(parse_order_range).transpose()?;
            let parsed_mute_mask = mute_mask
                .as_deref()
                .map(parse_mute_mask)
                .transpose()?
                .unwrap_or(0);
            let mut dsp = cfg.tracker_dsp;
            if let Some(sep) = stereo_separation {
                dsp.stereo_separation = sep;
            }
            let is_stdout = output == Path::new("-");
            let batch_mode = inputs.len() > 1 || inputs.first().is_some_and(|p| p.is_dir());
            let resolved_format = format
                .map(ExportFormat::from)
                .or({
                    if is_stdout {
                        Some(match bit_depth {
                            BitDepthArg::Float32 => ExportFormat::Raw32f,
                            BitDepthArg::Pcm16 => ExportFormat::Raw16,
                        })
                    } else {
                        None
                    }
                })
                .or_else(|| (bit_depth == BitDepthArg::Float32).then_some(ExportFormat::Wav32f))
                .or_else(|| {
                    (!batch_mode)
                        .then(|| ExportFormat::from_extension(&output))
                        .flatten()
                })
                .unwrap_or(ExportFormat::Wav16);
            let template = WavExportConfig {
                input: PathBuf::new(),
                output: output.clone(),
                soundfont: sf,
                tracker_engine: tracker_engine.map_or(cfg.tracker_engine, Into::into),
                midi_engine: midi_engine.map_or(cfg.midi_engine, Into::into),
                opl_bank: opl_bank.unwrap_or(cfg.opl_bank),
                custom_opl_bank: custom_opl,
                sample_rate,
                subsong,
                all_subsongs,
                mute_mask: parsed_mute_mask,
                bit_depth: resolved_format.as_bit_depth(),
                max_duration,
                stems,
                order_range: parsed_range,
                loop_count,
                fadeout_secs: fadeout,
                dsp: Some(dsp),
                format: Some(resolved_format),
                vorbis_quality: quality,
                opus_bitrate_kbps: bitrate,
            };
            if batch_mode {
                cmd_render_batch(&inputs, &output, recursive, jobs, &template)
            } else {
                let mut single = template;
                single.input = inputs
                    .into_iter()
                    .next()
                    .ok_or_else(|| anyhow::anyhow!("missing input path"))?;
                cmd_render(&single)
            }
        }
        Command::Rip { input, output, sfz } => {
            let written = crate::audio::export::rip_module_samples_with_sfz(&input, &output, sfz)?;
            println!(
                "Extracted {} file(s) to {}",
                written.len(),
                output.display()
            );
            Ok(())
        }
        Command::DumpPatterns {
            file,
            order,
            tracker_engine,
            json,
        } => {
            let cfg = load_cli_settings_defaults();
            cmd_dump_patterns(
                &file,
                order,
                tracker_engine.map_or(cfg.tracker_engine, Into::into),
                json,
            )
        }
        Command::Completions { shell } => {
            cmd_completions(shell);
            Ok(())
        }
        Command::Play => send_remote(IpcCommand::Play),
        Command::Pause => send_remote(IpcCommand::Pause),
        Command::Stop => send_remote(IpcCommand::Stop),
        Command::Next => send_remote(IpcCommand::Next),
        Command::Prev => send_remote(IpcCommand::Prev),
        Command::Seek { target } => send_remote(IpcCommand::Seek(target)),
        Command::Volume { value } => send_remote(IpcCommand::Volume(value)),
        Command::Mute { state } => send_remote(IpcCommand::Mute(state.map(Into::into))),
        Command::Repeat { mode } => send_remote(IpcCommand::Repeat(mode.into())),
        Command::Shuffle { state } => send_remote(IpcCommand::Shuffle(state.map(Into::into))),
        Command::Subsong { target } => send_remote(IpcCommand::Subsong(target)),
        Command::Enqueue { paths } => {
            let cwd = env::current_dir()?;
            let resolved = paths
                .into_iter()
                .map(|p| if p.is_absolute() { p } else { cwd.join(p) })
                .collect();
            send_remote(IpcCommand::Enqueue(resolved))
        }
        Command::Status { json } => send_remote(IpcCommand::Status { json }),
        Command::Watch { json, interval_ms } => cmd_watch(json, interval_ms),
        Command::Diff {
            file,
            engine_a,
            engine_b,
            seconds,
            sample_rate,
            output,
            json,
        } => cmd_diff(
            &file,
            engine_a.into(),
            engine_b.into(),
            seconds,
            sample_rate,
            output.as_deref(),
            json,
        ),
        Command::ExportMidi {
            file,
            output,
            tracker_engine,
        } => {
            let cfg = load_cli_settings_defaults();
            cmd_export_midi(
                &file,
                &output,
                tracker_engine.map_or(cfg.tracker_engine, Into::into),
            )
        }
        Command::RenderVideo {
            file,
            output,
            width,
            height,
            fps,
            seconds,
        } => cmd_render_video(&file, &output, width, height, fps, seconds),
        Command::Quit => send_remote(IpcCommand::Quit),
    }
}

fn send_remote(cmd: IpcCommand) -> anyhow::Result<()> {
    let reply = ipc::send_command(&cmd).map_err(io::Error::other)?;
    if !reply.is_empty() {
        println!("{reply}");
    }
    Ok(())
}

fn cmd_watch(json: bool, interval_ms: u64) -> anyhow::Result<()> {
    use std::io::Write as _;
    let mut last_payload: Option<String> = None;
    let sleep_dur = std::time::Duration::from_millis(interval_ms.clamp(50, 5000));
    let mut stdout = io::stdout().lock();
    loop {
        match ipc::send_command(&IpcCommand::Status { json }) {
            Ok(reply) => {
                if last_payload.as_deref() != Some(reply.as_str()) {
                    if writeln!(stdout, "{reply}").is_err() || stdout.flush().is_err() {
                        break;
                    }
                    last_payload = Some(reply);
                }
            }
            Err(_) => {
                if last_payload.is_some() {
                    break;
                }
                return Err(io::Error::other("no active ModTrak instance").into());
            }
        }
        std::thread::sleep(sleep_dur);
    }
    Ok(())
}

fn cmd_completions(shell: ShellArg) {
    let mut cmd = Cli::command();
    clap_complete::generate(
        clap_complete::Shell::from(shell),
        &mut cmd,
        "modtrak",
        &mut io::stdout(),
    );
}

impl From<BitDepthArg> for WavBitDepth {
    fn from(value: BitDepthArg) -> Self {
        match value {
            BitDepthArg::Pcm16 => Self::Pcm16,
            BitDepthArg::Float32 => Self::Float32,
        }
    }
}

impl From<ExportFormatArg> for ExportFormat {
    fn from(value: ExportFormatArg) -> Self {
        match value {
            ExportFormatArg::Wav => Self::Wav16,
            ExportFormatArg::Wav32 => Self::Wav32f,
            ExportFormatArg::Flac => Self::Flac,
            ExportFormatArg::Ogg => Self::OggVorbis,
            ExportFormatArg::Opus => Self::Opus,
            ExportFormatArg::Raw16 => Self::Raw16,
            ExportFormatArg::Raw32f => Self::Raw32f,
        }
    }
}

fn parse_order_range(spec: &str) -> anyhow::Result<(usize, usize)> {
    let (a, b) = spec
        .split_once("..")
        .ok_or_else(|| anyhow::anyhow!("order-range must be START..END (got {spec:?})"))?;
    let start: usize = a.trim().parse()?;
    let end: usize = b.trim().parse()?;
    if end < start {
        anyhow::bail!("order-range end ({end}) must be >= start ({start})");
    }
    Ok((start, end))
}

fn cmd_render(config: &WavExportConfig) -> anyhow::Result<()> {
    let summary = export_wav(config, None, |_| {})?;
    let secs = summary.total_frames as f64 / f64::from(summary.sample_rate);
    if config.output == Path::new("-") {
        eprintln!(
            "Rendered {} frames ({secs:.2}s) at {} Hz to stdout",
            summary.total_frames, summary.sample_rate
        );
    } else {
        println!(
            "Rendered {} frames ({secs:.2}s) at {} Hz to {}",
            summary.total_frames,
            summary.sample_rate,
            config.output.display(),
        );
    }
    Ok(())
}

fn collect_batch_inputs(inputs: &[PathBuf], recursive: bool) -> anyhow::Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    for path in inputs {
        if path.is_dir() {
            if recursive {
                for entry in walkdir::WalkDir::new(path).follow_links(false) {
                    let entry = entry?;
                    if entry.file_type().is_file()
                        && crate::library::import::is_supported_extension(entry.path())
                    {
                        files.push(entry.into_path());
                    }
                }
            } else {
                for entry in std::fs::read_dir(path)? {
                    let entry = entry?;
                    let p = entry.path();
                    if p.is_file() && crate::library::import::is_supported_extension(&p) {
                        files.push(p);
                    }
                }
            }
        } else {
            files.push(path.clone());
        }
    }
    files.sort();
    files.dedup();
    Ok(files)
}

fn cmd_render_batch(
    inputs: &[PathBuf],
    out_dir: &Path,
    recursive: bool,
    jobs: Option<usize>,
    template: &WavExportConfig,
) -> anyhow::Result<()> {
    if out_dir == Path::new("-") {
        anyhow::bail!("batch render requires an output directory, not stdout (-)");
    }
    let files = collect_batch_inputs(inputs, recursive)?;
    if files.is_empty() {
        anyhow::bail!("no playable files found in input paths");
    }
    std::fs::create_dir_all(out_dir)?;
    let ext = template.resolved_format().extension();
    let workers = jobs
        .unwrap_or_else(|| {
            std::thread::available_parallelism()
                .map(std::num::NonZeroUsize::get)
                .unwrap_or(1)
        })
        .clamp(1, 32)
        .min(files.len());
    let next_idx = std::sync::atomic::AtomicUsize::new(0);
    type BatchItemResult = Result<(PathBuf, u64), (PathBuf, String)>;
    let results: std::sync::Mutex<Vec<BatchItemResult>> =
        std::sync::Mutex::new(Vec::with_capacity(files.len()));

    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| {
                loop {
                    let idx = next_idx.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let Some(input) = files.get(idx) else {
                        break;
                    };
                    let stem = input
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("track");
                    let out_path = out_dir.join(format!("{stem}.{ext}"));
                    let mut cfg = template.clone();
                    cfg.input = input.clone();
                    cfg.output = out_path.clone();
                    let res = export_wav(&cfg, None, |_| {})
                        .map(|s| (out_path, s.total_frames))
                        .map_err(|e| (input.clone(), e.to_string()));
                    if let Ok(mut guard) = results.lock() {
                        guard.push(res);
                    }
                }
            });
        }
    });

    let results = results.into_inner().map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut ok_count = 0usize;
    let mut failures = Vec::new();
    for res in results {
        match res {
            Ok((out, frames)) => {
                ok_count += 1;
                println!("Rendered {frames} frames to {}", out.display());
            }
            Err((inp, err)) => {
                failures.push(format!("{}: {err}", inp.display()));
            }
        }
    }
    if !failures.is_empty() {
        anyhow::bail!(
            "batch render completed {ok_count}/{} files; failures:\n{}",
            files.len(),
            failures.join("\n")
        );
    }
    println!("Batch rendered {ok_count} file(s) to {}", out_dir.display());
    Ok(())
}

fn json_str(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn json_str_array(items: &[String]) -> String {
    let inner: Vec<String> = items.iter().map(|item| json_str(item)).collect();
    format!("[{}]", inner.join(","))
}

fn is_soundfont_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("sf2") || ext.eq_ignore_ascii_case("sf3"))
}

fn format_duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "--:--".to_owned();
    }
    let total = seconds.round() as u64;
    format!("{:02}:{:02} ({seconds:.2}s)", total / 60, total % 60)
}

enum FileInfo {
    Tracker {
        path: String,
        title: String,
        format: String,
        duration_seconds: Option<f64>,
        channels: usize,
        patterns: usize,
        orders: usize,
        subsongs: Vec<String>,
        samples: Vec<String>,
        instruments: Vec<String>,
    },
    Midi {
        path: String,
        format: u16,
        tracks: usize,
        ppqn: u16,
        duration_seconds: f64,
        events: usize,
        channels: Vec<u8>,
    },
    SoundFont {
        path: String,
        bytes: usize,
        presets: usize,
        instruments: usize,
        samples: usize,
        compressed_sf3: bool,
    },
    Chip {
        path: String,
        meta: ChipMetadata,
    },
}

fn inspect_file(path: &Path, tracker_engine: TrackerEngineChoice) -> anyhow::Result<FileInfo> {
    let display = path.display().to_string();
    if is_soundfont_extension(path) {
        let bytes = read::read_bounded_regular(path, BANK_LIMIT)?;
        let len = bytes.len();
        let sf = registry::validate_soundfont_bytes(&bytes)?;
        return Ok(FileInfo::SoundFont {
            path: display,
            bytes: len,
            presets: sf.presets,
            instruments: sf.instruments,
            samples: sf.samples,
            compressed_sf3: sf.compressed_sf3,
        });
    }
    if is_chip_extension(path) {
        let meta = ChipPlayback::inspect_file(path)?;
        return Ok(FileInfo::Chip {
            path: display,
            meta,
        });
    }
    if is_midi_extension(path) {
        let bytes = read::read_bounded_regular(path, MIDI_LIMIT)?;
        let parsed =
            smf::parse_smf(&bytes, || true).map_err(crate::audio::midi::MidiError::from)?;
        let format = match parsed.score.header.format {
            midly::Format::SingleTrack => 0,
            midly::Format::Parallel => 1,
            midly::Format::Sequential => 2,
        };
        let tracks = parsed.score.tracks.len();
        let ppqn = parsed.ppqn.round() as u16;
        let mut events = 0_usize;
        let mut ch_mask = 0_u16;
        let duration_seconds = smf::walk_timed_events(
            &parsed,
            || true,
            |_, channel, _| {
                events += 1;
                if channel < 16 {
                    ch_mask |= 1_u16 << channel;
                }
            },
        )
        .map_err(crate::audio::midi::MidiError::from)?;
        let channels = (0..16_u8)
            .filter(|ch| (ch_mask & (1_u16 << ch)) != 0)
            .map(|ch| ch + 1)
            .collect();
        return Ok(FileInfo::Midi {
            path: display,
            format,
            tracks,
            ppqn,
            duration_seconds,
            events,
            channels,
        });
    }
    let mut song = Tracker::load_with_engine(path, 48_000, tracker_engine)?;
    let duration_seconds = song.duration_seconds();
    let meta = song.metadata().clone();
    Ok(FileInfo::Tracker {
        path: display,
        title: meta.title,
        format: meta.format,
        duration_seconds,
        channels: meta.channels,
        patterns: meta.patterns,
        orders: meta.orders,
        subsongs: meta.subsongs,
        samples: meta.samples,
        instruments: meta.instruments,
    })
}

fn cmd_info(
    files: &[std::path::PathBuf],
    show_samples: bool,
    show_instruments: bool,
    tracker_engine: TrackerEngineChoice,
    json: bool,
) -> anyhow::Result<()> {
    let mut infos = Vec::with_capacity(files.len());
    let mut had_error = false;
    for path in files {
        match inspect_file(path, tracker_engine) {
            Ok(info) => infos.push(info),
            Err(err) => {
                eprintln!("error: {}: {err}", path.display());
                had_error = true;
            }
        }
    }
    if json {
        let items: Vec<String> = infos
            .iter()
            .map(|info| match info {
                FileInfo::Tracker {
                    path,
                    title,
                    format,
                    duration_seconds,
                    channels,
                    patterns,
                    orders,
                    subsongs,
                    samples,
                    instruments,
                } => {
                    let dur = duration_seconds
                        .map_or_else(|| "null".to_owned(), |d| format!("{d:.3}"));
                    let mut extra = String::new();
                    if show_samples {
                        let _ = write!(extra, ",\"samples\":{}", json_str_array(samples));
                    }
                    if show_instruments {
                        let _ = write!(extra, ",\"instruments\":{}", json_str_array(instruments));
                    }
                    format!(
                        "{{\"kind\":\"tracker\",\"path\":{},\"title\":{},\"format\":{},\"duration_seconds\":{dur},\"channels\":{channels},\"patterns\":{patterns},\"orders\":{orders},\"subsongs\":{},\"sample_count\":{},\"instrument_count\":{}{extra}}}",
                        json_str(path),
                        json_str(title),
                        json_str(format),
                        subsongs.len(),
                        samples.len(),
                        instruments.len(),
                    )
                }
                FileInfo::Midi {
                    path,
                    format,
                    tracks,
                    ppqn,
                    duration_seconds,
                    events,
                    channels,
                } => {
                    let ch_list: Vec<String> = channels.iter().map(ToString::to_string).collect();
                    format!(
                        "{{\"kind\":\"midi\",\"path\":{},\"smf_format\":{format},\"tracks\":{tracks},\"ppqn\":{ppqn},\"duration_seconds\":{duration_seconds:.3},\"events\":{events},\"channels\":[{}]}}",
                        json_str(path),
                        ch_list.join(","),
                    )
                }
                FileInfo::SoundFont {
                    path,
                    bytes,
                    presets,
                    instruments,
                    samples,
                    ..
                } => format!(
                    "{{\"kind\":\"soundfont\",\"path\":{},\"bytes\":{bytes},\"presets\":{presets},\"instruments\":{instruments},\"samples\":{samples}}}",
                    json_str(path),
                ),
                FileInfo::Chip { path, meta } => {
                    let dur = meta
                        .duration_seconds
                        .map_or_else(|| "null".to_owned(), |d| format!("{d:.3}"));
                    format!(
                        "{{\"kind\":\"chip\",\"path\":{},\"title\":{},\"author\":{},\"format\":{},\"chip\":{},\"duration_seconds\":{dur},\"voices\":{},\"subsongs\":{}}}",
                        json_str(path),
                        json_str(&meta.title),
                        json_str(&meta.author),
                        json_str(&meta.format),
                        json_str(&meta.chip_name),
                        meta.voice_count,
                        meta.subsongs.len(),
                    )
                }
            })
            .collect();
        println!("[{}]", items.join(","));
    } else {
        for (idx, info) in infos.iter().enumerate() {
            if idx > 0 {
                println!();
            }
            match info {
                FileInfo::Tracker {
                    path,
                    title,
                    format,
                    duration_seconds,
                    channels,
                    patterns,
                    orders,
                    subsongs,
                    samples,
                    instruments,
                } => {
                    println!("File:        {path}");
                    println!("Kind:        Tracker ({format})");
                    if !title.is_empty() {
                        println!("Title:       {title}");
                    }
                    println!(
                        "Duration:    {}",
                        duration_seconds.map_or_else(|| "--:--".to_owned(), format_duration)
                    );
                    println!(
                        "Channels:    {channels}  Patterns: {patterns}  Orders: {orders}  Subsongs: {}",
                        subsongs.len()
                    );
                    println!(
                        "Samples:     {}  Instruments: {}",
                        samples.len(),
                        instruments.len()
                    );
                    if show_samples && !samples.is_empty() {
                        println!("Sample list:");
                        for (i, name) in samples.iter().enumerate() {
                            if !name.trim().is_empty() {
                                println!("  {:02}: {name}", i + 1);
                            }
                        }
                    }
                    if show_instruments && !instruments.is_empty() {
                        println!("Instrument list:");
                        for (i, name) in instruments.iter().enumerate() {
                            if !name.trim().is_empty() {
                                println!("  {:02}: {name}", i + 1);
                            }
                        }
                    }
                }
                FileInfo::Midi {
                    path,
                    format,
                    tracks,
                    ppqn,
                    duration_seconds,
                    events,
                    channels,
                } => {
                    println!("File:        {path}");
                    println!("Kind:        Standard MIDI (SMF {format})");
                    println!("Duration:    {}", format_duration(*duration_seconds));
                    println!("Tracks:      {tracks}  PPQN: {ppqn}  Events: {events}");
                    let ch_str = if channels.is_empty() {
                        "none".to_owned()
                    } else {
                        channels
                            .iter()
                            .map(ToString::to_string)
                            .collect::<Vec<_>>()
                            .join(", ")
                    };
                    println!("Channels:    {ch_str}");
                }
                FileInfo::SoundFont {
                    path,
                    bytes,
                    presets,
                    instruments,
                    samples,
                    compressed_sf3,
                } => {
                    let kind = if *compressed_sf3 {
                        "SoundFont (.sf3)"
                    } else {
                        "SoundFont (.sf2)"
                    };
                    println!("File:        {path}");
                    println!("Kind:        {kind}");
                    println!("Size:        {bytes} bytes");
                    println!(
                        "Presets:     {presets}  Instruments: {instruments}  Samples: {samples}"
                    );
                }
                FileInfo::Chip { path, meta } => {
                    println!("File:        {path}");
                    println!(
                        "Kind:        Chiptune ({}, {})",
                        meta.format, meta.chip_name
                    );
                    if !meta.title.is_empty() {
                        println!("Title:       {}", meta.title);
                    }
                    if !meta.author.is_empty() {
                        println!("Author:      {}", meta.author);
                    }
                    println!(
                        "Duration:    {}",
                        meta.duration_seconds
                            .map_or_else(|| "--:--".to_owned(), format_duration)
                    );
                    println!(
                        "Voices:      {}  Subsongs: {}",
                        meta.voice_count,
                        meta.subsongs.len()
                    );
                }
            }
        }
    }
    if had_error {
        anyhow::bail!("one or more files failed to inspect")
    } else {
        Ok(())
    }
}

#[allow(clippy::too_many_arguments)]
fn cmd_probe(
    path: &Path,
    soundfont: Option<&Path>,
    tracker_engine: TrackerEngineChoice,
    midi_engine: MidiEngineChoice,
    opl_bank: u16,
    custom_opl_bank: Option<&Path>,
    sample_rate: u32,
    json: bool,
) -> anyhow::Result<()> {
    if is_chip_extension(path) {
        let mut chip = ChipPlayback::open_file(path, sample_rate, None, None)?;
        let meta = chip.metadata().clone();
        let (mut left, mut right) = ([0.0_f32; CHUNK_FRAMES], [0.0_f32; CHUNK_FRAMES]);
        let mut frames = 0_usize;
        let mut peak = 0.0_f32;
        for _ in 0..8 {
            let count = chip.render(&mut left, &mut right);
            if count == 0 {
                break;
            }
            frames += count;
            for sample in left[..count].iter().chain(&right[..count]) {
                if !sample.is_finite() {
                    anyhow::bail!("nonfinite chiptune PCM");
                }
                peak = peak.max(sample.abs());
            }
        }
        if json {
            println!(
                "{{\"kind\":\"chip\",\"engine\":{},\"format\":{},\"path\":{},\"sample_rate\":{sample_rate},\"decoded_frames\":{frames},\"voices\":{},\"subsongs\":{},\"peak\":{peak:.6}}}",
                json_str(&meta.chip_name),
                json_str(&meta.format),
                json_str(&path.display().to_string()),
                meta.voice_count,
                meta.subsongs.len(),
            );
        } else {
            println!(
                "{} ({}) decoded {frames} stereo frames at {sample_rate} Hz ({} voices, {} subsongs, peak {peak:.4})",
                meta.chip_name,
                meta.format,
                meta.voice_count,
                meta.subsongs.len(),
            );
        }
        return Ok(());
    }
    if is_midi_extension(path) {
        let mut playback = open_cli_midi(
            path,
            soundfont,
            midi_engine,
            opl_bank,
            custom_opl_bank,
            sample_rate,
        )?;
        let engine_label = playback.backend_id().label();
        let duration = playback.duration_seconds();
        let (mut left, mut right) = ([0.0_f32; 1024], [0.0_f32; 1024]);
        let mut frames = 0_usize;
        let mut peak = 0.0_f32;
        for _ in 0..8 {
            if playback.is_ended() {
                break;
            }
            let count = playback.render(&mut left, &mut right)?;
            if count == 0 {
                break;
            }
            frames += count;
            for sample in left[..count].iter().chain(&right[..count]) {
                if !sample.is_finite() {
                    anyhow::bail!("nonfinite MIDI PCM");
                }
                peak = peak.max(sample.abs());
            }
        }
        if json {
            println!(
                "{{\"kind\":\"midi\",\"engine\":{},\"path\":{},\"sample_rate\":{sample_rate},\"decoded_frames\":{frames},\"duration_seconds\":{duration:.3},\"peak\":{peak:.6}}}",
                json_str(engine_label),
                json_str(&path.display().to_string()),
            );
        } else {
            println!(
                "{engine_label} decoded {frames} stereo frames at {sample_rate} Hz (duration {duration:.2}s, peak {peak:.4})"
            );
        }
        return Ok(());
    }

    let bytes = read::read_bounded_regular(path, TRACKER_LIMIT)?;
    let (resolved, frames) = registry::probe_tracker_bytes_with_backend(
        &bytes,
        sample_rate,
        CHUNK_FRAMES,
        tracker_engine,
    )?;
    let engine_label = resolved.label();
    if json {
        println!(
            "{{\"kind\":\"tracker\",\"engine\":{},\"path\":{},\"sample_rate\":{sample_rate},\"decoded_frames\":{frames}}}",
            json_str(engine_label),
            json_str(&path.display().to_string()),
        );
    } else {
        println!("{engine_label} decoded {frames} stereo frames at {sample_rate} Hz");
    }
    Ok(())
}

fn data_dir_or_err() -> anyhow::Result<std::path::PathBuf> {
    persistence::locations()
        .map(|(_, data)| data)
        .ok_or_else(|| anyhow::anyhow!("platform storage directories unavailable"))
}

fn cmd_playlist(action: PlaylistCommand) -> anyhow::Result<()> {
    let data_dir = data_dir_or_err()?;
    match action {
        PlaylistCommand::List { json } => {
            let listing = persistence::list_playlists(&data_dir)?;
            if json {
                let items: Vec<String> = listing
                    .entries
                    .iter()
                    .map(|entry| {
                        let tracks = entry.tracks.map_or_else(|| "null".to_owned(), |n| n.to_string());
                        let dur = entry.duration.map_or_else(|| "null".to_owned(), |d| format!("{:.3}", d.as_secs_f64()));
                        let err = entry.error.as_deref().map_or_else(|| "null".to_owned(), json_str);
                        format!(
                            "{{\"name\":{},\"tracks\":{tracks},\"duration_seconds\":{dur},\"error\":{err}}}",
                            json_str(&entry.name),
                        )
                    })
                    .collect();
                println!(
                    "{{\"truncated\":{},\"playlists\":[{}]}}",
                    listing.truncated,
                    items.join(",")
                );
            } else if listing.entries.is_empty() {
                println!(
                    "No saved playlists in {}",
                    persistence::data_db_path(&data_dir).display()
                );
            } else {
                for entry in &listing.entries {
                    if let Some(err) = &entry.error {
                        println!("{}  [error: {err}]", entry.name);
                    } else {
                        let tracks = entry.tracks.unwrap_or(0);
                        let dur = entry.duration.map_or_else(
                            || "--:--".to_owned(),
                            |d| format_duration(d.as_secs_f64()),
                        );
                        println!("{}  ({tracks} tracks, {dur})", entry.name);
                    }
                }
                if listing.truncated {
                    println!(
                        "(listing truncated at {} playlists)",
                        persistence::MAX_SAVED_PLAYLISTS
                    );
                }
            }
        }
        PlaylistCommand::Show { name, json } => {
            let loaded = persistence::load_playlist(&data_dir, &name)?;
            if json {
                let entries: Vec<String> = loaded
                    .queue
                    .entries()
                    .iter()
                    .map(|entry| {
                        let dur = entry.duration.map_or_else(
                            || "null".to_owned(),
                            |d| format!("{:.3}", d.as_secs_f64()),
                        );
                        format!(
                            "{{\"title\":{},\"path\":{},\"duration_seconds\":{dur}}}",
                            json_str(&entry.title),
                            json_str(&entry.path.display().to_string()),
                        )
                    })
                    .collect();
                println!(
                    "{{\"name\":{},\"tracks\":{},\"entries\":[{}]}}",
                    json_str(&name),
                    loaded.queue.entries().len(),
                    entries.join(","),
                );
            } else {
                println!("Playlist: {name} ({} tracks)", loaded.queue.entries().len());
                for (i, entry) in loaded.queue.entries().iter().enumerate() {
                    let dur = entry.duration.map_or_else(
                        || "--:--".to_owned(),
                        |d| {
                            let s = d.as_secs();
                            format!("{:02}:{:02}", s / 60, s % 60)
                        },
                    );
                    println!(
                        "  {:>3}. {} [{}] ({})",
                        i + 1,
                        entry.title,
                        dur,
                        entry.path.display()
                    );
                }
            }
        }
        PlaylistCommand::Rename { from, to } => {
            persistence::rename_playlist(&data_dir, &from, &to)?;
            println!("Renamed playlist '{from}' to '{to}'");
        }
        PlaylistCommand::Delete { name } => {
            persistence::delete_playlist(&data_dir, &name)?;
            println!("Deleted playlist '{name}'");
        }
        PlaylistCommand::Import {
            file,
            name,
            overwrite,
        } => {
            let loaded = crate::queue::m3u_pls::read_external_playlist(&file)?;
            let target_name = match name {
                Some(n) => n,
                None => file
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .ok_or_else(|| {
                        anyhow::anyhow!("could not derive playlist name from '{}'", file.display())
                    })?,
            };
            let count = loaded.queue.entries().len();
            persistence::save_playlist(&data_dir, &target_name, &loaded, overwrite)?;
            println!(
                "Imported '{target_name}' ({count} entries) from {}",
                file.display()
            );
        }
        PlaylistCommand::Export {
            name,
            output,
            overwrite,
        } => {
            let format = crate::queue::m3u_pls::ExternalPlaylistFormat::from_extension(&output)
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "unsupported playlist extension on '{}' (use .m3u, .m3u8, or .pls)",
                        output.display()
                    )
                })?;
            let loaded = persistence::load_playlist(&data_dir, &name)?;
            let count = loaded.queue.entries().len();
            crate::queue::m3u_pls::write_external_playlist(&output, &loaded, format, overwrite)?;
            println!(
                "Exported '{name}' ({count} entries) to {}",
                output.display()
            );
        }
        PlaylistCommand::Render {
            name,
            output,
            cue,
            format,
            sample_rate,
            soundfont,
            tracker_engine,
            midi_engine,
            opl_bank,
        } => {
            let cfg = load_cli_settings_defaults();
            let loaded = persistence::load_playlist(&data_dir, &name)?;
            let tracks: Vec<(PathBuf, String)> = loaded
                .queue
                .entries()
                .iter()
                .filter(|e| !e.path.as_os_str().is_empty())
                .map(|e| (e.path.clone(), e.title.clone()))
                .collect();
            let sf = soundfont.or_else(|| {
                cfg.soundfont
                    .as_ref()
                    .and_then(|np| np.on_host(None).ok().flatten())
                    .filter(|p| p.is_file())
            });
            let custom_opl = cfg
                .custom_opl_bank
                .as_ref()
                .and_then(|np| np.on_host(None).ok().flatten())
                .filter(|p| p.is_file());
            let resolved_format = format
                .map(ExportFormat::from)
                .or_else(|| ExportFormat::from_extension(&output))
                .unwrap_or(ExportFormat::Wav16);
            let cue_path = cue.unwrap_or_else(|| output.with_extension("cue"));
            let template = WavExportConfig {
                input: PathBuf::new(),
                output: output.clone(),
                soundfont: sf,
                tracker_engine: tracker_engine.map_or(cfg.tracker_engine, Into::into),
                midi_engine: midi_engine.map_or(cfg.midi_engine, Into::into),
                opl_bank: opl_bank.unwrap_or(cfg.opl_bank),
                custom_opl_bank: custom_opl,
                sample_rate,
                subsong: 0,
                all_subsongs: false,
                mute_mask: 0,
                bit_depth: resolved_format.as_bit_depth(),
                max_duration: None,
                stems: false,
                order_range: None,
                loop_count: 0,
                fadeout_secs: None,
                dsp: Some(cfg.tracker_dsp),
                format: Some(resolved_format),
                vorbis_quality: None,
                opus_bitrate_kbps: None,
            };
            let summary =
                crate::audio::export::export_playlist_mixtape(&name, &tracks, &template, &cue_path)?;
            println!(
                "Rendered mixtape '{}' ({} tracks, {:.1}s) -> {} + {}",
                name,
                tracks.len(),
                summary.total_frames as f64 / f64::from(summary.sample_rate.max(1)),
                output.display(),
                cue_path.display()
            );
        }
    }
    Ok(())
}

fn cmd_paths(json: bool) -> anyhow::Result<()> {
    let (config_dir, data_dir) = anyhow::Context::context(
        persistence::locations(),
        "platform storage directories unavailable",
    )?;
    let cache_dir = anyhow::Context::context(
        persistence::cache_dir(),
        "platform cache directory unavailable",
    )?;
    let settings = config_dir.join("settings.toml");
    let data_db = persistence::data_db_path(&data_dir);
    let cache_db = persistence::cache_db_path(&cache_dir);
    if json {
        println!(
            "{{\"config_dir\":{},\"data_dir\":{},\"cache_dir\":{},\"settings_file\":{},\"settings_exists\":{},\"data_db\":{},\"data_db_exists\":{},\"cache_db\":{},\"cache_db_exists\":{}}}",
            json_str(&config_dir.display().to_string()),
            json_str(&data_dir.display().to_string()),
            json_str(&cache_dir.display().to_string()),
            json_str(&settings.display().to_string()),
            settings.is_file(),
            json_str(&data_db.display().to_string()),
            data_db.is_file(),
            json_str(&cache_db.display().to_string()),
            cache_db.is_file(),
        );
    } else {
        println!("Config dir:    {}", config_dir.display());
        println!("Data dir:      {}", data_dir.display());
        println!("Cache dir:     {}", cache_dir.display());
        println!(
            "Settings file: {} ({})",
            settings.display(),
            if settings.is_file() {
                "exists"
            } else {
                "not created"
            }
        );
        println!(
            "Data DB:       {} ({})",
            data_db.display(),
            if data_db.is_file() {
                "exists"
            } else {
                "not created"
            }
        );
        println!(
            "Cache DB:      {} ({})",
            cache_db.display(),
            if cache_db.is_file() {
                "exists"
            } else {
                "not created"
            }
        );
    }
    Ok(())
}

fn cmd_devices(json: bool) -> anyhow::Result<()> {
    let devices = output::list_output_devices()?;
    if json {
        let items: Vec<String> = devices
            .iter()
            .map(|dev| {
                let fmt = dev.default_format.map_or_else(
                    || "null".to_owned(),
                    |f| {
                        format!(
                            "{{\"sample_rate\":{},\"channels\":{},\"sample_format\":{}}}",
                            f.sample_rate,
                            f.channels,
                            json_str(&format!("{:?}", f.sample_format)),
                        )
                    },
                );
                format!(
                    "{{\"name\":{},\"default\":{},\"format\":{fmt}}}",
                    json_str(&dev.name),
                    dev.is_default,
                )
            })
            .collect();
        println!("[{}]", items.join(","));
    } else if devices.is_empty() {
        println!("No audio output devices found");
    } else {
        for dev in &devices {
            let marker = if dev.is_default { "*" } else { " " };
            let fmt = dev.default_format.map_or_else(
                || "unsupported/unavailable".to_owned(),
                |f| {
                    format!(
                        "{} Hz, {} ch, {:?}",
                        f.sample_rate, f.channels, f.sample_format
                    )
                },
            );
            println!("{marker} {} ({fmt})", dev.name);
        }
    }
    Ok(())
}

fn parse_mute_mask(raw: &str) -> anyhow::Result<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(0);
    }
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        return u64::from_str_radix(hex, 16)
            .map_err(|_| anyhow::anyhow!("invalid hex mute mask '{raw}'"));
    }
    let mut mask = 0_u64;
    for part in trimmed.split(',') {
        let p = part.trim();
        if p.is_empty() {
            continue;
        }
        let ch: usize = p
            .parse()
            .map_err(|_| anyhow::anyhow!("invalid channel number '{p}' in mute mask '{raw}'"))?;
        if ch == 0 || ch > 64 {
            anyhow::bail!("channel {ch} out of range 1..=64 in mute mask '{raw}'");
        }
        mask |= 1_u64 << (ch - 1);
    }
    Ok(mask)
}

fn cmd_dump_patterns(
    path: &Path,
    only_order: Option<usize>,
    tracker_engine: TrackerEngineChoice,
    json: bool,
) -> anyhow::Result<()> {
    let mut song = Tracker::load_with_engine(path, 48_000, tracker_engine)?;
    let meta = song.metadata().clone();
    let total_orders = meta.orders;
    if let Some(ord) = only_order
        && ord >= total_orders
    {
        anyhow::bail!(
            "order {ord} out of range (module has {total_orders} order(s))"
        );
    }
    let order_range = match only_order {
        Some(ord) => ord..ord + 1,
        None => 0..total_orders,
    };

    // Scan order table for diagnostics: unused patterns & restart/loop hints.
    let mut used_patterns = std::collections::BTreeSet::new();
    for ord in 0..total_orders {
        let vp = song.viewport(
            crate::audio::tracker::TrackerRequest {
                order: ord,
                raw_pattern: None,
                order_start: ord,
                order_len: 1,
                first_row: 0,
                rows: 0,
                first_channel: 0,
                channels: 0,
                globals: false,
            },
            1,
        );
        if let Some(pat) = vp.orders.first().and_then(|o| o.pattern) {
            used_patterns.insert(pat);
        }
    }
    let unused_patterns: Vec<usize> = (0..meta.patterns)
        .filter(|p| !used_patterns.contains(p))
        .collect();

    if json {
        let mut order_entries = Vec::new();
        for ord in order_range {
            let vp = song.viewport(
                crate::audio::tracker::TrackerRequest {
                    order: ord,
                    raw_pattern: None,
                    order_start: ord,
                    order_len: 1,
                    first_row: 0,
                    rows: 1024,
                    first_channel: 0,
                    channels: meta.channels.min(64),
                    globals: true,
                },
                1,
            );
            let pat_id = vp.orders.first().and_then(|o| o.pattern);
            let rows_json: Vec<String> = vp
                .rows
                .iter()
                .map(|r| {
                    let cells: Vec<String> = r.cells.iter().map(|c| json_str(c)).collect();
                    format!(
                        "{{\"row\":{},\"globals\":{},\"cells\":[{}]}}",
                        r.row,
                        json_str(&r.globals),
                        cells.join(",")
                    )
                })
                .collect();
            let pat_str = pat_id.map_or_else(|| "null".to_owned(), |p| p.to_string());
            order_entries.push(format!(
                "{{\"order\":{ord},\"pattern\":{pat_str},\"rows\":[{}]}}",
                rows_json.join(",")
            ));
        }
        let unused_json: Vec<String> = unused_patterns.iter().map(usize::to_string).collect();
        let restart_json = meta
            .extra
            .restart_position
            .map_or_else(|| "null".to_owned(), |r| r.to_string());
        println!(
            "{{\"title\":{},\"format\":{},\"channels\":{},\"orders\":{},\"patterns\":{},\"restart_order\":{restart_json},\"unused_patterns\":[{}],\"dump\":[{}]}}",
            json_str(&meta.title),
            json_str(&meta.format),
            meta.channels,
            meta.orders,
            meta.patterns,
            unused_json.join(","),
            order_entries.join(","),
        );
        return Ok(());
    }

    println!(
        "# {} ({}, {} ch, {} orders, {} patterns)",
        meta.title, meta.format, meta.channels, meta.orders, meta.patterns
    );
    if !unused_patterns.is_empty() {
        let list: Vec<String> = unused_patterns.iter().map(|p| format!("{p:02}")).collect();
        println!(
            "# Diagnostics: {} unused pattern(s): {}",
            unused_patterns.len(),
            list.join(", ")
        );
    }
    if let Some(restart) = meta.extra.restart_position {
        println!("# Loop restart order: {restart:02}");
    }
    for ord in order_range {
        let vp = song.viewport(
            crate::audio::tracker::TrackerRequest {
                order: ord,
                raw_pattern: None,
                order_start: ord,
                order_len: 1,
                first_row: 0,
                rows: 1024,
                first_channel: 0,
                channels: meta.channels.min(64),
                globals: true,
            },
            1,
        );
        let pat_id = vp
            .orders
            .first()
            .and_then(|o| o.pattern)
            .map_or_else(|| "--".to_owned(), |p| format!("{p:02}"));
        let pat_name = vp
            .orders
            .first()
            .and_then(|o| o.pattern)
            .and_then(|p| meta.pattern_names.get(p))
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .map_or_else(String::new, |n| format!(" \"{n}\""));
        println!("\n=== Order {ord:02} / Pattern {pat_id}{pat_name} ===");
        for r in &vp.rows {
            let mut line = format!("{:03} | ", r.row);
            for (idx, cell) in r.cells.iter().enumerate() {
                if idx > 0 {
                    line.push_str(" | ");
                }
                line.push_str(cell);
            }
            if !r.globals.is_empty() {
                let _ = write!(line, "  [{}]", r.globals);
            }
            println!("{line}");
        }
    }
    Ok(())
}

fn cmd_diff(
    file: &Path,
    engine_a: TrackerEngineChoice,
    engine_b: TrackerEngineChoice,
    seconds: f64,
    sample_rate: u32,
    output: Option<&Path>,
    json: bool,
) -> anyhow::Result<()> {
    let bytes = read::read_bounded_regular(file, TRACKER_LIMIT)?;
    let fname = file.file_name().and_then(|s| s.to_str());
    let depacked = registry::depack_module_bytes(&bytes, fname, TRACKER_LIMIT as usize);
    let raw = depacked.as_deref().unwrap_or(&bytes);

    let mut dec_a = Tracker::load_bytes_with_engine(raw, fname, sample_rate, engine_a)?;
    let mut dec_b = Tracker::load_bytes_with_engine(raw, fname, sample_rate, engine_b)?;

    let max_frames = (seconds.clamp(0.1, 600.0) * f64::from(sample_rate)).round() as u64;
    let mut la = [0.0_f32; CHUNK_FRAMES];
    let mut ra = [0.0_f32; CHUNK_FRAMES];
    let mut lb = [0.0_f32; CHUNK_FRAMES];
    let mut rb = [0.0_f32; CHUNK_FRAMES];

    let diff_wav: Option<crate::audio::export::LiveRecorder> = if let Some(out_path) = output {
        Some(crate::audio::export::LiveRecorder::start(
            out_path.to_path_buf(),
            sample_rate,
        )?)
    } else {
        None
    };

    let mut total_frames = 0u64;
    let mut peak_diff = 0.0_f64;
    let mut sum_sq_diff = 0.0_f64;
    let mut dl = [0.0_f32; CHUNK_FRAMES];
    let mut dr = [0.0_f32; CHUNK_FRAMES];

    while total_frames < max_frames {
        let na = dec_a.render(&mut la, &mut ra);
        let nb = dec_b.render(&mut lb, &mut rb);
        let n = na.max(nb).min((max_frames - total_frames) as usize);
        if n == 0 {
            break;
        }
        for i in 0..n {
            let va_l = if i < na { la[i] } else { 0.0 };
            let va_r = if i < na { ra[i] } else { 0.0 };
            let vb_l = if i < nb { lb[i] } else { 0.0 };
            let vb_r = if i < nb { rb[i] } else { 0.0 };
            let diff_l = va_l - vb_l;
            let diff_r = va_r - vb_r;
            dl[i] = diff_l;
            dr[i] = diff_r;
            let abs_l = f64::from(diff_l.abs());
            let abs_r = f64::from(diff_r.abs());
            peak_diff = peak_diff.max(abs_l).max(abs_r);
            sum_sq_diff += abs_l * abs_l + abs_r * abs_r;
        }
        if let Some(ref rec) = diff_wav {
            rec.push_planar(&dl[..n], &dr[..n]);
        }
        total_frames += n as u64;
    }

    if let Some(rec) = diff_wav {
        rec.finish()?;
    }

    let rms_diff = if total_frames > 0 {
        (sum_sq_diff / (2.0 * total_frames as f64)).sqrt()
    } else {
        0.0
    };
    let peak_db = if peak_diff > 1e-12 {
        20.0 * peak_diff.log10()
    } else {
        -120.0
    };
    let rms_db = if rms_diff > 1e-12 {
        20.0 * rms_diff.log10()
    } else {
        -120.0
    };
    let bit_exact = peak_diff < 1e-6;

    if json {
        println!(
            "{{\"engine_a\":{},\"engine_b\":{},\"frames\":{},\"sample_rate\":{},\"peak_diff\":{:.6},\"peak_db\":{:.2},\"rms_db\":{:.2},\"bit_exact\":{}}}",
            json_str(engine_a.label()),
            json_str(engine_b.label()),
            total_frames,
            sample_rate,
            peak_diff,
            peak_db,
            rms_db,
            bit_exact,
        );
    } else {
        println!(
            "Null-test {} vs {} ({total_frames} frames @ {sample_rate} Hz)",
            engine_a.label(),
            engine_b.label()
        );
        println!("  Peak divergence : {peak_db:+.2} dBFS ({peak_diff:.6})");
        println!("  RMS  divergence : {rms_db:+.2} dBFS");
        println!(
            "  Verdict         : {}",
            if bit_exact {
                "Bit-exact match"
            } else {
                "Engines diverge"
            }
        );
        if let Some(out) = output {
            println!("  Diff WAV saved  : {}", out.display());
        }
    }
    Ok(())
}

fn cmd_export_midi(
    file: &Path,
    output: &Path,
    engine: TrackerEngineChoice,
) -> anyhow::Result<()> {
    use modtrak_audio_core::midi_export::{
        MidiNoteEvent, MidiTrackExport, build_smf_type1, parse_tracker_note_to_midi,
        write_smf_file,
    };

    let bytes = read::read_bounded_regular(file, TRACKER_LIMIT)?;
    let fname = file.file_name().and_then(|s| s.to_str());
    let depacked = registry::depack_module_bytes(&bytes, fname, TRACKER_LIMIT as usize);
    let raw = depacked.as_deref().unwrap_or(&bytes);

    let mut song = Tracker::load_bytes_with_engine(raw, fname, 48_000, engine)?;
    let meta = song.metadata().clone();
    let ch_count = meta.channels.min(64);
    let tpqn: u16 = 480;
    let ticks_per_row: u32 = u32::from(tpqn) / 4;
    let bpm = meta.extra.initial_tempo.unwrap_or(125);

    let mut tracks: Vec<MidiTrackExport> = (0..ch_count)
        .map(|ch| MidiTrackExport {
            name: meta
                .channel_names
                .get(ch)
                .filter(|s| !s.trim().is_empty())
                .cloned()
                .unwrap_or_else(|| format!("Ch {:02}", ch + 1)),
            channel: (ch % 16) as u8,
            program: None,
            notes: Vec::new(),
        })
        .collect();

    let mut active_note: Vec<Option<(u32, u8)>> = vec![None; ch_count];
    let mut cur_tick: u32 = 0;

    for ord in 0..meta.orders {
        let vp = song.viewport(
            crate::audio::tracker::TrackerRequest {
                order: ord,
                raw_pattern: None,
                order_start: ord,
                order_len: 1,
                first_row: 0,
                rows: 1024,
                first_channel: 0,
                channels: ch_count,
                globals: false,
            },
            1,
        );
        for row in &vp.rows {
            for (ch, cell) in row.cells.iter().enumerate().take(ch_count) {
                let prefix = cell.get(..3).unwrap_or("");
                let is_off = matches!(prefix, "===" | "^^^" | "~~~");
                if is_off {
                    if let Some((start_tick, pitch)) = active_note[ch].take() {
                        tracks[ch].notes.push(MidiNoteEvent {
                            tick: start_tick,
                            duration_ticks: cur_tick.saturating_sub(start_tick).max(ticks_per_row),
                            channel: (ch % 16) as u8,
                            pitch,
                            velocity: 100,
                        });
                    }
                } else if let Some(pitch) = parse_tracker_note_to_midi(prefix) {
                    if let Some((start_tick, prev_pitch)) = active_note[ch].take() {
                        tracks[ch].notes.push(MidiNoteEvent {
                            tick: start_tick,
                            duration_ticks: cur_tick.saturating_sub(start_tick).max(1),
                            channel: (ch % 16) as u8,
                            pitch: prev_pitch,
                            velocity: 100,
                        });
                    }
                    active_note[ch] = Some((cur_tick, pitch));
                }
            }
            cur_tick = cur_tick.saturating_add(ticks_per_row);
        }
    }
    for (ch, slot) in active_note.into_iter().enumerate() {
        if let Some((start_tick, pitch)) = slot {
            tracks[ch].notes.push(MidiNoteEvent {
                tick: start_tick,
                duration_ticks: cur_tick.saturating_sub(start_tick).max(ticks_per_row),
                channel: (ch % 16) as u8,
                pitch,
                velocity: 100,
            });
        }
    }

    let non_empty: Vec<MidiTrackExport> = tracks
        .into_iter()
        .filter(|t| !t.notes.is_empty())
        .collect();
    let total_notes: usize = non_empty.iter().map(|t| t.notes.len()).sum();
    let smf = build_smf_type1(&meta.title, bpm, tpqn, &non_empty);
    write_smf_file(output, &smf)?;
    println!(
        "Exported {} ({} tracks, {} notes) -> {}",
        meta.title,
        non_empty.len(),
        total_notes,
        output.display()
    );
    Ok(())
}

fn cmd_render_video(
    file: &Path,
    output: &Path,
    width: u32,
    height: u32,
    fps: u32,
    max_seconds: Option<f64>,
) -> anyhow::Result<()> {
    use std::io::Write as _;
    use std::process::{Command as ProcCommand, Stdio};

    let width = width.clamp(320, 3840) & !1;
    let height = height.clamp(240, 2160) & !1;
    let fps = fps.clamp(15, 120);
    let sample_rate = 48_000u32;

    if ProcCommand::new("ffmpeg")
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_err()
    {
        anyhow::bail!("ffmpeg not found on PATH; install ffmpeg to use `modtrak render-video`");
    }

    let tmp_wav = std::env::temp_dir().join(format!(
        "modtrak-vid-{}.wav",
        std::process::id()
    ));
    let wav_cfg = WavExportConfig {
        input: file.to_path_buf(),
        output: tmp_wav.clone(),
        soundfont: None,
        tracker_engine: TrackerEngineChoice::default(),
        midi_engine: MidiEngineChoice::default(),
        opl_bank: 0,
        custom_opl_bank: None,
        sample_rate,
        subsong: 0,
        all_subsongs: false,
        mute_mask: 0,
        bit_depth: WavBitDepth::Pcm16,
        max_duration: max_seconds,
        stems: false,
        order_range: None,
        loop_count: 1,
        fadeout_secs: None,
        dsp: None,
        format: Some(ExportFormat::Wav16),
        vorbis_quality: None,
        opus_bitrate_kbps: None,
    };
    let stats = export_wav(&wav_cfg, None, |_| {})?;

    let wav_bytes = std::fs::read(&tmp_wav)?;
    let pcm_start = wav_bytes
        .windows(4)
        .position(|w| w == b"data")
        .map_or(44, |p| p + 8);
    let pcm_bytes = wav_bytes.get(pcm_start..).unwrap_or(&[]);
    let total_frames = pcm_bytes.len() / 4;
    let total_video_frames = ((total_frames as f64 / f64::from(sample_rate)) * f64::from(fps))
        .ceil()
        .max(1.0) as usize;
    let frames_per_tick = (sample_rate / fps).max(1) as usize;

    let mut child = ProcCommand::new("ffmpeg")
        .args([
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-s",
            &format!("{width}x{height}"),
            "-r",
            &fps.to_string(),
            "-i",
            "-",
            "-i",
            &tmp_wav.to_string_lossy(),
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
            "-b:a",
            "192k",
            "-shortest",
        ])
        .arg(output)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;

    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow::anyhow!("failed to open ffmpeg stdin"))?;

    let mut canvas = crate::ui::pixel_canvas::PixelCanvas::default();
    let bg = crate::ui::pixel_canvas::Rgba::rgb([14, 18, 26]);
    let grid_col = crate::ui::pixel_canvas::Rgba::rgb([36, 46, 62]);
    let wave_l = crate::ui::pixel_canvas::Rgba::rgb([86, 211, 100]);
    let wave_r = crate::ui::pixel_canvas::Rgba::rgb([88, 166, 255]);
    let mid_l = (height / 3) as f32;
    let mid_r = ((height * 2) / 3) as f32;
    let amp = (height as f32) * 0.22;

    for vf in 0..total_video_frames {
        canvas.resize_clear(width, height, bg);
        canvas.draw_hline(0, width as i32 - 1, mid_l as i32, grid_col);
        canvas.draw_hline(0, width as i32 - 1, mid_r as i32, grid_col);

        let start_sample = vf * frames_per_tick;
        let window_len = frames_per_tick.clamp(64, 1024);
        let mut prev_l: Option<(i32, i32)> = None;
        let mut prev_r: Option<(i32, i32)> = None;
        for col in 0..width {
            let s_idx = start_sample + ((col as usize) * window_len) / (width as usize).max(1);
            let byte_off = s_idx * 4;
            let (sl, sr) = if byte_off + 4 <= pcm_bytes.len() {
                let l = i16::from_le_bytes([pcm_bytes[byte_off], pcm_bytes[byte_off + 1]]);
                let r = i16::from_le_bytes([pcm_bytes[byte_off + 2], pcm_bytes[byte_off + 3]]);
                (f32::from(l) / 32768.0, f32::from(r) / 32768.0)
            } else {
                (0.0, 0.0)
            };
            let x = col as i32;
            let yl = (mid_l - sl * amp).round() as i32;
            let yr = (mid_r - sr * amp).round() as i32;
            if let Some((_, py)) = prev_l {
                canvas.draw_vline(x, py, yl, wave_l);
            }
            if let Some((_, py)) = prev_r {
                canvas.draw_vline(x, py, yr, wave_r);
            }
            prev_l = Some((x, yl));
            prev_r = Some((x, yr));
        }
        stdin.write_all(&canvas.data)?;
    }
    drop(stdin);
    let status = child.wait()?;
    let _ = std::fs::remove_file(&tmp_wav);
    if !status.success() {
        anyhow::bail!("ffmpeg exited with status {status}");
    }
    let dur_secs = stats.total_frames as f64 / f64::from(stats.sample_rate.max(1));
    println!(
        "Rendered {total_video_frames} video frames ({width}x{height} @ {fps} fps, {dur_secs:.1}s) -> {}",
        output.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_mute_mask_supports_hex_and_channel_lists() {
        assert_eq!(parse_mute_mask("").unwrap_or(99), 0);
        assert_eq!(parse_mute_mask("0x05").unwrap_or(0), 0b0101);
        assert_eq!(parse_mute_mask("1,3,4").unwrap_or(0), 0b1101);
        assert!(parse_mute_mask("0").is_err());
        assert!(parse_mute_mask("65").is_err());
        assert!(parse_mute_mask("0xZZ").is_err());
    }
}
