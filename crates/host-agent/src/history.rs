use litedesk_protocol::{SessionPermissions, SessionRole};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tracing::warn;

const MAX_HISTORY_ENTRIES: usize = 100;

/// Local session audit metadata stored on the host (HIST-01).
/// Strictly metadata-only: NEVER stores screen frames, audio, clipboard text, file contents, or passwords.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionHistoryEntry {
    pub id: String,
    pub peer_name: String,
    pub peer_platform: String,
    pub auth_method: String,
    pub role: SessionRole,
    pub permissions: SessionPermissions,
    pub started_at_ms: u64,
    pub ended_at_ms: u64,
    pub duration_secs: u64,
    /// One of: ended_by_client, ended_by_host, rejected, approval_timeout, trust_revoked, network_lost, failed.
    pub outcome: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure_reason: Option<String>,
}

pub struct SessionHistoryStore {
    path: PathBuf,
    entries: Vec<SessionHistoryEntry>,
}

impl SessionHistoryStore {
    pub fn load(base_dir: &Path) -> Self {
        let path = base_dir.join("host-session-history.json");
        let entries = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<Vec<SessionHistoryEntry>>(&raw).ok())
            .unwrap_or_default();
        Self { path, entries }
    }

    pub fn record(&mut self, entry: SessionHistoryEntry) {
        self.entries.insert(0, entry);
        if self.entries.len() > MAX_HISTORY_ENTRIES {
            self.entries.truncate(MAX_HISTORY_ENTRIES);
        }
        self.save();
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.save();
    }

    pub fn recent(&self, limit: usize) -> Vec<SessionHistoryEntry> {
        self.entries.iter().take(limit).cloned().collect()
    }

    fn save(&self) {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        let Ok(raw) = serde_json::to_string_pretty(&self.entries) else {
            return;
        };
        let tmp = self.path.with_extension("json.tmp");
        if std::fs::write(&tmp, &raw).is_ok() {
            if std::fs::rename(&tmp, &self.path).is_err() {
                if let Err(e) = std::fs::write(&self.path, &raw) {
                    warn!(error = %e, "Failed to persist host-session-history.json");
                }
                let _ = std::fs::remove_file(&tmp);
            }
        } else if let Err(e) = std::fs::write(&self.path, &raw) {
            warn!(error = %e, "Failed to write host-session-history.json");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_history_record_cap_and_clear() {
        let dir = std::env::temp_dir().join(format!("litedesk_hist_test_{}", uuid::Uuid::new_v4()));
        let _ = std::fs::create_dir_all(&dir);
        let mut store = SessionHistoryStore::load(&dir);

        for i in 0..5 {
            store.record(SessionHistoryEntry {
                id: format!("h_{i}"),
                peer_name: format!("Phone-{i}"),
                peer_platform: "android".into(),
                auth_method: "invite".into(),
                role: SessionRole::Viewer,
                permissions: SessionPermissions::view_only(),
                started_at_ms: 1000 + i * 1000,
                ended_at_ms: 2000 + i * 1000,
                duration_secs: 1,
                outcome: "ended_by_client".into(),
                failure_reason: None,
            });
        }
        assert_eq!(store.recent(3).len(), 3);
        assert_eq!(store.recent(1)[0].id, "h_4");

        // Reload from disk
        let reloaded = SessionHistoryStore::load(&dir);
        assert_eq!(reloaded.recent(10).len(), 5);

        store.clear();
        let reloaded_empty = SessionHistoryStore::load(&dir);
        assert!(reloaded_empty.recent(10).is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
