use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Fast-path binary input packet errors.
#[derive(Debug, Error)]
pub enum FastInputError {
    #[error("packet too short: expected {expected} bytes, got {actual}")]
    TooShort { expected: usize, actual: usize },
    #[error("unknown fast input opcode: 0x{0:02x}")]
    UnknownOpcode(u8),
}

/// Compact Xbox 360 / XInput compatible controller state (16-byte wire format when sent via `input-fast`).
/// `buttons` uses the standard XInput bitmask:
/// `0x0001` DPadUp, `0x0002` DPadDown, `0x0004` DPadLeft, `0x0008` DPadRight,
/// `0x0010` Start, `0x0020` Back, `0x0040` LThumb, `0x0080` RThumb,
/// `0x0100` LB, `0x0200` RB, `0x0400` Guide, `0x1000` A, `0x2000` B, `0x4000` X, `0x8000` Y.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct GamepadState {
    #[serde(default)]
    pub pad_index: u8,
    pub buttons: u16,
    pub lt: u8,
    pub rt: u8,
    pub lx: i16,
    pub ly: i16,
    pub rx: i16,
    pub ry: i16,
}

/// High-frequency input packets transmitted over the unordered/unreliable DataChannel (`input-fast`).
/// - Mouse packets (`0x01..=0x03`): 5 bytes little-endian `[opcode: u8, a: 2 bytes, b: 2 bytes]`.
/// - Gamepad packet (`0x04`): 16 bytes little-endian `[0x04, buttons(u16), lt(u8), rt(u8), lx(i16), ly(i16), rx(i16), ry(i16), pad_index(u8), 0, 0]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastInputEvent {
    /// Absolute normalized pointer coordinates across the primary display (`0..=65535`).
    MouseMoveAbs { x_norm: u16, y_norm: u16 },
    /// Relative pointer delta in pixels (used by Android touchpad mode & PC pointer lock).
    MouseMoveRel { dx: i16, dy: i16 },
    /// Mouse wheel delta (positive `dy` scrolls up, positive `dx` scrolls right).
    MouseWheel { dx: i16, dy: i16 },
    /// Full controller axis + button snapshot for native Xbox 360 virtual gamepad passthrough.
    GamepadState(GamepadState),
}

impl FastInputEvent {
    pub const WIRE_LEN: usize = 5;
    pub const GAMEPAD_WIRE_LEN: usize = 16;
    pub const OP_MOUSE_MOVE_ABS: u8 = 0x01;
    pub const OP_MOUSE_MOVE_REL: u8 = 0x02;
    pub const OP_MOUSE_WHEEL: u8 = 0x03;
    pub const OP_GAMEPAD_STATE: u8 = 0x04;

    pub fn encode(&self) -> [u8; Self::WIRE_LEN] {
        match *self {
            Self::MouseMoveAbs { x_norm, y_norm } => {
                let x = x_norm.to_le_bytes();
                let y = y_norm.to_le_bytes();
                [Self::OP_MOUSE_MOVE_ABS, x[0], x[1], y[0], y[1]]
            }
            Self::MouseMoveRel { dx, dy } => {
                let x = dx.to_le_bytes();
                let y = dy.to_le_bytes();
                [Self::OP_MOUSE_MOVE_REL, x[0], x[1], y[0], y[1]]
            }
            Self::MouseWheel { dx, dy } => {
                let x = dx.to_le_bytes();
                let y = dy.to_le_bytes();
                [Self::OP_MOUSE_WHEEL, x[0], x[1], y[0], y[1]]
            }
            Self::GamepadState(_) => [Self::OP_GAMEPAD_STATE, 0, 0, 0, 0],
        }
    }

