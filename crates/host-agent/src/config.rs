use anyhow::{Context, Result};
use argon2::password_hash::SaltString;
use argon2::{Argon2, PasswordHasher};
use clap::Parser;
use litedesk_protocol::QualityMode;
use rand_core::OsRng;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use uuid::Uuid;

#[derive(Debug, Parser)]
#[command(
    name = "litedesk-host",
    about = "LiteDesk Windows 10 Host Agent (DXGI + Hardware H.264 + WASAPI + WebRTC)"
)]
pub struct CliArgs {
    /// Path to TOML configuration file.
    #[arg(short, long, default_value = "litedesk-host.toml")]
    pub config: PathBuf,

    /// Signaling server URL (e.g. wss://1.2.3.4:9443 or ws://127.0.0.1:9443).
    #[arg(long)]
    pub server: Option<String>,

    /// Device ID to register under.
    #[arg(long)]
    pub device_id: Option<String>,

    /// Set/update the access password (hashed with Argon2id and saved into config).
    #[arg(long)]
    pub password: Option<String>,

    /// Private server token matching litedesk-server.toml.
    #[arg(long)]
    pub server_token: Option<String>,

    /// Expected SHA-256 certificate fingerprint (colon-separated hex) for self-signed servers.
    #[arg(long)]
    pub cert_fingerprint: Option<String>,

    /// Allow connecting to an unverified self-signed TLS cert (local dev only).
    #[arg(long)]
    pub insecure_tls: bool,

    /// Optional path to a live JSON input policy file (disableRemoteMouse / disableRemoteKeyboard).
    #[arg(long)]
    pub input_policy: Option<PathBuf>,

    /// Disable remote mouse input initially.
    #[arg(long)]
    pub disable_mouse: bool,

    /// Disable remote keyboard input initially.
    #[arg(long)]
    pub disable_keyboard: bool,

    /// Disable multi-device concurrent control (enforce single exclusive controller).
    #[arg(long)]
    pub single_client_only: bool,

    /// Maximum simultaneous remote controllers allowed when multi-client is enabled (1..=8).
    #[arg(long, default_value_t = 4)]
    pub max_clients: u8,

    /// Require explicit host-side approval before starting media/input for each incoming connection (AUTH-01).
    #[arg(long)]
    pub require_approval: bool,

    /// Allow multiple concurrent controllers instead of default 1 Controller + N Read-Only Viewers (AUTH-04).
    #[arg(long)]
    pub multi_controller_collab: bool,

    /// Path to write live host runtime state JSON (pending approvals & active sessions).
    #[arg(long)]
    pub state_file: Option<PathBuf>,

    /// Directory watched for live host action JSON drop-box files from the desktop UI.
    #[arg(long)]
    pub actions_dir: Option<PathBuf>,

    /// Run a local hardware capture + H.264 encode benchmark and exit.
    #[arg(long)]
    pub self_test: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HostConfig {
    /// Signaling server URL (`wss://...` or `ws://...`).
    #[serde(default = "default_server_url")]
    pub server_url: String,

    /// Optional shared private server token.
    #[serde(default)]
    pub server_token: Option<String>,

    /// Optional SHA-256 fingerprint of the signaling server's self-signed TLS certificate.
    #[serde(default)]
    pub cert_fingerprint: Option<String>,

    /// Skip TLS certificate verification (development only).
    #[serde(default)]
    pub insecure_tls: bool,

    /// Unique device identifier displayed to connecting clients.
    pub device_id: String,

    /// Friendly computer name.
    pub device_name: String,

    /// Argon2id PHC hash of the access password.
    pub password_hash: String,

    /// Initial quality profile.
    #[serde(default = "default_quality_mode")]
    pub default_mode: QualityMode,

    /// Bitrate cap (kbps) applied automatically when WebRTC falls back to TURN relay.
    #[serde(default = "default_relay_max_bitrate_kbps")]
    pub relay_max_bitrate_kbps: u32,
}

fn default_server_url() -> String {
    "wss://127.0.0.1:9443".to_string()
}

fn default_quality_mode() -> QualityMode {
    QualityMode::OfficeClarity
}

fn default_relay_max_bitrate_kbps() -> u32 {
    2500
}

pub fn hash_password(plaintext: &str) -> Result<String> {
    let salt = SaltString::generate(&mut OsRng);
    let hash = Argon2::default()
        .hash_password(plaintext.as_bytes(), &salt)
        .map_err(|e| anyhow::anyhow!("argon2 hash failed: {}", e))?
        .to_string();
    Ok(hash)
}

impl HostConfig {
    /// Loads existing config or creates a new one on first run.
    /// Returns `(config, generated_plaintext_password_if_new)`.
    pub fn load_or_init(path: &Path, cli: &CliArgs) -> Result<(Self, Option<String>)> {
        let mut generated_pwd = None;
        let mut dirty = false;

        let mut cfg = if path.exists() {
            let raw = std::fs::read_to_string(path)
                .with_context(|| format!("failed reading {}", path.display()))?;
            toml::from_str::<Self>(&raw)
                .with_context(|| format!("failed parsing {}", path.display()))?
        } else {
            let device_id = cli.device_id.clone().unwrap_or_else(|| {
                let u = Uuid::new_v4().simple().to_string();
                format!("pc-{}", &u[..8])
            });
            let device_name = std::env::var("COMPUTERNAME")
                .or_else(|_| std::env::var("HOSTNAME"))
                .unwrap_or_else(|_| "Win10-PC".to_string());
            let initial_pwd = cli.password.clone().unwrap_or_else(|| {
                let u = Uuid::new_v4().simple().to_string();
                u[..10].to_string()
            });
            generated_pwd = Some(initial_pwd.clone());
            dirty = true;
            Self {
                server_url: cli
                    .server
                    .clone()
                    .unwrap_or_else(default_server_url),
                server_token: cli.server_token.clone(),
                cert_fingerprint: cli.cert_fingerprint.clone(),
                insecure_tls: cli.insecure_tls,
                device_id,
                device_name,
                password_hash: hash_password(&initial_pwd)?,
                default_mode: default_quality_mode(),
                relay_max_bitrate_kbps: default_relay_max_bitrate_kbps(),
            }
        };

        if let Some(s) = &cli.server {
            cfg.server_url = s.clone();
            dirty = true;
        }
        if let Some(id) = &cli.device_id {
            cfg.device_id = id.clone();
            dirty = true;
        }
        if let Some(tok) = &cli.server_token {
            cfg.server_token = Some(tok.clone());
            dirty = true;
        }
        if let Some(fp) = &cli.cert_fingerprint {
            cfg.cert_fingerprint = Some(fp.clone());
            dirty = true;
        }
        if cli.insecure_tls {
            cfg.insecure_tls = true;
        }
        if let Some(pwd) = &cli.password {
            if generated_pwd.is_none() {
                cfg.password_hash = hash_password(pwd)?;
                dirty = true;
            }
        }

        if dirty {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)?;
                }
            }
            let serialized = toml::to_string_pretty(&cfg)?;
            std::fs::write(path, serialized)
                .with_context(|| format!("failed saving {}", path.display()))?;
        }

        Ok((cfg, generated_pwd))
    }
}
