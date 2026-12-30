use std::{
    collections::HashMap,
    convert::Infallible,
    io::{self, Write},
    sync::{
        Arc, Condvar,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use crate::concurrency::set_current_thread_nice;
use modtrak_audio_core::sync::UnpoisonedMutex;

use ratatui::{
    backend::{Backend, ClearType, WindowSize},
    buffer::Buffer,
    layout::{Position, Rect, Size},
    style::{Color, Modifier},
};

use crate::ui::graphics::inline::{GraphicSlot, GraphicsFrame, KittySupport};

/// Returns `true` for ASCII and known 1-column UI glyphs (box drawing, blocks, Braille, middle dot)
/// so `AnsiEncoder` avoids emitting redundant CUP moves between consecutive visualizer cells.
#[inline]
fn is_single_column_symbol(sym: &str) -> bool {
    if sym.len() == 1 {
        return true;
    }
    let mut chars = sym.chars();
    let Some(ch) = chars.next() else {
        return false;
    };
    if chars.next().is_some() {
        return false;
    }
    matches!(ch, '\u{00B7}' | '\u{2500}'..='\u{259F}' | '\u{2800}'..='\u{28FF}')
}

/// Fast stack-allocated decimal formatter for `u16` (0..=65535).
#[inline]
fn push_u16(out: &mut Vec<u8>, mut n: u16) {
    let mut buf = [0_u8; 5];
    let mut idx = buf.len();
    loop {
        idx -= 1;
        buf[idx] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out.extend_from_slice(&buf[idx..]);
}

/// Fast stack-allocated decimal formatter for `u8` (0..=255).
#[inline]
fn push_u8(out: &mut Vec<u8>, mut n: u8) {
    let mut buf = [0_u8; 3];
    let mut idx = buf.len();
    loop {
        idx -= 1;
        buf[idx] = b'0' + (n % 10);
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out.extend_from_slice(&buf[idx..]);
}

#[inline]
fn push_sgr_sep(out: &mut Vec<u8>, first: &mut bool) {
    if *first {
        out.extend_from_slice(b"\x1b[");
        *first = false;
    } else {
        out.push(b';');
    }
}

fn push_sgr_color(out: &mut Vec<u8>, first: &mut bool, color: Color, base: u8) {
    // base: 30 for fg, 40 for bg, 58 for underline (only 38/48/58 extended)
    push_sgr_sep(out, first);
    match color {
        Color::Reset => {
            if base == 58 {
                out.extend_from_slice(b"59");
            } else {
                push_u8(out, base + 9);
            }
        }
        Color::Black => push_u8(out, base),
        Color::Red => push_u8(out, base + 1),
        Color::Green => push_u8(out, base + 2),
        Color::Yellow => push_u8(out, base + 3),
        Color::Blue => push_u8(out, base + 4),
        Color::Magenta => push_u8(out, base + 5),
        Color::Cyan => push_u8(out, base + 6),
        Color::Gray => push_u8(out, base + 7),
        Color::DarkGray => push_u8(out, base + 60),
        Color::LightRed => push_u8(out, base + 61),
        Color::LightGreen => push_u8(out, base + 62),
        Color::LightYellow => push_u8(out, base + 63),
        Color::LightBlue => push_u8(out, base + 64),
        Color::LightMagenta => push_u8(out, base + 65),
        Color::LightCyan => push_u8(out, base + 66),
        Color::White => push_u8(out, base + 67),
        Color::Indexed(idx) => {
            push_u8(out, if base == 58 { 58 } else { base + 8 });
            out.extend_from_slice(b";5;");
            push_u8(out, idx);
        }
        Color::Rgb(r, g, b) => {
            push_u8(out, if base == 58 { 58 } else { base + 8 });
            out.extend_from_slice(b";2;");
            push_u8(out, r);
            out.push(b';');
            push_u8(out, g);
            out.push(b';');
            push_u8(out, b);
        }
    }
}

/// Compact ANSI diff encoder tracking `fg`, `bg`, `underline_color`, and `modifier`
/// independently, combining SGR parameters, eliding `fg` on blank spaces, and
/// framing updates with synchronized output (`BSU`/`ESU`).
pub struct AnsiEncoder {
    out: Vec<u8>,
}

impl Default for AnsiEncoder {
    fn default() -> Self {
        Self::new()
    }
}

impl AnsiEncoder {
    pub fn new() -> Self {
        Self {
            out: Vec::with_capacity(256 * 1024),
        }
    }

    pub fn bytes(&self) -> &[u8] {
        &self.out
    }

    pub fn encode_diff(&mut self, prev: &Buffer, next: &Buffer, synchronized_output: bool) {
        self.out.clear();
        if synchronized_output {
            self.out.extend_from_slice(b"\x1b[?2026h");
        }

        let mut fg = Color::Reset;
        let mut bg = Color::Reset;
        let mut ul = Color::Reset;
        let mut modifier = Modifier::empty();
        let mut last_cursor: Option<(u16, u16)> = None;
        let mut styled = false;

        for (x, y, cell) in prev.diff_iter(next) {
            if !matches!(last_cursor, Some((cx, cy)) if cx == x && cy == y) {
                self.out.extend_from_slice(b"\x1b[");
                push_u16(&mut self.out, y.saturating_add(1));
                self.out.push(b';');
                push_u16(&mut self.out, x.saturating_add(1));
                self.out.push(b'H');
            }

            let sym = cell.symbol();
            let plain_space = sym == " "
                && !cell
                    .modifier
                    .intersects(Modifier::UNDERLINED | Modifier::CROSSED_OUT | Modifier::REVERSED);
            let target_fg = if plain_space { fg } else { cell.fg };

            let mod_changed = cell.modifier != modifier;
            let fg_changed = target_fg != fg;
            let bg_changed = cell.bg != bg;
            let ul_changed = cell.underline_color != ul;

            if mod_changed || fg_changed || bg_changed || ul_changed {
                let mut first = true;
                if mod_changed {
                    let removed = modifier - cell.modifier;
                    if removed.contains(Modifier::REVERSED) {
                        push_sgr_sep(&mut self.out, &mut first);
                        self.out.extend_from_slice(b"27");
                    }
                    if removed.contains(Modifier::BOLD) || removed.contains(Modifier::DIM) {
                        push_sgr_sep(&mut self.out, &mut first);
                        self.out.extend_from_slice(b"22");
                    }
                    if removed.contains(Modifier::ITALIC) {
                        push_sgr_sep(&mut self.out, &mut first);
                        self.out.extend_from_slice(b"23");
                    }
                    if removed.contains(Modifier::UNDERLINED) {
                        push_sgr_sep(&mut self.out, &mut first);
                        self.out.extend_from_slice(b"24");
                    }
                    if removed.intersects(Modifier::SLOW_BLINK | Modifier::RAPID_BLINK) {
                        push_sgr_sep(&mut self.out, &mut first);
                        self.out.extend_from_slice(b"25");
                    }
                    if removed.contains(Modifier::HIDDEN) {
                        push_sgr_sep(&mut self.out, &mut first);
                        self.out.extend_from_slice(b"28");
                    }
                    if removed.contains(Modifier::CROSSED_OUT) {
                        push_sgr_sep(&mut self.out, &mut first);
                        self.out.extend_from_slice(b"29");
                    }

                    // Re-emit BOLD/DIM if the other was removed by shared SGR 22.
                    let need_reemit_intensity =
                        removed.contains(Modifier::BOLD) || removed.contains(Modifier::DIM);
                    let added = cell.modifier - modifier;
                    if added.contains(Modifier::BOLD)
                        || (need_reemit_intensity && cell.modifier.contains(Modifier::BOLD))
                    {
                        push_sgr_sep(&mut self.out, &mut first);
                        self.out.push(b'1');
                    }
                    if added.contains(Modifier::DIM)
                        || (need_reemit_intensity && cell.modifier.contains(Modifier::DIM))
                    {
                        push_sgr_sep(&mut self.out, &mut first);
                        self.out.push(b'2');
                    }
                    if added.contains(Modifier::ITALIC) {
                        push_sgr_sep(&mut self.out, &mut first);
                        self.out.push(b'3');
                    }
                    if added.contains(Modifier::UNDERLINED) {
                        push_sgr_sep(&mut self.out, &mut first);
                        self.out.push(b'4');
                    }
                    if added.contains(Modifier::SLOW_BLINK) {
                        push_sgr_sep(&mut self.out, &mut first);
                        self.out.push(b'5');
                    }
                    if added.contains(Modifier::RAPID_BLINK) {
                        push_sgr_sep(&mut self.out, &mut first);
                        self.out.push(b'6');
                    }
                    if added.contains(Modifier::REVERSED) {
                        push_sgr_sep(&mut self.out, &mut first);
                        self.out.push(b'7');
                    }
                    if added.contains(Modifier::HIDDEN) {
                        push_sgr_sep(&mut self.out, &mut first);
                        self.out.push(b'8');
                    }
                    if added.contains(Modifier::CROSSED_OUT) {
                        push_sgr_sep(&mut self.out, &mut first);
                        self.out.push(b'9');
                    }
                    modifier = cell.modifier;
                }

                if fg_changed {
                    push_sgr_color(&mut self.out, &mut first, target_fg, 30);
                    fg = target_fg;
                }
                if bg_changed {
                    push_sgr_color(&mut self.out, &mut first, cell.bg, 40);
                    bg = cell.bg;
                }
                if ul_changed {
                    push_sgr_color(&mut self.out, &mut first, cell.underline_color, 58);
                    ul = cell.underline_color;
                }
                if !first {
                    self.out.push(b'm');
                    styled = true;
                }
            }

            self.out.extend_from_slice(sym.as_bytes());
            last_cursor = if is_single_column_symbol(sym) {
                Some((x.saturating_add(1), y))
            } else {
                // Multi-byte / wide grapheme: let next cell emit explicit CUP if needed.
                None
            };
        }

        if styled {
            self.out.extend_from_slice(b"\x1b[0m");
        }
        if synchronized_output {
            self.out.extend_from_slice(b"\x1b[?2026l");
        }
    }
}

/// Zero-syscall Ratatui `Backend` used on the UI thread to populate a `Buffer`
/// via `Terminal::get_frame()` without touching `stdout`.
pub struct StagingBackend {
    size: Size,
}

impl StagingBackend {
    pub fn new(width: u16, height: u16) -> Self {
        Self {
            size: Size::new(width, height),
        }
    }

    pub fn set_size(&mut self, width: u16, height: u16) {
        self.size = Size::new(width, height);
    }
}

impl Backend for StagingBackend {
    type Error = Infallible;

    fn draw<'a, I>(&mut self, _content: I) -> Result<(), Self::Error>
    where
        I: Iterator<Item = (u16, u16, &'a ratatui::buffer::Cell)>,
    {
        Ok(())
    }

    fn hide_cursor(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }

    fn show_cursor(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }

    fn get_cursor_position(&mut self) -> Result<Position, Self::Error> {
        Ok(Position::ORIGIN)
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, _position: P) -> Result<(), Self::Error> {
        Ok(())
    }

    fn clear(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }

    fn clear_region(&mut self, _clear_type: ClearType) -> Result<(), Self::Error> {
        Ok(())
    }

    fn append_lines(&mut self, _n: u16) -> Result<(), Self::Error> {
        Ok(())
    }

    fn size(&self) -> Result<Size, Self::Error> {
        Ok(self.size)
    }

    fn window_size(&mut self) -> Result<WindowSize, Self::Error> {
        Ok(WindowSize {
            columns_rows: self.size,
            pixels: Size::ZERO,
        })
    }

    fn flush(&mut self) -> Result<(), Self::Error> {
        Ok(())
    }
}

struct SharedFrameSlot {
    staged: Buffer,
    staged_gfx: GraphicsFrame,
    has_frame: bool,
    force_clear: bool,
    shutdown: bool,
    pending_mouse: Option<bool>,
    pending_kitty: Option<KittySupport>,
    splash: Option<(Buffer, Instant)>,
}

impl SharedFrameSlot {
    fn new(initial_area: Rect) -> Self {
        Self {
            staged: Buffer::empty(initial_area),
            staged_gfx: Vec::new(),
            has_frame: false,
            force_clear: false,
            shutdown: false,
            pending_mouse: None,
            pending_kitty: None,
            splash: None,
        }
    }

    fn arm_splash_at(&mut self, splash_buf: Buffer, due: Instant) {
        if !self.has_frame {
            self.splash = Some((splash_buf, due));
        }
    }

    fn publish_into(&mut self, ui_buf: &mut Buffer, ui_gfx: &mut GraphicsFrame) {
        self.splash = None;
        std::mem::swap(ui_buf, &mut self.staged);
        std::mem::swap(ui_gfx, &mut self.staged_gfx);
        self.has_frame = true;
    }

    fn take_ready_at(
        &mut self,
        draw_buf: &mut Buffer,
        draw_gfx: &mut GraphicsFrame,
        now: Instant,
    ) -> bool {
        if self.has_frame {
            std::mem::swap(draw_buf, &mut self.staged);
            std::mem::swap(draw_gfx, &mut self.staged_gfx);
            self.has_frame = false;
            true
        } else if self.splash.as_ref().is_some_and(|(_, due)| now >= *due)
            && let Some((buf, _)) = self.splash.take()
        {
            *draw_buf = buf;
            draw_gfx.clear();
            true
        } else {
            false
        }
    }
}

/// Dedicated terminal presenter owning `io::stdout().lock()`, buffer diffing,
/// compact ANSI encoding, Kitty graphics sideband, and PTY flushing on `modtrak-presenter`.
pub struct PresenterHandle {
    shared: Arc<(UnpoisonedMutex<SharedFrameSlot>, Condvar)>,
    busy: Arc<AtomicBool>,
    thread: Option<JoinHandle<io::Result<()>>>,
}

impl PresenterHandle {
    pub fn spawn(
        initial_area: Rect,
        synchronized_output: bool,
        kitty_support: KittySupport,
    ) -> io::Result<Self> {
        let shared = Arc::new((
            UnpoisonedMutex::new(SharedFrameSlot::new(initial_area)),
            Condvar::new(),
        ));
        let busy = Arc::new(AtomicBool::new(false));
        let worker_shared = Arc::clone(&shared);
        let worker_busy = Arc::clone(&busy);
        let thread = thread::Builder::new()
            .name("modtrak-presenter".to_owned())
            .spawn(move || {
                run_presenter(
                    worker_shared,
                    worker_busy,
                    initial_area,
                    synchronized_output,
                    kitty_support,
                )
            })?;
        Ok(Self {
            shared,
            busy,
            thread: Some(thread),
        })
    }

    /// Returns `true` while a published frame is still queued or being flushed to the PTY.
    #[inline]
    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::Acquire)
    }

    /// Arms a fallback splash screen to display if no real frame is published before `delay`.
    pub fn arm_startup_splash(&self, splash_buf: Buffer, delay: Duration) {
        let (lock, cvar) = &*self.shared;
        let mut guard = lock.lock();
        guard.arm_splash_at(splash_buf, Instant::now() + delay);
        cvar.notify_one();
    }

    /// Atomically swaps `ui_buf` and `ui_gfx` with the presenter's staging slot, waking the
    /// presenter thread without blocking on PTY I/O.
    pub fn publish_swap(&self, ui_buf: &mut Buffer, ui_gfx: &mut GraphicsFrame) {
        let (lock, cvar) = &*self.shared;
        let mut guard = lock.lock();
        guard.publish_into(ui_buf, ui_gfx);
        self.busy.store(true, Ordering::Release);
        cvar.notify_one();
    }

    /// Requests a full screen clear before applying the next frame (used on resize).
    pub fn request_clear(&self) {
        let (lock, cvar) = &*self.shared;
        let mut guard = lock.lock();
        guard.force_clear = true;
        cvar.notify_one();
    }

    /// Toggles mouse capture from the presenter thread so `stdout` stays single-owned.
    pub fn set_mouse_capture(&self, enabled: bool) {
        let (lock, cvar) = &*self.shared;
        let mut guard = lock.lock();
        guard.pending_mouse = Some(enabled);
        cvar.notify_one();
    }

    /// Updates the active inline graphics protocol on the presenter thread, clearing stale
    /// placements from the previous protocol before redrawing.
    pub fn set_kitty_support(&self, support: KittySupport) {
        let (lock, cvar) = &*self.shared;
        let mut guard = lock.lock();
        guard.pending_kitty = Some(support);
        cvar.notify_one();
    }

    pub fn close(&mut self) -> io::Result<()> {
        let (lock, cvar) = &*self.shared;
        {
            let mut guard = lock.lock();
            guard.shutdown = true;
            cvar.notify_one();
        }
        if let Some(handle) = self.thread.take() {
            match handle.join() {
                Ok(res) => res?,
                Err(_) => return Err(io::Error::other("presenter thread panicked")),
            }
        }
        Ok(())
    }
}

impl Drop for PresenterHandle {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

type ActiveGraphicMeta = (Rect, u32, u32, u64);

#[derive(Default)]
struct GfxSidebandState {
    active: HashMap<GraphicSlot, ActiveGraphicMeta>,
    shm_counter: u64,
    raw_scratch: Vec<u8>,
    zlib_scratch: Vec<u8>,
    b64_scratch: Vec<u8>,
    pre_bytes: Vec<u8>,
    post_bytes: Vec<u8>,
}

impl GfxSidebandState {
    fn clear_all(&mut self, out: &mut Vec<u8>, support: KittySupport) {
        if !self.active.is_empty() {
            if support.is_kitty() {
                crate::ui::graphics::inline::write_delete_all(out);
            }
            self.active.clear();
        }
    }

    fn prepare_frame(
        &mut self,
        next: &[crate::ui::graphics::inline::GraphicPlacement],
        support: KittySupport,
    ) {
        self.pre_bytes.clear();
        self.post_bytes.clear();

        // Delete any slot no longer present in `next`.
        let mut to_remove = Vec::new();
        for &slot in self.active.keys() {
            if !next.iter().any(|p| p.slot == slot) {
                to_remove.push(slot);
            }
        }
        for slot in to_remove {
            if support.is_kitty() {
                crate::ui::graphics::inline::write_delete_id(&mut self.pre_bytes, slot.id());
            }
            self.active.remove(&slot);
        }

        // Transmit any new or changed placements.
        for p in next {
            let meta = (p.area, p.width, p.height, p.content_hash);
            if self.active.get(&p.slot).copied() == Some(meta) {
                continue;
            }
            crate::ui::graphics::inline::write_transmit(
                &mut self.post_bytes,
                p,
                support,
                &mut self.shm_counter,
                &mut self.raw_scratch,
                &mut self.zlib_scratch,
                &mut self.b64_scratch,
            );
            self.active.insert(p.slot, meta);
        }
    }
}

fn run_presenter(
    shared: Arc<(UnpoisonedMutex<SharedFrameSlot>, Condvar)>,
    busy: Arc<AtomicBool>,
    initial_area: Rect,
    synchronized_output: bool,
    mut kitty_support: KittySupport,
) -> io::Result<()> {
    set_current_thread_nice(5);
    let mut stdout = io::stdout().lock();
    let mut prev_buf = Buffer::empty(initial_area);
    let mut draw_buf = Buffer::empty(initial_area);
    let mut draw_gfx: GraphicsFrame = Vec::new();
    let mut encoder = AnsiEncoder::new();
    let mut gfx_state = GfxSidebandState::default();

    loop {
        let (has_frame, mut force_clear, pending_mouse, pending_kitty, shutdown) = {
            let (lock, cvar) = &*shared;
            let mut guard = lock.lock();
            if !guard.has_frame {
                busy.store(false, Ordering::Release);
            }
            while !guard.has_frame
                && !guard.force_clear
                && guard.pending_mouse.is_none()
                && guard.pending_kitty.is_none()
                && !guard.shutdown
            {
                if let Some((_, due)) = guard.splash {
                    let now = Instant::now();
                    if now >= due {
                        break;
                    }
                    guard = match cvar.wait_timeout(guard, due.saturating_duration_since(now)) {
                        Ok((g, _)) => g,
                        Err(poisoned) => poisoned.into_inner().0,
                    };
                } else {
                    guard = match cvar.wait(guard) {
                        Ok(g) => g,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                }
            }
            if guard.shutdown {
                (false, false, None, None, true)
            } else {
                let has_frame = guard.take_ready_at(&mut draw_buf, &mut draw_gfx, Instant::now());
                let force_clear = guard.force_clear;
                guard.force_clear = false;
                let pending_mouse = guard.pending_mouse.take();
                let pending_kitty = guard.pending_kitty.take();
                (has_frame, force_clear, pending_mouse, pending_kitty, false)
            }
        };

        if shutdown {
            if !gfx_state.active.is_empty() {
                let mut cleanup = Vec::with_capacity(32);
                gfx_state.clear_all(&mut cleanup, kitty_support);
                let _ = stdout.write_all(&cleanup);
                let _ = stdout.flush();
            }
            break;
        }

        if let Some(enabled) = pending_mouse {
            if enabled {
                let _ = crossterm::execute!(stdout, crossterm::event::EnableMouseCapture);
            } else {
                let _ = crossterm::execute!(stdout, crossterm::event::DisableMouseCapture);
            }
        }

        if let Some(next_kitty) = pending_kitty
            && next_kitty != kitty_support
        {
            let mut cleanup = Vec::with_capacity(32);
            gfx_state.clear_all(&mut cleanup, kitty_support);
            if !cleanup.is_empty() {
                stdout.write_all(&cleanup)?;
            }
            kitty_support = next_kitty;
            force_clear = true;
        }

        let area_changed = has_frame && prev_buf.area != draw_buf.area;
        if force_clear || area_changed {
            let mut reset_seq = Vec::with_capacity(48);
            gfx_state.clear_all(&mut reset_seq, kitty_support);
            reset_seq.extend_from_slice(b"\x1b[2J\x1b[H");
            stdout.write_all(&reset_seq)?;
            if !has_frame {
                stdout.flush()?;
            }
            let target_area = if has_frame {
                draw_buf.area
            } else {
                prev_buf.area
            };
            prev_buf.resize(target_area);
            prev_buf.reset();
        }

        if has_frame {
            let emit_gfx = !draw_gfx.is_empty() || !gfx_state.active.is_empty();
            if emit_gfx {
                gfx_state.prepare_frame(&draw_gfx, kitty_support);
            } else {
                gfx_state.pre_bytes.clear();
                gfx_state.post_bytes.clear();
            }

            encoder.encode_diff(&prev_buf, &draw_buf, synchronized_output);
            if gfx_state.pre_bytes.is_empty() && gfx_state.post_bytes.is_empty() {
                stdout.write_all(encoder.bytes())?;
            } else if synchronized_output {
                // Keep deletions, cell diffs, and image transmissions inside a single BSU/ESU frame.
                let ansi = encoder.bytes();
                const BSU: &[u8] = b"\x1b[?2026h";
                const ESU: &[u8] = b"\x1b[?2026l";
                let inner = ansi
                    .strip_prefix(BSU)
                    .and_then(|s| s.strip_suffix(ESU))
                    .unwrap_or(ansi);
                stdout.write_all(BSU)?;
                stdout.write_all(&gfx_state.pre_bytes)?;
                stdout.write_all(inner)?;
                stdout.write_all(&gfx_state.post_bytes)?;
                stdout.write_all(ESU)?;
            } else {
                stdout.write_all(&gfx_state.pre_bytes)?;
                stdout.write_all(encoder.bytes())?;
                stdout.write_all(&gfx_state.post_bytes)?;
            }
            stdout.flush()?;
            std::mem::swap(&mut prev_buf, &mut draw_buf);
        }
    }
    Ok(())
}
