mod audio;
mod capture;
mod clipboard;
mod config;
mod credentials;
mod desktop;
mod encoder;
mod file_transfer;
mod gamepad;
mod history;
mod host_ipc;
mod input;
mod session;
mod tls_client;

use anyhow::Result;
use clap::Parser;
use futures_util::{SinkExt, StreamExt};
use litedesk_protocol::{
    ControlMessage, IceServerConfig, SessionPermissions, SessionRole, SignalMessage,
    PROTOCOL_VERSION,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tracing::{error, info, warn};

use crate::config::{CliArgs, HostConfig};
use crate::credentials::{ActiveResumeRecord, CredentialStore, StoredTrustedDevice};
use crate::file_transfer::FileScopeStore;
use crate::history::{SessionHistoryEntry, SessionHistoryStore};
use crate::host_ipc::{
    drain_host_actions, now_unix_ms, write_runtime_state, ActiveSessionDto, HostAction,
    HostRuntimeState, PendingRequestDto,
};
use crate::input::InputInjector;
use crate::session::{probe_host_capabilities, ActiveRemoteSession, SharedMediaHub};

/// NOTIFY-01 #5: Default approval timeout is at least 2 minutes so users have time
/// to respond from background/tray notifications.
const APPROVAL_TIMEOUT_SECS: u64 = 120;

struct PendingSession {
    session_id: String,
    client_name: String,
    client_platform: String,
    auth_method: String,
    invite_label: Option<String>,
    requested_role: SessionRole,
    requested_permissions: SessionPermissions,
    trusted_device_id: Option<String>,
    client_device_id: Option<String>,
    ice_servers: Vec<IceServerConfig>,
    requested_at_ms: u64,
    expires_at_ms: u64,
    #[allow(dead_code)]
    requested_instant: Instant,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "litedesk_host=info".into()),
        )
        .init();

    let _ = rustls::crypto::ring::default_provider().install_default();

    let cli = CliArgs::parse();
    if cli.self_test {
        return run_hardware_self_test();
    }
    let (cfg, generated_pwd) = HostConfig::load_or_init(&cli.config, &cli)?;

    info!("============================================================");
    info!("LiteDesk Host Agent starting");
    info!("  Device ID   : {}", cfg.device_id);
    info!("  Device Name : {}", cfg.device_name);
    info!("  Server URL  : {}", cfg.server_url);
    if let Some(pwd) = generated_pwd {
        info!(
            "  Initial Pwd : {}  (saved as Argon2id hash in {})",
            pwd,
            cli.config.display()
        );
    }
    info!("============================================================");

    let base_dir = cli
        .config
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));

    let input = InputInjector::spawn(
        cli.disable_mouse,
        cli.disable_keyboard,
        !cli.single_client_only,
        cli.max_clients,
        cli.require_approval,
        cli.multi_controller_collab,
    );

    let policy_path = cli
        .input_policy
        .clone()
        .unwrap_or_else(|| base_dir.join("input-policy.json"));
    if let Ok(raw) = std::fs::read_to_string(&policy_path) {
        if let Ok(parsed) = serde_json::from_str::<crate::input::InputPolicyFile>(&raw) {
            input.set_policy_file(parsed);
        }
    }
    input.spawn_policy_watcher(policy_path);

    let state_file = cli
        .state_file
        .clone()
        .unwrap_or_else(|| base_dir.join("host-runtime-state.json"));
    let actions_dir = cli
        .actions_dir
        .clone()
        .unwrap_or_else(|| base_dir.join("host-actions"));
    let _ = std::fs::create_dir_all(&actions_dir);

    let _ = drain_host_actions(&actions_dir);
    let mut cred_store = CredentialStore::load(&base_dir);
    let file_scope_store = FileScopeStore::load(&base_dir);
    let mut history_store = SessionHistoryStore::load(&base_dir);
    write_runtime_state(
        &state_file,
        &HostRuntimeState {
            updated_at_ms: now_unix_ms(),
            host_pid: std::process::id(),
            device_id: cfg.device_id.clone(),
            require_approval: input.require_approval(),
            multi_controller_collab: input.multi_controller_collab(),
            input_paused: false,
            resume_window_secs: input.resume_window_secs(),
            pending_requests: Vec::new(),
            active_sessions: Vec::new(),
            active_invites: cred_store.active_invite_dtos(),
            trusted_devices: cred_store.trusted_device_dtos(),
            file_scope: file_scope_store.snapshot(),
            recent_history: history_store.recent(50),
        },
    );

    let mut backoff_secs = 1u64;

    loop {
        match run_signaling_loop(
            &cfg,
            &input,
            &state_file,
            &actions_dir,
            &mut cred_store,
            &file_scope_store,
            &mut history_store,
        )
        .await
        {
            Ok(()) => {
                warn!("Signaling connection closed; reconnecting...");
                backoff_secs = 1;
            }
            Err(e) => {
                warn!(error = %e, retry_in_secs = backoff_secs, "Signaling error; will retry");
            }
        }
        tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
        backoff_secs = (backoff_secs * 2).min(15);
    }
}

fn resolve_controller_name(sessions: &HashMap<String, ActiveRemoteSession>) -> Option<String> {
    let mut names: Vec<&str> = sessions
        .values()
        .filter(|s| s.role() == SessionRole::Controller)
        .map(|s| s.client_name.as_str())
        .collect();
    names.sort_unstable();
    if names.is_empty() {
        None
    } else {
        Some(names.join(" + "))
    }
}

fn sanitize_permissions(
    role: SessionRole,
    mut perms: SessionPermissions,
    multi_collab: bool,
) -> SessionPermissions {
    perms.view = true;
    if role == SessionRole::Viewer && !multi_collab {
        perms.mouse = false;
        perms.keyboard = false;
        perms.admin = false;
    }
    perms
}

/// Returns true if updating `(old_role, old)` -> `(new_role, new)` revokes any previously held role or permission.
/// Per RL-04 #6, revoking permissions MUST immediately invalidate the session's recovery token.
pub(crate) fn permissions_revoked(
    old_role: SessionRole,
    old: SessionPermissions,
    new_role: SessionRole,
    new: SessionPermissions,
) -> bool {
    (old_role == SessionRole::Controller && new_role == SessionRole::Viewer)
        || (old.mouse && !new.mouse)
        || (old.keyboard && !new.keyboard)
        || (old.clipboard && !new.clipboard)
        || (old.audio && !new.audio)
        || (old.file_transfer && !new.file_transfer)
        || (old.admin && !new.admin)
}

/// AUTH-06 #2 & #3: Enforce bound role & permissions for a trusted device connecting in unattended mode (`require_approval = false`).
/// - Viewer-trusted devices NEVER escalate to Controller, mouse, keyboard, or admin.
/// - Non-unattended Controller devices stay strictly within their bound permissions and NEVER gain admin.
/// - Only devices explicitly marked `unattended_allowed` may use full bound privileges (including admin if granted).
pub(crate) fn resolve_unattended_trusted_access(
    td: &StoredTrustedDevice,
    has_controller: bool,
    multi_collab: bool,
) -> (SessionRole, SessionPermissions) {
    if td.allowed_role == SessionRole::Viewer {
        let mut p = td.allowed_permissions;
        p.view = true;
        p.mouse = false;
        p.keyboard = false;
        p.admin = false;
        return (SessionRole::Viewer, p);
    }

    let eff_role = if !has_controller || multi_collab {
        SessionRole::Controller
    } else {
        SessionRole::Viewer
    };
    let mut eff_perms = td.allowed_permissions;
    if !td.unattended_allowed {
        eff_perms.admin = false;
    }
    (eff_role, sanitize_permissions(eff_role, eff_perms, multi_collab))
}

/// RL-04 #4 & 5.2: Resolve effective role & permissions when resuming a session.
/// Resumed permissions can ONLY remain equal or become stricter — NEVER escalate, and NEVER steal control from another controller.
pub(crate) fn resolve_resumed_access(
    rec: &ActiveResumeRecord,
    trusted_dev: Option<&StoredTrustedDevice>,
    has_other_controller: bool,
    multi_collab: bool,
) -> Option<(SessionRole, SessionPermissions)> {
    let mut role = rec.role;
    let mut perms = rec.permissions;

    if rec.trusted_device_id.is_some() {
        let td = trusted_dev?;
        if td.allowed_role == SessionRole::Viewer {
            role = SessionRole::Viewer;
        }
        perms = perms.intersect(td.allowed_permissions);
    }

    if role == SessionRole::Controller && has_other_controller && !multi_collab {
        role = SessionRole::Viewer;
    }

    let clean = sanitize_permissions(role, perms, multi_collab);
    Some((role, clean))
}

