use anyhow::{Context, Result};
use clap::Parser;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Parser)]
#[command(
    name = "litedesk-server",
    about = "Lightweight TLS signaling & TURN credential server for LiteDesk"
)]
pub struct CliArgs {
    /// Path to TOML configuration file.
    #[arg(short, long, default_value = "litedesk-server.toml")]
    pub config: PathBuf,

    /// Override listen address (e.g. 0.0.0.0:9443).
    #[arg(long)]
    pub listen: Option<String>,

    /// Override public IP or domain embedded into generated TLS cert and ICE URLs.
    #[arg(long)]
    pub public_host: Option<String>,

    /// Disable TLS (only recommended behind a TLS-terminating reverse proxy or local LAN debug).
    #[arg(long)]
    pub plain_ws: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServerConfig {
    /// Bind address for the WebSocket signaling server.
    #[serde(default = "default_listen")]
    pub listen: String,

    /// Public IP or domain of this VPS (used for auto-TLS SAN and STUN/TURN URLs).
    #[serde(default)]
    pub public_host: Option<String>,

    /// Optional shared private token required by both host and client to use this server.
    #[serde(default)]
    pub server_token: Option<String>,

    /// Disable TLS (plain ws://). Defaults to false (wss:// enabled).
    #[serde(default)]
    pub plain_ws: bool,

    /// Path to TLS certificate PEM (auto-generated if missing).
    #[serde(default = "default_cert_path")]
    pub cert_path: PathBuf,

    /// Path to TLS private key PEM (auto-generated if missing).
    #[serde(default = "default_key_path")]
    pub key_path: PathBuf,

    /// Extra STUN URLs advertised to peers for P2P NAT traversal.
    #[serde(default = "default_stun_urls")]
    pub stun_urls: Vec<String>,

    /// Coturn port (default 3478).
    #[serde(default = "default_turn_port")]
    pub turn_port: u16,

    /// Shared secret matching `static-auth-secret` in coturn (`turnserver.conf`).
    #[serde(default)]
    pub turn_secret: Option<String>,

    /// Lifetime (seconds) of generated temporary TURN credentials.
    #[serde(default = "default_turn_ttl_secs")]
    pub turn_ttl_secs: u64,
}

fn default_listen() -> String {
    "0.0.0.0:9443".to_string()
}

fn default_cert_path() -> PathBuf {
    PathBuf::from("certs/server.crt")
}

fn default_key_path() -> PathBuf {
    PathBuf::from("certs/server.key")
}

fn default_stun_urls() -> Vec<String> {
    vec![
        "stun:stun.miwifi.com:3478".to_string(),
        "stun:stun.qq.com:3478".to_string(),
    ]
}

fn default_turn_port() -> u16 {
    3478
}

fn default_turn_ttl_secs() -> u64 {
    12 * 3600
}

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            listen: default_listen(),
            public_host: None,
            server_token: None,
            plain_ws: false,
            cert_path: default_cert_path(),
            key_path: default_key_path(),
            stun_urls: default_stun_urls(),
            turn_port: default_turn_port(),
            turn_secret: None,
            turn_ttl_secs: default_turn_ttl_secs(),
        }
    }
}

impl ServerConfig {
    pub fn load_or_default(path: &Path, cli: &CliArgs) -> Result<Self> {
        let mut cfg = if path.exists() {
            let raw = std::fs::read_to_string(path)
                .with_context(|| format!("failed reading config file {}", path.display()))?;
            toml::from_str(&raw)
                .with_context(|| format!("failed parsing TOML config {}", path.display()))?
        } else {
            Self::default()
        };

        if let Some(listen) = &cli.listen {
            cfg.listen = listen.clone();
        }
        if let Some(host) = &cli.public_host {
            cfg.public_host = Some(host.clone());
        }
        if cli.plain_ws {
            cfg.plain_ws = true;
        }
        Ok(cfg)
    }
}
