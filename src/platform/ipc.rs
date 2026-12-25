use std::{
    fmt::Write as _,
    path::{Path, PathBuf},
};

use crate::queue::Repeat;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcCommand {
    Play,
    Pause,
    Stop,
    Next,
    Prev,
    Seek(String),
    Volume(String),
    Mute(Option<bool>),
    Repeat(Repeat),
    Shuffle(Option<bool>),
    Subsong(String),
    Enqueue(Vec<PathBuf>),
    Status { json: bool },
    Quit,
}

#[derive(Debug, Clone, PartialEq)]
pub struct IpcStatus {
    pub state: String,
    pub title: Option<String>,
    pub path: Option<String>,
    pub format: Option<String>,
    pub engine: Option<String>,
    pub elapsed_seconds: Option<f64>,
    pub duration_seconds: Option<f64>,
    pub volume_percent: Option<u8>,
    pub muted: bool,
    pub repeat: Repeat,
    pub shuffle: bool,
    pub queue_len: usize,
}

fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn hex_decode(hex: &str) -> Result<Vec<u8>, String> {
    if !hex.len().is_multiple_of(2) {
        return Err("invalid hex length".to_owned());
    }
    let mut out = Vec::with_capacity(hex.len() / 2);
    let (pairs, _) = hex.as_bytes().as_chunks::<2>();
    for pair in pairs {
        let s = std::str::from_utf8(pair).map_err(|_| "invalid hex utf8".to_owned())?;
        let val = u8::from_str_radix(s, 16).map_err(|_| "invalid hex digit".to_owned())?;
        out.push(val);
    }
    Ok(out)
}

#[cfg(unix)]
fn path_to_bytes(path: &Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    path.as_os_str().as_bytes().to_vec()
}

#[cfg(not(unix))]
fn path_to_bytes(path: &Path) -> Vec<u8> {
    path.to_string_lossy().as_bytes().to_vec()
}

#[cfg(unix)]
fn bytes_to_path(bytes: Vec<u8>) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    PathBuf::from(std::ffi::OsString::from_vec(bytes))
}