fn demote_other_controllers(
    active_sessions: &HashMap<String, ActiveRemoteSession>,
    keep_sid: &str,
) {
    for (sid, sess) in active_sessions.iter() {
        if sid != keep_sid && sess.role() == SessionRole::Controller {
            let mut next_perms = sess.permissions();
            next_perms.mouse = false;
            next_perms.keyboard = false;
            next_perms.admin = false;
            sess.set_role_and_permissions(SessionRole::Viewer, next_perms);
        }
    }
}

async fn broadcast_all_permissions(
    active_sessions: &HashMap<String, ActiveRemoteSession>,
    input_paused: bool,
) {
    let ctrl_name = resolve_controller_name(active_sessions);
    for sess in active_sessions.values() {
        sess.push_permissions_sync(ctrl_name.clone(), input_paused)
            .await;
    }
}

fn record_active_session_end(
    history_store: &mut SessionHistoryStore,
    sess: &ActiveRemoteSession,
    outcome: &str,
    failure_reason: Option<String>,
) {
    let ended_at_ms = now_unix_ms();
    let duration_secs = ended_at_ms.saturating_sub(sess.connected_at_ms) / 1000;
    history_store.record(SessionHistoryEntry {
        id: format!("h_{}", &uuid::Uuid::new_v4().simple().to_string()[..10]),
        peer_name: sess.client_name.clone(),
        peer_platform: sess.client_platform.clone(),
        auth_method: sess.auth_method.clone(),
        role: sess.role(),
        permissions: sess.permissions(),
        started_at_ms: sess.connected_at_ms,
        ended_at_ms,
        duration_secs,
        outcome: outcome.to_string(),
        failure_reason,
    });
}

fn record_pending_end(
    history_store: &mut SessionHistoryStore,
    p: &PendingSession,
    outcome: &str,
    failure_reason: Option<String>,
) {
    let ended_at_ms = now_unix_ms();
    let duration_secs = ended_at_ms.saturating_sub(p.requested_at_ms) / 1000;
    history_store.record(SessionHistoryEntry {
        id: format!("h_{}", &uuid::Uuid::new_v4().simple().to_string()[..10]),
        peer_name: p.client_name.clone(),
        peer_platform: p.client_platform.clone(),
        auth_method: p.auth_method.clone(),
        role: p.requested_role,
        permissions: p.requested_permissions,
        started_at_ms: p.requested_at_ms,
        ended_at_ms,
        duration_secs,
        outcome: outcome.to_string(),
        failure_reason,
    });
}

fn flush_runtime_state(
    state_file: &Path,
    device_id: &str,
    input: &InputInjector,
    pending_requests: &HashMap<String, PendingSession>,
    active_sessions: &HashMap<String, ActiveRemoteSession>,
    control_requests: &HashSet<String>,
    cred_store: &CredentialStore,
    file_scope_store: &FileScopeStore,
    history_store: &SessionHistoryStore,
) {
    let mut pending: Vec<PendingRequestDto> = pending_requests
        .values()
        .map(|p| PendingRequestDto {
            session_id: p.session_id.clone(),
            client_name: p.client_name.clone(),
            client_platform: p.client_platform.clone(),
            requested_at_ms: p.requested_at_ms,
            expires_at_ms: p.expires_at_ms,
            auth_method: p.auth_method.clone(),
            invite_label: p.invite_label.clone(),
            requested_role: p.requested_role,
            requested_permissions: p.requested_permissions,
            trusted_device_id: p.trusted_device_id.clone(),
        })
        .collect();
    pending.sort_by_key(|p| p.requested_at_ms);

    let mut active: Vec<ActiveSessionDto> = active_sessions
        .values()
        .map(|s| ActiveSessionDto {
            session_id: s.session_id.clone(),
            client_name: s.client_name.clone(),
            client_platform: s.client_platform.clone(),
            role: s.role(),
            permissions: s.permissions(),
            connected_at_ms: s.connected_at_ms,
            control_requested: control_requests.contains(&s.session_id),
            auth_method: s.auth_method.clone(),
            trusted_device_id: s.trusted_device_id(),
        })
        .collect();
    active.sort_by_key(|a| a.connected_at_ms);

    write_runtime_state(
        state_file,
        &HostRuntimeState {
            updated_at_ms: now_unix_ms(),
            host_pid: std::process::id(),
            device_id: device_id.to_string(),
            require_approval: input.require_approval(),
            multi_controller_collab: input.multi_controller_collab(),
            input_paused: input.is_input_paused(),
            resume_window_secs: input.resume_window_secs(),
            pending_requests: pending,
            active_sessions: active,
            active_invites: cred_store.active_invite_dtos(),
            trusted_devices: cred_store.trusted_device_dtos(),
            file_scope: file_scope_store.snapshot(),
            recent_history: history_store.recent(50),
        },
    );
}

