use anyhow::{anyhow, Context, Result};
use bytes::Bytes;
use litedesk_protocol::{
    ConflictPolicy, FileChunkFrame, FileMessage, SessionPermissions, SharedItemInfo,
    FILE_CHUNK_SIZE,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::SeekFrom;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;
use tokio::fs::{File, OpenOptions};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use tokio::sync::{watch, Mutex as AsyncMutex, Notify};
use tracing::{debug, info, warn};
use uuid::Uuid;
use webrtc::data_channel::data_channel_message::DataChannelMessage;
use webrtc::data_channel::RTCDataChannel;

const UPLOAD_ACK_INTERVAL_BYTES: u64 = 256 * 1024;
const DOWNLOAD_MAX_INFLIGHT_BYTES: u64 = 512 * 1024;

/// A single host-approved file or directory exposed for remote download (FILE-01 #1).
/// Never allows whole-disk browsing; clients only reference opaque `entry_id`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HostSharedScopeEntry {
    pub entry_id: String,
    pub path: String,
    pub is_dir: bool,
    pub label: String,
}

/// Host-side persisted file sharing & upload reception scope (`host-file-scope.json`).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct FileScopeConfig {
    /// Directory where remote uploads are stored. Empty disables uploads.
    pub receive_dir: String,
    /// Explicitly approved files or directories available for remote download.
    #[serde(default)]
    pub shared_entries: Vec<HostSharedScopeEntry>,
}

impl Default for FileScopeConfig {
    fn default() -> Self {
        Self {
            receive_dir: default_receive_dir().to_string_lossy().to_string(),
            shared_entries: Vec::new(),
        }
    }
}

pub fn default_receive_dir() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let p = PathBuf::from(profile).join("Downloads").join("LiteDeskReceived");
        return p;
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join("Downloads").join("LiteDeskReceived");
    }
    PathBuf::from("LiteDeskReceived")
}

pub struct FileScopeStore {
    path: PathBuf,
    config: Arc<Mutex<FileScopeConfig>>,
}

impl FileScopeStore {
    pub fn load(base_dir: &Path) -> Self {
        let path = base_dir.join("host-file-scope.json");
        let cfg = std::fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str::<FileScopeConfig>(&raw).ok())
            .unwrap_or_default();
        Self {
            path,
            config: Arc::new(Mutex::new(cfg)),
        }
    }

    pub fn shared(&self) -> Arc<Mutex<FileScopeConfig>> {
        Arc::clone(&self.config)
    }

    pub fn snapshot(&self) -> FileScopeConfig {
        self.config
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn update(&self, receive_dir: String, raw_paths: Vec<String>) -> FileScopeConfig {
        let mut entries = Vec::new();
        let mut seen_canon = std::collections::HashSet::new();
        for raw in raw_paths {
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
            if !seen_canon.insert(key) {
                continue;
            }
            let label = p
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(trimmed)
                .to_string();
            // Stable deterministic ID based on canonical path hash so re-saves keep IDs intact.
            let mut hasher = Sha256::new();
            hasher.update(canon.to_string_lossy().as_bytes());
            let hash = hex::encode(hasher.finalize());
            let entry_id = format!("sh_{}", &hash[..12]);
            entries.push(HostSharedScopeEntry {
                entry_id,
                path: p.to_string_lossy().to_string(),
                is_dir: meta.is_dir(),
                label,
            });
        }

        let next = FileScopeConfig {
            receive_dir: receive_dir.trim().to_string(),
            shared_entries: entries,
        };
        if let Ok(mut guard) = self.config.lock() {
            *guard = next.clone();
        }
        self.save(&next);
        next
    }

    fn save(&self, cfg: &FileScopeConfig) {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = std::fs::create_dir_all(parent);
            }
        }
        if let Ok(raw) = serde_json::to_string_pretty(cfg) {
            let tmp = self.path.with_extension("json.tmp");
            if std::fs::write(&tmp, &raw).is_ok() {
                if std::fs::rename(&tmp, &self.path).is_err() {
                    let _ = std::fs::write(&self.path, &raw);
                    let _ = std::fs::remove_file(&tmp);
                }
            } else {
                let _ = std::fs::write(&self.path, &raw);
            }
        }
    }
}

/// Strictly validates a single filename segment against path traversal and Windows reserved names.
pub fn sanitize_filename(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err(anyhow!("文件名不能为空或为相对路径"));
    }
    if trimmed.len() > 200 {
        return Err(anyhow!("文件名过长"));
    }
    if trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains(':')
        || trimmed.contains('\0')
        || trimmed.contains('*')
        || trimmed.contains('?')
        || trimmed.contains('"')
        || trimmed.contains('<')
        || trimmed.contains('>')
        || trimmed.contains('|')
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err(anyhow!("文件名包含非法字符或路径分隔符"));
    }
    let stem_upper = trimmed
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    const RESERVED: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
        "COM8", "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
    ];
    if RESERVED.contains(&stem_upper.as_str()) {
        return Err(anyhow!("文件名是系统保留名称"));
    }
    Ok(trimmed.to_string())
}

/// Generates a collision-free filename like `report (1).pdf`, `report (2).pdf` (FILE-01 #3).
pub fn suggest_non_conflicting_name(dir: &Path, clean_name: &str) -> String {
    if !dir.join(clean_name).exists() {
        return clean_name.to_string();
    }
    let p = Path::new(clean_name);
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(clean_name);
    let ext = p.extension().and_then(|s| s.to_str());
    for i in 1..=9999 {
        let candidate = match ext {
            Some(e) if !e.is_empty() => format!("{stem} ({i}).{e}"),
            _ => format!("{stem} ({i})"),
        };
        if !dir.join(&candidate).exists() {
            return candidate;
        }
    }
    format!("{stem}_{}", &Uuid::new_v4().simple().to_string()[..6])
}

impl FileScopeConfig {
    pub fn receive_label(&self) -> String {
        if self.receive_dir.trim().is_empty() {
            return "未开启上传接收目录".into();
        }
        Path::new(&self.receive_dir)
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("LiteDeskReceived")
            .to_string()
    }

