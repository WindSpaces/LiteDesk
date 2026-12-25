use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;

/// Bidirectional plain-text clipboard manager with echo-loop suppression.
#[derive(Clone)]
pub struct ClipboardBridge {
    last_remote_text: Arc<Mutex<Option<String>>>,
}

impl ClipboardBridge {
    pub fn new() -> Self {
        Self {
            last_remote_text: Arc::new(Mutex::new(None)),
        }
    }

    /// Writes remote clipboard text onto the Windows clipboard.
    pub fn apply_remote_text(&self, text: &str) {
        if let Ok(mut guard) = self.last_remote_text.lock() {
            *guard = Some(text.to_string());
        }
        let _ = win_set_clipboard_text(text);
    }

    /// Reads the current local Windows clipboard text once (used by explicit PRIV-01 read request).
    pub fn read_local_text(&self) -> Option<String> {
        win_get_clipboard_text().filter(|t| !t.is_empty() && t.len() <= 256 * 1024)
    }

    /// Spawns a lightweight background watcher that emits newly copied local Windows clipboard text.
    pub fn spawn_watcher(&self, stop_rx: tokio::sync::watch::Receiver<bool>) -> mpsc::UnboundedReceiver<String> {
        let (tx, rx) = mpsc::unbounded_channel();
        let last_remote = Arc::clone(&self.last_remote_text);

        std::thread::Builder::new()
            .name("litedesk-clipboard".to_string())
            .spawn(move || {
                let mut last_seq = win_clipboard_seq();
                while !*stop_rx.borrow() {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    let seq = win_clipboard_seq();
                    if seq == 0 || seq == last_seq {
                        continue;
                    }
                    last_seq = seq;

                    if let Some(text) = win_get_clipboard_text() {
                        let is_echo = last_remote
                            .lock()
                            .ok()
                            .and_then(|g| g.clone())
                            .as_deref()
                            == Some(text.as_str());
                        if !is_echo && !text.is_empty() && text.len() <= 256 * 1024 {
                            if tx.send(text).is_err() {
                                break;
                            }
                        }
                    }
                }
            })
            .expect("failed spawning clipboard watcher thread");

        rx
    }
}

#[cfg(windows)]
fn win_clipboard_seq() -> u32 {
    use windows::Win32::System::DataExchange::GetClipboardSequenceNumber;
    unsafe { GetClipboardSequenceNumber() }
}

#[cfg(windows)]
fn win_get_clipboard_text() -> Option<String> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows::Win32::System::Memory::{GlobalLock, GlobalUnlock};
    use windows::Win32::System::Ole::CF_UNICODETEXT;

    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_err() {
            return None;
        }
        if OpenClipboard(None).is_err() {
            return None;
        }
        let result = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
            let hglobal = HGLOBAL(handle.0);
            let ptr = GlobalLock(hglobal) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while *ptr.add(len) != 0 && len < 131_072 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let text = OsString::from_wide(slice).to_string_lossy().into_owned();
            let _ = GlobalUnlock(hglobal);
            Some(text)
        })();
        let _ = CloseClipboard();
        result
    }
}

#[cfg(windows)]
fn win_set_clipboard_text(text: &str) -> Result<(), ()> {
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
    use windows::Win32::System::Ole::CF_UNICODETEXT;

    let mut wide: Vec<u16> = text.encode_utf16().collect();
    wide.push(0);
    let byte_len = wide.len() * 2;

    unsafe {
        if OpenClipboard(None).is_err() {
            return Err(());
        }
        let res = (|| {
            EmptyClipboard().map_err(|_| ())?;
            let hmem = GlobalAlloc(GMEM_MOVEABLE, byte_len).map_err(|_| ())?;
            let ptr = GlobalLock(hmem) as *mut u16;
            if ptr.is_null() {
                return Err(());
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
            let _ = GlobalUnlock(hmem);
            SetClipboardData(CF_UNICODETEXT.0 as u32, HANDLE(hmem.0)).map_err(|_| ())?;
            Ok(())
        })();
        let _ = CloseClipboard();
        res
    }
}

#[cfg(not(windows))]
fn win_clipboard_seq() -> u32 {
    0
}

#[cfg(not(windows))]
fn win_get_clipboard_text() -> Option<String> {
    None
}

#[cfg(not(windows))]
fn win_set_clipboard_text(_text: &str) -> Result<(), ()> {
    Ok(())
}
