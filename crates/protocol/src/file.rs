use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Optimal binary chunk payload size for WebRTC SCTP DataChannels (32 KiB).
pub const FILE_CHUNK_SIZE: usize = 32 * 1024;

/// Magic header bytes identifying a LiteDesk binary file chunk frame ("LD").
pub const FILE_CHUNK_MAGIC: [u8; 2] = [0x4C, 0x44];

#[derive(Debug, Error)]
pub enum FileChunkError {
    #[error("file chunk frame too short: {0} bytes")]
    TooShort(usize),
    #[error("invalid file chunk magic header")]
    InvalidMagic,
    #[error("invalid transfer_id UTF-8")]
    InvalidTransferId,
}

/// Binary payload frame transmitted over `file-transfer` DataChannel.
/// Wire format: `[0x4C, 0x44, id_len: u8, transfer_id_utf8..., offset: u64 LE, data...]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChunkFrame {
    pub transfer_id: String,
    pub offset: u64,
    pub data: Vec<u8>,
}

impl FileChunkFrame {
    pub fn encode(&self) -> Vec<u8> {
        let id_bytes = self.transfer_id.as_bytes();
        let id_len = id_bytes.len().min(255);
        let mut out = Vec::with_capacity(2 + 1 + id_len + 8 + self.data.len());
        out.extend_from_slice(&FILE_CHUNK_MAGIC);
        out.push(id_len as u8);
        out.extend_from_slice(&id_bytes[..id_len]);
        out.extend_from_slice(&self.offset.to_le_bytes());
        out.extend_from_slice(&self.data);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, FileChunkError> {
        if bytes.len() < 11 {
            return Err(FileChunkError::TooShort(bytes.len()));
        }
        if bytes[0] != FILE_CHUNK_MAGIC[0] || bytes[1] != FILE_CHUNK_MAGIC[1] {
            return Err(FileChunkError::InvalidMagic);
        }
        let id_len = bytes[2] as usize;
        let header_end = 3 + id_len + 8;
        if bytes.len() < header_end {
            return Err(FileChunkError::TooShort(bytes.len()));
        }
        let transfer_id = std::str::from_utf8(&bytes[3..3 + id_len])
            .map_err(|_| FileChunkError::InvalidTransferId)?
            .to_string();
        let mut off_arr = [0u8; 8];
        off_arr.copy_from_slice(&bytes[3 + id_len..header_end]);
        let offset = u64::from_le_bytes(off_arr);
        let data = bytes[header_end..].to_vec();
        Ok(Self {
            transfer_id,
            offset,
            data,
        })
    }
}

/// Strategy when a destination file with the same name already exists (FILE-01 #3: never silent overwrite).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ConflictPolicy {
    /// Pause and ask the user before overwriting or renaming.
    #[default]
    Ask,
    /// Automatically append ` (1)`, ` (2)`, etc. to keep both files.
    AutoRename,
    /// Explicitly overwrite existing file (only after user confirmation).
    Overwrite,
    /// Skip/cancel if file already exists.
    Skip,
}

/// Sanitized metadata for a host-approved shared file or folder (never exposes raw host disk paths).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SharedItemInfo {
    pub entry_id: String,
    pub name: String,
    pub is_dir: bool,
    pub size_bytes: u64,
    pub modified_at_ms: u64,
    #[serde(default)]
    pub rel_name: String,
}

/// JSON control envelopes exchanged over the `file-transfer` WebRTC DataChannel (FILE-01).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum FileMessage {
    /// Client requests the list of host-approved shared entries (or files inside an approved shared folder).
    ListRequest {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        entry_id: Option<String>,
    },

    /// Host replies with explicitly approved shared items only (never whole-disk browsing).
    ListResponse {
        allowed: bool,
        receive_enabled: bool,
        receive_label: String,
        scope_summary: String,
        #[serde(default)]
        parent_entry_id: Option<String>,
        entries: Vec<SharedItemInfo>,
    },

    /// Client initiates or resumes a file upload (Client -> Host).
    UploadInit {
        transfer_id: String,
        file_name: String,
        total_bytes: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha256: Option<String>,
        #[serde(default)]
        conflict_policy: ConflictPolicy,
        #[serde(default)]
        resume_offset: u64,
    },

    /// Host accepts the upload and confirms the exact starting byte offset and target filename.
    UploadReady {
        transfer_id: String,
        accept_offset: u64,
        saved_name: String,
    },

    /// Host informs client that a same-named file already exists (never overwrites silently).
    UploadConflict {
        transfer_id: String,
        file_name: String,
        existing_size: u64,
        suggested_name: String,
    },

    /// Host periodic flow-control progress ACK during upload.
    UploadAck {
        transfer_id: String,
        received_bytes: u64,
    },

    /// Client signals that all upload chunks have been sent.
    UploadComplete {
        transfer_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        sha256: Option<String>,
    },

    /// Client requests downloading an approved file from the host (Host -> Client).
    DownloadInit {
        transfer_id: String,
        entry_id: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rel_name: Option<String>,
        #[serde(default)]
        resume_offset: u64,
    },

    /// Host confirms download metadata before streaming binary chunks.
    DownloadMeta {
        transfer_id: String,
        file_name: String,
        total_bytes: u64,
        start_offset: u64,
        sha256: String,
    },

    /// Client flow-control ACK allowing host to stream subsequent chunks without SCTP bloat.
    DownloadAck {
        transfer_id: String,
        received_bytes: u64,
    },

    /// Pause an active upload or download without discarding partial bytes.
    TransferPause {
        transfer_id: String,
    },

    /// Resume a paused transfer from a specific byte offset.
    TransferResume {
        transfer_id: String,
        offset: u64,
    },

    /// Cancel an upload or download and clean up partial temp state if requested.
    TransferCancel {
        transfer_id: String,
        #[serde(default)]
        reason: String,
    },

    /// Confirmation that a transfer finished and passed integrity verification.
    TransferDone {
        transfer_id: String,
        saved_name: String,
        total_bytes: u64,
        sha256: String,
    },

    /// Structured file transfer error (permission denied, out of scope, I/O error, checksum mismatch).
    TransferError {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        transfer_id: Option<String>,
        code: String,
        message: String,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_chunk_frame_roundtrip() {
        let frame = FileChunkFrame {
            transfer_id: "ft_123456".into(),
            offset: 65536,
            data: vec![1, 2, 3, 4, 250, 255],
        };
        let encoded = frame.encode();
        let decoded = FileChunkFrame::decode(&encoded).expect("decode valid chunk");
        assert_eq!(decoded, frame);
    }

    #[test]
    fn file_chunk_frame_rejects_bad_magic() {
        let bad = vec![0x00, 0x01, 0x02, b'a', b'b', 0, 0, 0, 0, 0, 0, 0, 0];
        assert!(matches!(
            FileChunkFrame::decode(&bad),
            Err(FileChunkError::InvalidMagic)
        ));
    }

    #[test]
    fn file_message_serde_roundtrip() {
        let msg = FileMessage::UploadInit {
            transfer_id: "ft_1".into(),
            file_name: "报告.pdf".into(),
            total_bytes: 102400,
            sha256: Some("abc".into()),
            conflict_policy: ConflictPolicy::Ask,
            resume_offset: 0,
        };
        let raw = serde_json::to_string(&msg).unwrap();
        let back: FileMessage = serde_json::from_str(&raw).unwrap();
        assert_eq!(back, msg);
    }
}