    pub fn scope_summary(&self) -> String {
        let file_cnt = self.shared_entries.iter().filter(|e| !e.is_dir).count();
        let dir_cnt = self.shared_entries.iter().filter(|e| e.is_dir).count();
        if file_cnt == 0 && dir_cnt == 0 {
            "仅限接收上传（暂未开放可下载文件，默认不开放整盘浏览）".into()
        } else {
            format!(
                "已授权下载：{} 个文件夹、{} 个单文件（绝不开放整盘浏览）",
                dir_cnt, file_cnt
            )
        }
    }

    pub fn list_approved(&self, entry_id: Option<&str>) -> Result<Vec<SharedItemInfo>> {
        match entry_id {
            None => {
                let mut items = Vec::new();
                for e in &self.shared_entries {
                    let p = Path::new(&e.path);
                    let Ok(meta) = std::fs::metadata(p) else {
                        continue;
                    };
                    items.push(SharedItemInfo {
                        entry_id: e.entry_id.clone(),
                        name: e.label.clone(),
                        is_dir: meta.is_dir(),
                        size_bytes: if meta.is_dir() { 0 } else { meta.len() },
                        modified_at_ms: modified_ms(&meta),
                        rel_name: String::new(),
                    });
                }
                Ok(items)
            }
            Some(id) => {
                let entry = self
                    .shared_entries
                    .iter()
                    .find(|e| e.entry_id == id && e.is_dir)
                    .ok_or_else(|| anyhow!("所选目录不在被控端已授权共享范围内"))?;
                let canon_dir = std::fs::canonicalize(&entry.path)
                    .context("无法读取被控端已授权共享目录")?;
                let mut items = Vec::new();
                let rd = std::fs::read_dir(&canon_dir).context("读取共享目录失败")?;
                for child in rd.flatten() {
                    let child_path = child.path();
                    // Only list direct regular files inside the approved folder (no recursive disk walking)
                    let Ok(meta) = child.metadata() else {
                        continue;
                    };
                    if !meta.is_file() {
                        continue;
                    }
                    let Ok(canon_child) = std::fs::canonicalize(&child_path) else {
                        continue;
                    };
                    if !canon_child.starts_with(&canon_dir) {
                        continue;
                    }
                    let Some(name) = child_path.file_name().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    if name.ends_with(".litedesk.part") {
                        continue;
                    }
                    items.push(SharedItemInfo {
                        entry_id: entry.entry_id.clone(),
                        name: name.to_string(),
                        is_dir: false,
                        size_bytes: meta.len(),
                        modified_at_ms: modified_ms(&meta),
                        rel_name: name.to_string(),
                    });
                }
                items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
                Ok(items)
            }
        }
    }

    /// Resolves a client download request STRICTLY within the host-approved shared entries.
    pub fn resolve_approved_download(
        &self,
        entry_id: &str,
        rel_name: Option<&str>,
    ) -> Result<(PathBuf, String)> {
        let entry = self
            .shared_entries
            .iter()
            .find(|e| e.entry_id == entry_id)
            .ok_or_else(|| anyhow!("该文件不在被控端授权的共享范围内"))?;

        if !entry.is_dir {
            let canon = std::fs::canonicalize(&entry.path)
                .context("被控端共享文件已不存在或无法访问")?;
            let meta = std::fs::metadata(&canon)?;
            if !meta.is_file() {
                return Err(anyhow!("目标不是常规文件"));
            }
            let name = canon
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(&entry.label)
                .to_string();
            return Ok((canon, name));
        }

        let clean_rel = sanitize_filename(
            rel_name.ok_or_else(|| anyhow!("缺少目录内目标文件名"))?,
        )?;
        let canon_dir = std::fs::canonicalize(&entry.path)
            .context("被控端授权共享目录不可访问")?;
        let candidate = canon_dir.join(&clean_rel);
        let canon_target = std::fs::canonicalize(&candidate)
            .context("指定文件不存在")?;
        if !canon_target.starts_with(&canon_dir) {
            return Err(anyhow!("拒绝访问授权目录之外的路径"));
        }
        let meta = std::fs::metadata(&canon_target)?;
        if !meta.is_file() {
            return Err(anyhow!("只能下载常规文件"));
        }
        Ok((canon_target, clean_rel))
    }
}

fn modified_ms(meta: &std::fs::Metadata) -> u64 {
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

async fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path).await?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = file.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

struct ActiveUpload {
    file: File,
    part_path: PathBuf,
    final_path: PathBuf,
    saved_name: String,
    total_bytes: u64,
    received_bytes: u64,
    last_ack_bytes: u64,
    allow_overwrite: bool,
}

struct ActiveDownload {
    paused: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    ack_bytes: Arc<AtomicU64>,
    ack_notify: Arc<Notify>,
}

/// Per-session bidirectional file transfer handler bound to `file-transfer` DataChannel (FILE-01).
pub struct SessionFileHandler {
    session_id: String,
    dc_file: Arc<RTCDataChannel>,
    permissions: Arc<Mutex<SessionPermissions>>,
    scope: Arc<Mutex<FileScopeConfig>>,
    stop_rx: watch::Receiver<bool>,
    uploads: Arc<AsyncMutex<HashMap<String, ActiveUpload>>>,
    downloads: Arc<AsyncMutex<HashMap<String, ActiveDownload>>>,
}

impl SessionFileHandler {
    pub fn new(
        session_id: String,
        dc_file: Arc<RTCDataChannel>,
        permissions: Arc<Mutex<SessionPermissions>>,
        scope: Arc<Mutex<FileScopeConfig>>,
        stop_rx: watch::Receiver<bool>,
    ) -> Arc<Self> {
        Arc::new(Self {
            session_id,
            dc_file,
            permissions,
            scope,
            stop_rx,
            uploads: Arc::new(AsyncMutex::new(HashMap::new())),
            downloads: Arc::new(AsyncMutex::new(HashMap::new())),
        })
    }

    pub fn has_file_permission(&self) -> bool {
        self.permissions
            .lock()
            .map(|p| p.file_transfer)
            .unwrap_or(false)
    }

