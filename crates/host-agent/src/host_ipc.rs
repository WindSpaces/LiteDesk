use crate::file_transfer::FileScopeConfig;
use crate::history::SessionHistoryEntry;
use litedesk_protocol::{SessionPermissions, SessionRole};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use tracing::warn;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingRequestDto {
    pub session_id: String,
    pub client_name: String,
    pub client_platform: String,
    pub requested_at_ms: u64,
    pub expires_at_ms: u64,
    #[serde(default)]
    pub auth_method: String,
    #[serde(default)]
    pub invite_label: Option<String>,
    #[serde(default = "default_role_controller")]
    pub requested_role: SessionRole,
    #[serde(default)]
    pub requested_permissions: SessionPermissions,
    #[serde(default)]
    pub trusted_device_id: Option<String>,
}

fn default_role_controller() -> SessionRole {
    SessionRole::Controller
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveSessionDto {
    pub session_id: String,
    pub client_name: String,
    pub client_platform: String,
    pub role: SessionRole,
    pub permissions: SessionPermissions,
    pub connected_at_ms: u64,
    pub control_requested: bool,
    #[serde(default)]
    pub auth_method: String,
    #[serde(default)]
    pub trusted_device_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveInviteDto {
    pub invite_id: String,
    pub invite_token: String,
    pub label: String,
    pub role: SessionRole,
    pub permissions: SessionPermissions,
    pub created_at_ms: u64,
    pub expires_at_ms: u64,
    pub single_use: bool,
    pub used_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TrustedDeviceDto {
    pub device_key_id: String,
    pub name: String,
    pub client_platform: String,
    pub created_at_ms: u64,
    pub last_used_at_ms: u64,
    #[serde(default = "default_role_viewer")]
    pub allowed_role: SessionRole,
    #[serde(default = "SessionPermissions::view_only")]
    pub allowed_permissions: SessionPermissions,
    #[serde(default)]
    pub unattended_allowed: bool,
}

fn default_role_viewer() -> SessionRole {
    SessionRole::Viewer
}

fn default_resume_window_secs() -> u64 {
    240
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct HostRuntimeState {
    pub updated_at_ms: u64,
    pub host_pid: u32,
    pub device_id: String,
    pub require_approval: bool,
    pub multi_controller_collab: bool,
    pub input_paused: bool,
    #[serde(default = "default_resume_window_secs")]
    pub resume_window_secs: u64,
    pub pending_requests: Vec<PendingRequestDto>,
    pub active_sessions: Vec<ActiveSessionDto>,
    #[serde(default)]
    pub active_invites: Vec<ActiveInviteDto>,
    #[serde(default)]
    pub trusted_devices: Vec<TrustedDeviceDto>,
    #[serde(default)]
    pub file_scope: FileScopeConfig,
    #[serde(default)]
    pub recent_history: Vec<SessionHistoryEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum HostAction {
    ApproveSession {
        #[serde(rename = "sessionId")]
        session_id: String,
        role: SessionRole,
        permissions: SessionPermissions,
        #[serde(default, rename = "trustDevice")]
        trust_device: bool,
        #[serde(default, rename = "unattendedAllowed")]
        unattended_allowed: bool,
    },
    RejectSession {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(default)]
        reason: Option<String>,
    },
    UpdateSessionPermissions {
        #[serde(rename = "sessionId")]
        session_id: String,
        role: SessionRole,
        permissions: SessionPermissions,
    },
    KickSession {
        #[serde(rename = "sessionId")]
        session_id: String,
        #[serde(default)]
        reason: Option<String>,
    },
    KickAllSessions {
        #[serde(default)]
        reason: Option<String>,
    },
    SetInputPaused {
        paused: bool,
    },
    DenyControlRequest {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    CreateInvite {
        #[serde(default)]
        label: String,
        role: SessionRole,
        permissions: SessionPermissions,
        #[serde(rename = "ttlSecs")]
        ttl_secs: u64,
        #[serde(default = "default_true", rename = "singleUse")]
        single_use: bool,
    },
    RevokeInvite {
        #[serde(rename = "inviteId")]
        invite_id: String,
    },
    TrustActiveSession {
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    RenameTrustedDevice {
        #[serde(rename = "deviceKeyId")]
        device_key_id: String,
        name: String,
    },
    UpdateTrustedDevicePolicy {
        #[serde(rename = "deviceKeyId")]
        device_key_id: String,
        role: SessionRole,
        permissions: SessionPermissions,
        #[serde(default, rename = "unattendedAllowed")]
        unattended_allowed: bool,
    },
    RemoveTrustedDevice {
        #[serde(rename = "deviceKeyId")]
        device_key_id: String,
    },
    UpdateFileScope {
        #[serde(rename = "receiveDir")]
        receive_dir: String,
        #[serde(default, rename = "sharedPaths")]
        shared_paths: Vec<String>,
    },
    ClearSessionHistory,
}

fn default_true() -> bool {
    true
}

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn write_runtime_state(path: &Path, state: &HostRuntimeState) {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = std::fs::create_dir_all(parent);
        }
    }
    let Ok(raw) = serde_json::to_string_pretty(state) else {
        return;
    };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, &raw).is_ok() {
        if std::fs::rename(&tmp, path).is_err() {
            let _ = std::fs::write(path, &raw);
            let _ = std::fs::remove_file(&tmp);
        }
    } else {
        let _ = std::fs::write(path, &raw);
    }
}

pub fn drain_host_actions(dir: &Path) -> Vec<HostAction> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<std::path::PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("json"))
        .collect();
    files.sort();

    let mut actions = Vec::new();
    for file in files {
        match std::fs::read_to_string(&file) {
            Ok(raw) => {
                match serde_json::from_str::<HostAction>(&raw) {
                    Ok(act) => actions.push(act),
                    Err(e) => {
                        warn!(path = %file.display(), error = %e, "Ignoring invalid host action file")
                    }
                }
                let _ = std::fs::remove_file(&file);
            }
            Err(_) => {}
        }
    }
    actions
}
