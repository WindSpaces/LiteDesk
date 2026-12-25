mod config;
mod state;
mod tls;
mod turn;

use anyhow::Result;
use argon2::{Argon2, PasswordHash, PasswordVerifier};
use clap::Parser;
use futures_util::{SinkExt, StreamExt};
use litedesk_protocol::{SignalMessage, PROTOCOL_VERSION};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::TcpListener;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;
use tracing::{error, info, warn};
use uuid::Uuid;

use crate::config::{CliArgs, ServerConfig};
use crate::state::{
    now_unix_ms, ActiveSession, AppState, ConnId, CredentialAuthResult, HostCredentials,
    RegisteredHost,
};
use crate::turn::build_ice_servers;
use std::sync::Mutex;

static NEXT_CONN_ID: AtomicU64 = AtomicU64::new(1);

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "litedesk_server=info".into()),
        )
        .init();

    let _ = rustls::crypto::ring::default_provider().install_default();

    let cli = CliArgs::parse();
    let cfg = ServerConfig::load_or_default(&cli.config, &cli)?;
    let listen_addr = cfg.listen.clone();

    let tls_material = if cfg.plain_ws {
        warn!("Running in PLAIN WS mode (no TLS). Use only behind a TLS reverse proxy or on trusted LAN.");
        None
    } else {
        let mat = tls::load_or_generate_tls(
            &cfg.cert_path,
            &cfg.key_path,
            cfg.public_host.as_deref(),
        )?;
        info!("============================================================");
        info!("TLS Certificate SHA-256 Fingerprint (pin this in Client/Host):");
        info!("  {}", mat.sha256_fingerprint);
        info!("============================================================");
        Some(mat)
    };

    let state = Arc::new(AppState::new(cfg));
    let listener = TcpListener::bind(&listen_addr).await?;
    info!(listen = %listen_addr, "LiteDesk signaling server listening");

    loop {
        let (tcp_stream, peer_addr) = listener.accept().await?;
        let state = Arc::clone(&state);
        let acceptor = tls_material.as_ref().map(|m| m.acceptor.clone());

        tokio::spawn(async move {
            if let Some(acceptor) = acceptor {
                match acceptor.accept(tcp_stream).await {
                    Ok(tls_stream) => handle_connection(tls_stream, peer_addr, state).await,
                    Err(err) => warn!(peer = %peer_addr, error = %err, "TLS handshake failed"),
                }
            } else {
                handle_connection(tcp_stream, peer_addr, state).await;
            }
        });
    }
}

async fn handle_connection<S>(stream: S, peer_addr: SocketAddr, state: Arc<AppState>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let ws_stream = match tokio_tungstenite::accept_async(stream).await {
        Ok(ws) => ws,
        Err(err) => {
            warn!(peer = %peer_addr, error = %err, "WebSocket upgrade failed");
            return;
        }
    };

    let conn_id: ConnId = NEXT_CONN_ID.fetch_add(1, Ordering::Relaxed);
    info!(conn_id, peer = %peer_addr, "WebSocket connected");

    let (mut ws_sink, mut ws_rx) = ws_stream.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<SignalMessage>();

    let writer = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            match serde_json::to_string(&msg) {
                Ok(text) => {
                    if ws_sink.send(Message::Text(text.into())).await.is_err() {
                        break;
                    }
                }
                Err(err) => error!(error = %err, "Failed serializing outbound SignalMessage"),
            }
        }
    });

    let mut owned_device_id: Option<String> = None;

    while let Some(frame) = ws_rx.next().await {
        let msg = match frame {
            Ok(Message::Text(text)) => match serde_json::from_str::<SignalMessage>(&text) {
                Ok(m) => m,
                Err(err) => {
                    let _ = tx.send(SignalMessage::Error {
                        code: "bad_json".into(),
                        message: format!("invalid signaling message: {}", err),
                    });
                    continue;
                }
            },
            Ok(Message::Close(_)) => break,
            Ok(Message::Ping(_)) | Ok(Message::Pong(_)) => continue,
            Ok(_) => continue,
            Err(err) => {
                warn!(conn_id, error = %err, "WebSocket read error");
                break;
            }
        };

        process_message(
            conn_id,
            peer_addr,
            msg,
            &tx,
            &state,
            &mut owned_device_id,
        )
        .await;
    }

    state.cleanup_connection(conn_id, owned_device_id.as_deref());
    drop(tx);
    let _ = writer.await;
    info!(conn_id, peer = %peer_addr, "WebSocket disconnected");
}