    pub fn encode_bytes(&self) -> Vec<u8> {
        match *self {
            Self::GamepadState(g) => {
                let b = g.buttons.to_le_bytes();
                let lx = g.lx.to_le_bytes();
                let ly = g.ly.to_le_bytes();
                let rx = g.rx.to_le_bytes();
                let ry = g.ry.to_le_bytes();
                vec![
                    Self::OP_GAMEPAD_STATE,
                    b[0],
                    b[1],
                    g.lt,
                    g.rt,
                    lx[0],
                    lx[1],
                    ly[0],
                    ly[1],
                    rx[0],
                    rx[1],
                    ry[0],
                    ry[1],
                    g.pad_index,
                    0,
                    0,
                ]
            }
            other => other.encode().to_vec(),
        }
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, FastInputError> {
        if bytes.is_empty() {
            return Err(FastInputError::TooShort {
                expected: Self::WIRE_LEN,
                actual: 0,
            });
        }
        if bytes[0] == Self::OP_GAMEPAD_STATE {
            if bytes.len() < Self::GAMEPAD_WIRE_LEN {
                return Err(FastInputError::TooShort {
                    expected: Self::GAMEPAD_WIRE_LEN,
                    actual: bytes.len(),
                });
            }
            return Ok(Self::GamepadState(GamepadState {
                buttons: u16::from_le_bytes([bytes[1], bytes[2]]),
                lt: bytes[3],
                rt: bytes[4],
                lx: i16::from_le_bytes([bytes[5], bytes[6]]),
                ly: i16::from_le_bytes([bytes[7], bytes[8]]),
                rx: i16::from_le_bytes([bytes[9], bytes[10]]),
                ry: i16::from_le_bytes([bytes[11], bytes[12]]),
                pad_index: bytes[13],
            }));
        }
        if bytes.len() < Self::WIRE_LEN {
            return Err(FastInputError::TooShort {
                expected: Self::WIRE_LEN,
                actual: bytes.len(),
            });
        }
        let a = [bytes[1], bytes[2]];
        let b = [bytes[3], bytes[4]];
        match bytes[0] {
            Self::OP_MOUSE_MOVE_ABS => Ok(Self::MouseMoveAbs {
                x_norm: u16::from_le_bytes(a),
                y_norm: u16::from_le_bytes(b),
            }),
            Self::OP_MOUSE_MOVE_REL => Ok(Self::MouseMoveRel {
                dx: i16::from_le_bytes(a),
                dy: i16::from_le_bytes(b),
            }),
            Self::OP_MOUSE_WHEEL => Ok(Self::MouseWheel {
                dx: i16::from_le_bytes(a),
                dy: i16::from_le_bytes(b),
            }),
            op => Err(FastInputError::UnknownOpcode(op)),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "lowercase")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QualityMode {
    /// Native resolution / crisp text, up to 30fps, zero frames emitted when screen is static.
    OfficeClarity,
    /// Low-latency 60fps mode with dynamic bitrate/resolution adaptation.
    SmoothLowLatency,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SpecialCombo {
    CtrlAltDel,
    TaskManager,
    LockScreen,
    ShowDesktop,
}

/// Native Android system navigation/hardware actions for PC-to-Android remote control.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum AndroidNavAction {
    Back,
    Home,
    Recents,
    Notifications,
    QuickSettings,
    LockScreen,
    VolumeUp,
    VolumeDown,
}

/// Role assigned by the host to each remote participant (AUTH-04).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SessionRole {
    Controller,
    Viewer,
}

/// Authoritative per-session capability permissions enforced by the host (AUTH-02 / FILE-01).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionPermissions {
    #[serde(default = "default_perm_true")]
    pub view: bool,
    #[serde(default)]
    pub mouse: bool,
    #[serde(default)]
    pub keyboard: bool,
    #[serde(default)]
    pub clipboard: bool,
    #[serde(default)]
    pub audio: bool,
    #[serde(default)]
    pub admin: bool,
    /// Independent bidirectional file transfer permission (FILE-01: never auto-inherited).
    #[serde(default)]
    pub file_transfer: bool,
}

fn default_perm_true() -> bool {
    true
}

impl SessionPermissions {
    pub fn view_only() -> Self {
        Self {
            view: true,
            mouse: false,
            keyboard: false,
            clipboard: false,
            audio: false,
            admin: false,
            file_transfer: false,
        }
    }

    /// AUTH-05: Default control grants ONLY view + mouse + keyboard.
    /// Sensitive capabilities (clipboard, audio, file_transfer, admin) MUST be explicitly opted in.
    pub fn standard_control() -> Self {
        Self {
            view: true,
            mouse: true,
            keyboard: true,
            clipboard: false,
            audio: false,
            admin: false,
            file_transfer: false,
        }
    }

