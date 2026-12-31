#![cfg_attr(debug_assertions, deny(warnings))]

mod analysis;
mod app;
mod audio;
mod cli;
mod concurrency;
mod files;
mod input;
mod keymap;
mod library;
mod persistence;
mod platform;
mod queue;
mod ui;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Generation(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct EntryId(pub u64);

pub const PCM_BLOCK_FRAMES: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub generation: Generation,
    pub song_frame: u64,
    pub left: f32,
    pub right: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PcmBlock {
    pub generation: Generation,
    pub start_song_frame: u64,
    pub len: u16,
    pub samples: [[f32; 2]; PCM_BLOCK_FRAMES],
}

impl PcmBlock {
    pub const fn empty(generation: Generation, start_song_frame: u64) -> Self {
        Self {
            generation,
            start_song_frame,
            len: 0,
            samples: [[0.0; 2]; PCM_BLOCK_FRAMES],
        }
    }

    pub fn single(frame: Frame) -> Self {
        let mut block = Self::empty(frame.generation, frame.song_frame);
        block.len = 1;
        block.samples[0] = [frame.left, frame.right];
        block
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct End {
    pub generation: Generation,
    pub end_sequence: u64,
    pub total_frames: u64,
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[allow(clippy::large_enum_variant)]
pub enum PcmChunk {
    Block(PcmBlock),
    End(End),
}

impl PcmChunk {
    pub fn single_frame(generation: Generation, song_frame: u64, left: f32, right: f32) -> Self {
        Self::Block(PcmBlock::single(Frame {
            generation,
            song_frame,
            left,
            right,
        }))
    }

    pub const fn end(generation: Generation, total_frames: u64, end_sequence: u64) -> Self {
        Self::End(End {
            generation,
            end_sequence,
            total_frames,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrainAck {
    pub generation: Generation,
    pub end_sequence: u64,
    pub consumed_frames: u64,
}

/// Panic-free `Duration` from seconds: NaN, infinite, negative, or overflowing input yields zero.
pub fn secs_to_duration(secs: f64) -> std::time::Duration {
    std::time::Duration::try_from_secs_f64(secs).unwrap_or_default()
}

use std::{
    env,
    io::{self, IsTerminal, Stdout},
    time::{Duration, Instant},
};

use crossterm::{
    cursor::{Hide, Show},
    event::{
        self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
        EnableFocusChange, EnableMouseCapture, Event, KeyEventKind, MouseEventKind,
    },
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};
use crate::{
    app::App,
    audio::tracker::Tracker,
    cli::StartupOptions,
    files::Browser,
    input::{handle_key, handle_mouse, handle_paste},
};

use ratatui::{Terminal, layout::Rect};

#[cfg(feature = "fast-alloc")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

const UNFOCUSED_FRAME_INTERVAL: Duration = Duration::from_millis(200);
const MAX_ADAPTIVE_FRAME_INTERVAL: Duration = Duration::from_millis(66);

struct FramePacer {
    base: Duration,
    current: Duration,
    slow_streak: u8,
    fast_streak: u8,
}

impl FramePacer {
    fn new(base: Duration) -> Self {
        Self {
            base,
            current: base,
            slow_streak: 0,
            fast_streak: 0,
        }
    }

    fn reset(&mut self) {
        self.current = self.base;
        self.slow_streak = 0;
        self.fast_streak = 0;
    }

    fn effective_interval(&self, focused: bool) -> Duration {
        if focused {
            self.current
        } else {
            self.current.max(UNFOCUSED_FRAME_INTERVAL)
        }
    }

    fn is_degraded(&self) -> bool {
        self.current >= Duration::from_millis(48)
    }

    fn gfx_scale_pct(&self) -> u8 {
        if self.current >= Duration::from_millis(48) {
            40
        } else if self.current >= Duration::from_millis(32) {
            65
        } else {
            100
        }
    }

    fn record_busy(&mut self) {
        self.fast_streak = 0;
        self.slow_streak = self.slow_streak.saturating_add(1);
        if self.slow_streak >= 3 {
            self.slow_streak = 0;
            self.current =
                (self.current + Duration::from_millis(16)).min(MAX_ADAPTIVE_FRAME_INTERVAL);
        }
    }

    fn record_frame(&mut self, render_elapsed: Duration) {
        if render_elapsed > (self.current * 3) / 4 {
            self.record_busy();
        } else if render_elapsed <= (self.base * 5) / 8 {
            self.slow_streak = 0;
            self.fast_streak = self.fast_streak.saturating_add(1);
            if self.fast_streak >= 8 {
                self.fast_streak = 0;
                self.current = self
                    .current
                    .saturating_sub(Duration::from_millis(8))
                    .max(self.base);
            }
        } else {
            self.slow_streak = 0;
            self.fast_streak = 0;
        }
    }
}

fn publish_frame(
    terminal: &mut Terminal<ui::presenter::StagingBackend>,
    presenter: &ui::presenter::PresenterHandle,
    app: &mut App,
) {
    let area = terminal.get_frame().area();
    let buf = terminal.current_buffer_mut();
    if buf.area != area {
        buf.resize(area);
    }
    buf.reset();
    {
        let mut frame = terminal.get_frame();
        ui::render(&mut frame, app);
    }
    presenter.publish_swap(terminal.current_buffer_mut(), &mut app.graphics_frame);
}

#[cfg(windows)]
static CTRL_QUIT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(windows)]
static SHUTDOWN_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(windows)]
#[allow(unsafe_code)]
unsafe extern "system" fn console_ctrl_handler(ctrl_type: u32) -> i32 {
    use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, CTRL_CLOSE_EVENT};
    match ctrl_type {
        CTRL_C_EVENT | CTRL_BREAK_EVENT => {
            CTRL_QUIT.store(true, std::sync::atomic::Ordering::SeqCst);
            1
        }
        CTRL_CLOSE_EVENT => {
            CTRL_QUIT.store(true, std::sync::atomic::Ordering::SeqCst);
            let deadline = Instant::now() + Duration::from_secs(3);
            while !SHUTDOWN_DONE.load(std::sync::atomic::Ordering::SeqCst)
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(10));
            }
            1
        }
        _ => 0,
    }
}

fn ctrl_quit_requested() -> bool {
    #[cfg(windows)]
    {
        CTRL_QUIT.load(std::sync::atomic::Ordering::SeqCst)
    }
    #[cfg(not(windows))]
    {
        false
    }
}

struct ConsoleGuard {
    #[cfg(windows)]
    prev_in_cp: u32,
    #[cfg(windows)]
    prev_out_cp: u32,
    #[cfg(windows)]
    ctrl_handler_installed: bool,
    vt_enabled: bool,
}

impl ConsoleGuard {
    #[cfg_attr(windows, allow(unsafe_code))]
    fn init() -> Self {
        #[cfg(windows)]
        {
            use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
            use windows_sys::Win32::System::Console::{
                ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleCP, GetConsoleMode,
                GetConsoleOutputCP, GetStdHandle, STD_OUTPUT_HANDLE, SetConsoleCP,
                SetConsoleCtrlHandler, SetConsoleMode, SetConsoleOutputCP,
            };
            const CP_UTF8: u32 = 65001;

            CTRL_QUIT.store(false, std::sync::atomic::Ordering::SeqCst);
            SHUTDOWN_DONE.store(false, std::sync::atomic::Ordering::SeqCst);
            // SAFETY: Standard Win32 console queries/updates with valid out-pointers and static handler callback.
            let (prev_in_cp, prev_out_cp, vt_enabled, ctrl_handler_installed) = unsafe {
                let prev_in = GetConsoleCP();
                let prev_out = GetConsoleOutputCP();
                let _ = SetConsoleCP(CP_UTF8);
                let _ = SetConsoleOutputCP(CP_UTF8);
                let handle = GetStdHandle(STD_OUTPUT_HANDLE);
                let mut vt = false;
                if !handle.is_null() && handle != INVALID_HANDLE_VALUE {
                    let mut mode = 0_u32;
                    if GetConsoleMode(handle, &mut mode) != 0
                        && ((mode & ENABLE_VIRTUAL_TERMINAL_PROCESSING) != 0
                            || SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING)
                                != 0)
                    {
                        vt = true;
                    }
                }
                let handler_ok = SetConsoleCtrlHandler(Some(console_ctrl_handler), 1) != 0;
                (prev_in, prev_out, vt, handler_ok)
            };
            Self {
                prev_in_cp,
                prev_out_cp,
                ctrl_handler_installed,
                vt_enabled,
            }
        }
        #[cfg(not(windows))]
        {
            Self { vt_enabled: false }
        }
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
impl Drop for ConsoleGuard {
    fn drop(&mut self) {
        use windows_sys::Win32::System::Console::{
            SetConsoleCP, SetConsoleCtrlHandler, SetConsoleOutputCP,
        };
        // SAFETY: Restores the console codepages and removes the static handler installed in `install`.
        unsafe {
            if self.ctrl_handler_installed {
                let _ = SetConsoleCtrlHandler(Some(console_ctrl_handler), 0);
            }
            if self.prev_in_cp != 0 {
                let _ = SetConsoleCP(self.prev_in_cp);
            }
            if self.prev_out_cp != 0 {
                let _ = SetConsoleOutputCP(self.prev_out_cp);
            }
        }
        SHUTDOWN_DONE.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

struct TerminalSession {
    stdout: Stdout,
    alternate: bool,
    paste: bool,
    focus: bool,
    mouse: bool,
    cursor_hidden: bool,
}

impl TerminalSession {
    fn enter(mouse_enabled: bool) -> io::Result<Self> {
        enable_raw_mode()?;
        let mut session = Self {
            stdout: io::stdout(),
            alternate: false,
            paste: false,
            focus: false,
            mouse: false,
            cursor_hidden: false,
        };
        session.alternate = true;
        execute!(session.stdout, EnterAlternateScreen)?;
        session.paste = true;
        execute!(session.stdout, EnableBracketedPaste)?;
        session.focus = true;
        execute!(session.stdout, EnableFocusChange)?;
        if mouse_enabled {
            session.mouse = true;
            execute!(session.stdout, EnableMouseCapture)?;
        }
        session.cursor_hidden = true;
        execute!(session.stdout, Hide)?;
        Ok(session)
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        if self.cursor_hidden {
            let _ = execute!(self.stdout, Show);
        }
        if self.mouse {
            let _ = execute!(self.stdout, DisableMouseCapture);
        }
        if self.focus {
            let _ = execute!(self.stdout, DisableFocusChange);
        }
        if self.paste {
            let _ = execute!(self.stdout, DisableBracketedPaste);
        }
        if self.alternate {
            let _ = execute!(self.stdout, LeaveAlternateScreen);
        }
        let _ = disable_raw_mode();
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn fd_is_fifo(fd: rustix::fd::BorrowedFd<'_>) -> bool {
    let Ok(stat) = rustix::fs::fstat(fd) else {
        return false;
    };
    rustix::fs::FileType::from_raw_mode(stat.st_mode) == rustix::fs::FileType::Fifo
}

#[cfg(all(unix, not(target_os = "macos")))]
fn terminal_launch_prefix(term_bin: &str) -> &'static [&'static str] {
    let name = std::path::Path::new(term_bin)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or(term_bin);
    match name {
        "xdg-terminal-exec" => &[],
        "gnome-terminal" => &["--"],
        "wezterm" => &["start", "--"],
        _ => &["-e"],
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn candidate_terminals(desktop: Option<&str>, env_terminal: Option<&str>) -> Vec<String> {
    let mut out = Vec::new();
    let mut push_unique = |item: &str| {
        if !item.is_empty() && !out.iter().any(|existing| existing == item) {
            out.push(item.to_owned());
        }
    };

    if let Some(term) = env_terminal {
        push_unique(term);
    }
    push_unique("xdg-terminal-exec");

    let desktop_lower = desktop.unwrap_or_default().to_ascii_lowercase();
    if desktop_lower.contains("kde") {
        push_unique("konsole");
    } else if desktop_lower.contains("gnome") {
        push_unique("kgx");
        push_unique("gnome-terminal");
    } else if desktop_lower.contains("xfce") {
        push_unique("xfce4-terminal");
    }

    for fallback in [
        "konsole",
        "kitty",
        "alacritty",
        "wezterm",
        "ghostty",
        "foot",
        "gnome-terminal",
        "kgx",
        "xfce4-terminal",
        "mate-terminal",
        "tilix",
        "terminator",
        "urxvt",
        "st",
        "x-terminal-emulator",
        "xterm",
    ] {
        push_unique(fallback);
    }
    out
}

fn try_relaunch_in_terminal() -> bool {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if env::var_os("MODTRAK_TERMINAL_REEXEC").is_some() {
            return false;
        }
        let has_display = env::var_os("DISPLAY").is_some_and(|v| !v.is_empty())
            || env::var_os("WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty());
        if !has_display {
            return false;
        }
        // Only auto-spawn a terminal window for non-piped launches (e.g. file manager double-click).
        if fd_is_fifo(rustix::stdio::stdin()) || fd_is_fifo(rustix::stdio::stdout()) {
            return false;
        }
        let Ok(exe) = env::current_exe() else {
            return false;
        };
        let args: Vec<std::ffi::OsString> = env::args_os().skip(1).collect();
        let desktop = env::var("XDG_CURRENT_DESKTOP").ok();
        let env_terminal = env::var("TERMINAL").ok();

        for term in candidate_terminals(desktop.as_deref(), env_terminal.as_deref()) {
            let mut cmd = std::process::Command::new(&term);
            cmd.args(terminal_launch_prefix(&term))
                .arg(&exe)
                .args(&args)
                .env("MODTRAK_TERMINAL_REEXEC", "1")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null());
            if cmd.spawn().is_ok() {
                return true;
            }
        }
        false
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        false
    }
}

fn run_shell(options: StartupOptions) -> anyhow::Result<()> {
    if !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        if try_relaunch_in_terminal() {
            return Ok(());
        }
        anyhow::bail!("modtrak needs a terminal; use --help or --probe without one");
    }
    crate::platform::logging::init();
    log::info!("ModTrak TUI session started");
    #[cfg(unix)]
    if let Ok(dev_null) = std::fs::OpenOptions::new().write(true).open("/dev/null") {
        let _ = rustix::stdio::dup2_stderr(&dev_null);
    }
    let console = ConsoleGuard::init();
    let mut app = App::default();
    app.library_mode = true;
    app.dispatch_os_alerts = true;
    app.apply_startup_options(options);
    let term = env::var("TERM").ok();
    let colorterm = env::var("COLORTERM").ok();
    let clicolor = env::var("CLICOLOR").ok();
    let wt_session = env::var("WT_SESSION").ok().filter(|v| !v.is_empty());
    let term_program = env::var("TERM_PROGRAM").ok().filter(|v| !v.is_empty());
    let conemu_pid = env::var("ConEmuPID").ok().filter(|v| !v.is_empty());
    let msystem = env::var("MSYSTEM").ok().filter(|v| !v.is_empty());
    let caps = ui::TerminalCapabilities::detect(&ui::TerminalHints {
        is_windows: cfg!(windows),
        term: term.as_deref(),
        colorterm: colorterm.as_deref(),
        no_color: env::var_os("NO_COLOR").is_some(),
        clicolor: clicolor.as_deref(),
        wt_session: wt_session.as_deref(),
        term_program: term_program.as_deref(),
        conemu_pid: conemu_pid.as_deref(),
        msystem: msystem.as_deref(),
        vt_enabled: console.vt_enabled,
    });
    app.ascii_mode |= caps.auto_ascii;
    app.safe_glyphs |= caps.safe_glyphs;
    app.low_bandwidth_console = caps.low_bandwidth;
    app.color_depth = caps.color_depth;
    app.visual_state.ascii = app.ascii_mode;
    app.visual_state.safe_glyphs = app.safe_glyphs;
    let frame_interval = if caps.low_bandwidth {
        Duration::from_millis(50)
    } else if env::var_os("TMUX").is_some() || (cfg!(windows) && !caps.synchronized_output) {
        Duration::from_millis(33)
    } else {
        Duration::from_millis(16)
    };
    // Drop the terminal guard before App: Browser::drop can wait for blocked filesystem I/O.
    let mut session = TerminalSession::enter(app.mouse_enabled)?;
    let (cols, rows) = crossterm::terminal::size()?;
    let in_multiplexer = env::var_os("TMUX").is_some() || env::var_os("STY").is_some();
    let can_probe_vt = (!cfg!(windows) || console.vt_enabled)
        && !caps.low_bandwidth
        && !app.ascii_mode
        && caps.color_depth == ui::ColorDepth::TrueColor;
    let can_probe_kitty = can_probe_vt
        && (!in_multiplexer
            || matches!(
                app.graphics,
                crate::persistence::GraphicsProtocol::Kitty
                    | crate::persistence::GraphicsProtocol::Sixel
                    | crate::persistence::GraphicsProtocol::ITerm2
            ));
    let probe_graphics =
        can_probe_kitty && app.graphics != crate::persistence::GraphicsProtocol::Off;
    #[cfg(windows)]
    {
        if can_probe_vt {
            let (support, cell_px) = ui::kitty::probe_windows_terminal(probe_graphics, cols, rows);
            app.kitty_support = support;
            app.cell_px = cell_px.unwrap_or_default();
        }
    }
    #[cfg(not(windows))]
    {
        let skip_shm = env::var_os("SSH_TTY").is_some() || env::var_os("SSH_CONNECTION").is_some();
        app.kitty_support = if probe_graphics {
            ui::kitty::probe_kitty_support(skip_shm)
        } else {
            ui::KittySupport::None
        };
        app.cell_px = ui::kitty::query_cell_pixel_size().unwrap_or_default();
    }
    let mut presenter_kitty = app.effective_kitty_support();
    log::debug!(
        "Terminal graphics probe: detected={:?}, effective={:?}, cell_px={}x{} (win={}x{} @ {}x{})",
        app.kitty_support,
        presenter_kitty,
        app.cell_px.width,
        app.cell_px.height,
        app.cell_px.win_width,
        app.cell_px.win_height,
        app.cell_px.win_cols,
        app.cell_px.win_rows,
    );
    let initial_area = Rect::new(0, 0, cols, rows);
    let mut terminal = Terminal::new(ui::presenter::StagingBackend::new(cols, rows))
        .map_err(|never| match never {})?;
    let mut presenter = ui::presenter::PresenterHandle::spawn(
        initial_area,
        caps.synchronized_output,
        presenter_kitty,
    )?;
    const SPLASH_GRACE: Duration = Duration::from_millis(150);
    let boot_started = Instant::now();
    {
        let area = terminal.get_frame().area();
        let buf = terminal.current_buffer_mut();
        if buf.area != area {
            buf.resize(area);
        }
        buf.reset();
        {
            let mut frame = terminal.get_frame();
            ui::render_startup_splash(&mut frame, &app, Duration::ZERO, "Initializing audio…");
        }
        presenter.arm_startup_splash(terminal.current_buffer_mut().clone(), SPLASH_GRACE);
    }
    app.browser = Some(Browser::new(env::current_dir()?)?);
    app.open_audio();
    app.apply_cli_audio_overrides();
    app.start_mpris();
    app.start_ipc();

    let mut last_splash_draw: Option<Instant> = None;
    while !app.storage.ready && app.browser.is_some() && !app.quitting {
        app.tick();
        if app.storage.ready {
            break;
        }
        if event::poll(Duration::from_millis(16))? {
            loop {
                match event::read()? {
                    Event::Key(key) if key.kind != KeyEventKind::Release => {
                        let ctrl_c = key.code == crossterm::event::KeyCode::Char('c')
                            && key
                                .modifiers
                                .contains(crossterm::event::KeyModifiers::CONTROL);
                        let quit_q = key.code == crossterm::event::KeyCode::Char('q')
                            && key.modifiers.is_empty();
                        if ctrl_c || quit_q {
                            app.quitting = true;
                            break;
                        }
                    }
                    Event::Resize(w, h) => {
                        terminal.backend_mut().set_size(w, h);
                        let _ = terminal.resize(Rect::new(0, 0, w, h));
                        if let Some(px) = ui::kitty::query_cell_pixel_size() {
                            app.cell_px = px;
                        }
                        presenter.request_clear();
                        last_splash_draw = None;
                    }
                    _ => {}
                }
                if app.quitting || !event::poll(Duration::ZERO)? {
                    break;
                }
            }
        }
        if ctrl_quit_requested() {
            app.quitting = true;
            break;
        }
        if !app.quitting
            && boot_started.elapsed() >= SPLASH_GRACE
            && last_splash_draw.is_none_or(|t| t.elapsed() >= frame_interval)
        {
            let area = terminal.get_frame().area();
            let buf = terminal.current_buffer_mut();
            if buf.area != area {
                buf.resize(area);
            }
            buf.reset();
            {
                let mut frame = terminal.get_frame();
                ui::render_startup_splash(
                    &mut frame,
                    &app,
                    boot_started.elapsed(),
                    "Loading session…",
                );
            }
            let mut splash_gfx = Vec::new();
            presenter.publish_swap(terminal.current_buffer_mut(), &mut splash_gfx);
            last_splash_draw = Some(Instant::now());
        }
    }

    if !app.quitting {
        if !caps.low_bandwidth && !app.visual_state.reduced_motion && !app.ascii_mode {
            app.ui_fx.trigger_startup();
        }
        publish_frame(&mut terminal, &presenter, &mut app);
    }
    let mut last_draw = Instant::now();
    let mut last_tick = Instant::now();
    let mut dirty = app.ui_fx.is_animating();
    let mut urgent_draw = false;
    let mut pacer = FramePacer::new(frame_interval);
    let mut last_view = (app.active_tab, app.visual);
    while !app.quitting {
        let cur_view = (app.active_tab, app.visual);
        if cur_view != last_view {
            pacer.reset();
            last_view = cur_view;
        }
        if ctrl_quit_requested() {
            app.quitting = true;
            break;
        }
        let animating = app.ui_fx.is_animating();
        let active = animating
            || app.sleep_timer.is_fading()
            || app.controller.as_ref().is_some_and(|c| {
                matches!(
                    c.state(),
                    crate::audio::State::Playing
                        | crate::audio::State::Loading
                        | crate::audio::State::Seeking
                )
            });
        let effective_interval = pacer.effective_interval(app.animating_allowed());
        app.dsp_interval_ms = u32::try_from(effective_interval.as_millis())
            .unwrap_or(250)
            .clamp(12, 250);
        app.load_degraded = pacer.is_degraded();
        app.gfx_scale_pct = pacer.gfx_scale_pct();
        let mut timeout = if active {
            effective_interval.saturating_sub(last_draw.elapsed())
        } else {
            Duration::from_millis(100)
        };
        if app.sleep_timer.is_active() {
            timeout = timeout.min(Duration::from_millis(250));
        }
        if urgent_draw {
            timeout = Duration::ZERO;
        } else if dirty {
            timeout = timeout.min(effective_interval.saturating_sub(last_draw.elapsed()));
            if presenter.is_busy() {
                timeout = timeout.max(Duration::from_millis(8));
            }
        }
        if let Some((_, until)) = app.add_highlight {
            timeout = timeout.min(until.saturating_duration_since(Instant::now()));
        }
        let mut had_any_event = false;
        let mut had_non_ignored_event = false;
        if event::poll(timeout)? {
            had_any_event = true;
            const MAX_HANDLED_EVENTS: usize = 64;
            const MAX_TOTAL_EVENTS: usize = 512;
            let mut handled = 0usize;
            let mut total = 0usize;
            let mut input_handled = false;
            let mut resized = false;
            let mut pending_resize: Option<(u16, u16)> = None;
            loop {
                match event::read()? {
                    Event::Key(key) => {
                        if key.kind != KeyEventKind::Release {
                            handle_key(&mut app, key);
                            dirty = true;
                            input_handled = true;
                            had_non_ignored_event = true;
                            handled += 1;
                        }
                    }
                    Event::Mouse(mouse) => {
                        if mouse.kind != MouseEventKind::Moved {
                            handle_mouse(&mut app, mouse);
                            dirty = true;
                            input_handled = true;
                            had_non_ignored_event = true;
                            handled += 1;
                        }
                    }
                    Event::Resize(w, h) => {
                        pending_resize = Some((w, h));
                        resized = true;
                        dirty = true;
                        had_non_ignored_event = true;
                        handled += 1;
                    }
                    Event::Paste(text) => {
                        had_non_ignored_event = true;
                        if handle_paste(&mut app, text) {
                            dirty = true;
                            input_handled = true;
                        }
                        handled += 1;
                    }
                    Event::FocusGained => {
                        app.terminal_focused = true;
                        dirty = true;
                        urgent_draw = true;
                        had_non_ignored_event = true;
                        handled += 1;
                    }
                    Event::FocusLost => {
                        app.terminal_focused = false;
                        had_non_ignored_event = true;
                        handled += 1;
                    }
                }
                total += 1;
                if handled >= MAX_HANDLED_EVENTS
                    || total >= MAX_TOTAL_EVENTS
                    || app.quitting
                    || !event::poll(Duration::ZERO)?
                {
                    break;
                }
            }
            if let Some((w, h)) = pending_resize {
                terminal.backend_mut().set_size(w, h);
                let _ = terminal.resize(Rect::new(0, 0, w, h));
                if let Some(px) = ui::kitty::query_cell_pixel_size() {
                    app.cell_px = px;
                }
                presenter.request_clear();
            }
            if input_handled {
                app.commit_state();
            }
            if input_handled || resized {
                urgent_draw = true;
            }
        }
        if ctrl_quit_requested() {
            app.quitting = true;
            break;
        }
        let tick_interval = if active {
            effective_interval.min(Duration::from_millis(100))
        } else {
            Duration::from_millis(50)
        };
        let tick_due =
            !had_any_event || had_non_ignored_event || last_tick.elapsed() >= tick_interval;
        if tick_due {
            dirty |= app.tick() || app.ui_fx.is_animating();
            last_tick = Instant::now();
        }
        if app
            .add_highlight
            .is_some_and(|(_, until)| Instant::now() >= until)
        {
            app.add_highlight = None;
            dirty = true;
        }
        if app.mouse_enabled != session.mouse {
            presenter.set_mouse_capture(app.mouse_enabled);
            session.mouse = app.mouse_enabled;
        }
        let next_kitty = app.effective_kitty_support();
        if next_kitty != presenter_kitty {
            presenter.set_kitty_support(next_kitty);
            presenter_kitty = next_kitty;
            dirty = true;
        }
        if app.quitting {
            break;
        }
        if !dirty {
            continue;
        }
        let until_draw = if urgent_draw {
            Duration::ZERO
        } else {
            pacer
                .effective_interval(app.animating_allowed())
                .saturating_sub(last_draw.elapsed())
        };
        if !until_draw.is_zero() {
            continue;
        }
        if !urgent_draw && presenter.is_busy() {
            pacer.record_busy();
            continue;
        }
        let render_started = Instant::now();
        publish_frame(&mut terminal, &presenter, &mut app);
        pacer.record_frame(render_started.elapsed());
        last_draw = Instant::now();
        dirty = false;
        urgent_draw = false;
    }
    if let Some(controller) = &mut app.controller {
        let _ = controller.stop();
    }
    presenter.close()?;
    drop(presenter);
    drop(terminal);
    drop(session);
    let deadline = Instant::now() + Duration::from_secs(2);
    while app.pending_state() && Instant::now() < deadline {
        app.tick();
        std::thread::sleep(Duration::from_millis(10));
    }
    if app.pending_state() {
        anyhow::bail!(
            "state unsaved: filesystem worker did not flush within 2 seconds or recovery required"
        );
    }
    if let Some(controller) = &mut app.controller {
        anyhow::Context::context(controller.close(), "failed to close playback controller")?;
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let parsed = cli::parse();
    if let Some(path) = parsed.probe {
        let bytes = crate::audio::read::read_bounded_regular(&path, 64 * 1024 * 1024)?;
        let frames = Tracker::probe_memory(&bytes, 48_000, 1024)?;
        println!(
            "{} decoded {frames} stereo frames at 48000 Hz",
            crate::audio::TrackerEngineChoice::default().label()
        );
    } else if let Some(command) = parsed.command {
        cli::commands::execute(command)?;
    } else {
        let options = StartupOptions::from(parsed.launch);
        let old_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let result = std::panic::catch_unwind(|| run_shell(options));
        std::panic::set_hook(old_hook);
        match result {
            Ok(result) => result?,
            Err(payload) => {
                let detail = payload
                    .downcast_ref::<&str>()
                    .copied()
                    .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
                    .unwrap_or("unknown panic");
                log::error!("terminal shell panicked: {detail}");
                anyhow::bail!("terminal shell panicked: {detail}");
            }
        }
    }
    Ok(())
}