async fn process_message(
    conn_id: ConnId,
    peer_addr: SocketAddr,
    msg: SignalMessage,
    tx: &mpsc::UnboundedSender<SignalMessage>,
    state: &Arc<AppState>,
    owned_device_id: &mut Option<String>,
) {
    match msg {
        SignalMessage::Ping { ts_ms } => {
            let _ = tx.send(SignalMessage::Pong { ts_ms });
        }
        SignalMessage::Pong { .. } => {}

        SignalMessage::HostRegister {
            protocol_version,
            device_id,
            device_name,
            password_hash,
            server_token,
            capabilities,
        } => {
            if protocol_version != PROTOCOL_VERSION {
                let _ = tx.send(SignalMessage::Error {
                    code: "protocol_mismatch".into(),
                    message: format!("expected protocol v{}", PROTOCOL_VERSION),
                });
                return;
            }
            if !state.check_server_token(server_token.as_deref()) {
                state.record_auth_failure(peer_addr.ip());
                let _ = tx.send(SignalMessage::Error {
                    code: "invalid_server_token".into(),
                    message: "server token rejected".into(),
                });
                return;
            }
            if PasswordHash::new(&password_hash).is_err() {
                let _ = tx.send(SignalMessage::Error {
                    code: "invalid_password_hash".into(),
                    message: "password_hash must be a valid Argon2id PHC string".into(),
                });
                return;
            }

            if let Some(prev) = state.hosts.insert(
                device_id.clone(),
                RegisteredHost {
                    conn_id,
                    _device_id: device_id.clone(),
                    device_name: device_name.clone(),
                    password_hash,
                    capabilities,
                    tx: tx.clone(),
                    credentials: Arc::new(Mutex::new(HostCredentials::default())),
                },
            ) {
                if prev.conn_id != conn_id {
                    let _ = prev.tx.send(SignalMessage::Error {
                        code: "replaced".into(),
                        message: "another host registered with the same device_id".into(),
                    });
                }
            }

            *owned_device_id = Some(device_id.clone());
            info!(conn_id, device_id = %device_id, device_name = %device_name, "Host registered");

            let _ = tx.send(SignalMessage::HostRegistered {
                device_id,
                server_version: env!("CARGO_PKG_VERSION").to_string(),
            });
        }

        SignalMessage::HostSyncCredentials {
            invites,
            trusted_devices,
            resumes,
        } => {
            let Some(dev_id) = owned_device_id.as_deref() else {
                return;
            };
            if let Some(host) = state.hosts.get(dev_id) {
                if host.conn_id == conn_id {
                    let inv_count = invites.len();
                    let td_count = trusted_devices.len();
                    let res_count = resumes.len();
                    host.sync_credentials(invites, trusted_devices, resumes);
                    info!(
                        conn_id,
                        device_id = %dev_id,
                        invites = inv_count,
                        trusted_devices = td_count,
                        resumes = res_count,
                        "Synchronized host invite, trusted-device & resume credentials"
                    );
                }
            }
        }

        SignalMessage::ClientConnect {
            protocol_version,
            device_id,
            password,
            client_name,
            client_platform,
            server_token,
            invite_token,
            trust_token,
            resume_token,
            client_device_id,
        } => {
            if protocol_version != PROTOCOL_VERSION {
                let _ = tx.send(SignalMessage::Error {
                    code: "protocol_mismatch".into(),
                    message: format!("expected protocol v{}", PROTOCOL_VERSION),
                });
                return;
            }
            if state.is_ip_rate_limited(peer_addr.ip()) {
                let _ = tx.send(SignalMessage::Error {
                    code: "rate_limited".into(),
                    message: "too many failed authentication attempts; try again later".into(),
                });
                return;
            }
            if !state.check_server_token(server_token.as_deref()) {
                state.record_auth_failure(peer_addr.ip());
                let _ = tx.send(SignalMessage::Error {
                    code: "invalid_server_token".into(),
                    message: "server token rejected".into(),
                });
                return;
            }

            let Some(host) = state.hosts.get(&device_id).map(|h| h.clone()) else {
                let _ = tx.send(SignalMessage::Error {
                    code: "host_offline".into(),
                    message: format!("device '{}' is not online", device_id),
                });
                return;
            };

            let mut auth_method = "password".to_string();
            let mut matched_invite_id: Option<String> = None;
            let mut matched_trusted_id: Option<String> = None;
            let mut matched_resume_id: Option<String> = None;

            if let Some(res_tok) = resume_token.as_deref().filter(|s| !s.trim().is_empty()) {
                match host.verify_resume_token(res_tok, client_device_id.as_deref(), now_unix_ms()) {
                    CredentialAuthResult::ResumeOk { resume_id } => {
                        auth_method = "resume".to_string();
                        matched_resume_id = Some(resume_id);
                    }
                    CredentialAuthResult::ResumeExpired => {
                        let _ = tx.send(SignalMessage::Error {
                            code: "resume_expired".into(),
                            message: "session recovery window expired; please reconnect and re-request approval".into(),
                        });
                        return;
                    }
                    _ => {
                        let _ = tx.send(SignalMessage::Error {
                            code: "resume_revoked".into(),
                            message: "session recovery credential was revoked or invalid".into(),
                        });
                        return;
                    }
                }
            } else if let Some(inv_tok) = invite_token.as_deref().filter(|s| !s.trim().is_empty()) {
                match host.verify_and_consume_invite(inv_tok, now_unix_ms()) {
                    CredentialAuthResult::InviteOk { invite_id } => {
                        auth_method = "invite".to_string();
                        matched_invite_id = Some(invite_id);
                    }
                    CredentialAuthResult::InviteExpired => {
                        let _ = tx.send(SignalMessage::Error {
                            code: "invite_expired".into(),
                            message: "temporary invite has expired".into(),
                        });
                        return;
                    }
                    _ => {
                        state.record_auth_failure(peer_addr.ip());
                        let _ = tx.send(SignalMessage::Error {
                            code: "invite_invalid".into(),
                            message: "temporary invite is invalid, already used, or revoked".into(),
                        });
                        return;
                    }
                }
            } else if let Some(tr_tok) = trust_token.as_deref().filter(|s| !s.trim().is_empty()) {
                match host.verify_trust_token(tr_tok) {
                    CredentialAuthResult::TrustedOk { device_key_id } => {
                        auth_method = "trusted_device".to_string();
                        matched_trusted_id = Some(device_key_id);
                    }
                    _ => {
                        state.record_auth_failure(peer_addr.ip());
                        let _ = tx.send(SignalMessage::Error {
                            code: "trust_revoked".into(),
                            message: "trusted device credential was revoked or invalid".into(),
                        });
                        return;
                    }
                }
            } else {
                let hash_clone = host.password_hash.clone();
                let pwd_clone = password;
                let verified = tokio::task::spawn_blocking(move || {
                    PasswordHash::new(&hash_clone)
                        .ok()
                        .and_then(|parsed| {
                            Argon2::default()
                                .verify_password(pwd_clone.as_bytes(), &parsed)
                                .ok()
                        })
                        .is_some()
                })
                .await
                .unwrap_or(false);

                if !verified {
                    state.record_auth_failure(peer_addr.ip());
                    warn!(peer = %peer_addr, device_id = %device_id, "Client password verification failed");
                    let _ = tx.send(SignalMessage::Error {
                        code: "invalid_password".into(),
                        message: "incorrect access password".into(),
                    });
                    return;
                }
            }

            state.clear_auth_failures(peer_addr.ip());

            let session_id = Uuid::new_v4().to_string();
            let ice_servers = build_ice_servers(&state.config, &session_id);

            state.sessions.insert(
                session_id.clone(),
                ActiveSession {
                    session_id: session_id.clone(),
                    host_conn_id: host.conn_id,
                    host_tx: host.tx.clone(),
                    client_conn_id: conn_id,
                    client_tx: tx.clone(),
                },
            );

            info!(
                session_id = %session_id,
                device_id = %device_id,
                client_name = %client_name,
                ?client_platform,
                auth_method = %auth_method,
                "Session approved"
            );

            let _ = host.tx.send(SignalMessage::IncomingSession {
                session_id: session_id.clone(),
                client_name,
                client_platform,
                ice_servers: ice_servers.clone(),
                auth_method: Some(auth_method),
                invite_id: matched_invite_id,
                trusted_device_id: matched_trusted_id,
                resume_id: matched_resume_id,
                client_device_id,
            });

            let _ = tx.send(SignalMessage::SessionApproved {
                session_id,
                host_name: host.device_name,
                host_capabilities: host.capabilities,
                ice_servers,
            });
        }

        SignalMessage::SdpOffer { session_id, sdp } => {
            forward_to_peer(
                conn_id,
                &session_id,
                SignalMessage::SdpOffer {
                    session_id: session_id.clone(),
                    sdp,
                },
                state,
            );
        }

        SignalMessage::SdpAnswer { session_id, sdp } => {
            forward_to_peer(
                conn_id,
                &session_id,
                SignalMessage::SdpAnswer {
                    session_id: session_id.clone(),
                    sdp,
                },
                state,
            );
        }

        SignalMessage::IceCandidate {
            session_id,
            candidate,
            sdp_mid,
            sdp_mline_index,
        } => {
            forward_to_peer(
                conn_id,
                &session_id,
                SignalMessage::IceCandidate {
                    session_id: session_id.clone(),
                    candidate,
                    sdp_mid,
                    sdp_mline_index,
                },
                state,
            );
        }

        SignalMessage::SessionEnd { session_id, reason } => {
            if let Some((_, sess)) = state.sessions.remove(&session_id) {
                let peer_tx = if sess.host_conn_id == conn_id {
                    &sess.client_tx
                } else if sess.client_conn_id == conn_id {
                    &sess.host_tx
                } else {
                    return;
                };
                let _ = peer_tx.send(SignalMessage::SessionEnd { session_id, reason });
            }
        }

        other => {
            warn!(conn_id, ?other, "Unexpected client/host message ignored");
        }
    }
}

fn forward_to_peer(
    sender_conn_id: ConnId,
    session_id: &str,
    msg: SignalMessage,
    state: &Arc<AppState>,
) {
    if let Some(sess) = state.sessions.get(session_id) {
        let target = if sess.host_conn_id == sender_conn_id {
            Some(&sess.client_tx)
        } else if sess.client_conn_id == sender_conn_id {
            Some(&sess.host_tx)
        } else {
            None
        };
        if let Some(tx) = target {
            let _ = tx.send(msg);
        }
    }
}
