use serde::{Deserialize, Serialize};

/// Hardware and OS capabilities reported by the Win10 host agent upon registration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct HostCapabilities {
    pub os: String,
    pub encoders: Vec<String>,
    pub has_audio: bool,
    pub uac_supported: bool,
    pub width: u32,
    pub height: u32,
}

/// ICE server descriptor returned by the signaling server (STUN + time-limited TURN credentials).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IceServerConfig {
    pub urls: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credential: Option<String>,
}

/// Client platform tag so host/UI can adapt defaults (e.g. touchpad mode on Android).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ClientPlatform {
    Windows,
    Macos,
    Linux,
    Android,
    Web,
}

/// Server-side verification record for a time-limited temporary invite (PRIV-03).
/// Plaintext invite secrets are never stored on or sent to the signaling server; only SHA-256 hashes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct InviteTokenRecord {
    pub token_id: String,
    pub secret_hash: String,
    pub expires_at_ms: u64,
    #[serde(default = "default_single_use")]
    pub single_use: bool,
}

fn default_single_use() -> bool {
    true
}

/// Server-side verification record for a revocable trusted client device (PRIV-04).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct TrustedDeviceRecord {
    pub device_key_id: String,
    pub secret_hash: String,
}

/// Server-side verification record for a short-lived session recovery credential (RL-04).
/// Server stores ONLY the irreversible SHA-256 hash and expiry/device binding.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResumeTokenRecord {
    pub resume_id: String,
    pub secret_hash: String,
    pub expires_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_device_id: Option<String>,
}

/// JSON messages exchanged over the TLS WebSocket signaling channel.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SignalMessage {
    /// Sent by Win10 host agent to register itself as online.
    HostRegister {
        protocol_version: u32,
        device_id: String,
        device_name: String,
        /// Argon2id PHC hash of the host's access password (never sent in plaintext).
        password_hash: String,
        /// Optional private server token to prevent unauthorized registrations.
        #[serde(default)]
        server_token: Option<String>,
        capabilities: HostCapabilities,
    },

    /// Sent by server acknowledging host registration.
    HostRegistered {
        device_id: String,
        server_version: String,
    },

    /// Sent by host to synchronize active temporary invite, trusted device, and short-lived resume hashes (PRIV-03/04 & RL-04).
    HostSyncCredentials {
        #[serde(default)]
        invites: Vec<InviteTokenRecord>,
        #[serde(default)]
        trusted_devices: Vec<TrustedDeviceRecord>,
        #[serde(default)]
        resumes: Vec<ResumeTokenRecord>,
    },

    /// Sent by a client (PC / Android) requesting to connect to a host.
    ClientConnect {
        protocol_version: u32,
        device_id: String,
        #[serde(default)]
        password: String,
        client_name: String,
        client_platform: ClientPlatform,
        #[serde(default)]
        server_token: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        invite_token: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trust_token: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resume_token: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_device_id: Option<String>,
    },

    /// Sent by server to client once authentication succeeds.
    SessionApproved {
        session_id: String,
        host_name: String,
        host_capabilities: HostCapabilities,
        ice_servers: Vec<IceServerConfig>,
    },

    /// Sent by server to host notifying it of an authenticated incoming client.
    IncomingSession {
        session_id: String,
        client_name: String,
        client_platform: ClientPlatform,
        ice_servers: Vec<IceServerConfig>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        auth_method: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        invite_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        trusted_device_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        resume_id: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_device_id: Option<String>,
    },

    /// WebRTC SDP offer (generated by host or client).
    SdpOffer {
        session_id: String,
        sdp: String,
    },

    /// WebRTC SDP answer.
    SdpAnswer {
        session_id: String,
        sdp: String,
    },

    /// Trickle ICE candidate.
    IceCandidate {
        session_id: String,
        candidate: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        sdp_mid: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        sdp_mline_index: Option<u16>,
    },

    /// Graceful termination of a remote session.
    SessionEnd {
        session_id: String,
        reason: String,
    },

    /// Signaling keepalive.
    Ping {
        ts_ms: u64,
    },
    Pong {
        ts_ms: u64,
    },

    /// Structured protocol or auth error.
    Error {
        code: String,
        message: String,
    },
}
