use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeSystemKeyEvent {
    pub code: String,
    pub pressed: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NativeCaptureReleasedEvent {
    pub reason: String,
}

pub fn map_win_vk_to_code(vk: u32) -> Option<&'static str> {
    match vk {
        0x5B => Some("MetaLeft"),
        0x5C => Some("MetaRight"),
        _ => None,
    }
}

#[cfg(target_os = "windows")]
mod win_impl {
    use super::{map_win_vk_to_code, NativeCaptureReleasedEvent, NativeSystemKeyEvent};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering};
    use std::sync::mpsc::{self, Sender};
    use std::sync::{Mutex, OnceLock};
    use tauri::{AppHandle, Emitter, Manager};

    type HWND = isize;
    type HHOOK = isize;
    type HINSTANCE = isize;
    type WPARAM = usize;
    type LPARAM = isize;
    type LRESULT = isize;
    type BOOL = i32;

    const WH_KEYBOARD_LL: i32 = 13;
    const WM_KEYDOWN: usize = 0x0100;
    const WM_KEYUP: usize = 0x0101;
    const WM_SYSKEYDOWN: usize = 0x0104;
    const WM_SYSKEYUP: usize = 0x0105;
    const WM_QUIT: u32 = 0x0012;
    const LLKHF_ALTDOWN: u32 = 0x20;
    const LLKHF_INJECTED: u32 = 0x10;

    const VK_TAB: u32 = 0x09;
    const VK_CONTROL: i32 = 0x11;
    const VK_MENU: i32 = 0x12;
    const VK_LCONTROL: u32 = 0xA2;
    const VK_RCONTROL: u32 = 0xA3;
    const VK_LMENU: u32 = 0xA4;
    const VK_RMENU: u32 = 0xA5;
    const VK_LWIN: u32 = 0x5B;
    const VK_RWIN: u32 = 0x5C;

    #[repr(C)]
    struct KBDLLHOOKSTRUCT {
        vk_code: u32,
        scan_code: u32,
        flags: u32,
        time: u32,
        dw_extra_info: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct RECT {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct POINT {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct MSG {
        hwnd: HWND,
        message: u32,
        w_param: WPARAM,
        l_param: LPARAM,
        time: u32,
        pt: POINT,
    }

    #[allow(clashing_extern_declarations)]
    #[link(name = "user32")]
    extern "system" {
        fn SetWindowsHookExW(
            id_hook: i32,
            lpfn: unsafe extern "system" fn(i32, WPARAM, LPARAM) -> LRESULT,
            hmod: HINSTANCE,
            dw_thread_id: u32,
        ) -> HHOOK;
        fn UnhookWindowsHookEx(hhk: HHOOK) -> BOOL;
        fn CallNextHookEx(hhk: HHOOK, n_code: i32, w_param: WPARAM, l_param: LPARAM) -> LRESULT;
        fn GetMessageW(lp_msg: *mut MSG, h_wnd: HWND, w_msg_filter_min: u32, w_msg_filter_max: u32) -> BOOL;
        fn TranslateMessage(lp_msg: *const MSG) -> BOOL;
        fn DispatchMessageW(lp_msg: *const MSG) -> LRESULT;
        fn PostThreadMessageW(id_thread: u32, msg: u32, w_param: WPARAM, l_param: LPARAM) -> BOOL;
        fn GetForegroundWindow() -> HWND;
        fn GetWindowThreadProcessId(h_wnd: HWND, lpdw_process_id: *mut u32) -> u32;
        fn IsIconic(h_wnd: HWND) -> BOOL;
        fn GetClientRect(h_wnd: HWND, lp_rect: *mut RECT) -> BOOL;
        fn ClientToScreen(h_wnd: HWND, lp_point: *mut POINT) -> BOOL;
        fn ClipCursor(lp_rect: *const RECT) -> BOOL;
        fn GetAsyncKeyState(v_key: i32) -> i16;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    enum HookDispatch {
        SystemKey { code: &'static str, pressed: bool },
        CaptureReleased { reason: &'static str },
    }

    static CAPTURE_SYSTEM_KEYS: AtomicBool = AtomicBool::new(false);
    static LOCK_CURSOR: AtomicBool = AtomicBool::new(false);
    static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
    static OUR_PID: AtomicU32 = AtomicU32::new(0);
    static HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);
    static HOOK_TX: OnceLock<Mutex<Option<Sender<HookDispatch>>>> = OnceLock::new();

    fn hook_tx_slot() -> &'static Mutex<Option<Sender<HookDispatch>>> {
        HOOK_TX.get_or_init(|| Mutex::new(None))
    }

    fn emit_from_hook(msg: HookDispatch) {
        if let Ok(guard) = hook_tx_slot().try_lock() {
            if let Some(tx) = guard.as_ref() {
                let _ = tx.send(msg);
            }
        }
    }

    fn is_our_window_foreground() -> bool {
        let our_pid = OUR_PID.load(Ordering::Relaxed);
        if our_pid == 0 {
            return false;
        }
        let fg = unsafe { GetForegroundWindow() };
        if fg == 0 {
            return false;
        }
        let mut fg_pid: u32 = 0;
        unsafe {
            GetWindowThreadProcessId(fg, &mut fg_pid);
        }
        if fg_pid != our_pid {
            return false;
        }
        let main_hwnd = MAIN_HWND.load(Ordering::Relaxed);
        if main_hwnd != 0 && unsafe { IsIconic(main_hwnd) } != 0 {
            return false;
        }
        true
    }

    pub fn release_cursor_clip() {
        unsafe {
            let _ = ClipCursor(std::ptr::null());
        }
    }

    pub fn apply_cursor_clip_if_needed() {
        if !LOCK_CURSOR.load(Ordering::Acquire) {
            release_cursor_clip();
            return;
        }
        if !is_our_window_foreground() {
            release_cursor_clip();
            return;
        }
        let hwnd = MAIN_HWND.load(Ordering::Acquire);
        if hwnd == 0 {
            return;
        }
        unsafe {
            let mut rect = RECT::default();
            if GetClientRect(hwnd, &mut rect) == 0 {
                return;
            }
            let width = rect.right - rect.left;
            let height = rect.bottom - rect.top;
            if width < 64 || height < 64 {
                return;
            }
            let mut tl = POINT {
                x: rect.left,
                y: rect.top,
            };
            let mut br = POINT {
                x: rect.right,
                y: rect.bottom,
            };
            if ClientToScreen(hwnd, &mut tl) == 0 || ClientToScreen(hwnd, &mut br) == 0 {
                return;
            }
            // Inset by 2px so cursor cannot touch monitor edges or trigger taskbar auto-hide.
            let clip = RECT {
                left: tl.x + 2,
                top: tl.y + 2,
                right: (br.x - 2).max(tl.x + 16),
                bottom: (br.y - 2).max(tl.y + 16),
            };
            let _ = ClipCursor(&clip);
        }
    }

    unsafe extern "system" fn keyboard_hook_proc(
        n_code: i32,
        w_param: WPARAM,
        l_param: LPARAM,
    ) -> LRESULT {
        if n_code >= 0 {
            let capture_keys = CAPTURE_SYSTEM_KEYS.load(Ordering::Relaxed);
            let lock_cursor = LOCK_CURSOR.load(Ordering::Relaxed);
            if (capture_keys || lock_cursor) && is_our_window_foreground() {
                let kb = &*(l_param as *const KBDLLHOOKSTRUCT);
                // Never intercept synthetic/injected events (e.g. from local automation or host).
                if (kb.flags & LLKHF_INJECTED) == 0 {
                    let is_down = w_param == WM_KEYDOWN || w_param == WM_SYSKEYDOWN;
                    let is_up = w_param == WM_KEYUP || w_param == WM_SYSKEYUP;

                    if is_down || is_up {
                        // 1. Always release cursor clip cleanly when user presses Alt+Tab so they can switch apps.
                        if lock_cursor && is_down && kb.vk_code == VK_TAB && (kb.flags & LLKHF_ALTDOWN) != 0 {
                            release_cursor_clip();
                            emit_from_hook(HookDispatch::CaptureReleased { reason: "alt_tab" });
                            return CallNextHookEx(0, n_code, w_param, l_param);
                        }

                        // 2. Universal escape chord: Ctrl + Alt releases cursor lock cleanly (VMware/Parsec convention).
                        if lock_cursor && is_down {
                            let is_ctrl_key = kb.vk_code == VK_LCONTROL || kb.vk_code == VK_RCONTROL;
                            let is_alt_key = kb.vk_code == VK_LMENU || kb.vk_code == VK_RMENU;
                            if is_ctrl_key || is_alt_key {
                                let ctrl_held = is_ctrl_key || (GetAsyncKeyState(VK_CONTROL) as u16 & 0x8000) != 0;
                                let alt_held = is_alt_key || (GetAsyncKeyState(VK_MENU) as u16 & 0x8000) != 0;
                                if ctrl_held && alt_held {
                                    LOCK_CURSOR.store(false, Ordering::Release);
                                    release_cursor_clip();
                                    emit_from_hook(HookDispatch::CaptureReleased { reason: "ctrl_alt" });
                                }
                            }
                        }

                        // 3. Intercept Windows keys (LWIN / RWIN) so ONLY the remote PC opens Start Menu / handles Win+shortcuts!
                        if capture_keys && (kb.vk_code == VK_LWIN || kb.vk_code == VK_RWIN) {
                            if let Some(code) = map_win_vk_to_code(kb.vk_code) {
                                emit_from_hook(HookDispatch::SystemKey {
                                    code,
                                    pressed: is_down,
                                });
                                // Swallow from local Windows OS (prevents opening local Start Menu!).
                                return 1;
                            }
                        }
                    }
                }
            }
        }
        CallNextHookEx(0, n_code, w_param, l_param)
    }

    #[derive(Clone, Default)]
    pub struct InputCaptureManager {
        started: std::sync::Arc<AtomicBool>,
    }

    impl InputCaptureManager {
        fn ensure_threads_started(&self, app: &AppHandle) {
            if self.started.swap(true, Ordering::AcqRel) {
                return;
            }
            OUR_PID.store(std::process::id(), Ordering::Release);
            let (tx, rx) = mpsc::channel::<HookDispatch>();
            if let Ok(mut slot) = hook_tx_slot().lock() {
                *slot = Some(tx);
            }

            // Emitter thread: forwards low-level hook messages to Tauri frontend without blocking WH_KEYBOARD_LL.
            let app_emit = app.clone();
            let _ = std::thread::Builder::new()
                .name("litedesk-hook-emit".to_string())
                .spawn(move || {
                    while let Ok(ev) = rx.recv() {
                        match ev {
                            HookDispatch::SystemKey { code, pressed } => {
                                let _ = app_emit.emit(
                                    "native-system-key",
                                    NativeSystemKeyEvent {
                                        code: code.to_string(),
                                        pressed,
                                    },
                                );
                            }
                            HookDispatch::CaptureReleased { reason } => {
                                let _ = app_emit.emit(
                                    "native-capture-released",
                                    NativeCaptureReleasedEvent {
                                        reason: reason.to_string(),
                                    },
                                );
                            }
                        }
                    }
                });

            // Dedicated Win32 low-level keyboard hook thread with message pump.
            let _ = std::thread::Builder::new()
                .name("litedesk-win-kbd-hook".to_string())
                .spawn(move || unsafe {
                    HOOK_THREAD_ID.store(GetCurrentThreadId(), Ordering::Release);
                    let hook = SetWindowsHookExW(WH_KEYBOARD_LL, keyboard_hook_proc, 0, 0);
                    if hook == 0 {
                        HOOK_THREAD_ID.store(0, Ordering::Release);
                        return;
                    }
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, 0, 0, 0) > 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    UnhookWindowsHookEx(hook);
                    HOOK_THREAD_ID.store(0, Ordering::Release);
                    release_cursor_clip();
                });

            // Lightweight ClipCursor refresh watchdog (keeps clip rect synced during resize/fullscreen/focus changes).
            let _ = std::thread::Builder::new()
                .name("litedesk-cursor-clip".to_string())
                .spawn(move || loop {
                    std::thread::sleep(std::time::Duration::from_millis(120));
                    if LOCK_CURSOR.load(Ordering::Acquire) {
                        apply_cursor_clip_if_needed();
                    }
                });
        }

        pub fn set_capture(
            &self,
            app: &AppHandle,
            capture_system_keys: bool,
            lock_cursor: bool,
        ) -> Result<(), String> {
            if let Some(win) = app.get_webview_window("main") {
                if let Ok(hwnd) = win.hwnd() {
                    let raw = hwnd.0 as *const c_void as isize;
                    MAIN_HWND.store(raw, Ordering::Release);
                }
            }
            if capture_system_keys || lock_cursor {
                self.ensure_threads_started(app);
            }
            CAPTURE_SYSTEM_KEYS.store(capture_system_keys, Ordering::Release);
            LOCK_CURSOR.store(lock_cursor, Ordering::Release);
            if lock_cursor {
                apply_cursor_clip_if_needed();
            } else {
                release_cursor_clip();
            }
            Ok(())
        }

        pub fn on_window_focus_changed(&self, focused: bool) {
            if !focused {
                release_cursor_clip();
            } else if LOCK_CURSOR.load(Ordering::Acquire) {
                apply_cursor_clip_if_needed();
            }
        }

        pub fn shutdown(&self) {
            CAPTURE_SYSTEM_KEYS.store(false, Ordering::Release);
            LOCK_CURSOR.store(false, Ordering::Release);
            release_cursor_clip();
            let tid = HOOK_THREAD_ID.load(Ordering::Acquire);
            if tid != 0 {
                unsafe {
                    let _ = PostThreadMessageW(tid, WM_QUIT, 0, 0);
                }
            }
        }
    }
}

#[cfg(not(target_os = "windows"))]
mod win_impl {
    use tauri::AppHandle;

    #[derive(Clone, Default)]
    pub struct InputCaptureManager;

    impl InputCaptureManager {
        pub fn set_capture(
            &self,
            _app: &AppHandle,
            _capture_system_keys: bool,
            _lock_cursor: bool,
        ) -> Result<(), String> {
            Ok(())
        }

        pub fn on_window_focus_changed(&self, _focused: bool) {}
        pub fn shutdown(&self) {}
    }
}

pub use win_impl::InputCaptureManager;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_windows_virtual_keys_to_w3c_codes() {
        assert_eq!(map_win_vk_to_code(0x5B), Some("MetaLeft"));
        assert_eq!(map_win_vk_to_code(0x5C), Some("MetaRight"));
        assert_eq!(map_win_vk_to_code(0x41), None);
    }
}
