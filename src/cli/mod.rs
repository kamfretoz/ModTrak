pub mod commands;

use std::{ffi::OsString, path::PathBuf};

use clap::{Args, Parser, Subcommand, ValueEnum};

use crate::{
    app::{ActiveTab, Visual},
    audio::{MidiEngineChoice, TrackerEngineChoice},
    persistence::{GraphicsProtocol, Theme},
    queue::Repeat,
};

const KEYBIND_HELP: &str = "\
Shell keybindings:
  Tabs: 1 Files, 2 Queue, 3 Playlists, 4 Visualizer, 5 Patterns, 6 Settings; w/\\ split view, Tab switch focus
  Library: arrows/j/k browse, Enter open/play, a add/append, d delete, o Add paths, Ctrl+S Save As, Ctrl+O Load playlist
  Playback: Space pause/resume, n/p next/previous, s stop, [/] seek, g time, +/- volume, m mute, r repeat, z shuffle, R retry device
  Visuals & overlays: b SF2, v/d/Left/Right visuals, T theme, i info (,/. subsongs), ? help, q quit; F2 patterns, t/Home follow";

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum RepeatArg {
    Off,
    One,
    All,
}

impl From<RepeatArg> for Repeat {
    fn from(value: RepeatArg) -> Self {
        match value {
            RepeatArg::Off => Self::Off,
            RepeatArg::One => Self::One,
            RepeatArg::All => Self::All,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum TabArg {
    Library,
    Visualizer,
    Patterns,
    Settings,
}

impl From<TabArg> for ActiveTab {
    fn from(value: TabArg) -> Self {
        match value {
            TabArg::Library => Self::Library,
            TabArg::Visualizer => Self::Visualizer,
            TabArg::Patterns => Self::Timeline,
            TabArg::Settings => Self::Settings,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum VisualArg {
    Vfd,
    Scope,
    Spectrum,
    Spectrogram,
    Levels,
    #[value(name = "pitch-roll", alias = "note-dots")]
    PitchRoll,
    Dash,
}

impl From<VisualArg> for Visual {
    fn from(value: VisualArg) -> Self {
        match value {
            VisualArg::Vfd => Self::Vfd,
            VisualArg::Scope => Self::Scope,
            VisualArg::Spectrum => Self::Spectrum,
            VisualArg::Spectrogram => Self::Spectrogram,
            VisualArg::Levels => Self::Levels,
            VisualArg::PitchRoll => Self::NoteDots,
            VisualArg::Dash => Self::Dash,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ThemeArg {
    Classic,
    RetroWave,
    Vaporwave,
    Cyberpunk,
    VfdPhosphor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum GraphicsArg {
    Auto,
    Kitty,
    Sixel,
    #[value(name = "iterm2")]
    ITerm2,
    Off,
}

impl From<GraphicsArg> for GraphicsProtocol {
    fn from(value: GraphicsArg) -> Self {
        match value {
            GraphicsArg::Auto => Self::Auto,
            GraphicsArg::Kitty => Self::Kitty,
            GraphicsArg::Sixel => Self::Sixel,
            GraphicsArg::ITerm2 => Self::ITerm2,
            GraphicsArg::Off => Self::Off,
        }
    }
}

impl From<ThemeArg> for Theme {
    fn from(value: ThemeArg) -> Self {
        match value {
            ThemeArg::Classic => Self::Classic,
            ThemeArg::RetroWave => Self::RetroWave,
            ThemeArg::Vaporwave => Self::Vaporwave,
            ThemeArg::Cyberpunk => Self::Cyberpunk,
            ThemeArg::VfdPhosphor => Self::VfdPhosphor,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum TrackerEngineArg {
    Openmpt,
    Libxmp,
    Auto,
    Pt2,
    Ft2,
    St3,
    It2,
}

impl From<TrackerEngineArg> for TrackerEngineChoice {
    fn from(value: TrackerEngineArg) -> Self {
        match value {
            TrackerEngineArg::Openmpt => Self::OpenMpt,
            TrackerEngineArg::Libxmp => Self::LibXmp,
            TrackerEngineArg::Auto => Self::Auto,
            TrackerEngineArg::Pt2 => Self::ProTracker2,
            TrackerEngineArg::Ft2 => Self::FastTracker2,
            TrackerEngineArg::St3 => Self::ScreamTracker3,
            TrackerEngineArg::It2 => Self::ImpulseTracker2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum MidiEngineArg {
    Auto,
    Soundfont,
    Ymfmidi,
    Hardware,
}

impl From<MidiEngineArg> for MidiEngineChoice {
    fn from(value: MidiEngineArg) -> Self {
        match value {
            MidiEngineArg::Auto => Self::Auto,
            MidiEngineArg::Soundfont => Self::SoundFont,
            MidiEngineArg::Ymfmidi => Self::YmfMidi,
            MidiEngineArg::Hardware => Self::Hardware,
        }
    }
}

#[derive(Debug, Parser)]
#[command(
    name = "modtrak",
    version,
    about = "Terminal tracker and Standard MIDI music player",
    args_conflicts_with_subcommands = true,
    after_long_help = KEYBIND_HELP
)]
pub struct Cli {
    /// Probe a tracker file headlessly and exit (48 kHz stereo decode check)
    #[arg(
        long,
        value_name = "FILE",
        conflicts_with_all = [
            "paths", "play", "append", "recursive", "playlist", "soundfont",
            "volume", "mute", "repeat", "shuffle", "no_shuffle", "subsong",
            "tab", "visual", "theme", "graphics", "ascii", "safe_glyphs", "reduced_motion", "no_mouse",
            "no_mpris", "buffer_frames", "device", "tracker_engine", "midi_engine", "midi_out", "midi_in", "opl_bank", "no_save"
        ]
    )]
    pub probe: Option<PathBuf>,

    #[command(subcommand)]
    pub command: Option<Command>,

    #[command(flatten)]
    pub launch: LaunchArgs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ToggleArg {
    On,
    Off,
}

impl From<ToggleArg> for bool {
    fn from(value: ToggleArg) -> Self {
        matches!(value, ToggleArg::On)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum BitDepthArg {
    #[value(name = "16")]
    Pcm16,
    #[value(name = "32f")]
    Float32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ExportFormatArg {
    Wav,
    Wav32,
    Flac,
    Ogg,
    Opus,
    Raw16,
    Raw32f,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ShellArg {
    Bash,
    Zsh,
    Fish,
    Powershell,
    Elvish,
}

impl From<ShellArg> for clap_complete::Shell {
    fn from(value: ShellArg) -> Self {
        match value {
            ShellArg::Bash => Self::Bash,
            ShellArg::Zsh => Self::Zsh,
            ShellArg::Fish => Self::Fish,
            ShellArg::Powershell => Self::PowerShell,
            ShellArg::Elvish => Self::Elvish,
        }
    }
}

#[derive(Debug, Clone, Subcommand)]
pub enum Command {
    /// Print metadata and diagnostics for tracker, MIDI, or SoundFont files
    Info {
        /// Files to inspect (.mod, .xm, .s3m, .it, .mid, .midi, .sf2, .sf3)
        #[arg(required = true, value_name = "FILE")]
        files: Vec<PathBuf>,

        /// List tracker sample names
        #[arg(long)]
        samples: bool,

        /// List tracker instrument names
        #[arg(long)]
        instruments: bool,

        /// Tracker engine for inspecting module metadata
        #[arg(long, value_enum)]
        tracker_engine: Option<TrackerEngineArg>,

        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },

    /// Decode-verify a tracker or MIDI file headlessly
    Probe {
        /// Audio file to probe
        #[arg(value_name = "FILE")]
        file: PathBuf,

        /// SoundFont (.sf2/.sf3) path when probing a MIDI file with SoundFont synth
        #[arg(short, long, value_name = "PATH", env = "MODTRAK_SOUNDFONT")]
        soundfont: Option<PathBuf>,

        /// Tracker decoder engine
        #[arg(long, value_enum)]
        tracker_engine: Option<TrackerEngineArg>,

        /// MIDI synthesizer engine
        #[arg(long, value_enum)]
        midi_engine: Option<MidiEngineArg>,

        /// Built-in OPL3 FM bank index for ymfmidi
        #[arg(long)]
        opl_bank: Option<u16>,

        /// External OPL3 FM patch bank file (.wopl/.op2/.ad/.opl/.tmb)
        #[arg(long, value_name = "PATH")]
        opl_bank_file: Option<PathBuf>,

        /// Sample rate in Hz (16000..=192000)
        #[arg(long, default_value_t = 48_000, value_parser = clap::value_parser!(u32).range(16_000..=192_000))]
        sample_rate: u32,

        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },

    /// Inspect or manage saved playlists
    Playlist {
        #[command(subcommand)]
        action: PlaylistCommand,
    },

    /// Show resolved configuration, data, and playlist paths
    Paths {
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },

    /// List available audio output devices and default stream formats
    Devices {
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },

    /// Render tracker, chip, or MIDI file(s) offline to audio (or raw PCM to `-` stdout)
    Render {
        /// Input file(s) or directory
        #[arg(required = true, value_name = "INPUT...")]
        inputs: Vec<PathBuf>,

        /// Output file path (`-` for raw PCM on stdout) or output directory in batch mode
        #[arg(short, long, value_name = "OUTPUT")]
        output: PathBuf,

        /// Recurse into subdirectories when an input is a directory
        #[arg(short = 'R', long)]
        recursive: bool,

        /// Parallel worker jobs for batch rendering
        #[arg(short = 'j', long, value_name = "N")]
        jobs: Option<usize>,

        /// SoundFont (.sf2/.sf3) path when rendering a MIDI file with SoundFont synth
        #[arg(short, long, value_name = "PATH", env = "MODTRAK_SOUNDFONT")]
        soundfont: Option<PathBuf>,

        /// Tracker decoder engine
        #[arg(long, value_enum)]
        tracker_engine: Option<TrackerEngineArg>,

        /// MIDI synthesizer engine
        #[arg(long, value_enum)]
        midi_engine: Option<MidiEngineArg>,

        /// Built-in OPL3 FM bank index for ymfmidi
        #[arg(long)]
        opl_bank: Option<u16>,

        /// External OPL3 FM patch bank file (.wopl/.op2/.ad/.opl/.tmb)
        #[arg(long, value_name = "PATH")]
        opl_bank_file: Option<PathBuf>,

        /// Sample rate in Hz (16000..=192000)
        #[arg(long, default_value_t = 48_000, value_parser = clap::value_parser!(u32).range(16_000..=192_000))]
        sample_rate: u32,

        /// Tracker subsong index (0-based)
        #[arg(long, default_value_t = 0)]
        subsong: usize,

        /// Render every subsong to separate files (<stem>_subNN.<ext>)
        #[arg(long)]
        all_subsongs: bool,

        /// Mute channels during export (hex mask like 0x05 or comma-separated 1-based list like 1,3)
        #[arg(long, value_name = "MASK")]
        mute_mask: Option<String>,

        /// Output sample format (16-bit PCM or 32-bit float WAV)
        #[arg(long, value_enum, default_value_t = BitDepthArg::Pcm16)]
        bit_depth: BitDepthArg,

        /// Output container/codec format (inferred from output extension if omitted)
        #[arg(long, value_enum)]
        format: Option<ExportFormatArg>,

        /// Ogg Vorbis VBR quality (-0.1..=1.0, default 0.6)
        #[arg(long, value_name = "QUALITY")]
        quality: Option<f32>,

        /// Opus target bitrate in kbps (16..=510, default 128)
        #[arg(long, value_name = "KBPS")]
        bitrate: Option<u32>,

        /// Maximum duration to render in seconds
        #[arg(long, value_name = "SECONDS")]
        max_duration: Option<f64>,

        /// Render each channel as a separate stem (<stem>_chNN.<ext>)
        #[arg(long)]
        stems: bool,

        /// Render only a specific order range (e.g. 2..5)
        #[arg(long, value_name = "START..END")]
        order_range: Option<String>,

        /// Tracker loop count (0 = play once, N = loop N times)
        #[arg(long, default_value_t = 0)]
        loop_count: i32,

        /// Fade-out duration in seconds when max-duration is set
        #[arg(long, value_name = "SECONDS")]
        fadeout: Option<f64>,

        /// Stereo separation percentage (0..200)
        #[arg(long, value_parser = clap::value_parser!(u16).range(0..=200))]
        stereo_separation: Option<u16>,
    },

    /// Extract all non-empty tracker samples as WAV files with loop metadata
    Rip {
        /// Input tracker module file
        #[arg(value_name = "INPUT")]
        input: PathBuf,

        /// Output directory for extracted sample WAVs
        #[arg(short, long, value_name = "DIR", default_value = ".")]
        output: PathBuf,

        /// Also emit DAW-ready .sfz instrument mappings alongside ripped WAVs
        #[arg(long)]
        sfz: bool,
    },

    /// Dump tracker pattern rows to stdout as plain text or JSON
    DumpPatterns {
        /// Input tracker module file
        #[arg(value_name = "FILE")]
        file: PathBuf,

        /// Restrict output to a single order index (0-based)
        #[arg(long, value_name = "INDEX")]
        order: Option<usize>,

        /// Tracker decoder engine
        #[arg(long, value_enum)]
        tracker_engine: Option<TrackerEngineArg>,

        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },

    /// Generate shell completion scripts
    Completions {
        /// Target shell
        #[arg(value_enum)]
        shell: ShellArg,
    },

    /// Resume or start playback on the active ModTrak instance
    Play,

    /// Pause playback on the active ModTrak instance
    Pause,

    /// Stop playback on the active ModTrak instance
    Stop,

    /// Skip to the next track on the active ModTrak instance
    Next,

    /// Skip to the previous track on the active ModTrak instance
    #[command(visible_alias = "previous")]
    Prev,

    /// Seek on the active ModTrak instance (seconds, MM:SS, +N, or -N)
    Seek {
        /// Target position or relative offset
        #[arg(allow_hyphen_values = true)]
        target: String,
    },

    /// Set or adjust volume on the active ModTrak instance (0..=100, +N, or -N)
    Volume {
        /// Percentage or relative delta
        #[arg(allow_hyphen_values = true)]
        value: String,
    },

    /// Toggle or set mute on the active ModTrak instance
    Mute {
        /// Optional explicit state
        #[arg(value_enum)]
        state: Option<ToggleArg>,
    },

    /// Set repeat mode on the active ModTrak instance
    Repeat {
        /// Repeat mode
        #[arg(value_enum)]
        mode: RepeatArg,
    },

    /// Toggle or set shuffle on the active ModTrak instance
    Shuffle {
        /// Optional explicit state
        #[arg(value_enum)]
        state: Option<ToggleArg>,
    },

    /// Select tracker subsong on the active ModTrak instance (index, next, or prev)
    Subsong {
        /// Subsong index, 'next', or 'prev'
        target: String,
    },

    /// Enqueue files into the active ModTrak instance
    #[command(visible_alias = "add")]
    Enqueue {
        /// Files to enqueue
        #[arg(required = true, value_name = "PATH")]
        paths: Vec<PathBuf>,
    },

    /// Print playback status of the active ModTrak instance
    Status {
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },

    /// Stream playback status updates as they change (ideal for status bars and overlays)
    Watch {
        /// Output newline-delimited JSON objects
        #[arg(long)]
        json: bool,

        /// Poll interval in milliseconds (50..=5000, default 200)
        #[arg(long, default_value_t = 200, value_parser = clap::value_parser!(u64).range(50..=5000))]
        interval_ms: u64,
    },

    /// Null-test two tracker engines in lockstep (A - B divergence metrics and optional diff WAV)
    Diff {
        /// Input tracker module file
        file: PathBuf,

        /// Engine A (default: openmpt)
        #[arg(long, value_enum, default_value_t = TrackerEngineArg::Openmpt)]
        engine_a: TrackerEngineArg,

        /// Engine B (default: libxmp)
        #[arg(long, value_enum, default_value_t = TrackerEngineArg::Libxmp)]
        engine_b: TrackerEngineArg,

        /// Maximum duration in seconds to compare (default: 30)
        #[arg(long, default_value_t = 30.0)]
        seconds: f64,

        /// Sample rate in Hz (default: 48000)
        #[arg(long, default_value_t = 48_000)]
        sample_rate: u32,

        /// Optional output WAV path for the (A - B) difference signal
        #[arg(short, long, value_name = "WAV")]
        output: Option<PathBuf>,

        /// Emit machine-readable JSON
        #[arg(long)]
        json: bool,
    },

    /// Export a tracker module's pattern note data to a Standard MIDI File (.mid Type-1)
    ExportMidi {
        /// Input tracker module file
        file: PathBuf,

        /// Output .mid file path
        #[arg(short, long, value_name = "MID")]
        output: PathBuf,

        /// Tracker engine used to parse patterns
        #[arg(long, value_enum)]
        tracker_engine: Option<TrackerEngineArg>,
    },

    /// Render a headless oscilloscope/spectrum video (.mp4/.mkv) piped through ffmpeg
    RenderVideo {
        /// Input tracker, MIDI, or chiptune file
        file: PathBuf,

        /// Output video file path (e.g. out.mp4)
        #[arg(short, long, value_name = "VIDEO")]
        output: PathBuf,

        /// Video width in pixels (default: 1280)
        #[arg(long, default_value_t = 1280)]
        width: u32,

        /// Video height in pixels (default: 720)
        #[arg(long, default_value_t = 720)]
        height: u32,

        /// Video framerate (default: 60)
        #[arg(long, default_value_t = 60)]
        fps: u32,

        /// Optional max duration in seconds
        #[arg(long)]
        seconds: Option<f64>,
    },

    /// Quit the active ModTrak instance cleanly
    Quit,
}

#[derive(Debug, Clone, Subcommand)]
pub enum PlaylistCommand {
    /// List saved playlists
    List {
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Show tracks inside a saved playlist
    Show {
        /// Saved playlist name
        name: String,
        /// Output machine-readable JSON
        #[arg(long)]
        json: bool,
    },
    /// Rename a saved playlist
    Rename {
        /// Existing playlist name
        from: String,
        /// New playlist name
        to: String,
    },
    /// Delete a saved playlist
    Delete {
        /// Saved playlist name
        name: String,
    },
    /// Import an external .m3u/.m3u8/.pls playlist into saved playlists
    Import {
        /// Source .m3u, .m3u8, or .pls file
        #[arg(value_name = "FILE")]
        file: PathBuf,
        /// Saved playlist name (defaults to file stem)
        #[arg(long)]
        name: Option<String>,
        /// Overwrite an existing saved playlist with the same name
        #[arg(long)]
        overwrite: bool,
    },
    /// Export a saved playlist to an external .m3u/.m3u8/.pls file
    Export {
        /// Saved playlist name
        name: String,
        /// Destination .m3u, .m3u8, or .pls file
        #[arg(short, long, value_name = "OUTPUT")]
        output: PathBuf,
        /// Overwrite an existing destination file
        #[arg(long)]
        overwrite: bool,
    },
    /// Render a saved playlist into a single gapless mixtape audio file with a .cue sheet
    Render {
        /// Saved playlist name
        name: String,
        /// Output audio file path (.wav, .flac, .ogg, .opus)
        #[arg(short, long, value_name = "OUTPUT")]
        output: PathBuf,
        /// Companion .cue sheet path (defaults to <output>.cue)
        #[arg(long, value_name = "CUE")]
        cue: Option<PathBuf>,
        /// Output format override
        #[arg(long, value_enum)]
        format: Option<ExportFormatArg>,
        /// Sample rate in Hz (16000..=192000)
        #[arg(long, default_value_t = 48_000, value_parser = clap::value_parser!(u32).range(16_000..=192_000))]
        sample_rate: u32,
        /// SoundFont (.sf2/.sf3) path for MIDI tracks
        #[arg(short, long, value_name = "PATH", env = "MODTRAK_SOUNDFONT")]
        soundfont: Option<PathBuf>,
        /// Tracker decoder engine
        #[arg(long, value_enum)]
        tracker_engine: Option<TrackerEngineArg>,
        /// MIDI synthesizer engine
        #[arg(long, value_enum)]
        midi_engine: Option<MidiEngineArg>,
        /// Built-in OPL3 FM bank index
        #[arg(long)]
        opl_bank: Option<u16>,
    },
}

#[derive(Debug, Clone, Default, Args)]
pub struct LaunchArgs {
    /// Files or directories to import on startup
    #[arg(value_name = "PATH")]
    pub paths: Vec<PathBuf>,

    /// Auto-start playback of the first imported or queued track
    #[arg(short, long)]
    pub play: bool,

    /// Append CLI paths or playlist to the restored session queue instead of replacing it
    #[arg(short, long)]
    pub append: bool,

    /// Recursively collect supported audio files from any directory passed on the CLI
    #[arg(short = 'R', long)]
    pub recursive: bool,

    /// Load a saved playlist by name on startup
    #[arg(short = 'P', long, value_name = "NAME")]
    pub playlist: Option<String>,

    /// SoundFont (.sf2) path for MIDI playback (session-only override)
    #[arg(short, long, value_name = "PATH", env = "MODTRAK_SOUNDFONT")]
    pub soundfont: Option<PathBuf>,

    /// Initial output volume percentage (0..=100, session-only override)
    #[arg(short, long, value_name = "PERCENT", value_parser = clap::value_parser!(u8).range(0..=100))]
    pub volume: Option<u8>,

    /// Start muted (session-only override)
    #[arg(long)]
    pub mute: bool,

    /// Initial repeat mode (session-only override)
    #[arg(short, long, value_enum)]
    pub repeat: Option<RepeatArg>,

    /// Enable shuffle on startup (session-only override)
    #[arg(short = 'z', long, conflicts_with = "no_shuffle")]
    pub shuffle: bool,

    /// Disable shuffle on startup (session-only override)
    #[arg(long, conflicts_with = "shuffle")]
    pub no_shuffle: bool,

    /// Initial tracker subsong index (0-based)
    #[arg(long, value_name = "INDEX")]
    pub subsong: Option<usize>,

    /// Initial UI tab (session-only override)
    #[arg(short, long, value_enum)]
    pub tab: Option<TabArg>,

    /// Initial visualizer mode (session-only override)
    #[arg(long, value_enum)]
    pub visual: Option<VisualArg>,

    /// Color theme (session-only override)
    #[arg(long, value_enum)]
    pub theme: Option<ThemeArg>,

    /// Terminal pixel graphics protocol (session-only override)
    #[arg(long, value_enum)]
    pub graphics: Option<GraphicsArg>,

    /// Force ASCII-only rendering (session-only override)
    #[arg(long)]
    pub ascii: bool,

    /// Use CMD/Consolas-safe box and block glyphs without Braille or emoji (session-only override)
    #[arg(long)]
    pub safe_glyphs: bool,

    /// Disable UI motion and animations (session-only override)
    #[arg(long)]
    pub reduced_motion: bool,

    /// Disable terminal mouse capture (session-only override)
    #[arg(long)]
    pub no_mouse: bool,

    /// Disable Linux MPRIS D-Bus integration (session-only override)
    #[arg(long)]
    pub no_mpris: bool,

    /// Audio output buffer size in frames (64..=16384, session-only override)
    #[arg(long, value_name = "FRAMES", value_parser = clap::value_parser!(u32).range(64..=16384))]
    pub buffer_frames: Option<u32>,

    /// Audio output device name (session-only override; see `modtrak devices`)
    #[arg(long, value_name = "NAME")]
    pub device: Option<String>,

    /// Tracker decoder engine (session-only override)
    #[arg(long, value_enum)]
    pub tracker_engine: Option<TrackerEngineArg>,

    /// MIDI synthesizer engine (session-only override)
    #[arg(long, value_enum)]
    pub midi_engine: Option<MidiEngineArg>,

    /// Hardware MIDI output port name or substring (session-only override)
    #[arg(long, value_name = "PORT")]
    pub midi_out: Option<String>,

    /// USB / hardware MIDI input port name or substring (session-only override)
    #[arg(long, value_name = "PORT")]
    pub midi_in: Option<String>,

    /// Built-in OPL3 FM bank index for ymfmidi (session-only override)
    #[arg(long, value_name = "INDEX")]
    pub opl_bank: Option<u16>,

    /// Do not write settings.toml or data.db changes to disk
    #[arg(long)]
    pub no_save: bool,

    /// Start in compact 3-5 line mini-player mode
    #[arg(long)]
    pub mini: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct StartupOptions {
    pub paths: Vec<PathBuf>,
    pub play: bool,
    pub append: bool,
    pub recursive: bool,
    pub playlist: Option<String>,
    pub soundfont: Option<PathBuf>,
    pub volume: Option<f32>,
    pub mute: bool,
    pub repeat: Option<Repeat>,
    pub shuffle: Option<bool>,
    pub subsong: Option<usize>,
    pub tab: Option<ActiveTab>,
    pub visual: Option<Visual>,
    pub theme: Option<Theme>,
    pub graphics: Option<GraphicsProtocol>,
    pub ascii: bool,
    pub safe_glyphs: bool,
    pub reduced_motion: bool,
    pub no_mouse: bool,
    pub no_mpris: bool,
    pub buffer_frames: Option<u32>,
    pub device: Option<String>,
    pub tracker_engine: Option<TrackerEngineChoice>,
    pub midi_engine: Option<MidiEngineChoice>,
    pub midi_out: Option<String>,
    pub midi_in: Option<String>,
    pub opl_bank: Option<u16>,
    pub no_save: bool,
    pub mini: bool,
}

impl From<LaunchArgs> for StartupOptions {
    fn from(args: LaunchArgs) -> Self {
        let shuffle = if args.shuffle {
            Some(true)
        } else if args.no_shuffle {
            Some(false)
        } else {
            None
        };
        Self {
            paths: args.paths,
            play: args.play,
            append: args.append,
            recursive: args.recursive,
            playlist: args.playlist,
            soundfont: args.soundfont,
            volume: args.volume.map(|pct| f32::from(pct) / 100.0),
            mute: args.mute,
            repeat: args.repeat.map(Into::into),
            shuffle,
            subsong: args.subsong,
            tab: args.tab.map(Into::into),
            visual: args.visual.map(Into::into),
            theme: args.theme.map(Into::into),
            graphics: args.graphics.map(Into::into),
            ascii: args.ascii,
            safe_glyphs: args.safe_glyphs,
            reduced_motion: args.reduced_motion,
            no_mouse: args.no_mouse,
            no_mpris: args.no_mpris,
            buffer_frames: args.buffer_frames,
            device: args.device,
            tracker_engine: args.tracker_engine.map(Into::into),
            midi_engine: args.midi_engine.map(Into::into),
            midi_out: args.midi_out,
            midi_in: args.midi_in,
            opl_bank: args.opl_bank,
            no_save: args.no_save,
            mini: args.mini,
        }
    }
}

pub fn parse() -> Cli {
    Cli::parse()
}

pub fn try_parse_from<I, T>(itr: I) -> Result<Cli, clap::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    Cli::try_parse_from(itr)
}