async fn run_signaling_loop(
    cfg: &HostConfig,
    input: &InputInjector,
    state_file: &Path,
    actions_dir: &Path,
    cred_store: &mut CredentialStore,
    file_scope_store: &FileScopeStore,
    history_store: &mut SessionHistoryStore,
) -> Result<()> {
    let ws = tls_client::connect_signaling_ws(
        &cfg.server_url,
        cfg.cert_fingerprint.as_deref(),
        cfg.insecure_tls,
    )
    .await?;

    let (mut ws_sink, mut ws_rx) = ws.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<SignalMessage>();

    let writer = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            if let Ok(json) = serde_json::to_string(&msg) {
                if ws_sink.send(Message::Text(json.into())).await.is_err() {
                    break;
                }
            }
        }
    });

    tx.send(SignalMessage::HostRegister {
        protocol_version: PROTOCOL_VERSION,
        device_id: cfg.device_id.clone(),
        device_name: cfg.device_name.clone(),
        password_hash: cfg.password_hash.clone(),
        server_token: cfg.server_token.clone(),
        capabilities: probe_host_capabilities(),
    })?;

    let mut pending_requests: HashMap<String, PendingSession> = HashMap::new();
    let mut active_sessions: HashMap<String, ActiveRemoteSession> = HashMap::new();
    let mut control_requests: HashSet<String> = HashSet::new();
    let media_hub = SharedMediaHub::new(cfg.default_mode, cfg.relay_max_bitrate_kbps);
    let (session_ended_tx, mut session_ended_rx) = mpsc::unbounded_channel::<String>();
    let (control_req_tx, mut control_req_rx) = mpsc::unbounded_channel::<String>();
    let mut ping_interval = tokio::time::interval(Duration::from_secs(20));
    let mut control_tick = tokio::time::interval(Duration::from_millis(100));
    let mut last_policy_tuple = (
        input.require_approval(),
        input.multi_controller_collab(),
        input.resume_window_secs(),
    );
    let mut last_prune = Instant::now();
    let mut last_resume_refresh = Instant::now();

    flush_runtime_state(
        state_file,
        &cfg.device_id,
        input,
        &pending_requests,
        &active_sessions,
        &control_requests,
        cred_store,
        file_scope_store,
        history_store,
    );

    let log_active_sessions = |sessions: &HashMap<String, ActiveRemoteSession>| {
        let mut names: Vec<String> = sessions
            .values()
            .map(|s| {
                let tag = match s.role() {
                    SessionRole::Controller => "控制",
                    SessionRole::Viewer => "查看",
                };
                format!("{}({})", s.client_name, tag)
            })
            .collect();
        names.sort_unstable();
        info!(
            active_clients = sessions.len(),
            clients = %names.join(", "),
            "Active remote sessions updated"
        );
    };

    loop {
        tokio::select! {
            _ = ping_interval.tick() => {
                let ts_ms = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                let _ = tx.send(SignalMessage::Ping { ts_ms });
            }
            _ = control_tick.tick() => {
                let mut state_dirty = false;
                let mut creds_dirty = false;

                // 0. Periodically prune expired temporary invites & resume tokens (every 5s).
                if last_prune.elapsed() >= Duration::from_secs(5) {
                    last_prune = Instant::now();
                    if cred_store.prune_expired() {
                        state_dirty = true;
                        creds_dirty = true;
                    }
                }

                // 0b. Keep actively connected sessions' resume tokens fresh (every 30s) without storing plaintext secrets.
                if last_resume_refresh.elapsed() >= Duration::from_secs(30) {
                    last_resume_refresh = Instant::now();
                    let win_secs = input.resume_window_secs();
                    let sids: Vec<String> = active_sessions.keys().cloned().collect();
                    let mut rotated: Vec<(String, ControlMessage)> = Vec::new();
                    for sid in sids {
                        if let Some((_rid, full_tok, exp_ms, clamped_win)) =
                            cred_store.rotate_resume_if_near_expiry(&sid, win_secs)
                        {
                            rotated.push((
                                sid,
                                ControlMessage::SessionResumeGrant {
                                    resume_token: full_tok,
                                    expires_at_ms: exp_ms,
                                    window_secs: clamped_win,
                                },
                            ));
                        }
                    }
                    if !rotated.is_empty() {
                        // Always sync SHA-256 hashes to signaling server BEFORE pushing raw tokens over DTLS!
                        let _ = tx.send(cred_store.to_sync_message());
                        for (sid, msg) in rotated {
                            if let Some(sess) = active_sessions.get(&sid) {
                                sess.send_resume_grant(msg).await;
                            }
                        }
                    }
                }

                // 1. Reap approval requests past their deadline (NOTIFY-01 #5: >=120s default, or shorter invite expiry).
                let now_check_ms = now_unix_ms();
                let expired_ids: Vec<String> = pending_requests
                    .iter()
                    .filter(|(_, p)| now_check_ms >= p.expires_at_ms)
                    .map(|(k, _)| k.clone())
                    .collect();
                for sid in expired_ids {
                    if let Some(p) = pending_requests.remove(&sid) {
                        warn!(session_id = %sid, client_name = %p.client_name, "Approval request timed out");
                        record_pending_end(
                            history_store,
                            &p,
                            "approval_timeout",
                            Some("连接确认超时未处理".into()),
                        );
                        let _ = tx.send(SignalMessage::SessionEnd {
                            session_id: sid,
                            reason: "approval_timeout".into(),
                        });
                        state_dirty = true;
                    }
                }

                // 2. Process host actions dropped by Tauri UI / emergency hotkey.
                let actions = drain_host_actions(actions_dir);
                for act in actions {
                    match act {
                        HostAction::CreateInvite {
                            label,
                            role,
                            permissions,
                            ttl_secs,
                            single_use,
                        } => {
                            let inv = cred_store.create_invite(
                                label,
                                role,
                                permissions,
                                ttl_secs,
                                single_use,
                            );
                            info!(
                                invite_id = %inv.invite_id,
                                ?role,
                                ttl_secs,
                                single_use,
                                "Created temporary invite"
                            );
                            state_dirty = true;
                            creds_dirty = true;
                        }
                        HostAction::RevokeInvite { invite_id } => {
                            if cred_store.revoke_invite(&invite_id) {
                                info!(invite_id = %invite_id, "Revoked temporary invite");
                                state_dirty = true;
                                creds_dirty = true;
                            }
                        }
                        HostAction::RenameTrustedDevice { device_key_id, name } => {
                            if cred_store.rename_trusted_device(&device_key_id, &name) {
                                info!(device_key_id = %device_key_id, new_name = %name, "Renamed trusted device");
                                state_dirty = true;
                            }
                        }
                        HostAction::UpdateTrustedDevicePolicy {
                            device_key_id,
                            role,
                            permissions,
                            unattended_allowed,
                        } => {
                            if let Some(updated_td) = cred_store.update_trusted_device_policy(
                                &device_key_id,
                                role,
                                permissions,
                                unattended_allowed,
                            ) {
                                info!(
                                    device_key_id = %device_key_id,
                                    role = ?updated_td.allowed_role,
                                    unattended_allowed = updated_td.unattended_allowed,
                                    "Updated trusted device access policy (AUTH-06)"
                                );
                                // Immediately narrow any active session authenticated by this trusted device if its live scope exceeds the updated policy.
                                let multi_collab = input.multi_controller_collab();
                                let affected_sids: Vec<String> = active_sessions
                                    .iter()
                                    .filter(|(_, s)| {
                                        s.trusted_device_id().as_deref() == Some(device_key_id.as_str())
                                    })
                                    .map(|(sid, _)| sid.clone())
                                    .collect();
                                let mut any_narrowed = false;
                                for sid in affected_sids {
                                    if let Some(sess) = active_sessions.get(&sid) {
                                        let cur_role = sess.role();
                                        let cur_perms = sess.permissions();
                                        let capped_role = if updated_td.allowed_role == SessionRole::Viewer {
                                            SessionRole::Viewer
                                        } else {
                                            cur_role
                                        };
                                        let capped_perms = sanitize_permissions(
                                            capped_role,
                                            cur_perms.intersect(updated_td.allowed_permissions),
                                            multi_collab,
                                        );
                                        if permissions_revoked(cur_role, cur_perms, capped_role, capped_perms) {
                                            sess.set_role_and_permissions(capped_role, capped_perms);
                                            if cred_store.revoke_resume_for_session(&sid) {
                                                creds_dirty = true;
                                            }
                                            sess.send_resume_grant(ControlMessage::SessionResumeGrant {
                                                resume_token: String::new(),
                                                expires_at_ms: 0,
                                                window_secs: 0,
                                            })
                                            .await;
                                            any_narrowed = true;
                                        }
                                    }
                                }
                                if any_narrowed {
                                    broadcast_all_permissions(&active_sessions, input.is_input_paused()).await;
                                }
                                state_dirty = true;
                            }
                        }
                        HostAction::RemoveTrustedDevice { device_key_id } => {
                            if cred_store.remove_trusted_device(&device_key_id) {
                                info!(device_key_id = %device_key_id, "Removed trusted device");
                                // Disconnect any currently active session authenticated by this removed device and revoke its resume tokens.
                                let to_kick: Vec<String> = active_sessions
                                    .iter()
                                    .filter(|(_, s)| s.trusted_device_id().as_deref() == Some(device_key_id.as_str()))
                                    .map(|(sid, _)| sid.clone())
                                    .collect();
                                for sid in to_kick {
                                    cred_store.revoke_resume_for_session(&sid);
                                    if let Some(sess) = active_sessions.remove(&sid) {
                                        record_active_session_end(
                                            history_store,
                                            &sess,
                                            "trust_revoked",
                                            Some("可信设备已被移除".into()),
                                        );
                                        let _ = tx.send(SignalMessage::SessionEnd {
                                            session_id: sid,
                                            reason: "trust_revoked".into(),
                                        });
                                        sess.close().await;
                                    }
                                }
                                if active_sessions.is_empty() && input.is_input_paused() {
                                    input.set_input_paused(false);
                                }
                                state_dirty = true;
                                creds_dirty = true;
                            }
                        }
                        HostAction::TrustActiveSession { session_id } => {
                            if let Some(sess) = active_sessions.get(&session_id) {
                                // AUTH-06: Bind trusted device strictly to this session's current role & permissions; unattended defaults OFF.
                                let (rec, full_tok) = cred_store.create_trusted_device(
                                    sess.client_name.clone(),
                                    sess.client_platform.clone(),
                                    sess.client_device_id.clone(),
                                    sess.role(),
                                    sess.permissions(),
                                    false,
                                );
                                // Sync hashes to server BEFORE delivering token to client!
                                let _ = tx.send(cred_store.to_sync_message());
                                sess.grant_trust(
                                    rec.device_key_id.clone(),
                                    full_tok,
                                    cfg.device_id.clone(),
                                    cfg.device_name.clone(),
                                ).await;
                                info!(
                                    session_id = %session_id,
                                    device_key_id = %rec.device_key_id,
                                    client_name = %sess.client_name,
                                    role = ?rec.allowed_role,
                                    "Granted trusted-device credential to active session"
                                );
                                state_dirty = true;
                            }
                        }
                        HostAction::ApproveSession {
                            session_id,
                            role,
                            permissions,
                            trust_device,
                            unattended_allowed,
                        } => {
                            let Some(pending) = pending_requests.remove(&session_id) else {
                                continue;
                            };
                            let allow_multi = input.allow_multi_client();
                            let max_clients = input.max_clients();
                            if !allow_multi {
                                let prev_list: Vec<ActiveRemoteSession> =
                                    active_sessions.drain().map(|(_, s)| s).collect();
                                control_requests.clear();
                                for prev in prev_list {
                                    cred_store.revoke_resume_for_session(&prev.session_id);
                                    record_active_session_end(
                                        history_store,
                                        &prev,
                                        "ended_by_host",
                                        Some("被新连接替换".into()),
                                    );
                                    let _ = tx.send(SignalMessage::SessionEnd {
                                        session_id: prev.session_id.clone(),
                                        reason: "replaced_by_new_client".into(),
                                    });
                                    prev.close().await;
                                }
                            } else if active_sessions.len() >= max_clients {
                                let _ = tx.send(SignalMessage::SessionEnd {
                                    session_id,
                                    reason: "max_clients_reached".into(),
                                });
                                state_dirty = true;
                                continue;
                            }

                            let multi_collab = input.multi_controller_collab();
                            let clean_perms = sanitize_permissions(role, permissions, multi_collab);
                            if role == SessionRole::Controller && !multi_collab {
                                demote_other_controllers(&active_sessions, &session_id);
                            }

                            let mut effective_trusted_id = pending.trusted_device_id.clone();
                            let mut initial_trust_grant: Option<ControlMessage> = None;
                            if trust_device && effective_trusted_id.is_none() {
                                let (rec, full_tok) = cred_store.create_trusted_device(
                                    pending.client_name.clone(),
                                    pending.client_platform.clone(),
                                    pending.client_device_id.clone(),
                                    role,
                                    clean_perms,
                                    unattended_allowed,
                                );
                                effective_trusted_id = Some(rec.device_key_id.clone());
                                initial_trust_grant = Some(ControlMessage::TrustGrant {
                                    device_key_id: rec.device_key_id,
                                    trust_token: full_tok,
                                    host_device_id: cfg.device_id.clone(),
                                    host_name: cfg.device_name.clone(),
                                });
                            }

                            // RL-04: Issue memory-only short-lived resume token bound to this session & approved scope.
                            let (_res_id, res_tok, res_exp_ms, res_win_secs) = cred_store.issue_resume_token(
                                session_id.clone(),
                                pending.client_name.clone(),
                                pending.client_platform.clone(),
                                pending.auth_method.clone(),
                                pending.client_device_id.clone(),
                                effective_trusted_id.clone(),
                                role,
                                clean_perms,
                                input.resume_window_secs(),
                            );
                            let initial_resume_grant = Some(ControlMessage::SessionResumeGrant {
                                resume_token: res_tok,
                                expires_at_ms: res_exp_ms,
                                window_secs: res_win_secs,
                            });
                            // Sync SHA-256 hashes (trust + resume) to signaling server BEFORE starting WebRTC offer!
                            let _ = tx.send(cred_store.to_sync_message());

                            let ctrl_name_after = if role == SessionRole::Controller {
                                Some(pending.client_name.clone())
                            } else {
                                resolve_controller_name(&active_sessions)
                            };

                            match ActiveRemoteSession::start(
                                session_id.clone(),
                                pending.client_name.clone(),
                                pending.client_platform.clone(),
                                pending.auth_method.clone(),
                                effective_trusted_id,
                                pending.client_device_id.clone(),
                                initial_trust_grant,
                                initial_resume_grant,
                                role,
                                clean_perms,
                                ctrl_name_after,
                                pending.ice_servers,
                                tx.clone(),
                                session_ended_tx.clone(),
                                control_req_tx.clone(),
                                input.clone(),
                                std::sync::Arc::clone(&media_hub),
                                file_scope_store.shared(),
                            ).await {
                                Ok(sess) => {
                                    info!(
                                        session_id = %session_id,
                                        client_name = %pending.client_name,
                                        ?role,
                                        trust_device,
                                        resume_window_secs = res_win_secs,
                                        "Approved incoming remote session"
                                    );
                                    active_sessions.insert(session_id, sess);
                                    log_active_sessions(&active_sessions);
                                    broadcast_all_permissions(&active_sessions, input.is_input_paused()).await;
                                }
                                Err(e) => {
                                    cred_store.revoke_resume_for_session(&session_id);
                                    creds_dirty = true;
                                    error!(error = %e, "Failed starting approved WebRTC session");
                                    let _ = tx.send(SignalMessage::SessionEnd {
                                        session_id,
                                        reason: format!("host_start_failed: {}", e),
                                    });
                                }
                            }
                            state_dirty = true;
                        }
                        HostAction::RejectSession { session_id, reason } => {
                            if let Some(p) = pending_requests.remove(&session_id) {
                                info!(session_id = %session_id, client_name = %p.client_name, "Host rejected incoming connection");
                                if let Some(cid) = p.client_device_id.as_deref() {
                                    if cred_store.revoke_resumes_for_client_device(cid) {
                                        creds_dirty = true;
                                    }
                                }
                                record_pending_end(
                                    history_store,
                                    &p,
                                    "rejected",
                                    Some("被控端拒绝了连接请求".into()),
                                );
                                let _ = tx.send(SignalMessage::SessionEnd {
                                    session_id,
                                    reason: reason.unwrap_or_else(|| "host_rejected".into()),
                                });
                                state_dirty = true;
                            }
                        }
                        HostAction::UpdateSessionPermissions { session_id, role, permissions } => {
                            control_requests.remove(&session_id);
                            if let Some(sess) = active_sessions.get(&session_id) {
                                let multi_collab = input.multi_controller_collab();
                                let old_role = sess.role();
                                let old_perms = sess.permissions();
                                let clean_perms = sanitize_permissions(role, permissions, multi_collab);
                                if role == SessionRole::Controller && !multi_collab {
                                    // Demoted peer loses controller role -> also revoke its resume token per RL-04 #6.
                                    let demoted_ids: Vec<String> = active_sessions
                                        .iter()
                                        .filter(|(sid, s)| *sid != &session_id && s.role() == SessionRole::Controller)
                                        .map(|(sid, _)| sid.clone())
                                        .collect();
                                    demote_other_controllers(&active_sessions, &session_id);
                                    for dsid in demoted_ids {
                                        if cred_store.revoke_resume_for_session(&dsid) {
                                            creds_dirty = true;
                                        }
                                        if let Some(dsess) = active_sessions.get(&dsid) {
                                            dsess.send_resume_grant(ControlMessage::SessionResumeGrant {
                                                resume_token: String::new(),
                                                expires_at_ms: 0,
                                                window_secs: 0,
                                            })
                                            .await;
                                        }
                                    }
                                }
                                sess.set_role_and_permissions(role, clean_perms);
                                if permissions_revoked(old_role, old_perms, role, clean_perms) {
                                    // RL-04 #6: Revoking any permission immediately invalidates the recovery credential.
                                    if cred_store.revoke_resume_for_session(&session_id) {
                                        creds_dirty = true;
                                    }
                                    sess.send_resume_grant(ControlMessage::SessionResumeGrant {
                                        resume_token: String::new(),
                                        expires_at_ms: 0,
                                        window_secs: 0,
                                    })
                                    .await;
                                } else {
                                    cred_store.update_resume_scope_for_session(&session_id, role, clean_perms);
                                }
                                info!(
                                    session_id = %session_id,
                                    client_name = %sess.client_name,
                                    ?role,
                                    "Updated live session role & permissions"
                                );
                                log_active_sessions(&active_sessions);
                                broadcast_all_permissions(&active_sessions, input.is_input_paused()).await;
                                state_dirty = true;
                            }
                        }
                        HostAction::DenyControlRequest { session_id } => {
                            if control_requests.remove(&session_id) {
                                if let Some(sess) = active_sessions.get(&session_id) {
                                    sess.push_permissions_sync(
                                        resolve_controller_name(&active_sessions),
                                        input.is_input_paused(),
                                    ).await;
                                }
                                state_dirty = true;
                            }
                        }
                        HostAction::KickSession { session_id, reason } => {
                            control_requests.remove(&session_id);
                            let end_reason = reason.unwrap_or_else(|| "host_kicked".into());
                            if cred_store.revoke_resume_for_session(&session_id) {
                                creds_dirty = true;
                            }
                            if let Some(sess) = active_sessions.remove(&session_id) {
                                info!(session_id = %session_id, client_name = %sess.client_name, "Host disconnected remote session");
                                record_active_session_end(
                                    history_store,
                                    &sess,
                                    "ended_by_host",
                                    None,
                                );
                                let _ = tx.send(SignalMessage::SessionEnd {
                                    session_id: session_id.clone(),
                                    reason: end_reason,
                                });
                                sess.close().await;
                                if active_sessions.is_empty() && input.is_input_paused() {
                                    input.set_input_paused(false);
                                }
                                log_active_sessions(&active_sessions);
                                broadcast_all_permissions(&active_sessions, input.is_input_paused()).await;
                                state_dirty = true;
                            } else if pending_requests.remove(&session_id).is_some() {
                                let _ = tx.send(SignalMessage::SessionEnd {
                                    session_id,
                                    reason: end_reason,
                                });
                                state_dirty = true;
                            }
                        }
                        HostAction::KickAllSessions { reason } => {
                            let end_reason = reason.unwrap_or_else(|| "host_stopped_all".into());
                            let had_any = !active_sessions.is_empty() || !pending_requests.is_empty();
                            if cred_store.revoke_all_resumes() {
                                creds_dirty = true;
                            }
                            for (sid, _) in pending_requests.drain() {
                                let _ = tx.send(SignalMessage::SessionEnd {
                                    session_id: sid,
                                    reason: end_reason.clone(),
                                });
                            }
                            for (sid, sess) in active_sessions.drain() {
                                record_active_session_end(
                                    history_store,
                                    &sess,
                                    "ended_by_host",
                                    Some("被控端停止全部连接".into()),
                                );
                                let _ = tx.send(SignalMessage::SessionEnd {
                                    session_id: sid,
                                    reason: end_reason.clone(),
                                });
                                sess.close().await;
                            }
                            control_requests.clear();
                            input.set_input_paused(false);
                            if had_any {
                                warn!(reason = %end_reason, "Host stopped all remote sessions");
                                log_active_sessions(&active_sessions);
                            }
                            state_dirty = true;
                        }
                        HostAction::SetInputPaused { paused } => {
                            input.set_input_paused(paused);
                            broadcast_all_permissions(&active_sessions, paused).await;
                            state_dirty = true;
                        }
                        HostAction::UpdateFileScope {
                            receive_dir,
                            shared_paths,
                        } => {
                            let updated = file_scope_store.update(receive_dir, shared_paths);
                            info!(
                                receive_dir = %updated.receive_dir,
                                shared_entries = updated.shared_entries.len(),
                                "Updated host file transfer scope"
                            );
                            state_dirty = true;
                        }
                        HostAction::ClearSessionHistory => {
                            history_store.clear();
                            info!("Cleared host local session history");
                            state_dirty = true;
                        }
                    }
                }

                // 3. Detect policy watcher updates.
                let cur_policy_tuple = (
                    input.require_approval(),
                    input.multi_controller_collab(),
                    input.resume_window_secs(),
                );
                if cur_policy_tuple != last_policy_tuple {
                    last_policy_tuple = cur_policy_tuple;
                    state_dirty = true;
                }

                if creds_dirty {
                    let _ = tx.send(cred_store.to_sync_message());
                }
                if state_dirty {
                    flush_runtime_state(
                        state_file,
                        &cfg.device_id,
                        input,
                        &pending_requests,
                        &active_sessions,
                        &control_requests,
                        cred_store,
                        file_scope_store,
                        history_store,
                    );
                }
            }
            Some(req_sid) = control_req_rx.recv() => {
                if active_sessions.contains_key(&req_sid) && control_requests.insert(req_sid.clone()) {
                    info!(session_id = %req_sid, "Viewer requested control permission");
                    flush_runtime_state(
                        state_file,
                        &cfg.device_id,
                        input,
                        &pending_requests,
                        &active_sessions,
                        &control_requests,
                        cred_store,
                        file_scope_store,
                        history_store,
                    );
                }
            }
            Some(dead_sid) = session_ended_rx.recv() => {
                control_requests.remove(&dead_sid);
                if let Some(sess) = active_sessions.remove(&dead_sid) {
                    info!(session_id = %dead_sid, client_name = %sess.client_name, "Remote session ended (ICE closed)");
                    record_active_session_end(
                        history_store,
                        &sess,
                        "network_lost",
                        Some("媒体连接中断".into()),
                    );
                    sess.close().await;
                    if active_sessions.is_empty() && input.is_input_paused() {
                        input.set_input_paused(false);
                    }
                    log_active_sessions(&active_sessions);
                    broadcast_all_permissions(&active_sessions, input.is_input_paused()).await;
                    flush_runtime_state(
                        state_file,
                        &cfg.device_id,
                        input,
                        &pending_requests,
                        &active_sessions,
                        &control_requests,
                        cred_store,
                        file_scope_store,
                        history_store,
                    );
                }
            }
            frame = ws_rx.next() => {
                let Some(frame) = frame else { break };
                let msg = match frame {
                    Ok(Message::Text(text)) => match serde_json::from_str::<SignalMessage>(&text) {
                        Ok(m) => m,
                        Err(e) => {
                            warn!(error = %e, "Ignoring invalid signaling JSON");
                            continue;
                        }
                    },
                    Ok(Message::Close(_)) => break,
                    Ok(_) => continue,
                    Err(e) => {
                        warn!(error = %e, "Signaling WebSocket read error");
                        break;
                    }
                };

                match msg {
                    SignalMessage::HostRegistered { device_id, server_version } => {
                        info!(device_id = %device_id, server_version = %server_version, "Online & ready for remote connections");
                        cred_store.prune_expired();
                        let _ = tx.send(cred_store.to_sync_message());
                        flush_runtime_state(
                            state_file,
                            &cfg.device_id,
                            input,
                            &pending_requests,
                            &active_sessions,
                            &control_requests,
                            cred_store,
                            file_scope_store,
                            history_store,
                        );
                    }
                    SignalMessage::IncomingSession {
                        session_id,
                        mut client_name,
                        client_platform,
                        ice_servers,
                        auth_method,
                        invite_id,
                        trusted_device_id,
                        resume_id,
                        client_device_id,
                    } => {
                        let allow_multi = input.allow_multi_client();
                        let max_clients = input.max_clients();
                        let require_approval = input.require_approval();
                        let multi_collab = input.multi_controller_collab();
                        let platform_str = format!("{:?}", client_platform).to_lowercase();
                        let auth_label = auth_method.unwrap_or_else(|| "password".to_string());

                        // RL-04: Fast-path short-lived recovery for previously approved sessions.
                        // Bypasses require_approval, NEVER re-consumes invites, NEVER creates duplicate sessions, NEVER escalates permissions.
                        if auth_label == "resume" {
                            let Some(rid) = resume_id.as_deref() else {
                                let _ = tx.send(SignalMessage::SessionEnd {
                                    session_id,
                                    reason: "resume_revoked".into(),
                                });
                                continue;
                            };
                            let Some(rec) = cred_store.lookup_resume(rid, now_unix_ms()) else {
                                let _ = tx.send(cred_store.to_sync_message());
                                let _ = tx.send(SignalMessage::SessionEnd {
                                    session_id,
                                    reason: "resume_revoked".into(),
                                });
                                continue;
                            };
                            if let Some(expected_cid) = rec.client_device_id.as_deref() {
                                if client_device_id.as_deref() != Some(expected_cid) {
                                    warn!(resume_id = %rid, "Rejecting resume: client_device_id mismatch");
                                    let _ = tx.send(SignalMessage::SessionEnd {
                                        session_id,
                                        reason: "resume_revoked".into(),
                                    });
                                    continue;
                                }
                            }
                            let trusted_dev = rec
                                .trusted_device_id
                                .as_deref()
                                .and_then(|tid| cred_store.get_trusted_device(tid).cloned());
                            if rec.trusted_device_id.is_some() && trusted_dev.is_none() {
                                cred_store.revoke_resume_for_session(&rec.active_session_id);
                                let _ = tx.send(cred_store.to_sync_message());
                                let _ = tx.send(SignalMessage::SessionEnd {
                                    session_id,
                                    reason: "resume_revoked".into(),
                                });
                                continue;
                            }

                            // Cleanly replace any lingering stale session from the same recovery chain first (5.2: zero duplicates).
                            let prev_sid = rec.active_session_id.clone();
                            if let Some(stale) = active_sessions.remove(&prev_sid) {
                                control_requests.remove(&prev_sid);
                                stale.close().await;
                            }

                            if allow_multi && active_sessions.len() >= max_clients {
                                let _ = tx.send(SignalMessage::SessionEnd {
                                    session_id,
                                    reason: "max_clients_reached".into(),
                                });
                                continue;
                            }
                            if !allow_multi && !active_sessions.is_empty() {
                                let prev_list: Vec<ActiveRemoteSession> =
                                    active_sessions.drain().map(|(_, s)| s).collect();
                                control_requests.clear();
                                for prev in prev_list {
                                    cred_store.revoke_resume_for_session(&prev.session_id);
                                    let _ = tx.send(SignalMessage::SessionEnd {
                                        session_id: prev.session_id.clone(),
                                        reason: "replaced_by_new_client".into(),
                                    });
                                    prev.close().await;
                                }
                            }

                            let has_other_controller = active_sessions
                                .values()
                                .any(|s| s.role() == SessionRole::Controller);
                            let Some((resumed_role, resumed_perms)) = resolve_resumed_access(
                                &rec,
                                trusted_dev.as_ref(),
                                has_other_controller,
                                multi_collab,
                            ) else {
                                let _ = tx.send(SignalMessage::SessionEnd {
                                    session_id,
                                    reason: "resume_revoked".into(),
                                });
                                continue;
                            };

                            let resumed_name = rec.client_name.clone();
                            let resumed_auth = rec.auth_method.clone();
                            let resumed_td = rec.trusted_device_id.clone();
                            let resumed_cid = rec.client_device_id.clone().or(client_device_id);
                            cred_store.rebind_resume_session(
                                rid,
                                session_id.clone(),
                                resumed_role,
                                resumed_perms,
                            );

                            let ctrl_name_after = if resumed_role == SessionRole::Controller {
                                Some(resumed_name.clone())
                            } else {
                                resolve_controller_name(&active_sessions)
                            };

                            match ActiveRemoteSession::start(
                                session_id.clone(),
                                resumed_name.clone(),
                                platform_str,
                                resumed_auth,
                                resumed_td,
                                resumed_cid,
                                None,
                                None,
                                resumed_role,
                                resumed_perms,
                                ctrl_name_after,
                                ice_servers,
                                tx.clone(),
                                session_ended_tx.clone(),
                                control_req_tx.clone(),
                                input.clone(),
                                std::sync::Arc::clone(&media_hub),
                                file_scope_store.shared(),
                            )
                            .await
                            {
                                Ok(sess) => {
                                    info!(
                                        session_id = %session_id,
                                        resume_id = %rid,
                                        client_name = %resumed_name,
                                        role = ?resumed_role,
                                        "Resumed existing remote session without re-approval (RL-04)"
                                    );
                                    active_sessions.insert(session_id, sess);
                                    log_active_sessions(&active_sessions);
                                    broadcast_all_permissions(&active_sessions, input.is_input_paused()).await;
                                    flush_runtime_state(
                                        state_file,
                                        &cfg.device_id,
                                        input,
                                        &pending_requests,
                                        &active_sessions,
                                        &control_requests,
                                        cred_store,
                                        file_scope_store,
                                        history_store,
                                    );
                                }
                                Err(e) => {
                                    error!(error = %e, "Failed starting resumed WebRTC session");
                                    let _ = tx.send(SignalMessage::SessionEnd {
                                        session_id,
                                        reason: format!("host_start_failed: {}", e),
                                    });
                                }
                            }
                            continue;
                        }

                        let mut invite_label: Option<String> = None;
                        let mut invite_expires_at_ms: Option<u64> = None;
                        let mut requested_role = SessionRole::Controller;
                        // AUTH-05: Default control requests only include view + mouse + keyboard.
                        let mut requested_perms = SessionPermissions::standard_control();
                        let mut matched_trusted_dev: Option<StoredTrustedDevice> = None;

                        if let Some(inv_id) = invite_id.as_deref() {
                            if let Some(inv) = cred_store.consume_invite(inv_id) {
                                invite_label = Some(inv.label);
                                invite_expires_at_ms = Some(inv.expires_at_ms);
                                requested_role = inv.role;
                                requested_perms = inv.permissions;
                                let _ = tx.send(cred_store.to_sync_message());
                            }
                        }
                        if let Some(td_id) = trusted_device_id.as_deref() {
                            if let Some(td) = cred_store.touch_trusted_device(td_id) {
                                client_name = td.name.clone();
                                requested_role = td.allowed_role;
                                requested_perms = td.allowed_permissions;
                                matched_trusted_dev = Some(td);
                            } else if auth_label == "trusted_device" {
                                let _ = tx.send(cred_store.to_sync_message());
                                let _ = tx.send(SignalMessage::SessionEnd {
                                    session_id,
                                    reason: "trust_revoked".into(),
                                });
                                continue;
                            }
                        }

                        info!(
                            session_id = %session_id,
                            client_name = %client_name,
                            platform = %platform_str,
                            auth_method = %auth_label,
                            require_approval,
                            allow_multi,
                            current_clients = active_sessions.len(),
                            max_clients,
                            "Incoming authenticated remote session"
                        );

                        if allow_multi && active_sessions.len() >= max_clients {
                            warn!(
                                session_id = %session_id,
                                max_clients,
                                "Rejecting incoming session: max simultaneous clients reached"
                            );
                            let _ = tx.send(SignalMessage::SessionEnd {
                                session_id,
                                reason: "max_clients_reached".into(),
                            });
                            continue;
                        }

                        if require_approval {
                            // AUTH-01 & PRIV-03 #2: Even temporary invites MUST pass host approval when require_approval=true!
                            let now_ms = now_unix_ms();
                            let default_exp = now_ms + APPROVAL_TIMEOUT_SECS * 1000;
                            let expires_at_ms = match invite_expires_at_ms {
                                Some(inv_exp) if inv_exp > now_ms + 15_000 => default_exp.min(inv_exp),
                                _ => default_exp,
                            };
                            let toast_sid = session_id.clone();
                            let toast_name = client_name.clone();
                            let toast_auth = auth_label.clone();
                            let toast_inv = invite_label.clone();
                            pending_requests.insert(
                                session_id.clone(),
                                PendingSession {
                                    session_id: session_id.clone(),
                                    client_name: client_name.clone(),
                                    client_platform: platform_str,
                                    auth_method: auth_label,
                                    invite_label,
                                    requested_role,
                                    requested_permissions: requested_perms,
                                    trusted_device_id,
                                    client_device_id,
                                    ice_servers,
                                    requested_at_ms: now_ms,
                                    expires_at_ms,
                                    requested_instant: Instant::now(),
                                },
                            );
                            // NOTIFY-01 #1: If the desktop UI window is completely closed while host keeps running,
                            // fire a clickable Windows Toast once per session_id so the user is alerted within 2 seconds.
                            maybe_notify_headless_approval(
                                toast_sid,
                                toast_name,
                                toast_auth,
                                toast_inv,
                            );
                            info!(
                                session_id = %session_id,
                                client_name = %client_name,
                                timeout_secs = (expires_at_ms.saturating_sub(now_ms)) / 1000,
                                "Pending host approval before establishing WebRTC media/input"
                            );
                            flush_runtime_state(
                                state_file,
                                &cfg.device_id,
                                input,
                                &pending_requests,
                                &active_sessions,
                                &control_requests,
                                cred_store,
                                file_scope_store,
                                history_store,
                            );
                            continue;
                        }

                        // Unattended direct mode:
                        if !allow_multi {
                            let prev_list: Vec<ActiveRemoteSession> =
                                active_sessions.drain().map(|(_, s)| s).collect();
                            control_requests.clear();
                            for prev in prev_list {
                                cred_store.revoke_resume_for_session(&prev.session_id);
                                let _ = tx.send(SignalMessage::SessionEnd {
                                    session_id: prev.session_id.clone(),
                                    reason: "replaced_by_new_client".into(),
                                });
                                prev.close().await;
                            }
                        }

                        let has_controller = active_sessions
                            .values()
                            .any(|s| s.role() == SessionRole::Controller);
                        let (initial_role, initial_perms) = if auth_label == "invite" {
                            let r = if requested_role == SessionRole::Viewer {
                                SessionRole::Viewer
                            } else if !has_controller || multi_collab {
                                SessionRole::Controller
                            } else {
                                SessionRole::Viewer
                            };
                            (r, sanitize_permissions(r, requested_perms, multi_collab))
                        } else if auth_label == "trusted_device" {
                            // AUTH-06 #2 & #3: Trusted devices strictly enforce their bound role, permissions, and unattended flag!
                            if let Some(td) = matched_trusted_dev.as_ref() {
                                resolve_unattended_trusted_access(td, has_controller, multi_collab)
                            } else {
                                (SessionRole::Viewer, SessionPermissions::view_only())
                            }
                        } else if !has_controller || multi_collab {
                            (SessionRole::Controller, SessionPermissions::full_unattended())
                        } else {
                            (SessionRole::Viewer, SessionPermissions::view_only())
                        };

                        // RL-04: Issue short-lived resume token for unattended sessions as well (e.g. one-time invite in unattended mode).
                        let (_res_id, res_tok, res_exp_ms, res_win_secs) = cred_store.issue_resume_token(
                            session_id.clone(),
                            client_name.clone(),
                            platform_str.clone(),
                            auth_label.clone(),
                            client_device_id.clone(),
                            trusted_device_id.clone(),
                            initial_role,
                            initial_perms,
                            input.resume_window_secs(),
                        );
                        let initial_resume_grant = Some(ControlMessage::SessionResumeGrant {
                            resume_token: res_tok,
                            expires_at_ms: res_exp_ms,
                            window_secs: res_win_secs,
                        });
                        let _ = tx.send(cred_store.to_sync_message());

                        let ctrl_name_after = if initial_role == SessionRole::Controller {
                            Some(client_name.clone())
                        } else {
                            resolve_controller_name(&active_sessions)
                        };

                        match ActiveRemoteSession::start(
                            session_id.clone(),
                            client_name,
                            platform_str,
                            auth_label,
                            trusted_device_id,
                            client_device_id,
                            None,
                            initial_resume_grant,
                            initial_role,
                            initial_perms,
                            ctrl_name_after,
                            ice_servers,
                            tx.clone(),
                            session_ended_tx.clone(),
                            control_req_tx.clone(),
                            input.clone(),
                            std::sync::Arc::clone(&media_hub),
                            file_scope_store.shared(),
                        ).await {
                            Ok(sess) => {
                                active_sessions.insert(session_id, sess);
                                log_active_sessions(&active_sessions);
                                broadcast_all_permissions(&active_sessions, input.is_input_paused()).await;
                                flush_runtime_state(
                                    state_file,
                                    &cfg.device_id,
                                    input,
                                    &pending_requests,
                                    &active_sessions,
                                    &control_requests,
                                    cred_store,
                                    file_scope_store,
                                    history_store,
                                );
                            }
                            Err(e) => {
                                cred_store.revoke_resume_for_session(&session_id);
                                let _ = tx.send(cred_store.to_sync_message());
                                error!(error = %e, "Failed starting remote WebRTC session");
                                let _ = tx.send(SignalMessage::SessionEnd {
                                    session_id,
                                    reason: format!("host_start_failed: {}", e),
                                });
                            }
                        }
                    }
                    SignalMessage::SdpAnswer { session_id, sdp } => {
                        if let Some(sess) = active_sessions.get(&session_id) {
                            if let Err(e) = sess.apply_answer(sdp).await {
                                warn!(session_id = %session_id, error = %e, "Failed applying SDP answer");
                            }
                        }
                    }
                    SignalMessage::IceCandidate {
                        session_id,
                        candidate,
                        sdp_mid,
                        sdp_mline_index,
                    } => {
                        if let Some(sess) = active_sessions.get(&session_id) {
                            if let Err(e) = sess
                                .add_ice_candidate(candidate, sdp_mid, sdp_mline_index)
                                .await
                            {
                                warn!(session_id = %session_id, error = %e, "Failed adding ICE candidate");
                            }
                        }
                    }
                    SignalMessage::SessionEnd { session_id, reason } => {
                        let mut changed = false;
                        let explicit_user_end = matches!(
                            reason.as_str(),
                            "client_closed" | "user_disconnect" | "peer_ended" | "user_cancelled"
                        );
                        if explicit_user_end && cred_store.revoke_resume_for_session(&session_id) {
                            // RL-04 #2: Explicit user stop immediately invalidates the recovery credential.
                            let _ = tx.send(cred_store.to_sync_message());
                        }
                        control_requests.remove(&session_id);
                        if let Some(p) = pending_requests.remove(&session_id) {
                            info!(session_id = %session_id, client_name = %p.client_name, reason = %reason, "Pending approval cancelled by peer");
                            changed = true;
                        }
                        if let Some(sess) = active_sessions.remove(&session_id) {
                            info!(session_id = %session_id, client_name = %sess.client_name, reason = %reason, "Remote session ended");
                            let (outcome, fail) = if explicit_user_end {
                                ("ended_by_client", None)
                            } else {
                                ("network_lost", Some(reason.clone()))
                            };
                            record_active_session_end(history_store, &sess, outcome, fail);
                            sess.close().await;
                            if active_sessions.is_empty() && input.is_input_paused() {
                                input.set_input_paused(false);
                            }
                            log_active_sessions(&active_sessions);
                            broadcast_all_permissions(&active_sessions, input.is_input_paused()).await;
                            changed = true;
                        }
                        if changed {
                            flush_runtime_state(
                                state_file,
                                &cfg.device_id,
                                input,
                                &pending_requests,
                                &active_sessions,
                                &control_requests,
                                cred_store,
                                file_scope_store,
                                history_store,
                            );
                        }
                    }
                    SignalMessage::Error { code, message } => {
                        error!(code = %code, message = %message, "Signaling server error");
                    }
                    SignalMessage::Pong { .. } | SignalMessage::Ping { .. } => {}
                    other => {
                        warn!(?other, "Unexpected signaling message on host");
                    }
                }
            }
        }
    }

    pending_requests.clear();
    control_requests.clear();
    for (_, sess) in active_sessions.drain() {
        sess.close().await;
    }
    input.set_input_paused(false);
    input.unplug_all_gamepads();
    flush_runtime_state(
        state_file,
        &cfg.device_id,
        input,
        &pending_requests,
        &active_sessions,
        &control_requests,
        cred_store,
        file_scope_store,
        history_store,
    );
    log_active_sessions(&active_sessions);
    drop(tx);
    let _ = writer.await;
    Ok(())
}

