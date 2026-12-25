use dashmap::DashMap;
use litedesk_protocol::{
    HostCapabilities, InviteTokenRecord, ResumeTokenRecord, SignalMessage, TrustedDeviceRecord,
};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;

use crate::config::ServerConfig;

pub type ConnId = u64;
pub type OutboundTx = mpsc::UnboundedSender<SignalMessage>;

#[derive(Debug, Default)]
pub struct HostCredentials {
    pub invites: HashMap<String, InviteTokenRecord>,
    pub trusted_devices: HashMap<String, TrustedDeviceRecord>,
    pub resumes: HashMap<String, ResumeTokenRecord>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CredentialAuthResult {
    InviteOk { invite_id: String },
    InviteExpired,
    InviteInvalid,
    TrustedOk { device_key_id: String },
    TrustRevoked,
    ResumeOk { resume_id: String },
    ResumeExpired,
    ResumeRevoked,
}

#[derive(Debug, Clone)]
pub struct RegisteredHost {
    pub conn_id: ConnId,
    pub _device_id: String,
    pub device_name: String,
    pub password_hash: String,
    pub capabilities: HostCapabilities,
    pub tx: OutboundTx,
    pub credentials: Arc<Mutex<HostCredentials>>,
}

pub fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

pub fn sha256_hex(secret: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(secret.as_bytes());
    hex::encode(hasher.finalize())
}

fn ct_eq_hex(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in ab.iter().zip(bb.iter()) {
        diff |= x.to_ascii_lowercase() ^ y.to_ascii_lowercase();
    }
    diff == 0
}

impl RegisteredHost {
    pub fn sync_credentials(
        &self,
        invites: Vec<InviteTokenRecord>,
        trusted_devices: Vec<TrustedDeviceRecord>,
        resumes: Vec<ResumeTokenRecord>,
    ) {
        let mut guard = self.credentials.lock().unwrap_or_else(|e| e.into_inner());
        guard.invites = invites
            .into_iter()
            .map(|r| (r.token_id.clone(), r))
            .collect();
        guard.trusted_devices = trusted_devices
            .into_iter()
            .map(|r| (r.device_key_id.clone(), r))
            .collect();
        guard.resumes = resumes
            .into_iter()
            .map(|r| (r.resume_id.clone(), r))
            .collect();
    }

    /// Atomically verifies an invite token (`<token_id>.<secret>`) against this host's synced invites.
    /// Removes expired or single-use invites immediately to prevent replay (PRIV-03).
    pub fn verify_and_consume_invite(&self, raw_token: &str, now_ms: u64) -> CredentialAuthResult {
        let Some((token_id, secret)) = raw_token.trim().split_once('.') else {
            return CredentialAuthResult::InviteInvalid;
        };
        if token_id.is_empty() || secret.len() < 8 {
            return CredentialAuthResult::InviteInvalid;
        }
        let mut guard = self.credentials.lock().unwrap_or_else(|e| e.into_inner());
        let Some(rec) = guard.invites.get(token_id).cloned() else {
            return CredentialAuthResult::InviteInvalid;
        };
        if now_ms > rec.expires_at_ms {
            guard.invites.remove(token_id);
            return CredentialAuthResult::InviteExpired;
        }
        let actual = sha256_hex(secret);
        if !ct_eq_hex(&actual, &rec.secret_hash) {
            return CredentialAuthResult::InviteInvalid;
        }
        if rec.single_use {
            guard.invites.remove(token_id);
        }
        CredentialAuthResult::InviteOk {
            invite_id: token_id.to_string(),
        }
    }

    /// Verifies a revocable trusted-device credential (`<device_key_id>.<secret>`) (PRIV-04).
    pub fn verify_trust_token(&self, raw_token: &str) -> CredentialAuthResult {
        let Some((key_id, secret)) = raw_token.trim().split_once('.') else {
            return CredentialAuthResult::TrustRevoked;
        };
        if key_id.is_empty() || secret.len() < 8 {
            return CredentialAuthResult::TrustRevoked;
        }
        let guard = self.credentials.lock().unwrap_or_else(|e| e.into_inner());
        let Some(rec) = guard.trusted_devices.get(key_id) else {
            return CredentialAuthResult::TrustRevoked;
        };
        let actual = sha256_hex(secret);
        if !ct_eq_hex(&actual, &rec.secret_hash) {
            return CredentialAuthResult::TrustRevoked;
        }
        CredentialAuthResult::TrustedOk {
            device_key_id: key_id.to_string(),
        }
    }