    /// AUTH-05 #3: Upgrading a viewer to controller adds ONLY mouse & keyboard,
    /// preserving all existing data/media/admin permissions unchanged.
    pub fn upgrade_to_controller(mut self) -> Self {
        self.view = true;
        self.mouse = true;
        self.keyboard = true;
        self
    }

    /// RL-04 #4 & AUTH-06: Ensures permissions never exceed an upper bound.
    pub fn intersect(self, bound: Self) -> Self {
        Self {
            view: self.view && bound.view,
            mouse: self.mouse && bound.mouse,
            keyboard: self.keyboard && bound.keyboard,
            clipboard: self.clipboard && bound.clipboard,
            audio: self.audio && bound.audio,
            admin: self.admin && bound.admin,
            file_transfer: self.file_transfer && bound.file_transfer,
        }
    }

    pub fn full_unattended() -> Self {
        Self {
            view: true,
            mouse: true,
            keyboard: true,
            clipboard: true,
            audio: true,
            admin: true,
            file_transfer: false,
        }
    }
}

impl Default for SessionPermissions {
    fn default() -> Self {
        Self::standard_control()
    }
}

/// Reliable control & input messages transmitted over `control-reliable` DataChannel.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlMessage {
    /// Mouse button press/release, optionally accompanied by exact normalized coordinates.
    MouseButton {
        button: MouseButton,
        pressed: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        x_norm: Option<u16>,
        #[serde(skip_serializing_if = "Option::is_none")]
        y_norm: Option<u16>,
    },

    /// Physical keyboard key down/up using W3C `KeyboardEvent.code` (e.g. "KeyA", "ControlLeft").
    KeyEvent {
        code: String,
        pressed: bool,
    },

    /// Safety reset releasing any held modifiers/keys (sent on window blur or disconnect).
    ReleaseAllKeys,

    /// Direct Unicode text injection (used for Android Chinese IME / soft keyboard input).
    TextInput {
        text: String,
    },

    /// Bidirectional plain-text clipboard sync (only when both permission & opt-in sync are active).
    ClipboardSync {
        text: String,
    },

    /// Explicit one-shot clipboard send/receive (PRIV-01: never auto-overwrites without user trigger).
    ClipboardOnce {
        text: String,
    },

    /// Client explicitly requests a one-shot read of the host clipboard (PRIV-01).
    RequestClipboardRead,

    /// Client toggles whether it wants automatic host->client clipboard sync for this session only.
    SetClipboardAutoSync {
        enabled: bool,
    },

    /// Viewer requests control role from the host (AUTH-04).
    RequestControl,

    /// Host pushes authoritative role, permissions, active controller & pause state to client.
    SessionPermissionsSync {
        role: SessionRole,
        permissions: SessionPermissions,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        controller_name: Option<String>,
        #[serde(default)]
        input_paused: bool,
    },

    /// Host grants a revocable trusted-device credential to this client over encrypted WebRTC (PRIV-04).
    TrustGrant {
        device_key_id: String,
        trust_token: String,
        host_device_id: String,
        host_name: String,
    },

    /// Host grants a short-lived, session-bound recovery credential over encrypted WebRTC (RL-04).
    /// Allows automatic recovery after transient drops without re-consuming invites or re-prompting approval.
    SessionResumeGrant {
        resume_token: String,
        expires_at_ms: u64,
        window_secs: u64,
    },

    /// Switch quality/latency profile dynamically without reconnecting.
    SetQualityMode {
        mode: QualityMode,
        #[serde(skip_serializing_if = "Option::is_none")]
        max_bitrate_kbps: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        max_fps: Option<u8>,
        /// Optional resolution scale factor (0.4..=1.0).
        #[serde(skip_serializing_if = "Option::is_none")]
        scale: Option<f32>,
        /// Whether client/host adaptive latency protection (<100ms) is enabled.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auto_adapt: Option<bool>,
    },

    /// Toggle desktop audio capture & streaming.
    SetAudioEnabled {
        enabled: bool,
    },

    /// Request an immediate H.264 IDR keyframe from the host encoder.
    RequestKeyframe,