#[cfg(not(unix))]
fn bytes_to_path(bytes: Vec<u8>) -> PathBuf {
    PathBuf::from(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn encode_command(cmd: &IpcCommand) -> String {
    match cmd {
        IpcCommand::Play => "PLAY\n".to_owned(),
        IpcCommand::Pause => "PAUSE\n".to_owned(),
        IpcCommand::Stop => "STOP\n".to_owned(),
        IpcCommand::Next => "NEXT\n".to_owned(),
        IpcCommand::Prev => "PREV\n".to_owned(),
        IpcCommand::Seek(target) => format!("SEEK {}\n", hex_encode(target.as_bytes())),
        IpcCommand::Volume(val) => format!("VOLUME {}\n", hex_encode(val.as_bytes())),
        IpcCommand::Mute(None) => "MUTE toggle\n".to_owned(),
        IpcCommand::Mute(Some(true)) => "MUTE on\n".to_owned(),
        IpcCommand::Mute(Some(false)) => "MUTE off\n".to_owned(),
        IpcCommand::Repeat(Repeat::Off) => "REPEAT off\n".to_owned(),
        IpcCommand::Repeat(Repeat::One) => "REPEAT one\n".to_owned(),
        IpcCommand::Repeat(Repeat::All) => "REPEAT all\n".to_owned(),
        IpcCommand::Shuffle(None) => "SHUFFLE toggle\n".to_owned(),
        IpcCommand::Shuffle(Some(true)) => "SHUFFLE on\n".to_owned(),
        IpcCommand::Shuffle(Some(false)) => "SHUFFLE off\n".to_owned(),
        IpcCommand::Subsong(arg) => format!("SUBSONG {}\n", hex_encode(arg.as_bytes())),
        IpcCommand::Enqueue(paths) => {
            let encoded: Vec<String> = paths
                .iter()
                .map(|p| hex_encode(&path_to_bytes(p)))
                .collect();
            format!("ENQUEUE {}\n", encoded.join(" "))
        }
        IpcCommand::Status { json: true } => "STATUS json\n".to_owned(),
        IpcCommand::Status { json: false } => "STATUS text\n".to_owned(),
        IpcCommand::Quit => "QUIT\n".to_owned(),
    }
}

pub fn decode_command(line: &str) -> Result<IpcCommand, String> {
    let trimmed = line.trim();
    let mut parts = trimmed.split_whitespace();
    let op = parts.next().ok_or_else(|| "empty command".to_owned())?;
    match op {
        "PLAY" => Ok(IpcCommand::Play),
        "PAUSE" => Ok(IpcCommand::Pause),
        "STOP" => Ok(IpcCommand::Stop),
        "NEXT" => Ok(IpcCommand::Next),
        "PREV" => Ok(IpcCommand::Prev),
        "STATUS" => match parts.next() {
            Some("json") => Ok(IpcCommand::Status { json: true }),
            Some("text") | None => Ok(IpcCommand::Status { json: false }),
            Some(other) => Err(format!("invalid status format: {other}")),
        },
        "QUIT" => Ok(IpcCommand::Quit),
        "SEEK" => {
            let hex = parts
                .next()
                .ok_or_else(|| "missing seek target".to_owned())?;
            let bytes = hex_decode(hex)?;
            let target = String::from_utf8(bytes).map_err(|_| "invalid seek utf8".to_owned())?;
            Ok(IpcCommand::Seek(target))
        }
        "VOLUME" => {
            let hex = parts
                .next()
                .ok_or_else(|| "missing volume value".to_owned())?;
            let bytes = hex_decode(hex)?;
            let val = String::from_utf8(bytes).map_err(|_| "invalid volume utf8".to_owned())?;
            Ok(IpcCommand::Volume(val))
        }
        "MUTE" => match parts.next() {
            Some("toggle") | None => Ok(IpcCommand::Mute(None)),
            Some("on") => Ok(IpcCommand::Mute(Some(true))),
            Some("off") => Ok(IpcCommand::Mute(Some(false))),
            Some(other) => Err(format!("invalid mute arg: {other}")),
        },
        "REPEAT" => match parts.next() {
            Some("off") => Ok(IpcCommand::Repeat(Repeat::Off)),
            Some("one") => Ok(IpcCommand::Repeat(Repeat::One)),
            Some("all") => Ok(IpcCommand::Repeat(Repeat::All)),
            Some(other) => Err(format!("invalid repeat arg: {other}")),
            None => Err("missing repeat arg".to_owned()),
        },
        "SHUFFLE" => match parts.next() {
            Some("toggle") | None => Ok(IpcCommand::Shuffle(None)),
            Some("on") => Ok(IpcCommand::Shuffle(Some(true))),
            Some("off") => Ok(IpcCommand::Shuffle(Some(false))),
            Some(other) => Err(format!("invalid shuffle arg: {other}")),
        },
        "SUBSONG" => {
            let hex = parts
                .next()
                .ok_or_else(|| "missing subsong arg".to_owned())?;
            let bytes = hex_decode(hex)?;
            let arg = String::from_utf8(bytes).map_err(|_| "invalid subsong utf8".to_owned())?;
            Ok(IpcCommand::Subsong(arg))
        }
        "ENQUEUE" => {
            let mut paths = Vec::new();
            for hex in parts {
                paths.push(bytes_to_path(hex_decode(hex)?));
            }
            if paths.is_empty() {
                return Err("missing enqueue paths".to_owned());
            }
            Ok(IpcCommand::Enqueue(paths))
        }
        other => Err(format!("unknown command: {other}")),
    }
}

pub fn json_str(value: &str) -> String {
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

impl IpcStatus {
    pub fn to_text(&self) -> String {
        let title = self.title.as_deref().unwrap_or("(no track)");
        let fmt = self
            .format
            .as_deref()
            .map_or(String::new(), |f| format!(" [{f}]"));
        let time = match (self.elapsed_seconds, self.duration_seconds) {
            (Some(e), Some(d)) => {
                let es = e.round() as u64;
                let ds = d.round() as u64;
                format!(
                    "{:02}:{:02}/{:02}:{:02}",
                    es / 60,
                    es % 60,
                    ds / 60,
                    ds % 60
                )
            }
            (Some(e), None) => {
                let es = e.round() as u64;
                format!("{:02}:{:02}/--:--", es / 60, es % 60)
            }
            _ => "--:--/--:--".to_owned(),
        };
        let vol = self
            .volume_percent
            .map_or_else(|| "--".to_owned(), |v| format!("{v}%"));
        let mute = if self.muted { " (muted)" } else { "" };
        let repeat = match self.repeat {
            Repeat::Off => "off",
            Repeat::One => "one",
            Repeat::All => "all",
        };
        let shuffle = if self.shuffle { "on" } else { "off" };
        format!(
            "{}: {title}{fmt} | {time} | vol {vol}{mute} | repeat {repeat} | shuffle {shuffle} | queue {}",
            self.state.to_uppercase(),
            self.queue_len,
        )
    }

    pub fn to_json(&self) -> String {
        let title = self
            .title
            .as_deref()
            .map_or_else(|| "null".to_owned(), json_str);
        let path = self
            .path
            .as_deref()
            .map_or_else(|| "null".to_owned(), json_str);
        let format = self
            .format
            .as_deref()
            .map_or_else(|| "null".to_owned(), json_str);
        let engine = self
            .engine
            .as_deref()
            .map_or_else(|| "null".to_owned(), json_str);
        let elapsed = self
            .elapsed_seconds
            .map_or_else(|| "null".to_owned(), |s| format!("{s:.3}"));
        let duration = self
            .duration_seconds
            .map_or_else(|| "null".to_owned(), |s| format!("{s:.3}"));
        let volume = self
            .volume_percent
            .map_or_else(|| "null".to_owned(), |v| v.to_string());
        let repeat = match self.repeat {
            Repeat::Off => "off",
            Repeat::One => "one",
            Repeat::All => "all",
        };
        format!(
            "{{\"state\":{},\"title\":{title},\"path\":{path},\"format\":{format},\"engine\":{engine},\"elapsed_seconds\":{elapsed},\"duration_seconds\":{duration},\"volume_percent\":{volume},\"muted\":{},\"repeat\":{},\"shuffle\":{},\"queue_len\":{}}}",
            json_str(&self.state),
            self.muted,
            json_str(repeat),
            self.shuffle,
            self.queue_len,
        )
    }
}

#[cfg_attr(not(any(unix, windows)), allow(dead_code))]
fn parse_response(line: &str) -> Result<String, String> {
    let trimmed = line.trim_end_matches(['\r', '\n']);
    if let Some(ok) = trimmed.strip_prefix("OK ") {
        Ok(ok.to_owned())
    } else if trimmed == "OK" {
        Ok(String::new())
    } else if let Some(err) = trimmed.strip_prefix("ERR ") {
        Err(err.to_owned())
    } else {
        Err(format!("unexpected IPC response: {trimmed}"))
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn windows_pipe_name_from(override_val: Option<&str>, username: Option<&str>) -> String {
    fn sanitize(raw: &str) -> String {
        let cleaned: String = raw
            .chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                    ch
                } else {
                    '_'
                }
            })
            .collect();
        if cleaned.is_empty() {
            "default".to_owned()
        } else {
            cleaned
        }
    }

    if let Some(val) = override_val.map(str::trim).filter(|s| !s.is_empty()) {
        if val
            .get(..9)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(r"\\.\pipe\"))
        {
            return val.to_owned();
        }
        return format!(r"\\.\pipe\{}", sanitize(val));
    }

    let user = username
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map_or_else(|| "default".to_owned(), sanitize);
    format!(r"\\.\pipe\modtrak-{user}")
}

#[cfg(unix)]
mod platform {
    use std::{
        env, fs,
        io::{BufRead, BufReader, Write},
        os::unix::net::{UnixListener, UnixStream},
        path::PathBuf,
        time::Duration,
    };

    use super::{IpcCommand, decode_command, encode_command};

    pub fn socket_path() -> PathBuf {
        if let Some(path) = env::var_os("MODTRAK_IPC_SOCKET") {
            return PathBuf::from(path);
        }
        if let Some(runtime) = env::var_os("XDG_RUNTIME_DIR") {
            return PathBuf::from(runtime).join("modtrak.sock");
        }
        let uid = rustix::process::geteuid().as_raw();
        env::temp_dir().join(format!("modtrak-{uid}.sock"))
    }

    pub struct Server {
        listener: UnixListener,
        path: PathBuf,
    }

    impl Server {
        pub fn bind() -> Option<Self> {
            let path = socket_path();
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let listener = match UnixListener::bind(&path) {
                Ok(listener) => listener,
                Err(err) if err.kind() == std::io::ErrorKind::AddrInUse => {
                    if UnixStream::connect(&path).is_ok() {
                        // Another live ModTrak instance already owns this socket.
                        return None;
                    }
                    let _ = fs::remove_file(&path);
                    UnixListener::bind(&path).ok()?
                }
                Err(_) => return None,
            };
            if listener.set_nonblocking(true).is_err() {
                let _ = fs::remove_file(&path);
                return None;
            }
            Some(Self { listener, path })
        }

        pub fn poll(&self, mut handler: impl FnMut(IpcCommand) -> Result<String, String>) -> bool {
            let mut handled = false;
            while let Ok((mut stream, _)) = self.listener.accept() {
                let _ = stream.set_nonblocking(false);
                let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
                let _ = stream.set_write_timeout(Some(Duration::from_millis(100)));
                let mut line = String::new();
                let mut reader = BufReader::new(&mut stream);
                let reply = match reader.read_line(&mut line) {
                    Ok(0) => continue,
                    Ok(_) => match decode_command(&line) {
                        Ok(cmd) => {
                            handled = true;
                            match handler(cmd) {
                                Ok(payload) => format!("OK {payload}\n"),
                                Err(err) => format!("ERR {err}\n"),
                            }
                        }
                        Err(err) => format!("ERR {err}\n"),
                    },
                    Err(err) => format!("ERR {err}\n"),
                };
                let _ = stream.write_all(reply.as_bytes());
                let _ = stream.flush();
            }
            handled
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.path);
        }
    }

    pub fn send_command(cmd: &IpcCommand) -> Result<String, String> {
        let path = socket_path();
        let mut stream = UnixStream::connect(&path)
            .map_err(|err| format!("no active ModTrak instance at {} ({err})", path.display()))?;
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
        let encoded = encode_command(cmd);
        stream
            .write_all(encoded.as_bytes())
            .map_err(|err| format!("failed to send command: {err}"))?;
        stream
            .flush()
            .map_err(|err| format!("failed to flush command: {err}"))?;
        let mut line = String::new();
        let mut reader = BufReader::new(stream);
        reader
            .read_line(&mut line)
            .map_err(|err| format!("failed to read response: {err}"))?;
        super::parse_response(&line)
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod platform {
    use std::{
        env,
        fs::OpenOptions,
        io::{BufRead, BufReader, Write},
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
            mpsc::{self, Receiver, SyncSender, TrySendError},
        },
        thread::{self, JoinHandle},
        time::{Duration, Instant},
    };

    use windows_sys::Win32::{
        Foundation::{
            CloseHandle, ERROR_PIPE_BUSY, ERROR_PIPE_CONNECTED, GetLastError, HANDLE,
            INVALID_HANDLE_VALUE,
        },
        Storage::FileSystem::{
            FILE_FLAG_FIRST_PIPE_INSTANCE, FlushFileBuffers, PIPE_ACCESS_DUPLEX, ReadFile,
            WriteFile,
        },
        System::Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
            PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, PeekNamedPipe, WaitNamedPipeW,
        },
    };

    use super::{
        IpcCommand, decode_command, encode_command, parse_response, windows_pipe_name_from,
    };

    const MAX_IPC_BYTES: usize = 64 * 1024;
    const PIPE_BUFFER_BYTES: u32 = 4096;
    const PIPE_TIMEOUT_MS: u32 = 2000;

    type PipeRequest = (IpcCommand, SyncSender<Result<String, String>>);

    struct SendHandle(HANDLE);

    // SAFETY: Win32 named-pipe HANDLEs are kernel objects safe to transfer to the single IPC worker thread.
    unsafe impl Send for SendHandle {}

    fn pipe_name() -> String {
        let override_val = env::var("MODTRAK_IPC_SOCKET").ok();
        let username = env::var("USERNAME").ok();
        windows_pipe_name_from(override_val.as_deref(), username.as_deref())
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn write_all_pipe(handle: HANDLE, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            let chunk_len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
            let mut written = 0_u32;
            // SAFETY: `handle` is an open synchronous pipe handle; `bytes` is valid for `chunk_len` bytes and `written` is valid.
            let ok = unsafe {
                WriteFile(
                    handle,
                    bytes.as_ptr(),
                    chunk_len,
                    &mut written,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 || written == 0 {
                break;
            }
            let step = usize::try_from(written)
                .unwrap_or(bytes.len())
                .min(bytes.len());
            bytes = &bytes[step..];
        }
    }

    fn read_pipe_line(handle: HANDLE) -> Result<Option<String>, String> {
        let mut buf = Vec::with_capacity(256);
        let mut chunk = [0_u8; 512];
        let mut idle_since = Instant::now();
        loop {
            let mut avail = 0_u32;
            // SAFETY: `handle` is an open pipe handle and `avail` is a valid out-pointer.
            let peek_ok = unsafe {
                PeekNamedPipe(
                    handle,
                    std::ptr::null_mut(),
                    0,
                    std::ptr::null_mut(),
                    &mut avail,
                    std::ptr::null_mut(),
                )
            };
            if peek_ok == 0 {
                if buf.is_empty() {
                    return Ok(None);
                }
                break;
            }
            if avail == 0 {
                if idle_since.elapsed() >= Duration::from_millis(50) {
                    if buf.is_empty() {
                        return Ok(None);
                    }
                    return Err("IPC read timed out".to_owned());
                }
                thread::sleep(Duration::from_millis(2));
                continue;
            }
            let to_read = u32::try_from(chunk.len()).unwrap_or(512).min(avail);
            let mut read = 0_u32;
            // SAFETY: `handle` is an open synchronous pipe handle; `chunk` is valid for `to_read` bytes and `read` is valid.
            let ok = unsafe {
                ReadFile(
                    handle,
                    chunk.as_mut_ptr(),
                    to_read,
                    &mut read,
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 || read == 0 {
                if buf.is_empty() {
                    return Ok(None);
                }
                break;
            }
            idle_since = Instant::now();
            let n = usize::try_from(read)
                .unwrap_or(chunk.len())
                .min(chunk.len());
            if buf.len().saturating_add(n) > MAX_IPC_BYTES {
                return Err("command exceeds 64 KiB limit".to_owned());
            }
            buf.extend_from_slice(&chunk[..n]);
            if chunk[..n].contains(&b'\n') {
                break;
            }
        }
        let text = String::from_utf8(buf).map_err(|_| "invalid utf8 IPC command".to_owned())?;
        Ok(Some(text))
    }

    fn handle_pipe_client(handle: HANDLE, cmd_tx: &SyncSender<PipeRequest>) -> Option<String> {
        let line = match read_pipe_line(handle) {
            Ok(Some(line)) => line,
            Ok(None) => return None,
            Err(err) => return Some(format!("ERR {err}\n")),
        };
        let cmd = match decode_command(&line) {
            Ok(cmd) => cmd,
            Err(err) => return Some(format!("ERR {err}\n")),
        };
        let (reply_tx, reply_rx) = mpsc::sync_channel::<Result<String, String>>(1);
        match cmd_tx.try_send((cmd, reply_tx)) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => return Some("ERR IPC queue full\n".to_owned()),
            Err(TrySendError::Disconnected(_)) => {
                return Some("ERR ModTrak is shutting down\n".to_owned());
            }
        }
        match reply_rx.recv_timeout(Duration::from_secs(2)) {
            Ok(Ok(payload)) => Some(format!("OK {payload}\n")),
            Ok(Err(err)) => Some(format!("ERR {err}\n")),
            Err(_) => Some("ERR IPC request timed out\n".to_owned()),
        }
    }

    pub struct Server {
        pipe_name: String,
        cmd_rx: Option<Receiver<PipeRequest>>,
        shutdown: Arc<AtomicBool>,
        worker: Option<JoinHandle<()>>,
    }

    impl Server {
        pub fn bind() -> Option<Self> {
            let name = pipe_name();
            let wide = to_wide(&name);
            // SAFETY: `wide` is a NUL-terminated UTF-16 pipe name; null security attrs use default ACL.
            let handle = unsafe {
                CreateNamedPipeW(
                    wide.as_ptr(),
                    PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
                    PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                    1,
                    PIPE_BUFFER_BYTES,
                    PIPE_BUFFER_BYTES,
                    PIPE_TIMEOUT_MS,
                    std::ptr::null(),
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                return None;
            }
            let pipe = SendHandle(handle);
            let shutdown = Arc::new(AtomicBool::new(false));
            let worker_shutdown = Arc::clone(&shutdown);
            let (cmd_tx, cmd_rx) = mpsc::sync_channel::<PipeRequest>(16);
            let worker = thread::Builder::new()
                .name("modtrak-ipc".to_owned())
                .spawn(move || {
                    let pipe = pipe;
                    while !worker_shutdown.load(Ordering::Acquire) {
                        // SAFETY: `pipe.0` is an exclusively owned valid named-pipe server handle.
                        let connected = unsafe { ConnectNamedPipe(pipe.0, std::ptr::null_mut()) };
                        if connected == 0 {
                            // SAFETY: Reads the Win32 error set by the immediately preceding `ConnectNamedPipe` call.
                            let err = unsafe { GetLastError() };
                            if err != ERROR_PIPE_CONNECTED {
                                // SAFETY: `pipe.0` is an exclusively owned valid named-pipe server handle.
                                unsafe {
                                    let _ = DisconnectNamedPipe(pipe.0);
                                }
                                if worker_shutdown.load(Ordering::Acquire) {
                                    break;
                                }
                                std::thread::sleep(Duration::from_millis(10));
                                continue;
                            }
                        }
                        if worker_shutdown.load(Ordering::Acquire) {
                            // SAFETY: `pipe.0` is an exclusively owned valid named-pipe server handle.
                            unsafe {
                                let _ = DisconnectNamedPipe(pipe.0);
                            }
                            break;
                        }
                        if let Some(reply) = handle_pipe_client(pipe.0, &cmd_tx) {
                            write_all_pipe(pipe.0, reply.as_bytes());
                            // SAFETY: `pipe.0` is a connected valid named-pipe server handle.
                            unsafe {
                                let _ = FlushFileBuffers(pipe.0);
                            }
                        }
                        // SAFETY: `pipe.0` is an exclusively owned valid named-pipe server handle.
                        unsafe {
                            let _ = DisconnectNamedPipe(pipe.0);
                        }
                    }
                    // SAFETY: Called once on worker exit; `pipe.0` is not used afterward.
                    unsafe {
                        let _ = CloseHandle(pipe.0);
                    }
                })
                .ok();
            let Some(worker) = worker else {
                // SAFETY: Worker spawn failed so `handle` was never moved; close it once here.
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return None;
            };
            Some(Self {
                pipe_name: name,
                cmd_rx: Some(cmd_rx),
                shutdown,
                worker: Some(worker),
            })
        }

        pub fn poll(&self, mut handler: impl FnMut(IpcCommand) -> Result<String, String>) -> bool {
            let Some(rx) = &self.cmd_rx else {
                return false;
            };
            let mut handled = false;
            while let Ok((cmd, reply_tx)) = rx.try_recv() {
                handled = true;
                let _ = reply_tx.send(handler(cmd));
            }
            handled
        }
    }

    impl Drop for Server {
        fn drop(&mut self) {
            self.shutdown.store(true, Ordering::Release);
            drop(self.cmd_rx.take());
            if let Some(worker) = self.worker.take() {
                let deadline = Instant::now() + Duration::from_millis(300);
                while !worker.is_finished() && Instant::now() < deadline {
                    let _ = OpenOptions::new()
                        .read(true)
                        .write(true)
                        .open(&self.pipe_name);
                    thread::sleep(Duration::from_millis(10));
                }
                if worker.is_finished() {
                    let _ = worker.join();
                }
            }
        }
    }

    pub fn send_command(cmd: &IpcCommand) -> Result<String, String> {
        let name = pipe_name();
        let mut stream = match OpenOptions::new().read(true).write(true).open(&name) {
            Ok(file) => file,
            Err(err)
                if err.raw_os_error() == Some(i32::try_from(ERROR_PIPE_BUSY).unwrap_or(231)) =>
            {
                let wide = to_wide(&name);
                // SAFETY: `wide` is a NUL-terminated UTF-16 pipe name.
                let ready = unsafe { WaitNamedPipeW(wide.as_ptr(), PIPE_TIMEOUT_MS) };
                if ready == 0 {
                    return Err(format!("ModTrak IPC pipe busy at {name}"));
                }
                OpenOptions::new()
                    .read(true)
                    .write(true)
                    .open(&name)
                    .map_err(|open_err| {
                        format!("no active ModTrak instance at {name} ({open_err})")
                    })?
            }
            Err(err) => {
                return Err(format!("no active ModTrak instance at {name} ({err})"));
            }
        };
        let encoded = encode_command(cmd);
        stream
            .write_all(encoded.as_bytes())
            .map_err(|err| format!("failed to send command: {err}"))?;
        stream
            .flush()
            .map_err(|err| format!("failed to flush command: {err}"))?;
        let mut line = String::new();
        let mut reader = BufReader::new(stream);
        reader
            .read_line(&mut line)
            .map_err(|err| format!("failed to read response: {err}"))?;
        parse_response(&line)
    }
}

#[cfg(not(any(unix, windows)))]
mod platform {
    use super::IpcCommand;

    pub struct Server;

    impl Server {
        pub fn bind() -> Option<Self> {
            None
        }

        pub fn poll(&self, _handler: impl FnMut(IpcCommand) -> Result<String, String>) -> bool {
            false
        }
    }

    pub fn send_command(_cmd: &IpcCommand) -> Result<String, String> {
        Err("remote playback control is currently supported on Unix platforms only".to_owned())
    }
}

pub use platform::{Server, send_command};