    /// Immediately aborts all running uploads/downloads when permission is revoked or session ends (FILE-01 #5).
    pub async fn revoke_all_transfers(&self, reason: &str) {
        {
            let mut dls = self.downloads.lock().await;
            for (tid, dl) in dls.drain() {
                dl.cancelled.store(true, Ordering::Release);
                dl.ack_notify.notify_waiters();
                let _ = self
                    .send_msg(&FileMessage::TransferError {
                        transfer_id: Some(tid),
                        code: "permission_revoked".into(),
                        message: reason.to_string(),
                    })
                    .await;
            }
        }
        {
            let mut ups = self.uploads.lock().await;
            for (tid, mut up) in ups.drain() {
                let _ = up.file.flush().await;
                let _ = self
                    .send_msg(&FileMessage::TransferError {
                        transfer_id: Some(tid),
                        code: "permission_revoked".into(),
                        message: reason.to_string(),
                    })
                    .await;
            }
        }
    }

    async fn send_msg(&self, msg: &FileMessage) -> Result<()> {
        let json = serde_json::to_string(msg)?;
        self.dc_file.send_text(json).await?;
        Ok(())
    }

    pub async fn handle_dc_message(self: &Arc<Self>, msg: DataChannelMessage) {
        if *self.stop_rx.borrow() {
            return;
        }
        if msg.is_string {
            let Ok(text) = std::str::from_utf8(&msg.data) else {
                return;
            };
            let Ok(cmd) = serde_json::from_str::<FileMessage>(text) else {
                warn!(session_id = %self.session_id, "Ignoring malformed FileMessage JSON");
                return;
            };
            self.handle_control_message(cmd).await;
        } else {
            self.handle_binary_chunk(&msg.data).await;
        }
    }

    async fn handle_control_message(self: &Arc<Self>, cmd: FileMessage) {
        // Strict protocol-level enforcement of independent file_transfer permission (AUTH-02 / FILE-01).
        if !self.has_file_permission() {
            let tid = match &cmd {
                FileMessage::UploadInit { transfer_id, .. }
                | FileMessage::UploadComplete { transfer_id, .. }
                | FileMessage::DownloadInit { transfer_id, .. }
                | FileMessage::TransferResume { transfer_id, .. } => Some(transfer_id.clone()),
                _ => None,
            };
            let _ = self
                .send_msg(&FileMessage::TransferError {
                    transfer_id: tid,
                    code: "permission_denied".into(),
                    message: "被控端未授予本次会话的文件传输权限（需在被控端单独开启）".into(),
                })
                .await;
            return;
        }

        match cmd {
            FileMessage::ListRequest { entry_id } => {
                let scope = self
                    .scope
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_default();
                let receive_enabled = !scope.receive_dir.trim().is_empty();
                match scope.list_approved(entry_id.as_deref()) {
                    Ok(entries) => {
                        let _ = self
                            .send_msg(&FileMessage::ListResponse {
                                allowed: true,
                                receive_enabled,
                                receive_label: scope.receive_label(),
                                scope_summary: scope.scope_summary(),
                                parent_entry_id: entry_id,
                                entries,
                            })
                            .await;
                    }
                    Err(e) => {
                        let _ = self
                            .send_msg(&FileMessage::TransferError {
                                transfer_id: None,
                                code: "out_of_scope".into(),
                                message: e.to_string(),
                            })
                            .await;
                    }
                }
            }

            FileMessage::UploadInit {
                transfer_id,
                file_name,
                total_bytes,
                conflict_policy,
                resume_offset,
                ..
            } => {
                self.handle_upload_init(
                    transfer_id,
                    file_name,
                    total_bytes,
                    conflict_policy,
                    resume_offset,
                )
                .await;
            }

            FileMessage::UploadComplete {
                transfer_id,
                sha256,
            } => {
                self.handle_upload_complete(transfer_id, sha256).await;
            }

            FileMessage::DownloadInit {
                transfer_id,
                entry_id,
                rel_name,
                resume_offset,
            } => {
                self.handle_download_init(transfer_id, entry_id, rel_name, resume_offset)
                    .await;
            }

            FileMessage::DownloadAck {
                transfer_id,
                received_bytes,
            } => {
                let dls = self.downloads.lock().await;
                if let Some(dl) = dls.get(&transfer_id) {
                    dl.ack_bytes.store(received_bytes, Ordering::Release);
                    dl.ack_notify.notify_waiters();
                }
            }

            FileMessage::TransferPause { transfer_id } => {
                // Pause download if running
                {
                    let dls = self.downloads.lock().await;
                    if let Some(dl) = dls.get(&transfer_id) {
                        dl.paused.store(true, Ordering::Release);
                        dl.ack_notify.notify_waiters();
                    }
                }
                // Pause upload: flush & release handle while keeping .litedesk.part for resume
                {
                    let mut ups = self.uploads.lock().await;
                    if let Some(mut up) = ups.remove(&transfer_id) {
                        let _ = up.file.flush().await;
                        debug!(
                            session_id = %self.session_id,
                            transfer_id = %transfer_id,
                            bytes = up.received_bytes,
                            "Paused upload; preserved .part file for resume"
                        );
                    }
                }
            }

            FileMessage::TransferResume {
                transfer_id,
                offset,
            } => {
                let dls = self.downloads.lock().await;
                if let Some(dl) = dls.get(&transfer_id) {
                    dl.paused.store(false, Ordering::Release);
                    dl.ack_bytes.store(offset, Ordering::Release);
                    dl.ack_notify.notify_waiters();
                }
            }

            FileMessage::TransferCancel {
                transfer_id,
                reason,
            } => {
                {
                    let mut dls = self.downloads.lock().await;
                    if let Some(dl) = dls.remove(&transfer_id) {
                        dl.cancelled.store(true, Ordering::Release);
                        dl.ack_notify.notify_waiters();
                    }
                }
                {
                    let mut ups = self.uploads.lock().await;
                    if let Some(up) = ups.remove(&transfer_id) {
                        drop(up.file);
                        let _ = tokio::fs::remove_file(&up.part_path).await;
                    }
                }
                debug!(
                    session_id = %self.session_id,
                    transfer_id = %transfer_id,
                    reason = %reason,
                    "File transfer cancelled"
                );
            }

            _ => {}
        }
    }