/// NOTIFY-01 #1: When the LiteDesk desktop UI is completely closed (not running in tray) while
/// `litedesk-host.exe` continues running in the background, fire a clickable Windows Toast once
/// per incoming request so the user sees it within 2 seconds without opening the window first.
#[cfg(windows)]
fn maybe_notify_headless_approval(
    session_id: String,
    client_name: String,
    auth_method: String,
    invite_label: Option<String>,
) {
    if std::env::var("LITEDESK_SUPPRESS_TOAST").as_deref() == Ok("1") {
        return;
    }
    // Skip when running inside non-interactive Session 0 (handled by interactive UI / ui_daemon).
    if std::env::var("USERNAME")
        .map(|u| u.eq_ignore_ascii_case("SYSTEM") || u.ends_with('$'))
        .unwrap_or(false)
    {
        return;
    }
    std::thread::Builder::new()
        .name("litedesk-host-toast".to_string())
        .spawn(move || {
            use std::os::windows::process::CommandExt;
            use std::process::{Command, Stdio};
            const CREATE_NO_WINDOW: u32 = 0x08000000;

            // Avoid duplicate Toast if desktop `litedesk-client.exe` UI/tray is already alive.
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                let pid_file = PathBuf::from(local).join("LiteDesk").join("client-ui.pid");
                if let Ok(raw) = std::fs::read_to_string(&pid_file) {
                    if let Ok(pid) = raw.trim().parse::<u32>() {
                        let mut chk = Command::new("tasklist");
                        chk.args(["/FI", &format!("PID eq {}", pid), "/NH"])
                            .stdin(Stdio::null())
                            .stdout(Stdio::piped())
                            .stderr(Stdio::null())
                            .creation_flags(CREATE_NO_WINDOW);
                        if let Ok(out) = chk.output() {
                            let s = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
                            if s.contains(&pid.to_string()) && s.contains("litedesk") {
                                return;
                            }
                        }
                    }
                }
            }

            let esc = |s: &str| {
                s.replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;")
                    .replace('"', "&quot;")
                    .replace('\'', "&apos;")
            };
            let src = match auth_method.to_ascii_lowercase().as_str() {
                "invite" => match invite_label.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(lbl) => format!("临时邀请：{}", lbl),
                    None => "临时邀请".to_string(),
                },
                "trusted_device" => "可信设备".to_string(),
                _ => "密码连接".to_string(),
            };
            let launch = format!("litedesk://approval?sid={}", esc(&session_id));
            let xml = format!(
                concat!(
                    "<toast launch=\"{launch}\" activationType=\"protocol\" scenario=\"reminder\">",
                    "<visual><binding template=\"ToastGeneric\">",
                    "<text>🔔 LiteDesk 收到远程连接请求</text>",
                    "<text>来自「{name}」（{src}）· 点击“打开并确认”审核权限</text>",
                    "</binding></visual>",
                    "<actions><action content=\"打开并确认\" arguments=\"{launch}\" activationType=\"protocol\"/></actions>",
                    "</toast>"
                ),
                launch = launch,
                name = esc(&client_name),
                src = esc(&src),
            );
            const B64: &[u8; 64] =
                b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
            let mut b64 = String::with_capacity(((xml.len() + 2) / 3) * 4);
            for c in xml.as_bytes().chunks(3) {
                let n = ((c[0] as u32) << 16)
                    | (if c.len() > 1 { (c[1] as u32) << 8 } else { 0 })
                    | (if c.len() > 2 { c[2] as u32 } else { 0 });
                b64.push(B64[((n >> 18) & 63) as usize] as char);
                b64.push(B64[((n >> 12) & 63) as usize] as char);
                b64.push(if c.len() > 1 { B64[((n >> 6) & 63) as usize] as char } else { '=' });
                b64.push(if c.len() > 2 { B64[(n & 63) as usize] as char } else { '=' });
            }
            let ps = format!(
                concat!(
                    "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null; ",
                    "[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null; ",
                    "$doc = New-Object Windows.Data.Xml.Dom.XmlDocument; ",
                    "$doc.LoadXml([System.Text.Encoding]::UTF8.GetString([System.Convert]::FromBase64String('{b64}'))); ",
                    "$t = New-Object Windows.UI.Notifications.ToastNotification $doc; ",
                    "[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('{{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}}\\WindowsPowerShell\\v1.0\\powershell.exe').Show($t)"
                ),
                b64 = b64
            );
            let mut cmd = Command::new("powershell.exe");
            cmd.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &ps])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW);
            let _ = cmd.status();
        })
        .ok();
}

