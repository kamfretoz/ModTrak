#[cfg(unix)]
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, SyncSender, TrySendError};

const MAX_ALERT_CHARS: usize = 120;

/// Strips control/bidi characters and bounds desktop alert text length.
pub fn sanitize_alert(text: &str) -> String {
    let mut out = String::with_capacity(text.len().min(MAX_ALERT_CHARS));
    for ch in text.chars() {
        let mapped = match ch {
            '\n' | '\r' | '\t' => ' ',
            '\u{200E}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}' => continue,
            c if c.is_control() => continue,
            c => c,
        };
        if out.chars().count() >= MAX_ALERT_CHARS {
            break;
        }
        out.push(mapped);
    }
    out.trim().to_owned()
}

/// Non-blocking desktop notification sender backed by a single bounded worker thread.
#[derive(Default)]
pub struct AlertDispatcher {
    tx: Option<SyncSender<(String, String)>>,
}

impl AlertDispatcher {
    pub fn send(&mut self, title: &str, body: &str) {
        let title = sanitize_alert(title);
        let body = sanitize_alert(body);
        if title.is_empty() && body.is_empty() {
            return;
        }
        if self.tx.is_none() {
            let (tx, rx) = mpsc::sync_channel::<(String, String)>(4);
            let spawned = std::thread::Builder::new()
                .name("modtrak-alerts".to_owned())
                .spawn(move || {
                    while let Ok((t, b)) = rx.recv() {
                        dispatch_os_alert(&t, &b);
                    }
                });
            if spawned.is_ok() {
                self.tx = Some(tx);
            }
        }
        if let Some(tx) = &self.tx
            && matches!(
                tx.try_send((title, body)),
                Err(TrySendError::Disconnected(_))
            )
        {
            self.tx = None;
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn dispatch_os_alert(title: &str, body: &str) {
    let _ = Command::new("notify-send")
        .args(["--app-name=ModTrak", "--expire-time=7000", "--", title, body])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(target_os = "macos")]
fn dispatch_os_alert(title: &str, body: &str) {
    let _ = Command::new("osascript")
        .args([
            "-e",
            "on run argv",
            "-e",
            "display notification (item 2 of argv) with title (item 1 of argv)",
            "-e",
            "end run",
            "--",
            title,
            body,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
fn dispatch_os_alert(title: &str, body: &str) {
    use windows_sys::Win32::UI::{
        Shell::{
            NIF_INFO, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW,
        },
        WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_OVERLAPPED},
    };

    fn copy_wide(dst: &mut [u16], src: &str) {
        let mut idx = 0;
        for unit in src.encode_utf16() {
            if idx + 1 >= dst.len() {
                break;
            }
            dst[idx] = unit;
            idx += 1;
        }
        if !dst.is_empty() {
            dst[idx] = 0;
        }
    }

    let class_name: Vec<u16> = "STATIC\0".encode_utf16().collect();
    let window_name: Vec<u16> = "ModTrak Alert\0".encode_utf16().collect();
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_name.as_ptr(),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if hwnd.is_null() {
        return;
    }

    let mut nid = NOTIFYICONDATAW {
        cbSize: u32::try_from(std::mem::size_of::<NOTIFYICONDATAW>()).unwrap_or(0),
        hWnd: hwnd,
        uID: 1,
        uFlags: NIF_INFO | NIF_TIP,
        dwInfoFlags: NIIF_INFO,
        ..Default::default()
    };
    copy_wide(&mut nid.szTip, "ModTrak");
    copy_wide(&mut nid.szInfoTitle, title);
    copy_wide(&mut nid.szInfo, body);

    unsafe {
        if Shell_NotifyIconW(NIM_ADD, &nid) != 0 {
            std::thread::sleep(std::time::Duration::from_millis(500));
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
        }
        let _ = DestroyWindow(hwnd);
    }
}

#[cfg(not(any(unix, target_os = "windows")))]
fn dispatch_os_alert(_title: &str, _body: &str) {}
