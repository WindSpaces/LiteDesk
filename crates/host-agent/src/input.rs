use crate::gamepad::{RumbleEvent, VirtualGamepadHub};
use litedesk_protocol::{
    ControlMessage, FastInputEvent, MouseButton, SessionPermissions, SessionRole, SpecialCombo,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::Arc;
use std::time::Duration;
use tracing::{debug, info, warn};

fn default_allow_multi_client() -> bool {
    true
}

fn default_max_clients() -> u8 {
    4
}

pub const DEFAULT_RESUME_WINDOW_SECS: u64 = 240;
pub const MIN_RESUME_WINDOW_SECS: u64 = 60;
pub const MAX_RESUME_WINDOW_SECS: u64 = 300;

fn default_resume_window_secs() -> u64 {
    DEFAULT_RESUME_WINDOW_SECS
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct InputPolicyFile {
    #[serde(default)]
    pub disable_remote_mouse: bool,
    #[serde(default)]
    pub disable_remote_keyboard: bool,
    #[serde(default = "default_allow_multi_client")]
    pub allow_multi_client: bool,
    #[serde(default = "default_max_clients")]
    pub max_clients: u8,
    #[serde(default)]
    pub require_approval: bool,
    #[serde(default)]
    pub multi_controller_collab: bool,
    #[serde(default = "default_resume_window_secs")]
    pub resume_window_secs: u64,
}

impl Default for InputPolicyFile {
    fn default() -> Self {
        Self {
            disable_remote_mouse: false,
            disable_remote_keyboard: false,
            allow_multi_client: true,
            max_clients: 4,
            require_approval: false,
            multi_controller_collab: false,
            resume_window_secs: DEFAULT_RESUME_WINDOW_SECS,
        }
    }
}

#[derive(Debug)]
pub enum InputCommand {
    Fast(FastInputEvent),
    MouseButton {
        button: MouseButton,
        pressed: bool,
        x_norm: Option<u16>,
        y_norm: Option<u16>,
    },
    Key {
        code: String,
        pressed: bool,
    },
    Text(String),
    Special(SpecialCombo),
    ReleaseAll,
}

/// Handle to the dedicated Win32 input injection thread.
/// Running input on a dedicated OS thread allows calling `SetThreadDesktop` cleanly
/// whenever Windows transitions to/from the UAC Secure Desktop.
#[derive(Clone)]
pub struct InputInjector {
    tx: Sender<InputCommand>,
    mouse_disabled: Arc<AtomicBool>,
    keyboard_disabled: Arc<AtomicBool>,
    allow_multi_client: Arc<AtomicBool>,
    max_clients: Arc<AtomicU8>,
    require_approval: Arc<AtomicBool>,
    multi_controller_collab: Arc<AtomicBool>,
    resume_window_secs: Arc<AtomicU64>,
    input_paused: Arc<AtomicBool>,
    gamepad: VirtualGamepadHub,
}

impl InputInjector {
    pub fn spawn(
        initial_mouse_disabled: bool,
        initial_keyboard_disabled: bool,
        initial_allow_multi_client: bool,
        initial_max_clients: u8,
        initial_require_approval: bool,
        initial_multi_controller_collab: bool,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<InputCommand>();
        std::thread::Builder::new()
            .name("litedesk-input".to_string())
            .spawn(move || input_worker_loop(rx))
            .expect("failed spawning input thread");
        let gamepad = VirtualGamepadHub::new();
        Self {
            tx,
            mouse_disabled: Arc::new(AtomicBool::new(initial_mouse_disabled)),
            keyboard_disabled: Arc::new(AtomicBool::new(initial_keyboard_disabled)),
            allow_multi_client: Arc::new(AtomicBool::new(initial_allow_multi_client)),
            max_clients: Arc::new(AtomicU8::new(initial_max_clients.clamp(1, 8))),
            require_approval: Arc::new(AtomicBool::new(initial_require_approval)),
            multi_controller_collab: Arc::new(AtomicBool::new(initial_multi_controller_collab)),
            resume_window_secs: Arc::new(AtomicU64::new(DEFAULT_RESUME_WINDOW_SECS)),
            input_paused: Arc::new(AtomicBool::new(false)),
            gamepad,
        }
    }

    pub fn is_gamepad_vigem_available(&self) -> bool {
        self.gamepad.is_available()
    }

    pub fn subscribe_gamepad_rumble(&self) -> tokio::sync::broadcast::Receiver<RumbleEvent> {
        self.gamepad.subscribe_rumble()
    }

    pub fn unplug_all_gamepads(&self) {
        self.gamepad.unplug_all();
    }

    pub fn is_mouse_disabled(&self) -> bool {
        self.mouse_disabled.load(Ordering::Acquire)
    }

    pub fn is_keyboard_disabled(&self) -> bool {
        self.keyboard_disabled.load(Ordering::Acquire)
    }

    pub fn allow_multi_client(&self) -> bool {
        self.allow_multi_client.load(Ordering::Acquire)
    }

    pub fn max_clients(&self) -> usize {
        if !self.allow_multi_client() {
            1
        } else {
            self.max_clients.load(Ordering::Acquire).clamp(1, 8) as usize
        }
    }

    pub fn require_approval(&self) -> bool {
        self.require_approval.load(Ordering::Acquire)
    }

    pub fn multi_controller_collab(&self) -> bool {
        self.multi_controller_collab.load(Ordering::Acquire)
    }

    pub fn resume_window_secs(&self) -> u64 {
        self.resume_window_secs
            .load(Ordering::Acquire)
            .clamp(MIN_RESUME_WINDOW_SECS, MAX_RESUME_WINDOW_SECS)
    }

    pub fn is_input_paused(&self) -> bool {
        self.input_paused.load(Ordering::Acquire)
    }

    pub fn set_input_paused(&self, paused: bool) {
        let prev = self.input_paused.swap(paused, Ordering::AcqRel);
        if !prev && paused {
            self.release_all();
        }
        if prev != paused {
            info!(input_paused = paused, "Updated host session input pause state");
        }
    }

    pub fn set_policy_file(&self, p: InputPolicyFile) {
        let clamped_max = p.max_clients.clamp(1, 8);
        let clamped_resume = p
            .resume_window_secs
            .clamp(MIN_RESUME_WINDOW_SECS, MAX_RESUME_WINDOW_SECS);
        let prev_mouse = self
            .mouse_disabled
            .swap(p.disable_remote_mouse, Ordering::AcqRel);
        let prev_kbd = self
            .keyboard_disabled
            .swap(p.disable_remote_keyboard, Ordering::AcqRel);
        let prev_multi = self
            .allow_multi_client
            .swap(p.allow_multi_client, Ordering::AcqRel);
        let prev_max = self.max_clients.swap(clamped_max, Ordering::AcqRel);
        let prev_appr = self
            .require_approval
            .swap(p.require_approval, Ordering::AcqRel);
        let prev_collab = self
            .multi_controller_collab
            .swap(p.multi_controller_collab, Ordering::AcqRel);
        let prev_resume = self
            .resume_window_secs
            .swap(clamped_resume, Ordering::AcqRel);
        if (!prev_mouse && p.disable_remote_mouse) || (!prev_kbd && p.disable_remote_keyboard) {
            // Release any held keys/modifiers immediately when blocking remote input.
            self.release_all();
        }
        if prev_mouse != p.disable_remote_mouse
            || prev_kbd != p.disable_remote_keyboard
            || prev_multi != p.allow_multi_client
            || prev_max != clamped_max
            || prev_appr != p.require_approval
            || prev_collab != p.multi_controller_collab
            || prev_resume != clamped_resume
        {
            info!(
                disable_remote_mouse = p.disable_remote_mouse,
                disable_remote_keyboard = p.disable_remote_keyboard,
                allow_multi_client = p.allow_multi_client,
                max_clients = clamped_max,
                require_approval = p.require_approval,
                multi_controller_collab = p.multi_controller_collab,
                resume_window_secs = clamped_resume,
                "Updated host remote input, approval & role policy"
            );
        }
    }

    /// Watches an optional JSON policy file so the desktop UI or admin service can toggle
    /// remote mouse/keyboard disable, approval mode, and multi-client settings live without restarting `litedesk-host.exe`.
    pub fn spawn_policy_watcher(&self, policy_path: PathBuf) {
        let injector = self.clone();
        std::thread::Builder::new()
            .name("litedesk-policy-watch".to_string())
            .spawn(move || {
                let mut last_raw: Option<String> = None;
                loop {
                    if let Ok(raw) = std::fs::read_to_string(&policy_path) {
                        if last_raw.as_deref() != Some(raw.as_str()) {
                            if let Ok(parsed) = serde_json::from_str::<InputPolicyFile>(&raw) {
                                injector.set_policy_file(parsed);
                            }
                            last_raw = Some(raw);
                        }
                    }
                    std::thread::sleep(Duration::from_millis(150));
                }
            })
            .ok();
    }

    pub fn can_inject_mouse(
        &self,
        role: SessionRole,
        perms: &SessionPermissions,
        secure_desktop: bool,
    ) -> bool {
        if self.is_input_paused() || self.is_mouse_disabled() || !perms.mouse {
            return false;
        }
        if role == SessionRole::Viewer && !self.multi_controller_collab() {
            return false;
        }
        if secure_desktop && !perms.admin {
            return false;
        }
        true
    }

    pub fn can_inject_keyboard(
        &self,
        role: SessionRole,
        perms: &SessionPermissions,
        secure_desktop: bool,
    ) -> bool {
        if self.is_input_paused() || self.is_keyboard_disabled() || !perms.keyboard {
            return false;
        }
        if role == SessionRole::Viewer && !self.multi_controller_collab() {
            return false;
        }
        if secure_desktop && !perms.admin {
            return false;
        }
        true
    }

    pub fn can_inject_special(
        &self,
        role: SessionRole,
        perms: &SessionPermissions,
        combo: SpecialCombo,
        secure_desktop: bool,
    ) -> bool {
        if !self.can_inject_keyboard(role, perms, secure_desktop) {
            return false;
        }
        match combo {
            SpecialCombo::CtrlAltDel | SpecialCombo::TaskManager | SpecialCombo::LockScreen => {
                perms.admin
            }
            SpecialCombo::ShowDesktop => true,
        }
    }

    pub fn can_inject_gamepad(
        &self,
        role: SessionRole,
        perms: &SessionPermissions,
        secure_desktop: bool,
    ) -> bool {
        self.can_inject_mouse(role, perms, secure_desktop)
            && self.can_inject_keyboard(role, perms, secure_desktop)
    }

    pub fn send_fast_authorized(
        &self,
        ev: FastInputEvent,
        role: SessionRole,
        perms: &SessionPermissions,
    ) {
        let secure = crate::desktop::is_secure_desktop();
        match ev {
            FastInputEvent::GamepadState(gp) => {
                if self.can_inject_gamepad(role, perms, secure) {
                    self.gamepad.update(gp);
                }
            }
            other => {
                if !self.can_inject_mouse(role, perms, secure) {
                    return;
                }
                let _ = self.tx.send(InputCommand::Fast(other));
            }
        }
    }

    pub fn handle_control_authorized(
        &self,
        msg: &ControlMessage,
        role: SessionRole,
        perms: &SessionPermissions,
    ) {
        let secure = crate::desktop::is_secure_desktop();
        match msg {
            ControlMessage::MouseButton {
                button,
                pressed,
                x_norm,
                y_norm,
            } => {
                if !self.can_inject_mouse(role, perms, secure) {
                    return;
                }
                let _ = self.tx.send(InputCommand::MouseButton {
                    button: *button,
                    pressed: *pressed,
                    x_norm: *x_norm,
                    y_norm: *y_norm,
                });
            }
            ControlMessage::KeyEvent { code, pressed } => {
                if !self.can_inject_keyboard(role, perms, secure) {
                    return;
                }
                let _ = self.tx.send(InputCommand::Key {
                    code: code.clone(),
                    pressed: *pressed,
                });
            }
            ControlMessage::TextInput { text } => {
                if !self.can_inject_keyboard(role, perms, secure) {
                    return;
                }
                let _ = self.tx.send(InputCommand::Text(text.clone()));
            }
            ControlMessage::GamepadState(gp) => {
                if self.can_inject_gamepad(role, perms, secure) {
                    self.gamepad.update(*gp);
                }
            }
            ControlMessage::TriggerSpecialCombo { combo } => {
                if !self.can_inject_special(role, perms, *combo, secure) {
                    return;
                }
                let _ = self.tx.send(InputCommand::Special(*combo));
            }
            ControlMessage::ReleaseAllKeys => {
                self.gamepad.neutral_all();
                let _ = self.tx.send(InputCommand::ReleaseAll);
            }
            _ => {}
        }
    }

    pub fn release_all(&self) {
        self.gamepad.neutral_all();
        let _ = self.tx.send(InputCommand::ReleaseAll);
    }
}

#[cfg(windows)]
fn input_worker_loop(rx: mpsc::Receiver<InputCommand>) {
    use std::mem::size_of;
    use std::time::{Duration, Instant};
    use windows::core::PCSTR;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};
    use windows::Win32::System::Shutdown::LockWorkStation;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
        KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, KEYEVENTF_UNICODE, MOUSEEVENTF_ABSOLUTE,
        MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN,
        MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
        MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, VIRTUAL_KEY,
    };

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum PendingRelease {
        Key(u16, bool),
        Mouse {
            button: MouseButton,
            x_norm: Option<u16>,
            y_norm: Option<u16>,
        },
    }

    const MIN_GAME_DWELL: Duration = Duration::from_millis(28);

    let mut held_keys: HashSet<(u16, bool)> = HashSet::new();
    let mut held_key_times: HashMap<(u16, bool), Instant> = HashMap::new();
    let mut held_mouse_times: HashMap<MouseButton, Instant> = HashMap::new();
    let mut pending_releases: Vec<(Instant, PendingRelease)> = Vec::new();
    let mut last_desk_check = Instant::now() - Duration::from_secs(5);

    let send_inputs = |inputs: &[INPUT]| {
        if inputs.is_empty() {
            return;
        }
        let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
        if sent == 0 {
            debug!("SendInput returned 0 (possibly blocked by UIPI or desktop switch)");
        }
    };

    let make_mouse = |dx: i32, dy: i32, mouse_data: u32, flags: windows::Win32::UI::Input::KeyboardAndMouse::MOUSE_EVENT_FLAGS| -> INPUT {
        INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: mouse_data,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    };

    let mouse_btn_flags = |button: MouseButton, pressed: bool| {
        match (button, pressed) {
            (MouseButton::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
            (MouseButton::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
            (MouseButton::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
            (MouseButton::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
            (MouseButton::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
            (MouseButton::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
            (MouseButton::Back, true) => (MOUSEEVENTF_XDOWN, 1),
            (MouseButton::Back, false) => (MOUSEEVENTF_XUP, 1),
            (MouseButton::Forward, true) => (MOUSEEVENTF_XDOWN, 2),
            (MouseButton::Forward, false) => (MOUSEEVENTF_XUP, 2),
        }
    };

    let make_scan_key = |scan: u16, extended: bool, pressed: bool| -> INPUT {
        let mut flags = KEYEVENTF_SCANCODE;
        if extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if !pressed {
            flags |= KEYEVENTF_KEYUP;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VIRTUAL_KEY(0),
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    };

    let exec_mouse_button = |button: MouseButton, pressed: bool, x_norm: Option<u16>, y_norm: Option<u16>| {
        let mut batch = Vec::with_capacity(2);
        if let (Some(x), Some(y)) = (x_norm, y_norm) {
            batch.push(make_mouse(
                x as i32,
                y as i32,
                0,
                MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
            ));
        }
        let (flags, data) = mouse_btn_flags(button, pressed);
        batch.push(make_mouse(0, 0, data, flags));
        send_inputs(&batch);
    };

    loop {
        // Flush any due deferred key/mouse releases (non-blocking game dwell protection).
        if !pending_releases.is_empty() {
            let now = Instant::now();
            let mut idx = 0;
            while idx < pending_releases.len() {
                if pending_releases[idx].0 <= now {
                    let (_, rel) = pending_releases.remove(idx);
                    match rel {
                        PendingRelease::Key(scan, ext) => {
                            held_keys.remove(&(scan, ext));
                            held_key_times.remove(&(scan, ext));
                            send_inputs(&[make_scan_key(scan, ext, false)]);
                        }
                        PendingRelease::Mouse { button, x_norm, y_norm } => {
                            held_mouse_times.remove(&button);
                            exec_mouse_button(button, false, x_norm, y_norm);
                        }
                    }
                } else {
                    idx += 1;
                }
            }
        }

        let cmd = if let Some(next_at) = pending_releases.iter().map(|(t, _)| *t).min() {
            let wait = next_at.saturating_duration_since(Instant::now());
            match rx.recv_timeout(wait) {
                Ok(c) => c,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(c) => c,
                Err(_) => break,
            }
        };

        // Periodically keep the input thread synced to the active desktop (Default / Winlogon UAC).
        if last_desk_check.elapsed() >= Duration::from_millis(200) {
            let _ = crate::desktop::win::sync_thread_to_input_desktop();
            last_desk_check = Instant::now();
        }

        match cmd {
            InputCommand::Fast(ev) => match ev {
                FastInputEvent::MouseMoveAbs { x_norm, y_norm } => {
                    let inp = make_mouse(
                        x_norm as i32,
                        y_norm as i32,
                        0,
                        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE,
                    );
                    send_inputs(&[inp]);
                }
                FastInputEvent::MouseMoveRel { dx, dy } => {
                    let inp = make_mouse(dx as i32, dy as i32, 0, MOUSEEVENTF_MOVE);
                    send_inputs(&[inp]);
                }
                FastInputEvent::MouseWheel { dx, dy } => {
                    let mut batch = Vec::with_capacity(2);
                    if dy != 0 {
                        batch.push(make_mouse(0, 0, (dy as i32) as u32, MOUSEEVENTF_WHEEL));
                    }
                    if dx != 0 {
                        batch.push(make_mouse(0, 0, (dx as i32) as u32, MOUSEEVENTF_HWHEEL));
                    }
                    send_inputs(&batch);
                }
                FastInputEvent::GamepadState(_) => {}
            },

            InputCommand::MouseButton {
                button,
                pressed,
                x_norm,
                y_norm,
            } => {
                let now = Instant::now();
                if pressed {
                    // Flush any pending deferred release for the same button before re-pressing.
                    if let Some(pos) = pending_releases.iter().position(|(_, r)| {
                        matches!(r, PendingRelease::Mouse { button: b, .. } if *b == button)
                    }) {
                        pending_releases.remove(pos);
                        exec_mouse_button(button, false, None, None);
                    }
                    held_mouse_times.insert(button, now);
                    exec_mouse_button(button, true, x_norm, y_norm);
                } else {
                    if let Some(&down_at) = held_mouse_times.get(&button) {
                        let due = down_at + MIN_GAME_DWELL;
                        if now < due {
                            pending_releases.retain(|(_, r)| {
                                !matches!(r, PendingRelease::Mouse { button: b, .. } if *b == button)
                            });
                            pending_releases.push((
                                due,
                                PendingRelease::Mouse {
                                    button,
                                    x_norm,
                                    y_norm,
                                },
                            ));
                            continue;
                        }
                    }
                    held_mouse_times.remove(&button);
                    exec_mouse_button(button, false, x_norm, y_norm);
                }
            }

            InputCommand::Key { code, pressed } => {
                if let Some((scan, ext)) = map_w3c_code_to_scancode(&code) {
                    let now = Instant::now();
                    if pressed {
                        if let Some(pos) = pending_releases
                            .iter()
                            .position(|(_, r)| *r == PendingRelease::Key(scan, ext))
                        {
                            pending_releases.remove(pos);
                            send_inputs(&[make_scan_key(scan, ext, false)]);
                        }
                        held_keys.insert((scan, ext));
                        held_key_times.insert((scan, ext), now);
                        send_inputs(&[make_scan_key(scan, ext, true)]);
                    } else {
                        if let Some(&down_at) = held_key_times.get(&(scan, ext)) {
                            let due = down_at + MIN_GAME_DWELL;
                            if now < due {
                                pending_releases
                                    .retain(|(_, r)| *r != PendingRelease::Key(scan, ext));
                                pending_releases.push((due, PendingRelease::Key(scan, ext)));
                                continue;
                            }
                        }
                        held_keys.remove(&(scan, ext));
                        held_key_times.remove(&(scan, ext));
                        send_inputs(&[make_scan_key(scan, ext, false)]);
                    }
                } else {
                    debug!(code = %code, "Unmapped keyboard code");
                }
            }

            InputCommand::Text(text) => {
                let mut batch = Vec::new();
                for unit in text.encode_utf16() {
                    batch.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VIRTUAL_KEY(0),
                                wScan: unit,
                                dwFlags: KEYEVENTF_UNICODE,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                    batch.push(INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VIRTUAL_KEY(0),
                                wScan: unit,
                                dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                                time: 0,
                                dwExtraInfo: 0,
                            },
                        },
                    });
                }
                send_inputs(&batch);
            }

            InputCommand::Special(combo) => match combo {
                SpecialCombo::CtrlAltDel => {
                    // Calls SendSAS(FALSE) from sas.dll (works when host runs as LocalSystem service).
                    unsafe {
                        if let Ok(lib) = LoadLibraryA(PCSTR(b"sas.dll\0".as_ptr())) {
                            if let Some(proc) = GetProcAddress(lib, PCSTR(b"SendSAS\0".as_ptr())) {
                                let send_sas: extern "system" fn(i32) = std::mem::transmute(proc);
                                send_sas(0);
                            }
                        } else {
                            warn!("Failed loading sas.dll for Ctrl+Alt+Del");
                        }
                    }
                }
                SpecialCombo::TaskManager => {
                    // Ctrl + Shift + Esc
                    let seq = [
                        make_scan_key(0x1D, false, true),
                        make_scan_key(0x2A, false, true),
                        make_scan_key(0x01, false, true),
                        make_scan_key(0x01, false, false),
                        make_scan_key(0x2A, false, false),
                        make_scan_key(0x1D, false, false),
                    ];
                    send_inputs(&seq);
                }
                SpecialCombo::LockScreen => {
                    let _ = unsafe { LockWorkStation() };
                }
                SpecialCombo::ShowDesktop => {
                    // Win + D
                    let seq = [
                        make_scan_key(0x5B, true, true),
                        make_scan_key(0x20, false, true),
                        make_scan_key(0x20, false, false),
                        make_scan_key(0x5B, true, false),
                    ];
                    send_inputs(&seq);
                }
            },

            InputCommand::ReleaseAll => {
                pending_releases.clear();
                held_key_times.clear();
                if !held_keys.is_empty() {
                    let batch: Vec<INPUT> = held_keys
                        .drain()
                        .map(|(scan, ext)| make_scan_key(scan, ext, false))
                        .collect();
                    send_inputs(&batch);
                }
                if !held_mouse_times.is_empty() {
                    let buttons: Vec<MouseButton> = held_mouse_times.drain().map(|(b, _)| b).collect();
                    for btn in buttons {
                        exec_mouse_button(btn, false, None, None);
                    }
                }
            }
        }
    }
}

#[cfg(not(windows))]
fn input_worker_loop(rx: mpsc::Receiver<InputCommand>) {
    while let Ok(_cmd) = rx.recv() {}
}

/// Maps W3C `KeyboardEvent.code` strings to `(PS/2 Set-1 Scan Code, is_extended_key)`.
pub fn map_w3c_code_to_scancode(code: &str) -> Option<(u16, bool)> {
    let pair = match code {
        "Escape" => (0x01, false),
        "Digit1" => (0x02, false),
        "Digit2" => (0x03, false),
        "Digit3" => (0x04, false),
        "Digit4" => (0x05, false),
        "Digit5" => (0x06, false),
        "Digit6" => (0x07, false),
        "Digit7" => (0x08, false),
        "Digit8" => (0x09, false),
        "Digit9" => (0x0A, false),
        "Digit0" => (0x0B, false),
        "Minus" => (0x0C, false),
        "Equal" => (0x0D, false),
        "Backspace" => (0x0E, false),
        "Tab" => (0x0F, false),
        "KeyQ" => (0x10, false),
        "KeyW" => (0x11, false),
        "KeyE" => (0x12, false),
        "KeyR" => (0x13, false),
        "KeyT" => (0x14, false),
        "KeyY" => (0x15, false),
        "KeyU" => (0x16, false),
        "KeyI" => (0x17, false),
        "KeyO" => (0x18, false),
        "KeyP" => (0x19, false),
        "BracketLeft" => (0x1A, false),
        "BracketRight" => (0x1B, false),
        "Enter" => (0x1C, false),
        "ControlLeft" => (0x1D, false),
        "KeyA" => (0x1E, false),
        "KeyS" => (0x1F, false),
        "KeyD" => (0x20, false),
        "KeyF" => (0x21, false),
        "KeyG" => (0x22, false),
        "KeyH" => (0x23, false),
        "KeyJ" => (0x24, false),
        "KeyK" => (0x25, false),
        "KeyL" => (0x26, false),
        "Semicolon" => (0x27, false),
        "Quote" => (0x28, false),
        "Backquote" => (0x29, false),
        "ShiftLeft" => (0x2A, false),
        "Backslash" => (0x2B, false),
        "KeyZ" => (0x2C, false),
        "KeyX" => (0x2D, false),
        "KeyC" => (0x2E, false),
        "KeyV" => (0x2F, false),
        "KeyB" => (0x30, false),
        "KeyN" => (0x31, false),
        "KeyM" => (0x32, false),
        "Comma" => (0x33, false),
        "Period" => (0x34, false),
        "Slash" => (0x35, false),
        "ShiftRight" => (0x36, false),
        "NumpadMultiply" => (0x37, false),
        "AltLeft" => (0x38, false),
        "Space" => (0x39, false),
        "CapsLock" => (0x3A, false),
        "F1" => (0x3B, false),
        "F2" => (0x3C, false),
        "F3" => (0x3D, false),
        "F4" => (0x3E, false),
        "F5" => (0x3F, false),
        "F6" => (0x40, false),
        "F7" => (0x41, false),
        "F8" => (0x42, false),
        "F9" => (0x43, false),
        "F10" => (0x44, false),
        "NumLock" => (0x45, true),
        "ScrollLock" => (0x46, false),
        "Numpad7" => (0x47, false),
        "Numpad8" => (0x48, false),
        "Numpad9" => (0x49, false),
        "NumpadSubtract" => (0x4A, false),
        "Numpad4" => (0x4B, false),
        "Numpad5" => (0x4C, false),
        "Numpad6" => (0x4D, false),
        "NumpadAdd" => (0x4E, false),
        "Numpad1" => (0x4F, false),
        "Numpad2" => (0x50, false),
        "Numpad3" => (0x51, false),
        "Numpad0" => (0x52, false),
        "NumpadDecimal" => (0x53, false),
        "F11" => (0x57, false),
        "F12" => (0x58, false),

        // Extended keys
        "NumpadEnter" => (0x1C, true),
        "ControlRight" => (0x1D, true),
        "NumpadDivide" => (0x35, true),
        "PrintScreen" => (0x37, true),
        "AltRight" => (0x38, true),
        "Home" => (0x47, true),
        "ArrowUp" => (0x48, true),
        "PageUp" => (0x49, true),
        "ArrowLeft" => (0x4B, true),
        "ArrowRight" => (0x4D, true),
        "End" => (0x4F, true),
        "ArrowDown" => (0x50, true),
        "PageDown" => (0x51, true),
        "Insert" => (0x52, true),
        "Delete" => (0x53, true),
        "MetaLeft" | "OSLeft" => (0x5B, true),
        "MetaRight" | "OSRight" => (0x5C, true),
        "ContextMenu" => (0x5D, true),
        _ => return None,
    };
    Some(pair)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_injector() -> InputInjector {
        let (tx, _rx) = mpsc::channel();
        InputInjector {
            tx,
            mouse_disabled: Arc::new(AtomicBool::new(false)),
            keyboard_disabled: Arc::new(AtomicBool::new(false)),
            allow_multi_client: Arc::new(AtomicBool::new(true)),
            max_clients: Arc::new(AtomicU8::new(4)),
            require_approval: Arc::new(AtomicBool::new(false)),
            multi_controller_collab: Arc::new(AtomicBool::new(false)),
            resume_window_secs: Arc::new(AtomicU64::new(DEFAULT_RESUME_WINDOW_SECS)),
            input_paused: Arc::new(AtomicBool::new(false)),
            gamepad: VirtualGamepadHub::disabled_for_test(),
        }
    }

    #[test]
    fn input_policy_json_roundtrip() {
        let p = InputPolicyFile {
            disable_remote_mouse: true,
            disable_remote_keyboard: false,
            allow_multi_client: true,
            max_clients: 6,
            require_approval: true,
            multi_controller_collab: false,
            resume_window_secs: 180,
        };
        let raw = serde_json::to_string(&p).unwrap();
        assert!(raw.contains("disableRemoteMouse"));
        assert!(raw.contains("allowMultiClient"));
        assert!(raw.contains("requireApproval"));
        assert!(raw.contains("resumeWindowSecs"));
        let back: InputPolicyFile = serde_json::from_str(&raw).unwrap();
        assert_eq!(p, back);

        // Legacy policy files without new fields default safely (unattended compatible, single controller default)
        let legacy: InputPolicyFile =
            serde_json::from_str(r#"{"disableRemoteMouse":true,"disableRemoteKeyboard":false}"#)
                .unwrap();
        assert!(legacy.allow_multi_client);
        assert_eq!(legacy.max_clients, 4);
        assert!(!legacy.require_approval);
        assert!(!legacy.multi_controller_collab);
        assert_eq!(legacy.resume_window_secs, DEFAULT_RESUME_WINDOW_SECS);
    }

    #[test]
    fn injector_enforces_roles_permissions_pause_and_secure_desktop() {
        let inj = test_injector();
        let ctrl_std = SessionPermissions::standard_control();
        let ctrl_admin = SessionPermissions::full_unattended();
        let view_only = SessionPermissions::view_only();

        // Standard controller works on normal desktop, but blocked on secure desktop & admin combos
        assert!(inj.can_inject_mouse(SessionRole::Controller, &ctrl_std, false));
        assert!(inj.can_inject_keyboard(SessionRole::Controller, &ctrl_std, false));
        assert!(!inj.can_inject_mouse(SessionRole::Controller, &ctrl_std, true));
        assert!(!inj.can_inject_keyboard(SessionRole::Controller, &ctrl_std, true));
        assert!(!inj.can_inject_special(
            SessionRole::Controller,
            &ctrl_std,
            SpecialCombo::CtrlAltDel,
            false
        ));
        assert!(inj.can_inject_special(
            SessionRole::Controller,
            &ctrl_std,
            SpecialCombo::ShowDesktop,
            false
        ));

        // Admin permission unlocks secure desktop & privileged combos
        assert!(inj.can_inject_mouse(SessionRole::Controller, &ctrl_admin, true));
        assert!(inj.can_inject_special(
            SessionRole::Controller,
            &ctrl_admin,
            SpecialCombo::CtrlAltDel,
            true
        ));

        // Viewer cannot inject even if perms had mouse/keyboard accidentally set, unless collab mode enabled
        assert!(!inj.can_inject_mouse(SessionRole::Viewer, &ctrl_std, false));
        assert!(!inj.can_inject_mouse(SessionRole::Viewer, &view_only, false));

        // Pause input blocks all remote injection regardless of admin permission
        inj.set_input_paused(true);
        assert!(!inj.can_inject_mouse(SessionRole::Controller, &ctrl_admin, false));
        assert!(!inj.can_inject_keyboard(SessionRole::Controller, &ctrl_admin, false));
        inj.set_input_paused(false);
        assert!(inj.can_inject_mouse(SessionRole::Controller, &ctrl_admin, false));

        // Policy toggles
        inj.set_policy_file(InputPolicyFile {
            disable_remote_mouse: true,
            disable_remote_keyboard: true,
            allow_multi_client: false,
            max_clients: 6,
            require_approval: true,
            multi_controller_collab: false,
            resume_window_secs: 240,
        });
        assert!(inj.is_mouse_disabled());
        assert!(inj.is_keyboard_disabled());
        assert_eq!(inj.max_clients(), 1);
        assert!(inj.require_approval());
        assert!(!inj.can_inject_mouse(SessionRole::Controller, &ctrl_admin, false));
    }
}