#[cfg(not(windows))]
fn maybe_notify_headless_approval(
    _session_id: String,
    _client_name: String,
    _auth_method: String,
    _invite_label: Option<String>,
) {
}

fn run_hardware_self_test() -> Result<()> {
    #[cfg(windows)]
    {
        use crate::capture::win::{CaptureOutcome, DesktopCapturer};
        use crate::encoder::win::{EncoderConfig, MfH264Encoder};
        use std::time::Instant;

        info!("Running live Win10 DXGI + H.264 MFT 30fps CFR jitter self-test (60 frames)...");
        let mut cap = DesktopCapturer::new(1.0)?;
        let (w, h) = cap.out_dimensions();
        let mut enc = MfH264Encoder::new(
            cap.device(),
            EncoderConfig {
                width: w,
                height: h,
                fps: 30,
                bitrate_kbps: 2500,
                low_latency_cbr: true,
            },
        )?;
        info!(
            encoder = %enc.encoder_name(),
            hardware = enc.is_hardware(),
            width = w,
            height = h,
            "Self-test encoder ready"
        );

        #[link(name = "winmm")]
        extern "system" {
            fn timeBeginPeriod(uPeriod: u32) -> u32;
            fn timeEndPeriod(uPeriod: u32) -> u32;
        }
        unsafe {
            let _ = timeBeginPeriod(1);
        }

        let target_interval = Duration::from_micros(1_000_000 / 30);
        let mut cpu_buf = Vec::new();
        let mut encoded_frames = 0u32;
        let mut total_bytes = 0usize;
        let mut total_enc_ms = 0.0f32;
        let mut intervals_ms: Vec<f32> = Vec::with_capacity(60);
        let bench_start = Instant::now();
        let mut next_deadline = bench_start;
        let mut prev_emit: Option<Instant> = None;

        for i in 0..60 {
            loop {
                let now = Instant::now();
                if now >= next_deadline {
                    break;
                }
                let rem = next_deadline - now;
                if rem > Duration::from_millis(2) {
                    std::thread::sleep(rem - Duration::from_millis(1));
                } else {
                    std::thread::yield_now();
                }
            }
            next_deadline += target_interval;

            let timeout = if i == 0 { 50 } else { 0 };
            match cap.capture_nv12(timeout, true)? {
                CaptureOutcome::Frame(nv12) => {
                    let t0 = Instant::now();
                    let outs = if enc.is_hardware() {
                        enc.encode_frame(Some(&nv12), None, i == 0)?
                    } else {
                        cap.readback_nv12_cpu(&mut cpu_buf)?;
                        enc.encode_frame(None, Some(&cpu_buf), i == 0)?
                    };
                    let dt_ms = t0.elapsed().as_secs_f32() * 1000.0;
                    for bytes in outs {
                        let emit_now = Instant::now();
                        if let Some(prev) = prev_emit {
                            intervals_ms.push(emit_now.duration_since(prev).as_secs_f32() * 1000.0);
                        }
                        prev_emit = Some(emit_now);
                        encoded_frames += 1;
                        total_bytes += bytes.len();
                        total_enc_ms += dt_ms;
                    }
                }
                CaptureOutcome::NoChange => {}
                CaptureOutcome::AccessLost => {
                    let _ = cap.rebuild_duplication(1.0);
                }
            }
        }

        unsafe {
            let _ = timeEndPeriod(1);
        }

        let elapsed_s = bench_start.elapsed().as_secs_f32().max(0.001);
        let avg_ms = if encoded_frames > 0 {
            total_enc_ms / encoded_frames as f32
        } else {
            0.0
        };
        intervals_ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let min_iv = intervals_ms.first().copied().unwrap_or(0.0);
        let p95_iv = intervals_ms
            .get(((intervals_ms.len() as f32 * 0.95) as usize).min(intervals_ms.len().saturating_sub(1)))
            .copied()
            .unwrap_or(0.0);
        let max_iv = intervals_ms.last().copied().unwrap_or(0.0);
        let actual_fps = encoded_frames as f32 / elapsed_s;
        let bitrate_kbps = ((total_bytes as f32 * 8.0) / elapsed_s / 1000.0) as u32;
        info!(
            encoded_frames,
            actual_fps = format!("{:.2}", actual_fps),
            bitrate_kbps,
            avg_encode_ms = format!("{:.2}", avg_ms),
            min_interval_ms = format!("{:.2}", min_iv),
            p95_interval_ms = format!("{:.2}", p95_iv),
            max_interval_ms = format!("{:.2}", max_iv),
            "Self-test completed!"
        );
        if encoded_frames == 0 {
            anyhow::bail!("self-test produced 0 encoded H.264 frames");
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        anyhow::bail!("self-test is Windows-only");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_trusted(
        role: SessionRole,
        perms: SessionPermissions,
        unattended: bool,
    ) -> StoredTrustedDevice {
        StoredTrustedDevice {
            device_key_id: "td_test".into(),
            name: "测试设备".into(),
            client_platform: "android".into(),
            client_device_id: Some("cid-1".into()),
            secret_hash: "hash".into(),
            created_at_ms: 1,
            last_used_at_ms: 1,
            allowed_role: role,
            allowed_permissions: perms,
            unattended_allowed: unattended,
        }
    }

    #[test]
    fn auth06_viewer_trusted_device_never_escalates_in_unattended_mode() {
        let viewer_td = sample_trusted(
            SessionRole::Viewer,
            SessionPermissions::full_unattended(),
            true,
        );
        let (role, perms) = resolve_unattended_trusted_access(&viewer_td, false, false);
        assert_eq!(role, SessionRole::Viewer);
        assert!(!perms.mouse);
        assert!(!perms.keyboard);
        assert!(!perms.admin);
    }

    #[test]
    fn auth06_non_unattended_controller_never_gains_admin_or_extra_perms() {
        let std_td = sample_trusted(
            SessionRole::Controller,
            SessionPermissions::standard_control(),
            false,
        );
        let (role, perms) = resolve_unattended_trusted_access(&std_td, false, false);
        assert_eq!(role, SessionRole::Controller);
        assert!(perms.mouse && perms.keyboard);
        assert!(!perms.clipboard && !perms.audio && !perms.file_transfer && !perms.admin);

        // Even if allowed_permissions had admin=true, unattended_allowed=false strips admin in unattended mode!
        let mut with_admin = SessionPermissions::standard_control();
        with_admin.admin = true;
        let non_unattended_admin = sample_trusted(SessionRole::Controller, with_admin, false);
        let (_, perms2) = resolve_unattended_trusted_access(&non_unattended_admin, false, false);
        assert!(!perms2.admin);

        // Only explicit unattended_allowed=true retains admin in unattended mode
        let explicit_unattended = sample_trusted(SessionRole::Controller, with_admin, true);
        let (_, perms3) = resolve_unattended_trusted_access(&explicit_unattended, false, false);
        assert!(perms3.admin);
    }

    #[test]
    fn rl04_resume_never_escalates_and_respects_other_controller_and_trust_narrowing() {
        let rec = ActiveResumeRecord {
            resume_id: "res_1".into(),
            secret_hash: "h".into(),
            original_session_id: "s1".into(),
            active_session_id: "s1".into(),
            client_name: "手机".into(),
            client_platform: "android".into(),
            auth_method: "invite".into(),
            client_device_id: Some("cid-1".into()),
            trusted_device_id: None,
            role: SessionRole::Controller,
            permissions: SessionPermissions::standard_control(),
            expires_at_ms: u64::MAX,
            window_secs: 240,
        };
        // Normal resume without another controller keeps exact minimal permissions
        let (role, perms) = resolve_resumed_access(&rec, None, false, false).unwrap();
        assert_eq!(role, SessionRole::Controller);
        assert_eq!(perms, SessionPermissions::standard_control());
        assert!(!perms.clipboard && !perms.audio && !perms.file_transfer && !perms.admin);

        // If another controller already holds control, resumed peer demotes to Viewer rather than stealing control
        let (role2, perms2) = resolve_resumed_access(&rec, None, true, false).unwrap();
        assert_eq!(role2, SessionRole::Viewer);
        assert!(!perms2.mouse && !perms2.keyboard && !perms2.admin);

        // If bound to a trusted device that was downgraded to Viewer, resume narrows strictly to Viewer
        let mut rec_td = rec.clone();
        rec_td.trusted_device_id = Some("td_test".into());
        let viewer_td = sample_trusted(SessionRole::Viewer, SessionPermissions::view_only(), false);
        let (role3, perms3) = resolve_resumed_access(&rec_td, Some(&viewer_td), false, false).unwrap();
        assert_eq!(role3, SessionRole::Viewer);
        assert!(!perms3.mouse && !perms3.keyboard);

        // If trusted device was removed (None), resume is rejected completely
        assert!(resolve_resumed_access(&rec_td, None, false, false).is_none());
    }

    #[test]
    fn permissions_revoked_detects_any_downgrade() {
        let std = SessionPermissions::standard_control();
        let mut with_clip = std;
        with_clip.clipboard = true;
        assert!(!permissions_revoked(SessionRole::Controller, std, SessionRole::Controller, with_clip));
        assert!(permissions_revoked(SessionRole::Controller, with_clip, SessionRole::Controller, std));
        assert!(permissions_revoked(SessionRole::Controller, std, SessionRole::Viewer, SessionPermissions::view_only()));
    }
}
