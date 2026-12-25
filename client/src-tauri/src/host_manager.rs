use anyhow::{anyhow, Context, Result};
use litedesk_protocol::{SessionPermissions, SessionRole};
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter, Manager};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

const MAX_LOG_LINES: usize = 40;

fn default_true() -> bool {
    true
}

fn default_max_clients() -> u8 {
    4
}

fn default_resume_window_secs() -> u64 {
    240
}

fn default_role_viewer() -> SessionRole {
    SessionRole::Viewer
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostUiConfig {
    #[serde(default)]
    pub server_url: String,
    #[serde(default)]
    pub server_token: String,
    #[serde(default)]
    pub cert_fingerprint: String,
    #[serde(default)]
    pub insecure_tls: bool,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default)]
    pub keep_running_on_exit: bool,
    #[serde(default)]
    pub disable_remote_mouse: bool,
    #[serde(default)]
    pub disable_remote_keyboard: bool,
    #[serde(default = "default_true")]
    pub allow_multi_client: bool,
    #[serde(default = "default_max_clients")]
    pub max_clients: u8,
    /// AUTH-01: Interactive desktop host defaults to requiring approval before starting media/input.
    #[serde(default = "default_true")]
    pub require_approval: bool,
    /// AUTH-04: Default false => 1 Controller + N Read-Only Viewers.
    #[serde(default)]
    pub multi_controller_collab: bool,
    /// RL-04: Short-lived automatic recovery window in seconds (60..=300, default 240s / 4 min).
    #[serde(default = "default_resume_window_secs")]
    pub resume_window_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InputPolicyPayload {
    disable_remote_mouse: bool,
    disable_remote_keyboard: bool,
    allow_multi_client: bool,
    max_clients: u8,
    #[serde(default)]
    require_approval: bool,
    #[serde(default)]
    multi_controller_collab: bool,
    #[serde(default = "default_resume_window_secs")]
    resume_window_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ActiveSessionDto {
    pub session_id: String,
    pub client_name: String,
    pub client_platform: String,
    pub role: SessionRole,
    pub permissions: SessionPermissions,
    pub connected_at_ms: u64,
    #[serde(default)]
    pub control_requested: bool,
    #[serde(default)]
    pub auth_method: String,
    #[serde(default)]
    pub trusted_device_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostSharedScopeEntryDto {
    pub entry_id: String,
    pub path: String,
    pub is_dir: bool,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileScopeConfigDto {
    #[serde(default)]
    pub receive_dir: String,
    #[serde(default)]
    pub shared_entries: Vec<HostSharedScopeEntryDto>,
}

impl Default for FileScopeConfigDto {
    fn default() -> Self {
        let default_recv = if let Ok(profile) = std::env::var("USERPROFILE") {
            PathBuf::from(profile)
                .join("Downloads")
                .join("LiteDeskReceived")
                .to_string_lossy()
                .to_string()
        } else {
            "LiteDeskReceived".to_string()
        };
        Self {
            receive_dir: default_recv,
            shared_entries: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionHistoryEntryDto {
    pub id: String,
    pub peer_name: String,
    pub peer_platform: String,
    pub auth_method: String,
    pub role: SessionRole,
    pub permissions: SessionPermissions,
    pub started_at_ms: u64,
    pub ended_at_ms: u64,
    pub duration_secs: u64,
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
struct HostRuntimeStateFile {
    #[serde(default)]
    updated_at_ms: u64,
    #[serde(default)]
    host_pid: u32,
    #[serde(default)]
    device_id: String,
    #[serde(default)]
    require_approval: bool,
    #[serde(default)]
    multi_controller_collab: bool,
    #[serde(default)]
    input_paused: bool,
    #[serde(default = "default_resume_window_secs")]
    resume_window_secs: u64,
    #[serde(default)]
    pending_requests: Vec<PendingRequestDto>,
    #[serde(default)]
    active_sessions: Vec<ActiveSessionDto>,
    #[serde(default)]
    active_invites: Vec<ActiveInviteDto>,
    #[serde(default)]
    trusted_devices: Vec<TrustedDeviceDto>,
    #[serde(default)]
    file_scope: FileScopeConfigDto,
    #[serde(default)]
    recent_history: Vec<SessionHistoryEntryDto>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStatusSnapshot {
    pub host_binary_found: bool,
    pub host_binary_path: String,
    pub running: bool,
    pub online: bool,
    pub in_session: bool,
    pub active_clients: usize,
    pub connected_client_names: Vec<String>,
    pub pid: Option<u32>,
    pub device_id: String,
    pub server_url: String,
    pub status_message: String,
    pub elevated_service_running: bool,
    pub disable_remote_mouse: bool,
    pub disable_remote_keyboard: bool,
    pub allow_multi_client: bool,
    pub max_clients: u8,
    pub require_approval: bool,
    pub multi_controller_collab: bool,
    pub resume_window_secs: u64,
    pub input_paused: bool,
    pub pending_requests: Vec<PendingRequestDto>,
    pub active_sessions: Vec<ActiveSessionDto>,
    pub active_invites: Vec<ActiveInviteDto>,
    pub trusted_devices: Vec<TrustedDeviceDto>,
    pub file_scope: FileScopeConfigDto,
    pub recent_history: Vec<SessionHistoryEntryDto>,
    pub recent_logs: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DetachedHostRecord {
    pid: u32,
    device_id: String,
    server_url: String,
}

struct HostRuntimeInner {
    child: Option<Child>,
    detached_pid: Option<u32>,
    online: bool,
    in_session: bool,
    active_clients: usize,
    connected_client_names: Vec<String>,
    device_id: String,
    server_url: String,
    status_message: String,
    keep_running_on_exit: bool,
    disable_remote_mouse: bool,
    disable_remote_keyboard: bool,
    allow_multi_client: bool,
    max_clients: u8,
    require_approval: bool,
    multi_controller_collab: bool,
    resume_window_secs: u64,
    input_paused: bool,
    pending_requests: Vec<PendingRequestDto>,
    active_sessions: Vec<ActiveSessionDto>,
    active_invites: Vec<ActiveInviteDto>,
    trusted_devices: Vec<TrustedDeviceDto>,
    file_scope: FileScopeConfigDto,
    recent_history: Vec<SessionHistoryEntryDto>,
    logs: VecDeque<String>,
    generation: u64,
}

impl Default for HostRuntimeInner {
    fn default() -> Self {
        Self {
            child: None,
            detached_pid: None,
            online: false,
            in_session: false,
            active_clients: 0,
            connected_client_names: Vec::new(),
            device_id: String::new(),
            server_url: String::new(),
            status_message: "未启动（开启后其他设备可通过邀请码或设备 ID 远程访问本机）".to_string(),
            keep_running_on_exit: false,
            disable_remote_mouse: false,
            disable_remote_keyboard: false,
            allow_multi_client: true,
            max_clients: 4,
            require_approval: true,
            multi_controller_collab: false,
            resume_window_secs: 240,
            input_paused: false,
            pending_requests: Vec::new(),
            active_sessions: Vec::new(),
            active_invites: Vec::new(),
            trusted_devices: Vec::new(),
            file_scope: load_local_file_scope(),
            recent_history: load_local_session_history(),
            logs: VecDeque::with_capacity(MAX_LOG_LINES),
            generation: 0,
        }
    }
}

#[derive(Clone, Default)]
pub struct HostManager {
    inner: Arc<Mutex<HostRuntimeInner>>,
}

pub fn generate_readable_password(len: usize) -> String {
    const ALPHABET: &[u8] = b"abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut random_bytes = vec![0u8; len.max(8)];
    let provider = rustls::crypto::ring::default_provider();
    let _ = provider.secure_random.fill(&mut random_bytes);
    random_bytes
        .into_iter()
        .take(len)
        .map(|b| ALPHABET[(b as usize) % ALPHABET.len()] as char)
        .collect()
}

pub fn generate_default_device_id() -> String {
    let raw_host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "win".to_string());
    let cleaned: String = raw_host
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-')
        .take(12)
        .collect::<String>()
        .to_ascii_lowercase();
    let suffix = generate_readable_password(4).to_ascii_lowercase();
    if cleaned.is_empty() {
        format!("pc-{}", suffix)
    } else {
        format!("pc-{}-{}", cleaned.trim_matches('-'), suffix)
    }
}

fn data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("LiteDesk");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".litedesk");
    }
    std::env::temp_dir().join("LiteDesk")
}

fn ui_config_path() -> PathBuf {
    data_dir().join("host-ui-config.json")
}

fn host_toml_path() -> PathBuf {
    data_dir().join("litedesk-host.toml")
}

fn detached_pid_path() -> PathBuf {
    data_dir().join("host-detached.json")
}

fn input_policy_path() -> PathBuf {
    data_dir().join("input-policy.json")
}

fn runtime_state_path() -> PathBuf {
    data_dir().join("host-runtime-state.json")
}

fn actions_dir_path() -> PathBuf {
    data_dir().join("host-actions")
}

#[cfg(target_os = "windows")]
fn elevated_service_data_dir() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("LITEDESK_SERVICE_DATA_DIR") {
        let p = PathBuf::from(custom);
        if p.is_dir() {
            return Some(p);
        }
    }
    if let Ok(program_data) = std::env::var("ProgramData") {
        let p = PathBuf::from(program_data).join("LiteDesk").join("service");
        if p.is_dir() {
            return Some(p);
        }
    }
    None
}

#[cfg(not(target_os = "windows"))]
fn elevated_service_data_dir() -> Option<PathBuf> {
    None
}

static ACTION_SEQ: AtomicU64 = AtomicU64::new(1);

fn drop_action_file(dir: &Path, payload: &serde_json::Value) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let seq = ACTION_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = dir.join(format!("{:016}-{:06}.tmp", ts, seq));
    let final_path = dir.join(format!("{:016}-{:06}.json", ts, seq));
    let raw = serde_json::to_string(payload)?;
    std::fs::write(&tmp_path, raw)?;
    std::fs::rename(&tmp_path, &final_path)?;
    Ok(())
}

fn write_input_policy_files(
    disable_mouse: bool,
    disable_keyboard: bool,
    allow_multi_client: bool,
    max_clients: u8,
    require_approval: bool,
    multi_controller_collab: bool,
    resume_window_secs: u64,
) -> Result<()> {
    let payload = InputPolicyPayload {
        disable_remote_mouse: disable_mouse,
        disable_remote_keyboard: disable_keyboard,
        allow_multi_client,
        max_clients: max_clients.clamp(1, 8),
        require_approval,
        multi_controller_collab,
        resume_window_secs: resume_window_secs.clamp(60, 300),
    };
    let json = serde_json::to_string_pretty(&payload)?;

    let dir = data_dir();
    std::fs::create_dir_all(&dir)?;
    std::fs::write(input_policy_path(), &json)?;

    // Mirror input/multi-client policy to elevated LiteDeskService when present,
    // while preserving unattended access (require_approval=false unless explicitly set on the service file)
    // so remote home PCs are never accidentally locked out while the user is away.
    if let Some(svc_dir) = elevated_service_data_dir() {
        let svc_policy_path = svc_dir.join("input-policy.json");
        let existing_svc_require_approval = std::fs::read_to_string(&svc_policy_path)
            .ok()
            .and_then(|r| serde_json::from_str::<InputPolicyPayload>(&r).ok())
            .map(|p| p.require_approval)
            .unwrap_or(false);
        let svc_payload = InputPolicyPayload {
            require_approval: existing_svc_require_approval,
            ..payload
        };
        if let Ok(svc_json) = serde_json::to_string_pretty(&svc_payload) {
            let _ = std::fs::write(svc_policy_path, svc_json);
        }
    }

    Ok(())
}

pub fn resolve_host_binary(app: &AppHandle) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    let exe_name = if cfg!(target_os = "windows") {
        "litedesk-host.exe"
    } else {
        "litedesk-host"
    };

    if let Ok(res_dir) = app.path().resource_dir() {
        candidates.push(res_dir.join("resources").join(exe_name));
        candidates.push(res_dir.join(exe_name));
    }
    if let Ok(cur_exe) = std::env::current_exe() {
        if let Some(dir) = cur_exe.parent() {
            candidates.push(dir.join("resources").join(exe_name));
            candidates.push(dir.join(exe_name));
            // Workspace dev/release fallback (client/src-tauri/target/release -> target/release)
            if let Some(repo_root) = dir
                .parent()
                .and_then(Path::parent)
                .and_then(Path::parent)
                .and_then(Path::parent)
            {
                candidates.push(repo_root.join("target").join("release").join(exe_name));
            }
        }
    }

    candidates.into_iter().find(|p| p.is_file())
}

fn is_pid_alive(pid: u32) -> bool {
    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("tasklist");
        cmd.args(["/FI", &format!("PID eq {}", pid), "/NH"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        if let Ok(out) = cmd.output() {
            let text = String::from_utf8_lossy(&out.stdout);
            return text.contains(&pid.to_string()) && text.to_ascii_lowercase().contains("litedesk-host");
        }
        false
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = pid;
        false
    }
}

fn kill_pid(pid: u32) {
    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("taskkill");
        cmd.args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        let _ = cmd.status();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = pid;
    }
}

fn is_elevated_service_running() -> bool {
    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("sc");
        cmd.args(["query", "LiteDeskService"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        if let Ok(out) = cmd.output() {
            let text = String::from_utf8_lossy(&out.stdout).to_ascii_uppercase();
            return out.status.success() && text.contains("RUNNING");
        }
        false
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

fn sanitize_device_id(raw: &str) -> Result<String> {
    let trimmed = raw.trim();
    if trimmed.len() < 3 || trimmed.len() > 48 {
        return Err(anyhow!("设备 ID 长度需在 3 到 48 个字符之间"));
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(anyhow!("设备 ID 仅支持英文字母、数字、短横线 (-) 与下划线 (_)"));
    }
    Ok(trimmed.to_string())
}

fn validate_config(cfg: &HostUiConfig) -> Result<HostUiConfig> {
    let server_url = cfg.server_url.trim().to_string();
    if !(server_url.starts_with("wss://") || server_url.starts_with("ws://")) {
        return Err(anyhow!("信令服务器地址必须以 wss:// 或 ws:// 开头"));
    }
    let device_id = sanitize_device_id(&cfg.device_id)?;
    let password = cfg.password.trim().to_string();
    if password.len() < 4 {
        return Err(anyhow!("访问密码至少需要 4 位字符"));
    }
    if password.len() > 64 {
        return Err(anyhow!("访问密码不能超过 64 位字符"));
    }
    Ok(HostUiConfig {
        server_url,
        server_token: cfg.server_token.trim().to_string(),
        cert_fingerprint: cfg.cert_fingerprint.trim().to_string(),
        insecure_tls: cfg.insecure_tls,
        device_id,
        password,
        auto_start: cfg.auto_start,
        keep_running_on_exit: cfg.keep_running_on_exit,
        disable_remote_mouse: cfg.disable_remote_mouse,
        disable_remote_keyboard: cfg.disable_remote_keyboard,
        allow_multi_client: cfg.allow_multi_client,
        max_clients: cfg.max_clients.clamp(1, 8),
        require_approval: cfg.require_approval,
        multi_controller_collab: cfg.multi_controller_collab,
        resume_window_secs: cfg.resume_window_secs.clamp(60, 300),
    })
}

fn push_log(logs: &mut VecDeque<String>, line: String) {
    let clean = strip_ansi_codes(&line).trim().to_string();
    if clean.is_empty() {
        return;
    }
    if logs.len() >= MAX_LOG_LINES {
        logs.pop_front();
    }
    logs.push_back(clean);
}

fn strip_ansi_codes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for ch in chars.by_ref() {
                if ('@'..='~').contains(&ch) {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

impl HostManager {
    pub fn load_or_init_config(&self) -> Result<HostUiConfig> {
        let path = ui_config_path();
        if path.is_file() {
            let raw = std::fs::read_to_string(&path)
                .with_context(|| format!("读取被控端配置失败: {}", path.display()))?;
            if let Ok(mut parsed) = serde_json::from_str::<HostUiConfig>(&raw) {
                if parsed.device_id.trim().is_empty() {
                    parsed.device_id = generate_default_device_id();
                }
                if parsed.password.trim().is_empty() {
                    parsed.password = generate_readable_password(10);
                }
                if let Ok(mut guard) = self.inner.lock() {
                    guard.disable_remote_mouse = parsed.disable_remote_mouse;
                    guard.disable_remote_keyboard = parsed.disable_remote_keyboard;
                    guard.allow_multi_client = parsed.allow_multi_client;
                    guard.max_clients = parsed.max_clients.clamp(1, 8);
                    guard.require_approval = parsed.require_approval;
                    guard.multi_controller_collab = parsed.multi_controller_collab;
                    guard.resume_window_secs = parsed.resume_window_secs.clamp(60, 300);
                }
                return Ok(parsed);
            }
        }

        let cfg = HostUiConfig {
            server_url: String::new(),
            server_token: String::new(),
            cert_fingerprint: String::new(),
            insecure_tls: false,
            device_id: generate_default_device_id(),
            password: generate_readable_password(10),
            auto_start: false,
            keep_running_on_exit: false,
            disable_remote_mouse: false,
            disable_remote_keyboard: false,
            allow_multi_client: true,
            max_clients: 4,
            require_approval: true,
            multi_controller_collab: false,
            resume_window_secs: 240,
        };
        let _ = self.persist_raw_config(&cfg);
        Ok(cfg)
    }

    fn persist_raw_config(&self, cfg: &HostUiConfig) -> Result<()> {
        let dir = data_dir();
        std::fs::create_dir_all(&dir)?;
        let json = serde_json::to_string_pretty(cfg)?;
        std::fs::write(ui_config_path(), json)?;
        Ok(())
    }

    pub fn save_config(&self, cfg: HostUiConfig) -> Result<HostUiConfig> {
        let valid = validate_config(&cfg)?;
        self.persist_raw_config(&valid)?;
        let _ = write_input_policy_files(
            valid.disable_remote_mouse,
            valid.disable_remote_keyboard,
            valid.allow_multi_client,
            valid.max_clients,
            valid.require_approval,
            valid.multi_controller_collab,
            valid.resume_window_secs,
        );
        if let Ok(mut guard) = self.inner.lock() {
            guard.keep_running_on_exit = valid.keep_running_on_exit;
            guard.disable_remote_mouse = valid.disable_remote_mouse;
            guard.disable_remote_keyboard = valid.disable_remote_keyboard;
            guard.allow_multi_client = valid.allow_multi_client;
            guard.max_clients = valid.max_clients;
            guard.require_approval = valid.require_approval;
            guard.multi_controller_collab = valid.multi_controller_collab;
            guard.resume_window_secs = valid.resume_window_secs;
        }
        Ok(valid)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_input_policy(
        &self,
        app: &AppHandle,
        disable_mouse: bool,
        disable_keyboard: bool,
        allow_multi_client: Option<bool>,
        max_clients: Option<u8>,
        require_approval: Option<bool>,
        multi_controller_collab: Option<bool>,
        resume_window_secs: Option<u64>,
    ) -> Result<HostStatusSnapshot> {
        let (eff_multi, eff_max, eff_approval, eff_collab, eff_resume) = {
            let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            (
                allow_multi_client.unwrap_or(guard.allow_multi_client),
                max_clients.unwrap_or(guard.max_clients).clamp(1, 8),
                require_approval.unwrap_or(guard.require_approval),
                multi_controller_collab.unwrap_or(guard.multi_controller_collab),
                resume_window_secs
                    .unwrap_or(guard.resume_window_secs)
                    .clamp(60, 300),
            )
        };
        write_input_policy_files(
            disable_mouse,
            disable_keyboard,
            eff_multi,
            eff_max,
            eff_approval,
            eff_collab,
            eff_resume,
        )?;
        if let Ok(mut cfg) = self.load_or_init_config() {
            cfg.disable_remote_mouse = disable_mouse;
            cfg.disable_remote_keyboard = disable_keyboard;
            cfg.allow_multi_client = eff_multi;
            cfg.max_clients = eff_max;
            cfg.require_approval = eff_approval;
            cfg.multi_controller_collab = eff_collab;
            cfg.resume_window_secs = eff_resume;
            let _ = self.persist_raw_config(&cfg);
        }
        if let Ok(mut guard) = self.inner.lock() {
            guard.disable_remote_mouse = disable_mouse;
            guard.disable_remote_keyboard = disable_keyboard;
            guard.allow_multi_client = eff_multi;
            guard.max_clients = eff_max;
            guard.require_approval = eff_approval;
            guard.multi_controller_collab = eff_collab;
            guard.resume_window_secs = eff_resume;
        }
        let snap = self.status(app);
        let _ = app.emit("host-status-changed", &snap);
        Ok(snap)
    }

    fn dispatch_action(&self, payload: serde_json::Value, broadcast_to_service: bool) -> Result<()> {
        let _ = drop_action_file(&actions_dir_path(), &payload);
        if broadcast_to_service {
            if let Some(svc_dir) = elevated_service_data_dir() {
                let _ = drop_action_file(&svc_dir.join("host-actions"), &payload);
            }
        }
        Ok(())
    }

    pub fn approve_session(
        &self,
        app: &AppHandle,
        session_id: String,
        role: SessionRole,
        permissions: SessionPermissions,
        trust_device: bool,
        unattended_allowed: bool,
    ) -> Result<HostStatusSnapshot> {
        self.dispatch_action(
            serde_json::json!({
                "action": "approve_session",
                "sessionId": session_id,
                "role": role,
                "permissions": permissions,
                "trustDevice": trust_device,
                "unattendedAllowed": unattended_allowed,
            }),
            true,
        )?;
        Ok(self.status(app))
    }

    pub fn create_invite(
        &self,
        app: &AppHandle,
        label: String,
        role: SessionRole,
        permissions: SessionPermissions,
        ttl_secs: u64,
        single_use: bool,
    ) -> Result<HostStatusSnapshot> {
        self.dispatch_action(
            serde_json::json!({
                "action": "create_invite",
                "label": label,
                "role": role,
                "permissions": permissions,
                "ttlSecs": ttl_secs,
                "singleUse": single_use,
            }),
            true,
        )?;
        Ok(self.status(app))
    }

    pub fn revoke_invite(&self, app: &AppHandle, invite_id: String) -> Result<HostStatusSnapshot> {
        self.dispatch_action(
            serde_json::json!({
                "action": "revoke_invite",
                "inviteId": invite_id,
            }),
            true,
        )?;
        Ok(self.status(app))
    }

    pub fn trust_active_session(
        &self,
        app: &AppHandle,
        session_id: String,
    ) -> Result<HostStatusSnapshot> {
        self.dispatch_action(
            serde_json::json!({
                "action": "trust_active_session",
                "sessionId": session_id,
            }),
            true,
        )?;
        Ok(self.status(app))
    }

    pub fn rename_trusted_device(
        &self,
        app: &AppHandle,
        device_key_id: String,
        name: String,
    ) -> Result<HostStatusSnapshot> {
        self.dispatch_action(
            serde_json::json!({
                "action": "rename_trusted_device",
                "deviceKeyId": device_key_id,
                "name": name,
            }),
            true,
        )?;
        Ok(self.status(app))
    }

    pub fn update_trusted_device_policy(
        &self,
        app: &AppHandle,
        device_key_id: String,
        role: SessionRole,
        permissions: SessionPermissions,
        unattended_allowed: bool,
    ) -> Result<HostStatusSnapshot> {
        self.dispatch_action(
            serde_json::json!({
                "action": "update_trusted_device_policy",
                "deviceKeyId": device_key_id,
                "role": role,
                "permissions": permissions,
                "unattendedAllowed": unattended_allowed,
            }),
            true,
        )?;
        Ok(self.status(app))
    }

    pub fn remove_trusted_device(
        &self,
        app: &AppHandle,
        device_key_id: String,
    ) -> Result<HostStatusSnapshot> {
        self.dispatch_action(
            serde_json::json!({
                "action": "remove_trusted_device",
                "deviceKeyId": device_key_id,
            }),
            true,
        )?;
        Ok(self.status(app))
    }

    pub fn update_file_scope(
        &self,
        app: &AppHandle,
        receive_dir: String,
        shared_paths: Vec<String>,
    ) -> Result<HostStatusSnapshot> {
        let next = build_file_scope_dto(receive_dir.clone(), shared_paths.clone());
        let scope_path = data_dir().join("host-file-scope.json");
        if let Some(parent) = scope_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(raw) = serde_json::to_string_pretty(&next) {
            let _ = std::fs::write(&scope_path, &raw);
        }
        if let Ok(mut guard) = self.inner.lock() {
            guard.file_scope = next;
        }
        // Best-effort live sync to running host-agent or elevated service
        let _ = self.dispatch_action(
            serde_json::json!({
                "action": "update_file_scope",
                "receiveDir": receive_dir,
                "sharedPaths": shared_paths,
            }),
            true,
        );
        let snap = self.status(app);
        let _ = app.emit("host-status-changed", &snap);
        Ok(snap)
    }

    pub fn clear_session_history(&self, app: &AppHandle) -> Result<HostStatusSnapshot> {
        let hist_path = data_dir().join("host-session-history.json");
        let _ = std::fs::write(&hist_path, "[]");
        if let Ok(mut guard) = self.inner.lock() {
            guard.recent_history.clear();
        }
        let _ = self.dispatch_action(
            serde_json::json!({
                "action": "clear_session_history",
            }),
            true,
        );
        let snap = self.status(app);
        let _ = app.emit("host-status-changed", &snap);
        Ok(snap)
    }

    pub fn reject_session(
        &self,
        app: &AppHandle,
        session_id: String,
        reason: Option<String>,
    ) -> Result<HostStatusSnapshot> {
        self.dispatch_action(
            serde_json::json!({
                "action": "reject_session",
                "sessionId": session_id,
                "reason": reason.unwrap_or_else(|| "host_rejected".to_string()),
            }),
            true,
        )?;
        Ok(self.status(app))
    }

    pub fn update_session_permissions(
        &self,
        app: &AppHandle,
        session_id: String,
        role: SessionRole,
        permissions: SessionPermissions,
    ) -> Result<HostStatusSnapshot> {
        self.dispatch_action(
            serde_json::json!({
                "action": "update_session_permissions",
                "sessionId": session_id,
                "role": role,
                "permissions": permissions,
            }),
            true,
        )?;
        Ok(self.status(app))
    }

    pub fn deny_control_request(
        &self,
        app: &AppHandle,
        session_id: String,
    ) -> Result<HostStatusSnapshot> {
        self.dispatch_action(
            serde_json::json!({
                "action": "deny_control_request",
                "sessionId": session_id,
            }),
            true,
        )?;
        Ok(self.status(app))
    }

    pub fn kick_session(&self, app: &AppHandle, session_id: String) -> Result<HostStatusSnapshot> {
        self.dispatch_action(
            serde_json::json!({
                "action": "kick_session",
                "sessionId": session_id,
                "reason": "host_kicked",
            }),
            true,
        )?;
        Ok(self.status(app))
    }

    pub fn kick_all_sessions(
        &self,
        app: &AppHandle,
        reason: Option<String>,
    ) -> Result<HostStatusSnapshot> {
        self.dispatch_action(
            serde_json::json!({
                "action": "kick_all_sessions",
                "reason": reason.unwrap_or_else(|| "host_stopped_all".to_string()),
            }),
            true,
        )?;
        if let Ok(mut guard) = self.inner.lock() {
            guard.input_paused = false;
        }
        let snap = self.status(app);
        let _ = app.emit("host-status-changed", &snap);
        Ok(snap)
    }

    pub fn set_input_paused(
        &self,
        app: &AppHandle,
        paused: bool,
    ) -> Result<HostStatusSnapshot> {
        self.dispatch_action(
            serde_json::json!({
                "action": "set_input_paused",
                "paused": paused,
            }),
            true,
        )?;
        if let Ok(mut guard) = self.inner.lock() {
            guard.input_paused = paused;
        }
        let snap = self.status(app);
        let _ = app.emit("host-status-changed", &snap);
        Ok(snap)
    }

    /// Starts the runtime-state file watcher (for live approval cards & session list)
    /// and registers the Windows global emergency-stop hotkey (`Ctrl+Alt+Shift+X`).
    pub fn start_background_watchers(&self, app: AppHandle) {
        // 1. Poll host-runtime-state.json every 250ms to push approval/session updates immediately.
        {
            let mgr = self.clone();
            let app_watch = app.clone();
            std::thread::Builder::new()
                .name("litedesk-state-watch".to_string())
                .spawn(move || {
                    let mut seen_pending_ids: HashSet<String> = HashSet::new();
                    let mut last_signature = String::new();
                    loop {
                        std::thread::sleep(Duration::from_millis(250));
                        let (managed_running, elevated) = {
                            let guard = mgr.inner.lock().unwrap_or_else(|e| e.into_inner());
                            (
                                guard.child.is_some() || guard.detached_pid.is_some(),
                                is_elevated_service_running(),
                            )
                        };

                        let state_path = if managed_running {
                            Some(runtime_state_path())
                        } else if elevated {
                            elevated_service_data_dir().map(|d| d.join("host-runtime-state.json"))
                        } else {
                            None
                        };

                        let parsed: Option<HostRuntimeStateFile> = state_path
                            .and_then(|p| std::fs::read_to_string(p).ok())
                            .and_then(|raw| serde_json::from_str::<HostRuntimeStateFile>(&raw).ok());

                        let (pending, active, invites, trusted, paused, resume_win, file_scope, history) = match parsed {
                            Some(st) if managed_running || elevated => (
                                st.pending_requests,
                                st.active_sessions,
                                st.active_invites,
                                st.trusted_devices,
                                st.input_paused,
                                st.resume_window_secs.clamp(60, 300),
                                st.file_scope,
                                st.recent_history,
                            ),
                            _ => (
                                Vec::new(),
                                Vec::new(),
                                Vec::new(),
                                Vec::new(),
                                false,
                                240,
                                load_local_file_scope(),
                                load_local_session_history(),
                            ),
                        };

                        let sig = serde_json::to_string(&(
                            &pending,
                            &active,
                            &invites,
                            &trusted,
                            paused,
                            resume_win,
                            &file_scope,
                            &history,
                        ))
                        .unwrap_or_default();
                        if sig != last_signature {
                            last_signature = sig;

                            // Detect brand-new incoming approval requests (deduplicated strictly by session_id per NOTIFY-01 #4).
                            let mut newly_arrived: Vec<PendingRequestDto> = Vec::new();
                            let current_ids: HashSet<String> =
                                pending.iter().map(|p| p.session_id.clone()).collect();
                            for req in &pending {
                                if !seen_pending_ids.contains(&req.session_id) {
                                    newly_arrived.push(req.clone());
                                }
                            }
                            seen_pending_ids = current_ids;

                            {
                                let mut guard = mgr.inner.lock().unwrap_or_else(|e| e.into_inner());
                                guard.pending_requests = pending.clone();
                                guard.active_sessions = active.clone();
                                guard.active_invites = invites;
                                guard.trusted_devices = trusted;
                                guard.input_paused = paused;
                                if managed_running || elevated {
                                    guard.resume_window_secs = resume_win;
                                }
                                guard.file_scope = file_scope;
                                guard.recent_history = history;
                                if managed_running {
                                    guard.active_clients = active.len();
                                    guard.connected_client_names =
                                        active.iter().map(|s| s.client_name.clone()).collect();
                                    guard.in_session = !active.is_empty();
                                }
                            }

                            // NOTIFY-01 #6: Update system tray tooltip live so pending requests remain visible even if OS Toast is muted.
                            #[cfg(not(target_os = "android"))]
                            if let Some(tray) = app_watch.tray_by_id("litedesk-tray") {
                                let tip = if !pending.is_empty() {
                                    let latest = pending.last().unwrap();
                                    format!(
                                        "LiteDesk · 🔔 {} 条待确认请求（最新：{}）— 点击打开并确认",
                                        pending.len(),
                                        latest.client_name
                                    )
                                } else if !active.is_empty() {
                                    format!("LiteDesk · 🟢 {} 台远程设备已连接", active.len())
                                } else if managed_running || elevated {
                                    "LiteDesk 远程控制 · 在线就绪（后台运行中）".to_string()
                                } else {
                                    "LiteDesk 远程控制".to_string()
                                };
                                let _ = tray.set_tooltip(Some(tip.as_str()));
                            }

                            if !newly_arrived.is_empty() {
                                // Trigger native OS Toast notification once per new request (NOTIFY-01 #1, #2, #3, #4).
                                for req in &newly_arrived {
                                    crate::os_notify::show_approval_toast_async(
                                        req.session_id.clone(),
                                        req.client_name.clone(),
                                        req.auth_method.clone(),
                                        req.invite_label.clone(),
                                    );
                                }
                                #[cfg(not(target_os = "android"))]
                                if let Some(win) = app_watch.get_webview_window("main") {
                                    let _ = win.request_user_attention(Some(
                                        tauri::UserAttentionType::Critical,
                                    ));
                                }
                                let _ = app_watch.emit("host-approval-requested", &pending);
                            }

                            let snap = mgr.status(&app_watch);
                            let _ = app_watch.emit("host-status-changed", &snap);
                        }
                    }
                })
                .ok();
        }

        // 2. Register Windows global emergency-stop hotkey: Ctrl + Alt + Shift + X (AUTH-03).
        #[cfg(target_os = "windows")]
        {
            let mgr_hk = self.clone();
            let app_hk = app.clone();
            win_hotkey::spawn_emergency_stop_hotkey(move || {
                let _ = mgr_hk.kick_all_sessions(&app_hk, Some("host_emergency_hotkey".to_string()));
                let _ = app_hk.emit("host-emergency-stopped", ());
            });
        }
    }

    fn refresh_detached_locked(&self, guard: &mut HostRuntimeInner) {
        if guard.child.is_some() {
            return;
        }
        if let Some(pid) = guard.detached_pid {
            if !is_pid_alive(pid) {
                guard.detached_pid = None;
                guard.online = false;
                guard.in_session = false;
                guard.status_message = "后台被控端已退出".to_string();
                let _ = std::fs::remove_file(detached_pid_path());
            }
            return;
        }

        let pid_file = detached_pid_path();
        if pid_file.is_file() {
            if let Ok(raw) = std::fs::read_to_string(&pid_file) {
                if let Ok(rec) = serde_json::from_str::<DetachedHostRecord>(&raw) {
                    if is_pid_alive(rec.pid) {
                        guard.detached_pid = Some(rec.pid);
                        guard.device_id = rec.device_id;
                        guard.server_url = rec.server_url;
                        guard.online = true;
                        guard.status_message = "后台被控端正在运行中（上次关闭窗口时保留）".to_string();
                        return;
                    }
                }
            }
            let _ = std::fs::remove_file(&pid_file);
        }
    }

    pub fn status(&self, app: &AppHandle) -> HostStatusSnapshot {
        let bin = resolve_host_binary(app);
        let elevated_running = is_elevated_service_running();

        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(child) = guard.child.as_mut() {
            if let Ok(Some(exit_status)) = child.try_wait() {
                guard.child = None;
                guard.online = false;
                guard.in_session = false;
                guard.status_message = format!("被控端进程已退出 ({})", exit_status);
            }
        }
        self.refresh_detached_locked(&mut guard);

        let pid = guard
            .child
            .as_ref()
            .map(Child::id)
            .or(guard.detached_pid);
        let running = pid.is_some();

        HostStatusSnapshot {
            host_binary_found: bin.is_some(),
            host_binary_path: bin
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default(),
            running,
            online: running && guard.online,
            in_session: running && guard.in_session,
            active_clients: if running { guard.active_clients } else { 0 },
            connected_client_names: if running {
                guard.connected_client_names.clone()
            } else {
                Vec::new()
            },
            pid,
            device_id: guard.device_id.clone(),
            server_url: guard.server_url.clone(),
            status_message: guard.status_message.clone(),
            elevated_service_running: elevated_running,
            disable_remote_mouse: guard.disable_remote_mouse,
            disable_remote_keyboard: guard.disable_remote_keyboard,
            allow_multi_client: guard.allow_multi_client,
            max_clients: guard.max_clients,
            require_approval: guard.require_approval,
            multi_controller_collab: guard.multi_controller_collab,
            resume_window_secs: guard.resume_window_secs,
            input_paused: (running || elevated_running) && guard.input_paused,
            pending_requests: if running || elevated_running {
                guard.pending_requests.clone()
            } else {
                Vec::new()
            },
            active_sessions: if running || elevated_running {
                guard.active_sessions.clone()
            } else {
                Vec::new()
            },
            active_invites: if running || elevated_running {
                guard.active_invites.clone()
            } else {
                Vec::new()
            },
            trusted_devices: if running || elevated_running {
                guard.trusted_devices.clone()
            } else {
                Vec::new()
            },
            file_scope: guard.file_scope.clone(),
            recent_history: guard.recent_history.clone(),
            recent_logs: guard.logs.iter().cloned().collect(),
        }
    }

    pub fn start_host(&self, app: &AppHandle, raw_cfg: HostUiConfig) -> Result<HostStatusSnapshot> {
        let cfg = self.save_config(raw_cfg)?;
        let bin = resolve_host_binary(app)
            .ok_or_else(|| anyhow!("未找到内置的 litedesk-host.exe 被控端组件，请重新安装最新版 LiteDesk"))?;

        // Stop any existing managed or detached instance first so new custom password applies immediately
        self.stop_host_internal();

        let dir = data_dir();
        std::fs::create_dir_all(&dir)?;
        let toml_path = host_toml_path();
        let _ = std::fs::remove_file(&toml_path);

        let policy_path = input_policy_path();
        let state_path = runtime_state_path();
        let actions_path = actions_dir_path();
        let _ = std::fs::create_dir_all(&actions_path);
        let _ = write_input_policy_files(
            cfg.disable_remote_mouse,
            cfg.disable_remote_keyboard,
            cfg.allow_multi_client,
            cfg.max_clients,
            cfg.require_approval,
            cfg.multi_controller_collab,
            cfg.resume_window_secs,
        );

        let mut cmd = Command::new(&bin);
        cmd.arg("--config")
            .arg(&toml_path)
            .arg("--input-policy")
            .arg(&policy_path)
            .arg("--state-file")
            .arg(&state_path)
            .arg("--actions-dir")
            .arg(&actions_path)
            .arg("--max-clients")
            .arg(cfg.max_clients.clamp(1, 8).to_string())
            .arg("--server")
            .arg(&cfg.server_url)
            .arg("--device-id")
            .arg(&cfg.device_id)
            .arg("--password")
            .arg(&cfg.password)
            .current_dir(&dir)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        if cfg.disable_remote_mouse {
            cmd.arg("--disable-mouse");
        }
        if cfg.disable_remote_keyboard {
            cmd.arg("--disable-keyboard");
        }
        if !cfg.allow_multi_client {
            cmd.arg("--single-client-only");
        }
        if cfg.require_approval {
            cmd.arg("--require-approval");
        }
        if cfg.multi_controller_collab {
            cmd.arg("--multi-controller-collab");
        }

        if !cfg.server_token.is_empty() {
            cmd.arg("--server-token").arg(&cfg.server_token);
        }
        if !cfg.cert_fingerprint.is_empty() {
            cmd.arg("--cert-fingerprint").arg(&cfg.cert_fingerprint);
        }
        if cfg.insecure_tls {
            cmd.arg("--insecure-tls");
        }
        #[cfg(target_os = "windows")]
        {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .with_context(|| format!("启动被控端失败: {}", bin.display()))?;
        let pid = child.id();
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();

        let gen = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.generation += 1;
            guard.child = Some(child);
            guard.detached_pid = None;
            guard.online = false;
            guard.in_session = false;
            guard.device_id = cfg.device_id.clone();
            guard.server_url = cfg.server_url.clone();
            guard.keep_running_on_exit = cfg.keep_running_on_exit;
            guard.status_message = "正在连接云端信令服务器并注册本机...".to_string();
            guard.logs.clear();
            guard.generation
        };

        // Record PID so detached background mode can still be recognized and stopped later
        let rec = DetachedHostRecord {
            pid,
            device_id: cfg.device_id.clone(),
            server_url: cfg.server_url.clone(),
        };
        if let Ok(rec_json) = serde_json::to_string(&rec) {
            let _ = std::fs::write(detached_pid_path(), rec_json);
        }

        if let Some(out) = stdout {
            self.spawn_log_reader(app.clone(), out, gen);
        }
        if let Some(err) = stderr {
            self.spawn_log_reader(app.clone(), err, gen);
        }

        let snap = self.status(app);
        let _ = app.emit("host-status-changed", &snap);
        Ok(snap)
    }

    fn spawn_log_reader<R: std::io::Read + Send + 'static>(
        &self,
        app: AppHandle,
        reader: R,
        gen: u64,
    ) {
        let inner = Arc::clone(&self.inner);
        let mgr = self.clone();
        std::thread::spawn(move || {
            let buf = BufReader::new(reader);
            for line_res in buf.lines() {
                let Ok(line) = line_res else { break };
                let clean = strip_ansi_codes(&line);
                let mut should_emit = false;
                {
                    let mut guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                    if guard.generation != gen {
                        break;
                    }
                    push_log(&mut guard.logs, clean.clone());

                    if clean.contains("Online & ready for remote connections") {
                        guard.online = true;
                        guard.in_session = false;
                        guard.active_clients = 0;
                        guard.connected_client_names.clear();
                        guard.status_message = "在线就绪 · 等待其他设备连接".to_string();
                        should_emit = true;
                    } else if let Some((count, names)) = parse_active_sessions_log(&clean) {
                        guard.online = true;
                        guard.active_clients = count;
                        guard.connected_client_names = names;
                        guard.in_session = count > 0;
                        guard.status_message = if count == 0 {
                            "在线就绪 · 等待其他设备连接".to_string()
                        } else if count == 1 {
                            "正在被 1 台设备远程控制中".to_string()
                        } else {
                            format!("正在被 {} 台设备同时控制中", count)
                        };
                        should_emit = true;
                    } else if clean.contains("Pending host approval before establishing") {
                        guard.online = true;
                        guard.status_message = "收到远程连接请求，等待本机确认授权...".to_string();
                        should_emit = true;
                    } else if clean.contains("Signaling error") || clean.contains("Signaling connection closed") {
                        guard.online = false;
                        guard.in_session = false;
                        guard.active_clients = 0;
                        guard.connected_client_names.clear();
                        guard.status_message = "信令连接中断，正在自动重连...".to_string();
                        should_emit = true;
                    } else if clean.contains("ERROR") {
                        should_emit = true;
                    }
                }
                if should_emit {
                    let snap = mgr.status(&app);
                    let _ = app.emit("host-status-changed", &snap);
                }
            }
            // Stream closed (process exited)
            let emit_exit = {
                let guard = inner.lock().unwrap_or_else(|e| e.into_inner());
                guard.generation == gen
            };
            if emit_exit {
                let snap = mgr.status(&app);
                let _ = app.emit("host-status-changed", &snap);
            }
        });
    }

    fn stop_host_internal(&self) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.generation += 1;
        if let Some(mut child) = guard.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Some(pid) = guard.detached_pid.take() {
            kill_pid(pid);
        }
        let pid_file = detached_pid_path();
        if pid_file.is_file() {
            if let Ok(raw) = std::fs::read_to_string(&pid_file) {
                if let Ok(rec) = serde_json::from_str::<DetachedHostRecord>(&raw) {
                    if is_pid_alive(rec.pid) {
                        kill_pid(rec.pid);
                    }
                }
            }
            let _ = std::fs::remove_file(&pid_file);
        }
        guard.online = false;
        guard.in_session = false;
        guard.active_clients = 0;
        guard.connected_client_names.clear();
        guard.pending_requests.clear();
        guard.active_sessions.clear();
        guard.active_invites.clear();
        guard.input_paused = false;
        let _ = std::fs::remove_file(runtime_state_path());
        guard.status_message = "已停止（当前不允许其他设备通过本客户端控制本机）".to_string();
    }

    pub fn stop_host(&self, app: &AppHandle) -> HostStatusSnapshot {
        self.stop_host_internal();
        let snap = self.status(app);
        let _ = app.emit("host-status-changed", &snap);
        snap
    }

    pub fn should_minimize_to_tray(&self) -> bool {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.child.is_some()
            || guard.detached_pid.is_some()
            || guard.keep_running_on_exit
            || is_elevated_service_running()
    }

    pub fn latest_pending_session_id(&self) -> Option<String> {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.pending_requests.last().map(|p| p.session_id.clone())
    }

    pub fn on_app_exit(&self) {
        let keep = {
            let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.keep_running_on_exit
        };
        if !keep {
            self.stop_host_internal();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_id_validation_works() {
        assert_eq!(sanitize_device_id(" pc-office_01 ").unwrap(), "pc-office_01");
        assert!(sanitize_device_id("ab").is_err());
        assert!(sanitize_device_id("bad id!").is_err());
    }

    #[test]
    fn password_generation_and_validation() {
        let pwd = generate_readable_password(10);
        assert_eq!(pwd.len(), 10);
        assert!(pwd.chars().all(|c| c.is_ascii_alphanumeric()));

        let bad_cfg = HostUiConfig {
            server_url: "wss://relay.example.com:9443".into(),
            server_token: String::new(),
            cert_fingerprint: String::new(),
            insecure_tls: false,
            device_id: "pc-test01".into(),
            password: "123".into(),
            auto_start: false,
            keep_running_on_exit: false,
            disable_remote_mouse: false,
            disable_remote_keyboard: false,
            allow_multi_client: true,
            max_clients: 4,
            require_approval: true,
            multi_controller_collab: false,
            resume_window_secs: 240,
        };
        assert!(validate_config(&bad_cfg).is_err());
    }

    #[test]
    fn ansi_stripping_works() {
        let sample = "\x1b[2m2026-12-17\x1b[0m \x1b[32mINFO\x1b[0m Online & ready";
        assert_eq!(strip_ansi_codes(sample), "2026-12-17 INFO Online & ready");
    }

    #[test]
    fn active_sessions_log_parser_works() {
        let line = "2026-12-20T04:00:00Z INFO litedesk_host: Active remote sessions updated active_clients=2 clients=Antigravity Android, LiteDesk PC";
        let (cnt, names) = parse_active_sessions_log(line).unwrap();
        assert_eq!(cnt, 2);
        assert_eq!(names, vec!["Antigravity Android", "LiteDesk PC"]);

        let zero = "2026-12-20T04:00:01Z INFO litedesk_host: Active remote sessions updated active_clients=0 clients=";
        let (cnt0, names0) = parse_active_sessions_log(zero).unwrap();
        assert_eq!(cnt0, 0);
        assert!(names0.is_empty());
    }
}

fn parse_active_sessions_log(line: &str) -> Option<(usize, Vec<String>)> {
    if !line.contains("Active remote sessions updated") {
        return None;
    }
    let idx = line.find("active_clients=")?;
    let rest = &line[idx + "active_clients=".len()..];
    let num_str: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    let count = num_str.parse::<usize>().ok()?;
    let names = if let Some(cidx) = rest.find("clients=") {
        let raw_clients = rest[cidx + "clients=".len()..].trim().trim_matches('"');
        if raw_clients.is_empty() {
            Vec::new()
        } else {
            raw_clients
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        }
    } else {
        Vec::new()
    };
    Some((count, names))
}

fn load_local_file_scope() -> FileScopeConfigDto {
    let p = data_dir().join("host-file-scope.json");
    std::fs::read_to_string(&p)
        .ok()
        .and_then(|raw| serde_json::from_str::<FileScopeConfigDto>(&raw).ok())
        .unwrap_or_default()
}

fn load_local_session_history() -> Vec<SessionHistoryEntryDto> {
    let p = data_dir().join("host-session-history.json");
    let mut list = std::fs::read_to_string(&p)
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<SessionHistoryEntryDto>>(&raw).ok())
        .unwrap_or_default();
    if list.len() > 50 {
        list.truncate(50);
    }
    list
}

fn build_file_scope_dto(receive_dir: String, shared_paths: Vec<String>) -> FileScopeConfigDto {
    use sha2::{Digest, Sha256};
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    for raw in shared_paths {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let p = PathBuf::from(trimmed);
        let Ok(meta) = std::fs::metadata(&p) else {
            continue;
        };
        let canon = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
        let key = canon.to_string_lossy().to_ascii_lowercase();
        if !seen.insert(key) {
            continue;
        }
        let label = p
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(trimmed)
            .to_string();
        let mut hasher = Sha256::new();
        hasher.update(canon.to_string_lossy().as_bytes());
        let hash = hex::encode(hasher.finalize());
        entries.push(HostSharedScopeEntryDto {
            entry_id: format!("sh_{}", &hash[..12]),
            path: p.to_string_lossy().to_string(),
            is_dir: meta.is_dir(),
            label,
        });
    }
    FileScopeConfigDto {
        receive_dir: receive_dir.trim().to_string(),
        shared_entries: entries,
    }
}

#[cfg(target_os = "windows")]
mod win_hotkey {
    use std::ffi::c_void;

    const WM_HOTKEY: u32 = 0x0312;
    const MOD_ALT: u32 = 0x0001;
    const MOD_CONTROL: u32 = 0x0002;
    const MOD_SHIFT: u32 = 0x0004;
    const MOD_NOREPEAT: u32 = 0x4000;
    const VK_X: u32 = 0x58;
    const HOTKEY_ID: i32 = 0x4C44;

    #[repr(C)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    struct Msg {
        hwnd: *mut c_void,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: Point,
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterHotKey(hwnd: *mut c_void, id: i32, fs_modifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(hwnd: *mut c_void, id: i32) -> i32;
        fn GetMessageW(
            lp_msg: *mut Msg,
            hwnd: *mut c_void,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
        ) -> i32;
    }

    /// Registers global Windows hotkey `Ctrl+Alt+Shift+X` to immediately disconnect all remote sessions (AUTH-03).
    pub fn spawn_emergency_stop_hotkey<F: Fn() + Send + 'static>(on_trigger: F) {
        std::thread::Builder::new()
            .name("litedesk-emergency-hotkey".to_string())
            .spawn(move || unsafe {
                let ok = RegisterHotKey(
                    std::ptr::null_mut(),
                    HOTKEY_ID,
                    MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT,
                    VK_X,
                );
                if ok == 0 {
                    return;
                }
                let mut msg: Msg = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    if msg.message == WM_HOTKEY && msg.wparam == HOTKEY_ID as usize {
                        on_trigger();
                    }
                }
                let _ = UnregisterHotKey(std::ptr::null_mut(), HOTKEY_ID);
            })
            .ok();
    }
}