    async fn handle_upload_init(
        &self,
        transfer_id: String,
        file_name: String,
        total_bytes: u64,
        conflict_policy: ConflictPolicy,
        resume_offset: u64,
    ) {
        let receive_dir_str = self
            .scope
            .lock()
            .map(|g| g.receive_dir.clone())
            .unwrap_or_default();
        if receive_dir_str.trim().is_empty() {
            let _ = self
                .send_msg(&FileMessage::TransferError {
                    transfer_id: Some(transfer_id),
                    code: "receive_disabled".into(),
                    message: "被控端未设置文件接收目录，无法上传文件".into(),
                })
                .await;
            return;
        }
        let clean_name = match sanitize_filename(&file_name) {
            Ok(n) => n,
            Err(e) => {
                let _ = self
                    .send_msg(&FileMessage::TransferError {
                        transfer_id: Some(transfer_id),
                        code: "invalid_filename".into(),
                        message: e.to_string(),
                    })
                    .await;
                return;
            }
        };

        let receive_dir = PathBuf::from(&receive_dir_str);
        if let Err(e) = tokio::fs::create_dir_all(&receive_dir).await {
            let _ = self
                .send_msg(&FileMessage::TransferError {
                    transfer_id: Some(transfer_id),
                    code: "io_error".into(),
                    message: format!("创建被控端接收目录失败: {e}"),
                })
                .await;
            return;
        }

        let initial_target = receive_dir.join(&clean_name);
        let (saved_name, allow_overwrite) = if initial_target.exists() {
            let existing_size = std::fs::metadata(&initial_target)
                .map(|m| m.len())
                .unwrap_or(0);
            let suggested = suggest_non_conflicting_name(&receive_dir, &clean_name);
            match conflict_policy {
                ConflictPolicy::Ask => {
                    let _ = self
                        .send_msg(&FileMessage::UploadConflict {
                            transfer_id,
                            file_name: clean_name,
                            existing_size,
                            suggested_name: suggested,
                        })
                        .await;
                    return;
                }
                ConflictPolicy::Skip => {
                    let _ = self
                        .send_msg(&FileMessage::TransferError {
                            transfer_id: Some(transfer_id),
                            code: "conflict_skipped".into(),
                            message: "目标位置已存在同名文件，已跳过上传".into(),
                        })
                        .await;
                    return;
                }
                ConflictPolicy::AutoRename => (suggested, false),
                ConflictPolicy::Overwrite => (clean_name.clone(), true),
            }
        } else {
            (clean_name.clone(), false)
        };

        let final_path = receive_dir.join(&saved_name);
        let part_path = receive_dir.join(format!(".{saved_name}.litedesk.part"));

        let existing_part_len = tokio::fs::metadata(&part_path)
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        let accept_offset = if resume_offset > 0 && existing_part_len > 0 {
            existing_part_len.min(resume_offset).min(total_bytes)
        } else {
            0
        };

        let open_res = if accept_offset > 0 {
            OpenOptions::new()
                .create(true)
                .write(true)
                .open(&part_path)
                .await
        } else {
            OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&part_path)
                .await
        };

        let mut file = match open_res {
            Ok(f) => f,
            Err(e) => {
                let _ = self
                    .send_msg(&FileMessage::TransferError {
                        transfer_id: Some(transfer_id),
                        code: "io_error".into(),
                        message: format!("无法创建临时文件: {e}"),
                    })
                    .await;
                return;
            }
        };

        if accept_offset > 0 {
            if let Err(e) = file.set_len(accept_offset).await {
                warn!(error = %e, "Failed to truncate part file to resume offset");
            }
            if let Err(e) = file.seek(SeekFrom::Start(accept_offset)).await {
                let _ = self
                    .send_msg(&FileMessage::TransferError {
                        transfer_id: Some(transfer_id),
                        code: "io_error".into(),
                        message: format!("定位续传偏移失败: {e}"),
                    })
                    .await;
                return;
            }
        }

        {
            let mut ups = self.uploads.lock().await;
            ups.insert(
                transfer_id.clone(),
                ActiveUpload {
                    file,
                    part_path,
                    final_path,
                    saved_name: saved_name.clone(),
                    total_bytes,
                    received_bytes: accept_offset,
                    last_ack_bytes: accept_offset,
                    allow_overwrite,
                },
            );
        }