    /// Execute privileged or OS-level key combinations on Windows.
    TriggerSpecialCombo {
        combo: SpecialCombo,
    },

    /// Execute native system navigation actions when controlling an Android host.
    AndroidAction {
        action: AndroidNavAction,
    },

    /// Reliable fallback for gamepad snapshots (e.g. final button release / disconnect reset).
    GamepadState(GamepadState),

    /// Host-to-client force feedback / rumble triggered by Windows ViGEmBus Xbox 360 emulation.
    GamepadRumble {
        #[serde(default)]
        pad_index: u8,
        large_motor: u8,
        small_motor: u8,
    },

    /// Host-to-client real-time cursor visibility state (true = menu/desktop cursor visible,
    /// false = hidden or locked to center by a 3D game). Drives automatic Game Mode menu-tap switching.
    CursorState {
        visible: bool,
    },

    /// Client-to-host latency probe.
    StatsPing {
        seq: u32,
        client_ts_ms: u64,
    },

    /// Host-to-client telemetry reply powering the HUD overlay.
    StatsPong {
        seq: u32,
        client_ts_ms: u64,
        encode_ms: f32,
        fps: f32,
        bitrate_kbps: u32,
        encoder_name: String,
        width: u32,
        height: u32,
        is_secure_desktop: bool,
        #[serde(default)]
        remote_mouse_disabled: bool,
        #[serde(default)]
        remote_keyboard_disabled: bool,
        #[serde(default = "default_active_clients")]
        active_clients: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<SessionRole>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        permissions: Option<SessionPermissions>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        controller_name: Option<String>,
        #[serde(default)]
        input_paused: bool,
        #[serde(default)]
        gamepad_vigem_available: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        cursor_visible: Option<bool>,
    },
}

fn default_active_clients() -> u32 {
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_input_roundtrip() {
        let cases = [
            FastInputEvent::MouseMoveAbs {
                x_norm: 32768,
                y_norm: 65535,
            },
            FastInputEvent::MouseMoveRel { dx: -120, dy: 45 },
            FastInputEvent::MouseWheel { dx: -15, dy: 120 },
        ];
        for ev in cases {
            let encoded = ev.encode();
            let decoded = FastInputEvent::decode(&encoded).unwrap();
            assert_eq!(ev, decoded);
        }

        let gp = FastInputEvent::GamepadState(GamepadState {
            pad_index: 1,
            buttons: 0x1000 | 0x0200,
            lt: 128,
            rt: 255,
            lx: -16384,
            ly: 32767,
            rx: 512,
            ry: -512,
        });
        let gp_bytes = gp.encode_bytes();
        assert_eq!(gp_bytes.len(), FastInputEvent::GAMEPAD_WIRE_LEN);
        assert_eq!(FastInputEvent::decode(&gp_bytes).unwrap(), gp);
    }

    #[test]
    fn control_message_json_roundtrip() {
        let msg = ControlMessage::SetQualityMode {
            mode: QualityMode::OfficeClarity,
            max_bitrate_kbps: Some(4000),
            max_fps: Some(90),
            scale: Some(0.85),
            auto_adapt: Some(true),
        };
        let raw = serde_json::to_string(&msg).unwrap();
        let parsed: ControlMessage = serde_json::from_str(&raw).unwrap();
        assert_eq!(msg, parsed);

        let perm_msg = ControlMessage::SessionPermissionsSync {
            role: SessionRole::Viewer,
            permissions: SessionPermissions::view_only(),
            controller_name: Some("Alice PC".to_string()),
            input_paused: true,
        };
        let raw_p = serde_json::to_string(&perm_msg).unwrap();
        let parsed_p: ControlMessage = serde_json::from_str(&raw_p).unwrap();
        assert_eq!(perm_msg, parsed_p);

        let cur_msg = ControlMessage::CursorState { visible: false };
        let raw_c = serde_json::to_string(&cur_msg).unwrap();
        assert!(raw_c.contains(r#""type":"cursor_state""#));
        let parsed_c: ControlMessage = serde_json::from_str(&raw_c).unwrap();
        assert_eq!(cur_msg, parsed_c);
    }
}
