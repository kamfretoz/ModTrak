//! Optional Discord Rich Presence (local IPC socket) and ListenBrainz offline-queued scrobbling.
//! Both integrations are compiled into the default build and disabled by default in `settings.toml`.
//! When disabled, zero threads, zero sockets, and zero disk writes are performed.

use std::{
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
    sync::mpsc::{self, SyncSender},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Debug, Clone)]
pub struct PresenceUpdate {
    pub title: String,
    pub detail: String,
    pub playing: bool,
}

#[derive(Debug, Clone)]
pub struct ScrobbleRecord {
    pub title: String,
    pub artist: String,
    pub format: String,
    pub listened_at: u64,
}

enum Msg {
    Presence(PresenceUpdate),
    Scrobble(ScrobbleRecord),
    Quit,
}

/// Non-blocking handle for optional Discord RPC & offline scrobble queue.
#[derive(Default)]
pub struct IntegrationsClient {
    tx: Option<SyncSender<Msg>>,
    pub discord_enabled: bool,
    discord_client_id: Option<String>,
    pub scrobble_enabled: bool,
}

impl IntegrationsClient {
    pub fn configure(
        &mut self,
        discord_enabled: bool,
        discord_client_id: Option<String>,
        scrobble_enabled: bool,
        queue_path: Option<PathBuf>,
    ) {
        let client_id = discord_client_id
            .map(|id| id.trim().to_owned())
            .filter(|id| !id.is_empty());
        if self.discord_enabled == discord_enabled
            && self.discord_client_id == client_id
            && self.scrobble_enabled == scrobble_enabled
            && (self.tx.is_some() == (discord_enabled || scrobble_enabled))
        {
            return;
        }
        if let Some(tx) = self.tx.take() {
            let _ = tx.try_send(Msg::Quit);
        }
        self.discord_enabled = discord_enabled;
        self.discord_client_id = client_id.clone();
        self.scrobble_enabled = scrobble_enabled;
        if !discord_enabled && !scrobble_enabled {
            return;
        }
        let (tx, rx) = mpsc::sync_channel::<Msg>(32);
        let qpath = queue_path.unwrap_or_else(|| PathBuf::from("scrobble_queue.jsonl"));
        let _ = thread::Builder::new()
            .name("modtrak-integrations".to_owned())
            .spawn(move || {
                while let Ok(msg) = rx.recv() {
                    match msg {
                        Msg::Quit => break,
                        Msg::Presence(update) if discord_enabled => {
                            if let Some(ref cid) = client_id {
                                let _ = send_discord_ipc_presence(cid, &update);
                            }
                        }
                        Msg::Scrobble(rec) if scrobble_enabled => {
                            let _ = append_scrobble_queue(&qpath, &rec);
                        }
                        _ => {}
                    }
                }
            });
        self.tx = Some(tx);
    }

    pub fn update_presence(&self, title: String, detail: String, playing: bool) {
        if !self.discord_enabled {
            return;
        }
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(Msg::Presence(PresenceUpdate {
                title,
                detail,
                playing,
            }));
        }
    }

    pub fn record_scrobble(&self, title: String, artist: String, format: String) {
        if !self.scrobble_enabled {
            return;
        }
        let listened_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        if let Some(tx) = &self.tx {
            let _ = tx.try_send(Msg::Scrobble(ScrobbleRecord {
                title,
                artist,
                format,
                listened_at,
            }));
        }
    }
}

impl Drop for IntegrationsClient {
    fn drop(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.try_send(Msg::Quit);
        }
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Appends a scrobble event to the local offline JSONL queue (`scrobble_queue.jsonl`).
pub fn append_scrobble_queue(path: &Path, rec: &ScrobbleRecord) -> std::io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    writeln!(
        file,
        "{{\"listened_at\":{},\"track_name\":{},\"artist_name\":{},\"format\":{}}}",
        rec.listened_at,
        json_escape(&rec.title),
        json_escape(&rec.artist),
        json_escape(&rec.format),
    )?;
    Ok(())
}

/// Best-effort local Discord IPC v1 presence update (Unix domain socket `discord-ipc-0..=9`).
#[cfg(unix)]
fn send_discord_ipc_presence(client_id: &str, update: &PresenceUpdate) -> std::io::Result<()> {
    use std::os::unix::net::UnixStream;
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .or_else(|| std::env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let mut stream = None;
    for i in 0..10 {
        let candidate = base.join(format!("discord-ipc-{i}"));
        if let Ok(s) = UnixStream::connect(&candidate) {
            stream = Some(s);
            break;
        }
    }
    let Some(mut sock) = stream else {
        return Ok(());
    };
    let _ = sock.set_write_timeout(Some(std::time::Duration::from_millis(250)));
    let _ = sock.set_read_timeout(Some(std::time::Duration::from_millis(250)));

    // Opcode 0: Handshake using configured Discord Application Client ID
    let handshake = format!("{{\"v\":1,\"client_id\":{}}}", json_escape(client_id));
    write_discord_frame(&mut sock, 0, handshake.as_bytes())?;

    // Opcode 1: SET_ACTIVITY
    let pid = std::process::id();
    let state_txt = if update.playing {
        &update.detail
    } else {
        "Paused"
    };
    let payload = format!(
        "{{\"cmd\":\"SET_ACTIVITY\",\"args\":{{\"pid\":{pid},\"activity\":{{\"details\":{},\"state\":{}}}}},\"nonce\":\"modtrak\"}}",
        json_escape(&update.title),
        json_escape(state_txt),
    );
    write_discord_frame(&mut sock, 1, payload.as_bytes())?;
    Ok(())
}

#[cfg(not(unix))]
fn send_discord_ipc_presence(_client_id: &str, _update: &PresenceUpdate) -> std::io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn write_discord_frame(w: &mut impl Write, opcode: u32, payload: &[u8]) -> std::io::Result<()> {
    let mut header = [0u8; 8];
    header[0..4].copy_from_slice(&opcode.to_le_bytes());
    header[4..8].copy_from_slice(&(payload.len() as u32).to_le_bytes());
    w.write_all(&header)?;
    w.write_all(payload)?;
    w.flush()
}