        info!(
            session_id = %self.session_id,
            transfer_id = %transfer_id,
            saved_name = %saved_name,
            total_bytes,
            accept_offset,
            "Accepted file upload"
        );
        let _ = self
            .send_msg(&FileMessage::UploadReady {
                transfer_id,
                accept_offset,
                saved_name,
            })
            .await;
    }

    async fn handle_binary_chunk(&self, raw: &[u8]) {
        if !self.has_file_permission() {
            return;
        }
        let Ok(frame) = FileChunkFrame::decode(raw) else {
            return;
        };

        let mut ack_to_send: Option<(String, u64)> = None;
        let mut err_to_send: Option<(String, String, String)> = None;

        {
            let mut ups = self.uploads.lock().await;
            if let Some(up) = ups.get_mut(&frame.transfer_id) {
                if frame.offset != up.received_bytes {
                    err_to_send = Some((
                        frame.transfer_id.clone(),
                        "offset_mismatch".into(),
                        format!(
                            "分片偏移不一致（期望 {}，收到 {}），请点击续传重试",
                            up.received_bytes, frame.offset
                        ),
                    ));
                } else if up.received_bytes.saturating_add(frame.data.len() as u64) > up.total_bytes
                {
                    err_to_send = Some((
                        frame.transfer_id.clone(),
                        "size_exceeded".into(),
                        "接收字节超过声明的文件大小".into(),
                    ));
                } else if let Err(e) = up.file.write_all(&frame.data).await {
                    err_to_send = Some((
                        frame.transfer_id.clone(),
                        "io_error".into(),
                        format!("写入磁盘失败: {e}"),
                    ));
                } else {
                    up.received_bytes += frame.data.len() as u64;
                    if up.received_bytes - up.last_ack_bytes >= UPLOAD_ACK_INTERVAL_BYTES
                        || up.received_bytes == up.total_bytes
                    {
                        up.last_ack_bytes = up.received_bytes;
                        ack_to_send = Some((frame.transfer_id.clone(), up.received_bytes));
                    }
                }
            }
        }

        if let Some((tid, code, message)) = err_to_send {
            let mut ups = self.uploads.lock().await;
            if let Some(mut up) = ups.remove(&tid) {
                let _ = up.file.flush().await;
            }
            let _ = self
                .send_msg(&FileMessage::TransferError {
                    transfer_id: Some(tid),
                    code,
                    message,
                })
                .await;
        } else if let Some((tid, received_bytes)) = ack_to_send {
            let _ = self
                .send_msg(&FileMessage::UploadAck {
                    transfer_id: tid,
                    received_bytes,
                })
                .await;
        }
    }

    async fn handle_upload_complete(&self, transfer_id: String, expected_sha256: Option<String>) {
        let up = {
            let mut ups = self.uploads.lock().await;
            ups.remove(&transfer_id)
        };
        let Some(mut up) = up else {
            let _ = self
                .send_msg(&FileMessage::TransferError {
                    transfer_id: Some(transfer_id),
                    code: "not_found".into(),
                    message: "未找到对应的上传任务".into(),
                })
                .await;
            return;
        };

        if let Err(e) = up.file.flush().await {
            let _ = self
                .send_msg(&FileMessage::TransferError {
                    transfer_id: Some(transfer_id),
                    code: "io_error".into(),
                    message: format!("刷盘失败: {e}"),
                })
                .await;
            return;
        }
        drop(up.file);

        if up.received_bytes != up.total_bytes {
            let _ = self
                .send_msg(&FileMessage::TransferError {
                    transfer_id: Some(transfer_id),
                    code: "incomplete".into(),
                    message: format!(
                        "文件传输未完整（已收到 {} / {} 字节），可点击续传",
                        up.received_bytes, up.total_bytes
                    ),
                })
                .await;
            return;
        }

        let actual_sha = match sha256_file(&up.part_path).await {
            Ok(h) => h,
            Err(e) => {
                let _ = self
                    .send_msg(&FileMessage::TransferError {
                        transfer_id: Some(transfer_id),
                        code: "io_error".into(),
                        message: format!("计算文件校验值失败: {e}"),
                    })
                    .await;
                return;
            }
        };

        if let Some(exp) = expected_sha256.filter(|s| !s.trim().is_empty()) {
            if !exp.eq_ignore_ascii_case(&actual_sha) {
                let _ = tokio::fs::remove_file(&up.part_path).await;
                let _ = self
                    .send_msg(&FileMessage::TransferError {
                        transfer_id: Some(transfer_id),
                        code: "checksum_mismatch".into(),
                        message: "文件完整性校验失败（SHA-256 不一致），请重新上传".into(),
                    })
                    .await;
                return;
            }
        }

        // Guard against race condition where same-named file appeared during upload.
        let mut final_path = up.final_path.clone();
        let mut final_name = up.saved_name.clone();
        if final_path.exists() {
            if up.allow_overwrite {
                let _ = tokio::fs::remove_file(&final_path).await;
            } else if let Some(parent) = final_path.parent() {
                final_name = suggest_non_conflicting_name(parent, &up.saved_name);
                final_path = parent.join(&final_name);
            }
        }

        if let Err(e) = tokio::fs::rename(&up.part_path, &final_path).await {
            let _ = self
                .send_msg(&FileMessage::TransferError {
                    transfer_id: Some(transfer_id),
                    code: "io_error".into(),
                    message: format!("保存最终文件失败: {e}"),
                })
                .await;
            return;
        }

        info!(
            session_id = %self.session_id,
            transfer_id = %transfer_id,
            saved_name = %final_name,
            total_bytes = up.total_bytes,
            "File upload completed and verified"
        );
        let _ = self
            .send_msg(&FileMessage::TransferDone {
                transfer_id,
                saved_name: final_name,
                total_bytes: up.total_bytes,
                sha256: actual_sha,
            })
            .await;
    }

    async fn handle_download_init(
        self: &Arc<Self>,
        transfer_id: String,
        entry_id: String,
        rel_name: Option<String>,
        resume_offset: u64,
    ) {
        let resolved = {
            let guard = self.scope.lock().unwrap_or_else(|e| e.into_inner());
            guard.resolve_approved_download(&entry_id, rel_name.as_deref())
        };
        let (path, file_name) = match resolved {
            Ok(v) => v,
            Err(e) => {
                let _ = self
                    .send_msg(&FileMessage::TransferError {
                        transfer_id: Some(transfer_id),
                        code: "out_of_scope".into(),
                        message: e.to_string(),
                    })
                    .await;
                return;
            }
        };

        let total_bytes = match tokio::fs::metadata(&path).await {
            Ok(m) => m.len(),
            Err(e) => {
                let _ = self
                    .send_msg(&FileMessage::TransferError {
                        transfer_id: Some(transfer_id),
                        code: "io_error".into(),
                        message: format!("读取文件大小失败: {e}"),
                    })
                    .await;
                return;
            }
        };
        let sha256 = match sha256_file(&path).await {
            Ok(h) => h,
            Err(e) => {
                let _ = self
                    .send_msg(&FileMessage::TransferError {
                        transfer_id: Some(transfer_id),
                        code: "io_error".into(),
                        message: format!("读取文件失败: {e}"),
                    })
                    .await;
                return;
            }
        };

        let start_offset = resume_offset.min(total_bytes);
        if self
            .send_msg(&FileMessage::DownloadMeta {
                transfer_id: transfer_id.clone(),
                file_name: file_name.clone(),
                total_bytes,
                start_offset,
                sha256: sha256.clone(),
            })
            .await
            .is_err()
        {
            return;
        }

        let paused = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::new(AtomicBool::new(false));
        let ack_bytes = Arc::new(AtomicU64::new(start_offset));
        let ack_notify = Arc::new(Notify::new());
        {
            let mut dls = self.downloads.lock().await;
            if let Some(prev) = dls.remove(&transfer_id) {
                prev.cancelled.store(true, Ordering::Release);
                prev.ack_notify.notify_waiters();
            }
            dls.insert(
                transfer_id.clone(),
                ActiveDownload {
                    paused: Arc::clone(&paused),
                    cancelled: Arc::clone(&cancelled),
                    ack_bytes: Arc::clone(&ack_bytes),
                    ack_notify: Arc::clone(&ack_notify),
                },
            );
        }

        let handler = Arc::clone(self);
        let mut stop_rx = self.stop_rx.clone();
        tokio::spawn(async move {
            let res: Result<bool> = async {
                let mut file = File::open(&path).await?;
                if start_offset > 0 {
                    file.seek(SeekFrom::Start(start_offset)).await?;
                }
                let mut offset = start_offset;
                let mut buf = vec![0u8; FILE_CHUNK_SIZE];

                loop {
                    if *stop_rx.borrow() || cancelled.load(Ordering::Acquire) {
                        return Ok(false);
                    }
                    if !handler.has_file_permission() {
                        let _ = handler
                            .send_msg(&FileMessage::TransferError {
                                transfer_id: Some(transfer_id.clone()),
                                code: "permission_revoked".into(),
                                message: "被控端已关闭本次会话的文件传输权限".into(),
                            })
                            .await;
                        return Ok(false);
                    }

                    // Wait cleanly while paused or while client ACK window is full
                    while paused.load(Ordering::Acquire)
                        || offset.saturating_sub(ack_bytes.load(Ordering::Acquire))
                            >= DOWNLOAD_MAX_INFLIGHT_BYTES
                    {
                        if *stop_rx.borrow() || cancelled.load(Ordering::Acquire) {
                            return Ok(false);
                        }
                        if !handler.has_file_permission() {
                            return Ok(false);
                        }
                        tokio::select! {
                            _ = stop_rx.changed() => return Ok(false),
                            _ = ack_notify.notified() => {}
                            _ = tokio::time::sleep(std::time::Duration::from_millis(200)) => {}
                        }
                    }

                    let n = file.read(&mut buf).await?;
                    if n == 0 {
                        break;
                    }
                    let frame = FileChunkFrame {
                        transfer_id: transfer_id.clone(),
                        offset,
                        data: buf[..n].to_vec(),
                    };
                    let bytes = Bytes::from(frame.encode());
                    handler.dc_file.send(&bytes).await?;
                    offset += n as u64;
                }

                handler
                    .send_msg(&FileMessage::TransferDone {
                        transfer_id: transfer_id.clone(),
                        saved_name: file_name.clone(),
                        total_bytes,
                        sha256: sha256.clone(),
                    })
                    .await?;
                Ok(true)
            }
            .await;

            if let Err(e) = res {
                let _ = handler
                    .send_msg(&FileMessage::TransferError {
                        transfer_id: Some(transfer_id.clone()),
                        code: "io_error".into(),
                        message: format!("文件读取或发送失败: {e}"),
                    })
                    .await;
            }
            let mut dls = handler.downloads.lock().await;
            dls.remove(&transfer_id);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_filename_blocks_traversal_and_reserved() {
        assert!(sanitize_filename("../secret.txt").is_err());
        assert!(sanitize_filename("sub/file.txt").is_err());
        assert!(sanitize_filename("sub\\file.txt").is_err());
        assert!(sanitize_filename("C:boot.ini").is_err());
        assert!(sanitize_filename("CON.txt").is_err());
        assert!(sanitize_filename("").is_err());
        assert_eq!(sanitize_filename("季度报告 2026.pdf").unwrap(), "季度报告 2026.pdf");
    }

    #[test]
    fn non_conflicting_name_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("litedesk_conflict_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("report.pdf"), b"v1").unwrap();
        assert_eq!(
            suggest_non_conflicting_name(&dir, "report.pdf"),
            "report (1).pdf"
        );
        std::fs::write(dir.join("report (1).pdf"), b"v2").unwrap();
        assert_eq!(
            suggest_non_conflicting_name(&dir, "report.pdf"),
            "report (2).pdf"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn approved_scope_blocks_unapproved_paths_and_traversal() {
        let root = std::env::temp_dir().join(format!("litedesk_scope_{}", Uuid::new_v4()));
        let shared_dir = root.join("shared");
        let secret_dir = root.join("secret");
        std::fs::create_dir_all(&shared_dir).unwrap();
        std::fs::create_dir_all(&secret_dir).unwrap();
        let allowed_file = shared_dir.join("hello.txt");
        let single_file = root.join("notes.md");
        let secret_file = secret_dir.join("keys.txt");
        std::fs::write(&allowed_file, b"ok").unwrap();
        std::fs::write(&single_file, b"notes").unwrap();
        std::fs::write(&secret_file, b"nope").unwrap();

        let store = FileScopeStore::load(&root);
        let cfg = store.update(
            root.join("recv").to_string_lossy().to_string(),
            vec![
                shared_dir.to_string_lossy().to_string(),
                single_file.to_string_lossy().to_string(),
            ],
        );

        let dir_entry = cfg.shared_entries.iter().find(|e| e.is_dir).unwrap();
        let file_entry = cfg.shared_entries.iter().find(|e| !e.is_dir).unwrap();

        // Direct child of approved folder works
        let (p1, n1) = cfg
            .resolve_approved_download(&dir_entry.entry_id, Some("hello.txt"))
            .unwrap();
        assert_eq!(n1, "hello.txt");
        assert!(p1.ends_with("hello.txt"));

        // Single approved file works
        let (p2, n2) = cfg
            .resolve_approved_download(&file_entry.entry_id, None)
            .unwrap();
        assert_eq!(n2, "notes.md");
        assert!(p2.ends_with("notes.md"));

        // Traversal out of approved folder is strictly blocked
        assert!(cfg
            .resolve_approved_download(&dir_entry.entry_id, Some("../secret/keys.txt"))
            .is_err());
        assert!(cfg
            .resolve_approved_download("sh_nonexistent", Some("keys.txt"))
            .is_err());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn webrtc_file_transfer_full_e2e_permissions_conflict_resume_download() {
        use webrtc::api::APIBuilder;
        use webrtc::peer_connection::configuration::RTCConfiguration;

        let root = std::env::temp_dir().join(format!("litedesk_wrtc_ft_{}", Uuid::new_v4()));
        let recv_dir = root.join("recv");
        let shared_dir = root.join("shared");
        std::fs::create_dir_all(&recv_dir).unwrap();
        std::fs::create_dir_all(&shared_dir).unwrap();

        // Pre-populate collision file in recv_dir and downloadable file in shared_dir
        std::fs::write(recv_dir.join("report.bin"), b"ORIGINAL_DO_NOT_OVERWRITE").unwrap();
        let download_payload: Vec<u8> = (0..(FILE_CHUNK_SIZE * 2 + 1234))
            .map(|i| (i % 251) as u8)
            .collect();
        std::fs::write(shared_dir.join("export.bin"), &download_payload).unwrap();

        let scope_store = FileScopeStore::load(&root);
        let scope_cfg = scope_store.update(
            recv_dir.to_string_lossy().to_string(),
            vec![shared_dir.to_string_lossy().to_string()],
        );
        let dir_entry_id = scope_cfg.shared_entries[0].entry_id.clone();

        // Establish two real DTLS/SCTP WebRTC PeerConnections on localhost
        let api = APIBuilder::new().build();
        let host_pc = Arc::new(api.new_peer_connection(RTCConfiguration::default()).await.unwrap());
        let client_pc = Arc::new(api.new_peer_connection(RTCConfiguration::default()).await.unwrap());

        let host_dc = host_pc
            .create_data_channel(litedesk_protocol::DC_FILE_TRANSFER, None)
            .await
            .unwrap();

        let perms = Arc::new(Mutex::new(SessionPermissions::standard_control()));
        assert!(!perms.lock().unwrap().file_transfer, "file_transfer must default OFF");
        let (stop_tx, stop_rx) = watch::channel(false);
        let handler = SessionFileHandler::new(
            "e2e_sess".into(),
            Arc::clone(&host_dc),
            Arc::clone(&perms),
            scope_store.shared(),
            stop_rx,
        );
        {
            let h = Arc::clone(&handler);
            host_dc.on_message(Box::new(move |m| {
                let h = Arc::clone(&h);
                Box::pin(async move { h.handle_dc_message(m).await })
            }));
        }

        let (dc_tx, mut dc_rx) = tokio::sync::mpsc::unbounded_channel::<Arc<RTCDataChannel>>();
        client_pc.on_data_channel(Box::new(move |ch| {
            let dc_tx = dc_tx.clone();
            Box::pin(async move {
                let _ = dc_tx.send(ch);
            })
        }));

        let offer = host_pc.create_offer(None).await.unwrap();
        let mut host_gather = host_pc.gathering_complete_promise().await;
        host_pc.set_local_description(offer).await.unwrap();
        let _ = host_gather.recv().await;
        let full_offer = host_pc.local_description().await.unwrap();

        client_pc.set_remote_description(full_offer).await.unwrap();
        let answer = client_pc.create_answer(None).await.unwrap();
        let mut client_gather = client_pc.gathering_complete_promise().await;
        client_pc.set_local_description(answer).await.unwrap();
        let _ = client_gather.recv().await;
        let full_answer = client_pc.local_description().await.unwrap();
        host_pc.set_remote_description(full_answer).await.unwrap();

        let client_dc = tokio::time::timeout(std::time::Duration::from_secs(10), dc_rx.recv())
            .await
            .expect("client dc received")
            .unwrap();

        let (msg_tx, mut msg_rx) = tokio::sync::mpsc::unbounded_channel::<FileMessage>();
        let (bin_tx, mut bin_rx) = tokio::sync::mpsc::unbounded_channel::<FileChunkFrame>();
        let open_notify = Arc::new(Notify::new());
        {
            let n = Arc::clone(&open_notify);
            client_dc.on_open(Box::new(move || {
                n.notify_waiters();
                Box::pin(async {})
            }));
        }
        client_dc.on_message(Box::new(move |m| {
            let msg_tx = msg_tx.clone();
            let bin_tx = bin_tx.clone();
            Box::pin(async move {
                if m.is_string {
                    if let Ok(text) = std::str::from_utf8(&m.data) {
                        if let Ok(fm) = serde_json::from_str::<FileMessage>(text) {
                            let _ = msg_tx.send(fm);
                        }
                    }
                } else if let Ok(frame) = FileChunkFrame::decode(&m.data) {
                    let _ = bin_tx.send(frame);
                }
            })
        }));

        if client_dc.ready_state() != webrtc::data_channel::data_channel_state::RTCDataChannelState::Open {
            tokio::time::timeout(std::time::Duration::from_secs(10), open_notify.notified())
                .await
                .expect("client dc open");
        }

        // 1. Unauthorized ListRequest MUST be rejected with permission_denied
        client_dc
            .send_text(serde_json::to_string(&FileMessage::ListRequest { entry_id: None }).unwrap())
            .await
            .unwrap();
        let err1 = tokio::time::timeout(std::time::Duration::from_secs(5), msg_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(err1, FileMessage::TransferError { ref code, .. } if code == "permission_denied"));

        // 2. Grant file_transfer permission -> ListRequest returns approved folder only
        perms.lock().unwrap().file_transfer = true;
        client_dc
            .send_text(serde_json::to_string(&FileMessage::ListRequest { entry_id: None }).unwrap())
            .await
            .unwrap();
        let list_resp = tokio::time::timeout(std::time::Duration::from_secs(5), msg_rx.recv())
            .await
            .unwrap()
            .unwrap();
        match list_resp {
            FileMessage::ListResponse { allowed, entries, .. } => {
                assert!(allowed);
                assert_eq!(entries.len(), 1);
                assert_eq!(entries[0].entry_id, dir_entry_id);
            }
            other => panic!("expected ListResponse, got {other:?}"),
        }

        // 3. Upload same-named file with ConflictPolicy::Ask -> MUST return UploadConflict (no overwrite!)
        let upload_payload: Vec<u8> = (0..(FILE_CHUNK_SIZE + 512)).map(|i| (i % 199) as u8).collect();
        let mut hasher = Sha256::new();
        hasher.update(&upload_payload);
        let upload_sha = hex::encode(hasher.finalize());

        client_dc
            .send_text(
                serde_json::to_string(&FileMessage::UploadInit {
                    transfer_id: "up_e2e".into(),
                    file_name: "report.bin".into(),
                    total_bytes: upload_payload.len() as u64,
                    sha256: Some(upload_sha.clone()),
                    conflict_policy: ConflictPolicy::Ask,
                    resume_offset: 0,
                })
                .unwrap(),
            )
            .await
            .unwrap();
        let conflict = tokio::time::timeout(std::time::Duration::from_secs(5), msg_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(conflict, FileMessage::UploadConflict { ref suggested_name, .. } if suggested_name == "report (1).bin"));

        // 4. Re-upload with AutoRename, send first chunk, pause, resume from offset, finish & verify SHA-256
        client_dc
            .send_text(
                serde_json::to_string(&FileMessage::UploadInit {
                    transfer_id: "up_e2e".into(),
                    file_name: "report.bin".into(),
                    total_bytes: upload_payload.len() as u64,
                    sha256: Some(upload_sha.clone()),
                    conflict_policy: ConflictPolicy::AutoRename,
                    resume_offset: 0,
                })
                .unwrap(),
            )
            .await
            .unwrap();
        let ready1 = tokio::time::timeout(std::time::Duration::from_secs(5), msg_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(ready1, FileMessage::UploadReady { accept_offset: 0, ref saved_name, .. } if saved_name == "report (1).bin"));

        // Send chunk 0 (32 KiB) then pause
        let f0 = FileChunkFrame {
            transfer_id: "up_e2e".into(),
            offset: 0,
            data: upload_payload[..FILE_CHUNK_SIZE].to_vec(),
        };
        client_dc.send(&Bytes::from(f0.encode())).await.unwrap();
        client_dc
            .send_text(serde_json::to_string(&FileMessage::TransferPause { transfer_id: "up_e2e".into() }).unwrap())
            .await
            .unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;

        // Resume upload from FILE_CHUNK_SIZE!
        client_dc
            .send_text(
                serde_json::to_string(&FileMessage::UploadInit {
                    transfer_id: "up_e2e".into(),
                    file_name: "report.bin".into(),
                    total_bytes: upload_payload.len() as u64,
                    sha256: Some(upload_sha.clone()),
                    conflict_policy: ConflictPolicy::AutoRename,
                    resume_offset: FILE_CHUNK_SIZE as u64,
                })
                .unwrap(),
            )
            .await
            .unwrap();
        let ready2 = tokio::time::timeout(std::time::Duration::from_secs(5), msg_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(ready2, FileMessage::UploadReady { accept_offset, .. } if accept_offset == FILE_CHUNK_SIZE as u64));

        // Send remaining 512 bytes & UploadComplete
        let f1 = FileChunkFrame {
            transfer_id: "up_e2e".into(),
            offset: FILE_CHUNK_SIZE as u64,
            data: upload_payload[FILE_CHUNK_SIZE..].to_vec(),
        };
        client_dc.send(&Bytes::from(f1.encode())).await.unwrap();
        client_dc
            .send_text(
                serde_json::to_string(&FileMessage::UploadComplete {
                    transfer_id: "up_e2e".into(),
                    sha256: Some(upload_sha.clone()),
                })
                .unwrap(),
            )
            .await
            .unwrap();

        let done_up = loop {
            let m = tokio::time::timeout(std::time::Duration::from_secs(5), msg_rx.recv())
                .await
                .unwrap()
                .unwrap();
            if matches!(m, FileMessage::TransferDone { .. }) {
                break m;
            }
        };
        assert!(matches!(done_up, FileMessage::TransferDone { ref saved_name, ref sha256, .. } if saved_name == "report (1).bin" && sha256 == &upload_sha));
        assert_eq!(std::fs::read(recv_dir.join("report.bin")).unwrap(), b"ORIGINAL_DO_NOT_OVERWRITE");
        assert_eq!(std::fs::read(recv_dir.join("report (1).bin")).unwrap(), upload_payload);

        // 5. Download approved file from shared folder & verify exact byte-for-byte payload
        client_dc
            .send_text(
                serde_json::to_string(&FileMessage::DownloadInit {
                    transfer_id: "dl_e2e".into(),
                    entry_id: dir_entry_id,
                    rel_name: Some("export.bin".into()),
                    resume_offset: 0,
                })
                .unwrap(),
            )
            .await
            .unwrap();
        let meta = tokio::time::timeout(std::time::Duration::from_secs(5), msg_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(meta, FileMessage::DownloadMeta { total_bytes, .. } if total_bytes == download_payload.len() as u64));

        let mut received_buf = Vec::new();
        while received_buf.len() < download_payload.len() {
            let chunk = tokio::time::timeout(std::time::Duration::from_secs(5), bin_rx.recv())
                .await
                .unwrap()
                .unwrap();
            assert_eq!(chunk.offset, received_buf.len() as u64);
            received_buf.extend_from_slice(&chunk.data);
            client_dc
                .send_text(
                    serde_json::to_string(&FileMessage::DownloadAck {
                        transfer_id: "dl_e2e".into(),
                        received_bytes: received_buf.len() as u64,
                    })
                    .unwrap(),
                )
                .await
                .unwrap();
        }
        let done_dl = tokio::time::timeout(std::time::Duration::from_secs(5), msg_rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert!(matches!(done_dl, FileMessage::TransferDone { total_bytes, .. } if total_bytes == download_payload.len() as u64));
        assert_eq!(received_buf, download_payload);

        let _ = stop_tx.send(true);
        let _ = host_pc.close().await;
        let _ = client_pc.close().await;
        let _ = std::fs::remove_dir_all(&root);
    }
}