    /// Verifies a short-lived session resume token (`<resume_id>.<secret>`) bound to this host
    /// and optionally to `client_device_id` (RL-04 / RL-05).
    pub fn verify_resume_token(
        &self,
        raw_token: &str,
        client_device_id: Option<&str>,
        now_ms: u64,
    ) -> CredentialAuthResult {
        let Some((resume_id, secret)) = raw_token.trim().split_once('.') else {
            return CredentialAuthResult::ResumeRevoked;
        };
        if resume_id.is_empty() || secret.len() < 16 {
            return CredentialAuthResult::ResumeRevoked;
        }
        let mut guard = self.credentials.lock().unwrap_or_else(|e| e.into_inner());
        let Some(rec) = guard.resumes.get(resume_id).cloned() else {
            return CredentialAuthResult::ResumeRevoked;
        };
        if now_ms > rec.expires_at_ms {
            guard.resumes.remove(resume_id);
            return CredentialAuthResult::ResumeExpired;
        }
        if let Some(bound_dev) = rec.client_device_id.as_deref().filter(|s| !s.trim().is_empty()) {
            let provided = client_device_id.map(str::trim).unwrap_or("");
            if provided != bound_dev {
                return CredentialAuthResult::ResumeRevoked;
            }
        }
        let actual = sha256_hex(secret);
        if !ct_eq_hex(&actual, &rec.secret_hash) {
            return CredentialAuthResult::ResumeRevoked;
        }
        CredentialAuthResult::ResumeOk {
            resume_id: resume_id.to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ActiveSession {
    pub session_id: String,
    pub host_conn_id: ConnId,
    pub host_tx: OutboundTx,
    pub client_conn_id: ConnId,
    pub client_tx: OutboundTx,
}

#[derive(Debug, Clone)]
struct AuthFailureWindow {
    failures: u32,
    window_start: Instant,
    banned_until: Option<Instant>,
}

pub struct AppState {
    pub config: ServerConfig,
    /// Online hosts keyed by `device_id`.
    pub hosts: DashMap<String, RegisteredHost>,
    /// Active WebRTC signaling sessions keyed by `session_id`.
    pub sessions: DashMap<String, ActiveSession>,
    /// Per-IP brute-force protection table.
    auth_limits: DashMap<IpAddr, AuthFailureWindow>,
}

impl AppState {
    pub fn new(config: ServerConfig) -> Self {
        Self {
            config,
            hosts: DashMap::new(),
            sessions: DashMap::new(),
            auth_limits: DashMap::new(),
        }
    }

    pub fn check_server_token(&self, provided: Option<&str>) -> bool {
        match &self.config.server_token {
            None => true,
            Some(expected) if expected.is_empty() => true,
            Some(expected) => provided == Some(expected.as_str()),
        }
    }

    pub fn is_ip_rate_limited(&self, ip: IpAddr) -> bool {
        if let Some(entry) = self.auth_limits.get(&ip) {
            if let Some(until) = entry.banned_until {
                if Instant::now() < until {
                    return true;
                }
            }
        }
        false
    }

    pub fn record_auth_failure(&self, ip: IpAddr) {
        const WINDOW: Duration = Duration::from_secs(60);
        const MAX_FAILURES: u32 = 5;
        const BAN_DURATION: Duration = Duration::from_secs(300);

        let now = Instant::now();
        let mut entry = self.auth_limits.entry(ip).or_insert(AuthFailureWindow {
            failures: 0,
            window_start: now,
            banned_until: None,
        });

        if now.duration_since(entry.window_start) > WINDOW {
            entry.failures = 1;
            entry.window_start = now;
            entry.banned_until = None;
        } else {
            entry.failures += 1;
            if entry.failures >= MAX_FAILURES {
                entry.banned_until = Some(now + BAN_DURATION);
            }
        }
    }

    pub fn clear_auth_failures(&self, ip: IpAddr) {
        self.auth_limits.remove(&ip);
    }

    /// Clean up any host registration or active sessions owned by `conn_id`.
    pub fn cleanup_connection(&self, conn_id: ConnId, owned_device_id: Option<&str>) {
        if let Some(dev_id) = owned_device_id {
            self.hosts.remove_if(dev_id, |_, h| h.conn_id == conn_id);
        }

        let affected: Vec<String> = self
            .sessions
            .iter()
            .filter(|s| s.host_conn_id == conn_id || s.client_conn_id == conn_id)
            .map(|s| s.session_id.clone())
            .collect();

        for sid in affected {
            if let Some((_, sess)) = self.sessions.remove(&sid) {
                let peer_tx = if sess.host_conn_id == conn_id {
                    &sess.client_tx
                } else {
                    &sess.host_tx
                };
                let _ = peer_tx.send(SignalMessage::SessionEnd {
                    session_id: sid,
                    reason: "peer_disconnected".to_string(),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_host() -> RegisteredHost {
        let (tx, _rx) = mpsc::unbounded_channel();
        RegisteredHost {
            conn_id: 1,
            _device_id: "pc-test".into(),
            device_name: "TestPC".into(),
            password_hash: "".into(),
            capabilities: HostCapabilities {
                os: "windows".into(),
                encoders: vec![],
                has_audio: true,
                uac_supported: true,
                width: 1920,
                height: 1080,
            },
            tx,
            credentials: Arc::new(Mutex::new(HostCredentials::default())),
        }
    }

    #[test]
    fn single_use_invite_expires_and_cannot_be_replayed() {
        let host = dummy_host();
        let secret = "SuperSecretInvite1234";
        let hash = sha256_hex(secret);
        host.sync_credentials(
            vec![
                InviteTokenRecord {
                    token_id: "inv1".into(),
                    secret_hash: hash.clone(),
                    expires_at_ms: 10_000,
                    single_use: true,
                },
                InviteTokenRecord {
                    token_id: "inv2".into(),
                    secret_hash: hash,
                    expires_at_ms: 5_000,
                    single_use: false,
                },
            ],
            vec![],
            vec![],
        );

        // Wrong secret fails
        assert_eq!(
            host.verify_and_consume_invite("inv1.WrongSecret123", 1_000),
            CredentialAuthResult::InviteInvalid
        );
        // Valid single-use succeeds once
        assert_eq!(
            host.verify_and_consume_invite(&format!("inv1.{}", secret), 1_000),
            CredentialAuthResult::InviteOk {
                invite_id: "inv1".into()
            }
        );
        // Replay fails immediately
        assert_eq!(
            host.verify_and_consume_invite(&format!("inv1.{}", secret), 1_001),
            CredentialAuthResult::InviteInvalid
        );
        // Expired invite fails with InviteExpired
        assert_eq!(
            host.verify_and_consume_invite(&format!("inv2.{}", secret), 6_000),
            CredentialAuthResult::InviteExpired
        );
    }

    #[test]
    fn trusted_device_token_revocation_blocks_immediately() {
        let host = dummy_host();
        let secret = "TrustedDeviceSecret9876";
        let hash = sha256_hex(secret);
        host.sync_credentials(
            vec![],
            vec![TrustedDeviceRecord {
                device_key_id: "td1".into(),
                secret_hash: hash,
            }],
            vec![],
        );
        assert_eq!(
            host.verify_trust_token(&format!("td1.{}", secret)),
            CredentialAuthResult::TrustedOk {
                device_key_id: "td1".into()
            }
        );
        // Revoke by syncing empty list
        host.sync_credentials(vec![], vec![], vec![]);
        assert_eq!(
            host.verify_trust_token(&format!("td1.{}", secret)),
            CredentialAuthResult::TrustRevoked
        );
    }

    #[test]
    fn resume_token_device_binding_expiry_and_revocation() {
        let host = dummy_host();
        let secret = "HighEntropyResumeSecret_0123456789";
        let hash = sha256_hex(secret);
        host.sync_credentials(
            vec![],
            vec![],
            vec![ResumeTokenRecord {
                resume_id: "res_abc".into(),
                secret_hash: hash,
                expires_at_ms: 10_000,
                client_device_id: Some("cli-dev-1".into()),
            }],
        );

        // Wrong client device fails
        assert_eq!(
            host.verify_resume_token(&format!("res_abc.{}", secret), Some("cli-dev-other"), 5_000),
            CredentialAuthResult::ResumeRevoked
        );
        // Correct device within window succeeds
        assert_eq!(
            host.verify_resume_token(&format!("res_abc.{}", secret), Some("cli-dev-1"), 5_000),
            CredentialAuthResult::ResumeOk {
                resume_id: "res_abc".into()
            }
        );
        // Expired returns ResumeExpired
        assert_eq!(
            host.verify_resume_token(&format!("res_abc.{}", secret), Some("cli-dev-1"), 12_000),
            CredentialAuthResult::ResumeExpired
        );
        // Subsequent call after eviction returns ResumeRevoked
        assert_eq!(
            host.verify_resume_token(&format!("res_abc.{}", secret), Some("cli-dev-1"), 12_001),
            CredentialAuthResult::ResumeRevoked
        );
    }
}
