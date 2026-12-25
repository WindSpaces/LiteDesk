use base64::Engine;
use hmac::{Hmac, Mac};
use litedesk_protocol::IceServerConfig;
use sha1::Sha1;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::config::ServerConfig;

type HmacSha1 = Hmac<Sha1>;

/// Builds the list of ICE servers for a newly authenticated session:
/// 1. Public & self-hosted STUN servers (enabling direct P2P hole-punching first).
/// 2. Time-limited coturn REST credentials (HMAC-SHA1) for TURN relay fallback.
pub fn build_ice_servers(cfg: &ServerConfig, session_id: &str) -> Vec<IceServerConfig> {
    let mut servers = Vec::new();

    let mut stun_urls = Vec::new();
    if let Some(host) = &cfg.public_host {
        if !host.is_empty() {
            stun_urls.push(format!("stun:{}:{}", host, cfg.turn_port));
        }
    }
    for url in &cfg.stun_urls {
        if !stun_urls.contains(url) {
            stun_urls.push(url.clone());
        }
    }
    if !stun_urls.is_empty() {
        servers.push(IceServerConfig {
            urls: stun_urls,
            username: None,
            credential: None,
        });
    }

    if let (Some(host), Some(secret)) = (&cfg.public_host, &cfg.turn_secret) {
        if !host.is_empty() && !secret.is_empty() {
            let now_secs = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            let expiry = now_secs + cfg.turn_ttl_secs;
            let username = format!("{}:{}", expiry, session_id);
            let credential = compute_coturn_credential(secret, &username);

            servers.push(IceServerConfig {
                urls: vec![
                    format!("turn:{}:{}?transport=udp", host, cfg.turn_port),
                    format!("turn:{}:{}?transport=tcp", host, cfg.turn_port),
                ],
                username: Some(username),
                credential: Some(credential),
            });
        }
    }

    servers
}

fn compute_coturn_credential(secret: &str, username: &str) -> String {
    let mut mac =
        HmacSha1::new_from_slice(secret.as_bytes()).expect("HMAC accepts key of any length");
    mac.update(username.as_bytes());
    let result = mac.finalize().into_bytes();
    base64::engine::general_purpose::STANDARD.encode(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_credentials_generated_when_configured() {
        let cfg = ServerConfig {
            public_host: Some("1.2.3.4".to_string()),
            turn_secret: Some("supersecret".to_string()),
            turn_port: 3478,
            ..Default::default()
        };
        let ice = build_ice_servers(&cfg, "sess-1");
        assert_eq!(ice.len(), 2);
        assert!(ice[0].urls[0].starts_with("stun:1.2.3.4:3478"));
        assert!(ice[1].username.as_deref().unwrap().ends_with(":sess-1"));
        assert!(!ice[1].credential.as_deref().unwrap().is_empty());
    }
}
