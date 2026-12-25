use litedesk_protocol::{
    InviteTokenRecord, ResumeTokenRecord, SessionPermissions, SessionRole, SignalMessage,
    TrustedDeviceRecord,
};
use rand_core::{OsRng, RngCore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::host_ipc::{now_unix_ms, ActiveInviteDto, TrustedDeviceDto};
use crate::input::{MAX_RESUME_WINDOW_SECS, MIN_RESUME_WINDOW_SECS};

const TOKEN_ALPHABET: &[u8] = b"abcdefghijkmnopqrstuvwxyzABCDEFGHJKLMNPQRSTUVWXYZ23456789";

fn random_token(len: usize) -> String {
    let mut bytes = vec![0u8; len];
    OsRng.fill_bytes(&mut bytes);
    bytes
        .into_iter()
        .map(|b| TOKEN_ALPHABET[(b as usize) % TOKEN_ALPHABET.len()] as char)
        .collect()
}

pub fn sha256_hex(secret: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(secret.as_bytes());
    hex::encode(hasher.finalize())
}

fn default_role_viewer() -> SessionRole {
    SessionRole::Viewer
}

/// Sanitizes permissions bound to a trusted device (AUTH-06).
/// A viewer-trusted device NEVER holds mouse/keyboard/admin or unattended privileges.
pub fn sanitize_trusted_binding(
    role: SessionRole,
    mut permissions: SessionPermissions,
    mut unattended_allowed: bool,
) -> (SessionRole, SessionPermissions, bool) {
    permissions.view = true;
    if role == SessionRole::Viewer {
        permissions.mouse = false;
        permissions.keyboard = false;
        permissions.admin = false;
        unattended_allowed = false;
    }
    (role, permissions, unattended_allowed)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredInvite {
    pub invite_id: String,
    pub label: String,
    /// Local host copy for QR / invite link display; NEVER sent to signaling server.
    pub secret: String,
    pub secret_hash: String,
    pub role: SessionRole,
    pub permissions: SessionPermissions,
    pub created_at_ms: u64,
    pub expires_at_ms: u64,
    pub single_use: bool,
    #[serde(default)]
    pub used_count: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredTrustedDevice {
    pub device_key_id: String,
    pub name: String,
    pub client_platform: String,
    #[serde(default)]
    pub client_device_id: Option<String>,
    pub secret_hash: String,
    pub created_at_ms: u64,
    pub last_used_at_ms: u64,
    /// AUTH-06: Bound access role for this trusted device.
    /// Legacy records without this field default strictly to Viewer (least privilege).
    #[serde(default = "default_role_viewer")]
    pub allowed_role: SessionRole,
    /// AUTH-06: Bound permissions for this trusted device.
    /// Legacy records without this field default strictly to view-only.
    #[serde(default = "SessionPermissions::view_only")]
    pub allowed_permissions: SessionPermissions,
    /// AUTH-06 #3: Only devices explicitly marked unattended may use full unattended
    /// privileges (including admin/UAC) when `requireApproval` is off.
    #[serde(default)]
    pub unattended_allowed: bool,
}

/// RL-04: Memory-only short-lived session recovery grant.
/// NEVER persisted to disk, NEVER written to runtime-state JSON, NEVER logged with raw secret.
#[derive(Debug, Clone)]
pub struct ActiveResumeRecord {
    pub resume_id: String,
    pub secret_hash: String,
    pub original_session_id: String,
    pub active_session_id: String,
    pub client_name: String,
    pub client_platform: String,
    pub auth_method: String,
    pub client_device_id: Option<String>,
    pub trusted_device_id: Option<String>,
    pub role: SessionRole,
    pub permissions: SessionPermissions,
    pub expires_at_ms: u64,
    pub window_secs: u64,
}

pub struct CredentialStore {
    invites_path: PathBuf,
    trusted_path: PathBuf,
    invites: Vec<StoredInvite>,
    trusted: Vec<StoredTrustedDevice>,
    /// RL-04: In-memory only active session resume records keyed by `resume_id`.
    resumes: HashMap<String, ActiveResumeRecord>,
}

impl CredentialStore {
    pub fn load(base_dir: &Path) -> Self {
        let invites_path = base_dir.join("host-invites.json");
        let trusted_path = base_dir.join("host-trusted-devices.json");
        let invites = std::fs::read_to_string(&invites_path)
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<StoredInvite>>(&s).ok())
            .unwrap_or_default();
        let trusted = std::fs::read_to_string(&trusted_path)
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<StoredTrustedDevice>>(&s).ok())
            .unwrap_or_default();
        let mut store = Self {
            invites_path,
            trusted_path,
            invites,
            trusted,
            resumes: HashMap::new(),
        };
        store.prune_expired();
        store
    }

    fn save_invites(&self) {
        if let Some(parent) = self.invites_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(raw) = serde_json::to_string_pretty(&self.invites) {
            let _ = std::fs::write(&self.invites_path, raw);
        }
    }

    fn save_trusted(&self) {
        if let Some(parent) = self.trusted_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(raw) = serde_json::to_string_pretty(&self.trusted) {
            let _ = std::fs::write(&self.trusted_path, raw);
        }
    }

    pub fn prune_expired(&mut self) -> bool {
        let now = now_unix_ms();
        let before_inv = self.invites.len();
        self.invites.retain(|inv| inv.expires_at_ms > now);
        let inv_changed = self.invites.len() != before_inv;
        if inv_changed {
            self.save_invites();
        }
        let before_res = self.resumes.len();
        self.resumes.retain(|_, r| r.expires_at_ms > now);
        let res_changed = self.resumes.len() != before_res;
        inv_changed || res_changed
    }

    pub fn create_invite(
        &mut self,
        label: String,
        role: SessionRole,
        mut permissions: SessionPermissions,
        ttl_secs: u64,
        single_use: bool,
    ) -> StoredInvite {
        self.prune_expired();
        permissions.view = true;
        if role == SessionRole::Viewer {
            permissions.mouse = false;
            permissions.keyboard = false;
            permissions.admin = false;
        }
        let now = now_unix_ms();
        let ttl_clamped = ttl_secs.clamp(60, 24 * 3600);
        let invite_id = format!("inv_{}", random_token(8));
        let secret = random_token(22);
        let secret_hash = sha256_hex(&secret);
        let clean_label = label.trim().to_string();
        let inv = StoredInvite {
            invite_id,
            label: if clean_label.is_empty() {
                if role == SessionRole::Viewer {
                    "临时观看邀请".to_string()
                } else {
                    "临时协助邀请".to_string()
                }
            } else {
                clean_label
            },
            secret,
            secret_hash,
            role,
            permissions,
            created_at_ms: now,
            expires_at_ms: now + ttl_clamped * 1000,
            single_use,
            used_count: 0,
        };
        self.invites.insert(0, inv.clone());
        self.invites.truncate(20);
        self.save_invites();
        inv
    }

    pub fn revoke_invite(&mut self, invite_id: &str) -> bool {
        let before = self.invites.len();
        self.invites.retain(|i| i.invite_id != invite_id);
        let changed = self.invites.len() != before;
        if changed {
            self.save_invites();
        }
        changed
    }

    pub fn consume_invite(&mut self, invite_id: &str) -> Option<StoredInvite> {
        let idx = self.invites.iter().position(|i| i.invite_id == invite_id)?;
        let inv = self.invites[idx].clone();
        if inv.single_use {
            self.invites.remove(idx);
        } else {
            self.invites[idx].used_count = self.invites[idx].used_count.saturating_add(1);
        }
        self.save_invites();
        Some(inv)
    }

    pub fn create_trusted_device(
        &mut self,
        name: String,
        client_platform: String,
        client_device_id: Option<String>,
        allowed_role: SessionRole,
        allowed_permissions: SessionPermissions,
        unattended_allowed: bool,
    ) -> (StoredTrustedDevice, String) {
        let now = now_unix_ms();
        if let Some(cid) = client_device_id.as_deref().filter(|s| !s.trim().is_empty()) {
            self.trusted
                .retain(|d| d.client_device_id.as_deref() != Some(cid));
        }
        let (clean_role, clean_perms, clean_unattended) =
            sanitize_trusted_binding(allowed_role, allowed_permissions, unattended_allowed);
        let device_key_id = format!("td_{}", random_token(8));
        let secret = random_token(26);
        let full_token = format!("{}.{}", device_key_id, secret);
        let rec = StoredTrustedDevice {
            device_key_id,
            name: if name.trim().is_empty() {
                "已信任设备".to_string()
            } else {
                name.trim().to_string()
            },
            client_platform,
            client_device_id,
            secret_hash: sha256_hex(&secret),
            created_at_ms: now,
            last_used_at_ms: now,
            allowed_role: clean_role,
            allowed_permissions: clean_perms,
            unattended_allowed: clean_unattended,
        };
        self.trusted.insert(0, rec.clone());
        self.trusted.truncate(50);
        self.save_trusted();
        (rec, full_token)
    }

    pub fn get_trusted_device(&self, device_key_id: &str) -> Option<&StoredTrustedDevice> {
        self.trusted.iter().find(|d| d.device_key_id == device_key_id)
    }

    pub fn touch_trusted_device(&mut self, device_key_id: &str) -> Option<StoredTrustedDevice> {
        let dev = self
            .trusted
            .iter_mut()
            .find(|d| d.device_key_id == device_key_id)?;
        dev.last_used_at_ms = now_unix_ms();
        let out = dev.clone();
        self.save_trusted();
        Some(out)
    }

    pub fn rename_trusted_device(&mut self, device_key_id: &str, new_name: &str) -> bool {
        let trimmed = new_name.trim();
        if trimmed.is_empty() {
            return false;
        }
        let Some(dev) = self
            .trusted
            .iter_mut()
            .find(|d| d.device_key_id == device_key_id)
        else {
            return false;
        };
        dev.name = trimmed.chars().take(40).collect();
        self.save_trusted();
        true
    }

    pub fn update_trusted_device_policy(
        &mut self,
        device_key_id: &str,
        allowed_role: SessionRole,
        allowed_permissions: SessionPermissions,
        unattended_allowed: bool,
    ) -> Option<StoredTrustedDevice> {
        let (clean_role, clean_perms, clean_unattended) =
            sanitize_trusted_binding(allowed_role, allowed_permissions, unattended_allowed);
        let dev = self
            .trusted
            .iter_mut()
            .find(|d| d.device_key_id == device_key_id)?;
        dev.allowed_role = clean_role;
        dev.allowed_permissions = clean_perms;
        dev.unattended_allowed = clean_unattended;
        let out = dev.clone();
        self.save_trusted();
        Some(out)
    }

    pub fn remove_trusted_device(&mut self, device_key_id: &str) -> bool {
        let before = self.trusted.len();
        self.trusted.retain(|d| d.device_key_id != device_key_id);
        let changed = self.trusted.len() != before;
        if changed {
            self.save_trusted();
        }
        self.revoke_resumes_for_trusted_device(device_key_id);
        changed
    }

    /// RL-04: Issue a high-entropy memory-only resume credential bound to `(session, client_device_id, role, permissions)`.
    /// Returns `(resume_id, full_token, expires_at_ms, clamped_window_secs)`.
    #[allow(clippy::too_many_arguments)]
    pub fn issue_resume_token(
        &mut self,
        session_id: String,
        client_name: String,
        client_platform: String,
        auth_method: String,
        client_device_id: Option<String>,
        trusted_device_id: Option<String>,
        role: SessionRole,
        permissions: SessionPermissions,
        window_secs: u64,
    ) -> (String, String, u64, u64) {
        self.prune_expired();
        // Remove any stale resume record previously bound to this same active session_id.
        self.resumes
            .retain(|_, r| r.active_session_id != session_id);
        let clamped_window = window_secs.clamp(MIN_RESUME_WINDOW_SECS, MAX_RESUME_WINDOW_SECS);
        let now = now_unix_ms();
        let expires_at_ms = now + clamped_window * 1000;
        let resume_id = format!("res_{}", random_token(8));
        let secret = random_token(32);
        let full_token = format!("{}.{}", resume_id, secret);
        let rec = ActiveResumeRecord {
            resume_id: resume_id.clone(),
            secret_hash: sha256_hex(&secret),
            original_session_id: session_id.clone(),
            active_session_id: session_id,
            client_name,
            client_platform,
            auth_method,
            client_device_id,
            trusted_device_id,
            role,
            permissions,
            expires_at_ms,
            window_secs: clamped_window,
        };
        self.resumes.insert(resume_id.clone(), rec);
        (resume_id, full_token, expires_at_ms, clamped_window)
    }

    /// Rotate an active session's resume token when less than half its window remains while connected,
    /// ensuring continuous sessions maintain a fresh post-disconnect recovery window without storing plaintext secrets.
    pub fn rotate_resume_if_near_expiry(
        &mut self,
        session_id: &str,
        window_secs: u64,
    ) -> Option<(String, String, u64, u64)> {
        let now = now_unix_ms();
        let clamped_window = window_secs.clamp(MIN_RESUME_WINDOW_SECS, MAX_RESUME_WINDOW_SECS);
        let existing = self
            .resumes
            .values()
            .find(|r| r.active_session_id == session_id)?
            .clone();
        let remaining_ms = existing.expires_at_ms.saturating_sub(now);
        if remaining_ms > (clamped_window * 1000) / 2 {
            return None;
        }
        let old_id = existing.resume_id.clone();
        self.resumes.remove(&old_id);
        let expires_at_ms = now + clamped_window * 1000;
        let new_resume_id = format!("res_{}", random_token(8));
        let secret = random_token(32);
        let full_token = format!("{}.{}", new_resume_id, secret);
        let next = ActiveResumeRecord {
            resume_id: new_resume_id.clone(),
            secret_hash: sha256_hex(&secret),
            expires_at_ms,
            window_secs: clamped_window,
            ..existing
        };
        self.resumes.insert(new_resume_id.clone(), next);
        Some((new_resume_id, full_token, expires_at_ms, clamped_window))
    }

    pub fn lookup_resume(&self, resume_id: &str, now_ms: u64) -> Option<ActiveResumeRecord> {
        let rec = self.resumes.get(resume_id)?;
        if now_ms > rec.expires_at_ms {
            return None;
        }
        Some(rec.clone())
    }

    /// Rebind an active resume record to a newly resumed WebRTC `session_id` and its effective (non-escalated) scope.
    pub fn rebind_resume_session(
        &mut self,
        resume_id: &str,
        new_session_id: String,
        effective_role: SessionRole,
        effective_permissions: SessionPermissions,
    ) -> Option<ActiveResumeRecord> {
        let rec = self.resumes.get_mut(resume_id)?;
        rec.active_session_id = new_session_id;
        rec.role = effective_role;
        rec.permissions = effective_permissions;
        Some(rec.clone())
    }

    pub fn update_resume_scope_for_session(
        &mut self,
        session_id: &str,
        role: SessionRole,
        permissions: SessionPermissions,
    ) -> bool {
        let mut updated = false;
        for rec in self.resumes.values_mut() {
            if rec.active_session_id == session_id {
                rec.role = role;
                rec.permissions = permissions;
                updated = true;
            }
        }
        updated
    }

    pub fn revoke_resume_for_session(&mut self, session_id: &str) -> bool {
        let before = self.resumes.len();
        self.resumes.retain(|_, r| {
            r.active_session_id != session_id && r.original_session_id != session_id
        });
        self.resumes.len() != before
    }

    pub fn revoke_resumes_for_trusted_device(&mut self, device_key_id: &str) -> bool {
        let before = self.resumes.len();
        self.resumes
            .retain(|_, r| r.trusted_device_id.as_deref() != Some(device_key_id));
        self.resumes.len() != before
    }

    pub fn revoke_resumes_for_client_device(&mut self, client_device_id: &str) -> bool {
        let before = self.resumes.len();
        self.resumes
            .retain(|_, r| r.client_device_id.as_deref() != Some(client_device_id));
        self.resumes.len() != before
    }

    pub fn revoke_all_resumes(&mut self) -> bool {
        if self.resumes.is_empty() {
            return false;
        }
        self.resumes.clear();
        true
    }

    pub fn to_sync_message(&self) -> SignalMessage {
        let now = now_unix_ms();
        let invites = self
            .invites
            .iter()
            .filter(|i| i.expires_at_ms > now)
            .map(|i| InviteTokenRecord {
                token_id: i.invite_id.clone(),
                secret_hash: i.secret_hash.clone(),
                expires_at_ms: i.expires_at_ms,
                single_use: i.single_use,
            })
            .collect();
        let trusted_devices = self
            .trusted
            .iter()
            .map(|d| TrustedDeviceRecord {
                device_key_id: d.device_key_id.clone(),
                secret_hash: d.secret_hash.clone(),
            })
            .collect();
        let resumes = self
            .resumes
            .values()
            .filter(|r| r.expires_at_ms > now)
            .map(|r| ResumeTokenRecord {
                resume_id: r.resume_id.clone(),
                secret_hash: r.secret_hash.clone(),
                expires_at_ms: r.expires_at_ms,
                client_device_id: r.client_device_id.clone(),
            })
            .collect();
        SignalMessage::HostSyncCredentials {
            invites,
            trusted_devices,
            resumes,
        }
    }

    pub fn active_invite_dtos(&self) -> Vec<ActiveInviteDto> {
        let now = now_unix_ms();
        self.invites
            .iter()
            .filter(|i| i.expires_at_ms > now)
            .map(|i| ActiveInviteDto {
                invite_id: i.invite_id.clone(),
                invite_token: format!("{}.{}", i.invite_id, i.secret),
                label: i.label.clone(),
                role: i.role,
                permissions: i.permissions,
                created_at_ms: i.created_at_ms,
                expires_at_ms: i.expires_at_ms,
                single_use: i.single_use,
                used_count: i.used_count,
            })
            .collect()
    }

    pub fn trusted_device_dtos(&self) -> Vec<TrustedDeviceDto> {
        self.trusted
            .iter()
            .map(|d| TrustedDeviceDto {
                device_key_id: d.device_key_id.clone(),
                name: d.name.clone(),
                client_platform: d.client_platform.clone(),
                created_at_ms: d.created_at_ms,
                last_used_at_ms: d.last_used_at_ms,
                allowed_role: d.allowed_role,
                allowed_permissions: d.allowed_permissions,
                unattended_allowed: d.unattended_allowed,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invite_trusted_device_bindings_and_resume_lifecycle() {
        let tmp = std::env::temp_dir().join(format!("litedesk_cred_test_{}", now_unix_ms()));
        let _ = std::fs::create_dir_all(&tmp);
        let mut store = CredentialStore::load(&tmp);

        let inv = store.create_invite(
            "帮同事看报障".into(),
            SessionRole::Viewer,
            SessionPermissions::standard_control(),
            600,
            true,
        );
        // Viewer invite sanitizes mouse/keyboard/admin to false
        assert!(!inv.permissions.mouse);
        assert!(!inv.permissions.keyboard);
        assert!(!inv.permissions.clipboard);
        assert!(!inv.permissions.audio);
        assert!(!inv.permissions.file_transfer);
        assert_eq!(store.active_invite_dtos().len(), 1);

        // Consuming single-use removes it
        let consumed = store.consume_invite(&inv.invite_id).unwrap();
        assert_eq!(consumed.label, "帮同事看报障");
        assert!(store.active_invite_dtos().is_empty());

        // AUTH-06: Trusted device bound to Viewer cannot retain mouse/keyboard/unattended
        let (td, full_tok) = store.create_trusted_device(
            "我的手机".into(),
            "android".into(),
            Some("dev-123".into()),
            SessionRole::Viewer,
            SessionPermissions::full_unattended(),
            true,
        );
        assert!(full_tok.starts_with(&format!("{}.", td.device_key_id)));
        assert_eq!(td.allowed_role, SessionRole::Viewer);
        assert!(!td.allowed_permissions.mouse);
        assert!(!td.allowed_permissions.keyboard);
        assert!(!td.allowed_permissions.admin);
        assert!(!td.unattended_allowed);

        // Upgrade trusted device policy explicitly to Controller + unattended
        let updated = store
            .update_trusted_device_policy(
                &td.device_key_id,
                SessionRole::Controller,
                SessionPermissions::standard_control(),
                true,
            )
            .unwrap();
        assert_eq!(updated.allowed_role, SessionRole::Controller);
        assert!(updated.allowed_permissions.mouse);
        assert!(updated.unattended_allowed);

        assert!(store.rename_trusted_device(&td.device_key_id, "主力手机"));
        let dto = &store.trusted_device_dtos()[0];
        assert_eq!(dto.name, "主力手机");
        assert_eq!(dto.allowed_role, SessionRole::Controller);
        assert!(dto.unattended_allowed);

        // RL-04: Issue memory-only resume token, verify hash-only sync, rebind, and revocation on trust removal
        let (res_id, res_tok, exp_ms, win_s) = store.issue_resume_token(
            "sess-1".into(),
            "主力手机".into(),
            "android".into(),
            "invite".into(),
            Some("dev-123".into()),
            Some(td.device_key_id.clone()),
            SessionRole::Controller,
            SessionPermissions::standard_control(),
            240,
        );
        assert!(res_tok.starts_with(&format!("{}.", res_id)));
        assert_eq!(win_s, 240);
        assert!(exp_ms > now_unix_ms());

        // Sync message carries ONLY SHA-256 hash, never raw secret
        if let SignalMessage::HostSyncCredentials { resumes, .. } = store.to_sync_message() {
            assert_eq!(resumes.len(), 1);
            assert_eq!(resumes[0].resume_id, res_id);
            assert_ne!(resumes[0].secret_hash, res_tok);
            assert_eq!(resumes[0].client_device_id.as_deref(), Some("dev-123"));
        } else {
            panic!("expected HostSyncCredentials");
        }

        // Rebind to new session ID during recovery
        let rebound = store
            .rebind_resume_session(
                &res_id,
                "sess-2".into(),
                SessionRole::Controller,
                SessionPermissions::standard_control(),
            )
            .unwrap();
        assert_eq!(rebound.original_session_id, "sess-1");
        assert_eq!(rebound.active_session_id, "sess-2");

        // Removing trusted device immediately revokes its resume token too!
        assert!(store.remove_trusted_device(&td.device_key_id));
        assert!(store.trusted_device_dtos().is_empty());
        assert!(store.lookup_resume(&res_id, now_unix_ms()).is_none());

        // Verify resume tokens are NEVER persisted to disk
        let reloaded = CredentialStore::load(&tmp);
        assert!(reloaded.lookup_resume(&res_id, now_unix_ms()).is_none());

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
