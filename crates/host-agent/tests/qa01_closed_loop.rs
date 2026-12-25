//! QA-01 Cross-Module Closed-Loop Integration Tests (v1.1 Phase 1).
//!
//! Spawns the real `litedesk-server` and `litedesk-host` binaries and acts as a real
//! WebSocket + WebRTC (`webrtc-rs`) client to prove end-to-end:
//! 1. Single-use invite -> approval required (no SDP before approve) -> minimal default perms (AUTH-05)
//!    -> unauthorized audio/clipboard/admin commands blocked -> consumed invite replay blocked
//!    -> abrupt disconnect -> short-lived resume_token recovers WITHOUT re-consuming invite or re-prompting approval (RL-04)
//!    -> permission downgrade immediately invalidates resume_token (`resume_revoked`).
//! 2. Host reject prevents any SDP/media establishment (AUTH-01 / QA-01 #2).
//! 3. Trusted device created from Viewer session NEVER escalates to mouse/keyboard/admin in unattended mode (AUTH-06 / #14),
//!    explicit user disconnect invalidates resume_token, and removing trusted device kicks session + blocks trust & resume.

use futures_util::{SinkExt, StreamExt};
use litedesk_protocol::{
    ClientPlatform, ControlMessage, IceServerConfig, SessionPermissions, SessionRole,
    SignalMessage, DC_CONTROL_RELIABLE, PROTOCOL_VERSION,
};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::mpsc;
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;
use webrtc::api::media_engine::{MediaEngine, MIME_TYPE_H264, MIME_TYPE_OPUS};
use webrtc::api::APIBuilder;
use webrtc::data_channel::data_channel_message::DataChannelMessage;
use webrtc::data_channel::RTCDataChannel;
use webrtc::ice_transport::ice_candidate::RTCIceCandidateInit;
use webrtc::ice_transport::ice_server::RTCIceServer;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
use webrtc::peer_connection::RTCPeerConnection;
use webrtc::rtp_transceiver::rtp_codec::{RTCRtpCodecCapability, RTCRtpCodecParameters, RTPCodecType};

struct ChildGuard(Child);
impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_tcp_port() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind free port");
    listener.local_addr().unwrap().port()
}

fn find_workspace_binary(name: &str) -> PathBuf {
    let exe = if cfg!(windows) {
        format!("{}.exe", name)
    } else {
        name.to_string()
    };
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let ws_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("workspace root");
    let candidates = [
        ws_root.join("target").join("debug").join(&exe),
        ws_root.join("target").join("release").join(&exe),
    ];
    for c in &candidates {
        if c.is_file() {
            return c.clone();
        }
    }
    // Build the requested binary on demand in debug mode.
    let pkg = match name {
        "litedesk-server" => "litedesk-server",
        "litedesk-host" => "litedesk-host",
        other => other,
    };
    let status = Command::new("cargo")
        .args(["build", "-p", pkg])
        .current_dir(ws_root)
        .status()
        .expect("failed running cargo build");
    assert!(status.success(), "cargo build -p {} failed", pkg);
    ws_root.join("target").join("debug").join(&exe)
}

fn drop_action(actions_dir: &Path, payload: serde_json::Value) {
    std::fs::create_dir_all(actions_dir).unwrap();
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let tmp = actions_dir.join(format!("{}.tmp", ts));
    let dst = actions_dir.join(format!("{}.json", ts));
    std::fs::write(&tmp, serde_json::to_string(&payload).unwrap()).unwrap();
    std::fs::rename(&tmp, &dst).unwrap();
}

async fn wait_for_state<F>(state_file: &Path, timeout_secs: u64, pred: F) -> serde_json::Value
where
    F: Fn(&serde_json::Value) -> bool,
{
    let deadline = tokio::time::Instant::now() + Duration::from_secs(timeout_secs);
    loop {
        if let Ok(raw) = std::fs::read_to_string(state_file) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                if pred(&val) {
                    return val;
                }
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for host runtime state condition (last={:?})",
            std::fs::read_to_string(state_file).ok()
        );
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
}

type WsStream =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn ws_connect_and_send(url: &str, msg: SignalMessage) -> WsStream {
    let (mut ws, _) = tokio_tungstenite::connect_async(url)
        .await
        .expect("ws connect");
    ws.send(Message::Text(serde_json::to_string(&msg).unwrap().into()))
        .await
        .expect("ws send");
    ws
}

async fn ws_next_signal(ws: &mut WsStream, secs: u64) -> SignalMessage {
    let res = timeout(Duration::from_secs(secs), async {
        while let Some(frame) = ws.next().await {
            if let Ok(Message::Text(txt)) = frame {
                if let Ok(m) = serde_json::from_str::<SignalMessage>(&txt) {
                    return m;
                }
            }
        }
        panic!("ws closed unexpectedly before receiving expected signal");
    })
    .await
    .expect("timeout waiting for SignalMessage");
    res
}

struct LiveClientSession {
    session_id: String,
    ws: WsStream,
    pc: Arc<RTCPeerConnection>,
    dc_ctrl: Arc<RTCDataChannel>,
    ctrl_rx: mpsc::UnboundedReceiver<ControlMessage>,
}

impl LiveClientSession {
    async fn complete_webrtc(
        mut ws: WsStream,
        session_id: String,
        ice_servers: Vec<IceServerConfig>,
    ) -> Self {
        let mut media_engine = MediaEngine::default();
        media_engine
            .register_codec(
                RTCRtpCodecParameters {
                    capability: RTCRtpCodecCapability {
                        mime_type: MIME_TYPE_H264.to_owned(),
                        clock_rate: 90_000,
                        channels: 0,
                        sdp_fmtp_line:
                            "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e02a"
                                .to_owned(),
                        ..Default::default()
                    },
                    payload_type: 102,
                    ..Default::default()
                },
                RTPCodecType::Video,
            )
            .unwrap();
        media_engine
            .register_codec(
                RTCRtpCodecParameters {
                    capability: RTCRtpCodecCapability {
                        mime_type: MIME_TYPE_OPUS.to_owned(),
                        clock_rate: 48_000,
                        channels: 2,
                        sdp_fmtp_line: "minptime=10;useinbandfec=1".to_owned(),
                        ..Default::default()
                    },
                    payload_type: 111,
                    ..Default::default()
                },
                RTPCodecType::Audio,
            )
            .unwrap();
        let api = APIBuilder::new().with_media_engine(media_engine).build();
        let rtc_ice: Vec<RTCIceServer> = ice_servers
            .into_iter()
            .map(|s| RTCIceServer {
                urls: s.urls,
                username: s.username.unwrap_or_default(),
                credential: s.credential.unwrap_or_default(),
                ..Default::default()
            })
            .collect();
        let pc = Arc::new(
            api.new_peer_connection(RTCConfiguration {
                ice_servers: rtc_ice,
                ..Default::default()
            })
            .await
            .unwrap(),
        );

        let (ctrl_tx, ctrl_rx) = mpsc::unbounded_channel::<ControlMessage>();
        let (dc_ready_tx, mut dc_ready_rx) = mpsc::unbounded_channel::<Arc<RTCDataChannel>>();
        let (ice_out_tx, mut ice_out_rx) = mpsc::unbounded_channel::<SignalMessage>();

        {
            let sid = session_id.clone();
            pc.on_ice_candidate(Box::new(move |cand| {
                let sid = sid.clone();
                let ice_out_tx = ice_out_tx.clone();
                Box::pin(async move {
                    if let Some(c) = cand {
                        if let Ok(init) = c.to_json() {
                            let _ = ice_out_tx.send(SignalMessage::IceCandidate {
                                session_id: sid,
                                candidate: init.candidate,
                                sdp_mid: init.sdp_mid,
                                sdp_mline_index: init.sdp_mline_index,
                            });
                        }
                    }
                })
            }));
        }

        {
            let ctrl_tx = ctrl_tx.clone();
            let dc_ready_tx = dc_ready_tx.clone();
            pc.on_data_channel(Box::new(move |dc: Arc<RTCDataChannel>| {
                let ctrl_tx = ctrl_tx.clone();
                let dc_ready_tx = dc_ready_tx.clone();
                Box::pin(async move {
                    if dc.label() == DC_CONTROL_RELIABLE {
                        let dc_open = Arc::clone(&dc);
                        let dc_ready_tx2 = dc_ready_tx.clone();
                        dc.on_open(Box::new(move || {
                            let _ = dc_ready_tx2.send(Arc::clone(&dc_open));
                            Box::pin(async {})
                        }));
                        dc.on_message(Box::new(move |msg: DataChannelMessage| {
                            if let Ok(s) = std::str::from_utf8(&msg.data) {
                                if let Ok(c) = serde_json::from_str::<ControlMessage>(s) {
                                    let _ = ctrl_tx.send(c);
                                }
                            }
                            Box::pin(async {})
                        }));
                    }
                })
            }));
        }

        // Wait for SDP Offer, answer it, exchange ICE until control DataChannel opens.
        let offer_sdp = loop {
            match ws_next_signal(&mut ws, 10).await {
                SignalMessage::SdpOffer { session_id: s, sdp } if s == session_id => break sdp,
                SignalMessage::IceCandidate {
                    candidate,
                    sdp_mid,
                    sdp_mline_index,
                    ..
                } => {
                    let _ = pc
                        .add_ice_candidate(RTCIceCandidateInit {
                            candidate,
                            sdp_mid,
                            sdp_mline_index,
                            username_fragment: None,
                        })
                        .await;
                }
                other => panic!("expected SdpOffer, got {:?}", other),
            }
        };

        pc.set_remote_description(RTCSessionDescription::offer(offer_sdp).unwrap())
            .await
            .unwrap();
        let answer = pc.create_answer(None).await.unwrap();
        pc.set_local_description(answer.clone()).await.unwrap();
        ws.send(Message::Text(
            serde_json::to_string(&SignalMessage::SdpAnswer {
                session_id: session_id.clone(),
                sdp: answer.sdp,
            })
            .unwrap()
            .into(),
        ))
        .await
        .unwrap();

        let dc_ctrl = timeout(Duration::from_secs(15), async {
            loop {
                tokio::select! {
                    Some(dc) = dc_ready_rx.recv() => break dc,
                    Some(out_ice) = ice_out_rx.recv() => {
                        let _ = ws.send(Message::Text(serde_json::to_string(&out_ice).unwrap().into())).await;
                    }
                    Some(Ok(Message::Text(txt))) = ws.next() => {
                        if let Ok(SignalMessage::IceCandidate { candidate, sdp_mid, sdp_mline_index, .. }) = serde_json::from_str(&txt) {
                            let _ = pc.add_ice_candidate(RTCIceCandidateInit {
                                candidate,
                                sdp_mid,
                                sdp_mline_index,
                                username_fragment: None,
                            }).await;
                        }
                    }
                }
            }
        })
        .await
        .expect("timed out waiting for control DataChannel open");

        Self {
            session_id,
            ws,
            pc,
            dc_ctrl,
            ctrl_rx,
        }
    }

    async fn send_ctrl(&self, msg: &ControlMessage) {
        let json = serde_json::to_string(msg).unwrap();
        self.dc_ctrl.send_text(json).await.expect("dc_ctrl send");
    }

    async fn drop_abruptly(mut self) {
        let _ = self.pc.close().await;
        let _ = self.ws.close(None).await;
    }

    async fn disconnect_explicitly(mut self) {
        let _ = self
            .ws
            .send(Message::Text(
                serde_json::to_string(&SignalMessage::SessionEnd {
                    session_id: self.session_id.clone(),
                    reason: "user_disconnect".into(),
                })
                .unwrap()
                .into(),
            ))
            .await;
        let _ = self.pc.close().await;
        let _ = self.ws.close(None).await;
    }
}

#[tokio::test]
async fn qa01_phase1_closed_loop_invite_resume_minimal_perms_and_trusted_boundaries() {
    let server_bin = find_workspace_binary("litedesk-server");
    let host_bin = find_workspace_binary("litedesk-host");

    let run_id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis();
    let tmp = std::env::temp_dir().join(format!("litedesk_qa01_{}", run_id));
    let server_dir = tmp.join("server");
    let host_dir = tmp.join("host");
    let actions_dir = host_dir.join("host-actions");
    let state_file = host_dir.join("host-runtime-state.json");
    let policy_file = host_dir.join("input-policy.json");
    std::fs::create_dir_all(&server_dir).unwrap();
    std::fs::create_dir_all(&actions_dir).unwrap();

    let port = free_tcp_port();
    let ws_url = format!("ws://127.0.0.1:{}", port);
    let server_token = "qa01-secret-token";
    let device_id = format!("pc-qa01-{}", run_id % 100000);

    let server_toml = server_dir.join("litedesk-server.toml");
    std::fs::write(
        &server_toml,
        format!(
            "listen = \"127.0.0.1:{}\"\nserver_token = \"{}\"\nplain_ws = true\nstun_urls = []\n",
            port, server_token
        ),
    )
    .unwrap();

    let _server_guard = ChildGuard(
        Command::new(&server_bin)
            .args(["--config", server_toml.to_str().unwrap()])
            .current_dir(&server_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn litedesk-server"),
    );

    tokio::time::sleep(Duration::from_millis(500)).await;

    std::fs::write(
        &policy_file,
        serde_json::json!({
            "disableRemoteMouse": false,
            "disableRemoteKeyboard": false,
            "allowMultiClient": true,
            "maxClients": 4,
            "requireApproval": true,
            "multiControllerCollab": false,
            "resumeWindowSecs": 180
        })
        .to_string(),
    )
    .unwrap();

    let host_toml = host_dir.join("litedesk-host.toml");
    let _host_guard = ChildGuard(
        Command::new(&host_bin)
            .env("LITEDESK_SUPPRESS_TOAST", "1")
            .args([
                "--config",
                host_toml.to_str().unwrap(),
                "--server",
                &ws_url,
                "--server-token",
                server_token,
                "--device-id",
                &device_id,
                "--password",
                "Qa01PassWord!",
                "--require-approval",
                "--input-policy",
                policy_file.to_str().unwrap(),
                "--state-file",
                state_file.to_str().unwrap(),
                "--actions-dir",
                actions_dir.to_str().unwrap(),
            ])
            .current_dir(&host_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn litedesk-host"),
    );

    // Wait for host online & state file populated
    wait_for_state(&state_file, 12, |st| {
        st["deviceId"].as_str() == Some(device_id.as_str())
            && st["requireApproval"].as_bool() == Some(true)
    })
    .await;

    // ==================== SCENARIO 1: Single-use invite -> Approval -> Minimal Perms -> Auto-Resume -> Revocation ====================
    drop_action(
        &actions_dir,
        serde_json::json!({
            "action": "create_invite",
            "label": "QA01单次邀请",
            "role": "controller",
            "permissions": SessionPermissions::standard_control(),
            "ttlSecs": 600,
            "singleUse": true
        }),
    );

    let st_inv = wait_for_state(&state_file, 8, |st| {
        st["activeInvites"]
            .as_array()
            .map(|a| !a.is_empty())
            .unwrap_or(false)
    })
    .await;
    let invite_token = st_inv["activeInvites"][0]["inviteToken"]
        .as_str()
        .unwrap()
        .to_string();
    // Wait briefly for HostSyncCredentials to land on server
    tokio::time::sleep(Duration::from_millis(250)).await;

    let mut ws1 = ws_connect_and_send(
        &ws_url,
        SignalMessage::ClientConnect {
            protocol_version: PROTOCOL_VERSION,
            device_id: device_id.clone(),
            password: String::new(),
            client_name: "QA01-Phone".into(),
            client_platform: ClientPlatform::Android,
            server_token: Some(server_token.into()),
            invite_token: Some(invite_token.clone()),
            trust_token: None,
            resume_token: None,
            client_device_id: Some("qa01-client-dev-1".into()),
        },
    )
    .await;

    let (sid1, ice1) = match ws_next_signal(&mut ws1, 6).await {
        SignalMessage::SessionApproved {
            session_id,
            ice_servers,
            ..
        } => (session_id, ice_servers),
        other => panic!("expected SessionApproved, got {:?}", other),
    };

    // Confirm pending approval card exists and NO SdpOffer arrives before approval (AUTH-01 #1)
    wait_for_state(&state_file, 6, |st| {
        st["pendingRequests"]
            .as_array()
            .map(|a| a.iter().any(|r| r["sessionId"].as_str() == Some(sid1.as_str())))
            .unwrap_or(false)
    })
    .await;
    assert!(
        timeout(Duration::from_millis(450), ws1.next()).await.is_err(),
        "host MUST NOT send SdpOffer before approval!"
    );

    // Consumed single-use invite CANNOT be replayed (PRIV-03 #1)
    let mut ws_replay = ws_connect_and_send(
        &ws_url,
        SignalMessage::ClientConnect {
            protocol_version: PROTOCOL_VERSION,
            device_id: device_id.clone(),
            password: String::new(),
            client_name: "Attacker".into(),
            client_platform: ClientPlatform::Windows,
            server_token: Some(server_token.into()),
            invite_token: Some(invite_token.clone()),
            trust_token: None,
            resume_token: None,
            client_device_id: Some("qa01-attacker".into()),
        },
    )
    .await;
    match ws_next_signal(&mut ws_replay, 5).await {
        SignalMessage::Error { code, .. } => assert_eq!(code, "invite_invalid"),
        other => panic!("expected invite_invalid on single-use replay, got {:?}", other),
    }

    // Approve with AUTH-05 minimal control permissions (mouse+keyboard ONLY; clipboard/audio/file/admin OFF)
    drop_action(
        &actions_dir,
        serde_json::json!({
            "action": "approve_session",
            "sessionId": sid1,
            "role": "controller",
            "permissions": SessionPermissions::standard_control(),
            "trustDevice": false,
            "unattendedAllowed": false
        }),
    );

    let mut sess1 = LiveClientSession::complete_webrtc(ws1, sid1.clone(), ice1).await;

    // Collect SessionPermissionsSync AND SessionResumeGrant over DTLS DataChannel
    let mut got_perms: Option<(SessionRole, SessionPermissions)> = None;
    let mut got_resume_token: Option<String> = None;
    timeout(Duration::from_secs(8), async {
        while got_perms.is_none() || got_resume_token.is_none() {
            if let Some(cmsg) = sess1.ctrl_rx.recv().await {
                match cmsg {
                    ControlMessage::SessionPermissionsSync {
                        role, permissions, ..
                    } => {
                        got_perms = Some((role, permissions));
                    }
                    ControlMessage::SessionResumeGrant {
                        resume_token,
                        expires_at_ms,
                        window_secs,
                    } => {
                        assert!(resume_token.starts_with("res_"));
                        assert!(expires_at_ms > 0);
                        assert_eq!(window_secs, 180);
                        got_resume_token = Some(resume_token);
                    }
                    _ => {}
                }
            }
        }
    })
    .await
    .expect("timed out waiting for initial permissions & resume grant");

    let (role1, perms1) = got_perms.unwrap();
    assert_eq!(role1, SessionRole::Controller);
    assert!(perms1.view && perms1.mouse && perms1.keyboard);
    assert!(
        !perms1.clipboard && !perms1.audio && !perms1.file_transfer && !perms1.admin,
        "AUTH-05 violated: minimal defaults must not grant clipboard/audio/file/admin!"
    );

    let resume_token = got_resume_token.unwrap();
    // RL-04 #5: Resume token secret MUST NEVER appear on disk in host runtime state or json files
    for entry in std::fs::read_dir(&host_dir).unwrap().flatten() {
        if entry.path().is_file() {
            if let Ok(text) = std::fs::read_to_string(entry.path()) {
                assert!(
                    !text.contains(&resume_token),
                    "RL-04 #5 violated: resume token leaked into {}",
                    entry.path().display()
                );
            }
        }
    }

    // QA-01 #3: Client attempts unauthorized clipboard/audio enable -> host refuses escalation!
    sess1
        .send_ctrl(&ControlMessage::SetClipboardAutoSync { enabled: true })
        .await;
    sess1
        .send_ctrl(&ControlMessage::SetAudioEnabled { enabled: true })
        .await;
    sess1.send_ctrl(&ControlMessage::RequestClipboardRead).await;
    sess1
        .send_ctrl(&ControlMessage::StatsPing {
            seq: 1,
            client_ts_ms: 12345,
        })
        .await;

    timeout(Duration::from_secs(5), async {
        while let Some(cmsg) = sess1.ctrl_rx.recv().await {
            match cmsg {
                ControlMessage::ClipboardOnce { .. } | ControlMessage::ClipboardSync { .. } => {
                    panic!("QA-01 #3 violated: host returned clipboard without clipboard permission!");
                }
                ControlMessage::StatsPong { permissions, .. } => {
                    let p = permissions.expect("permissions in StatsPong");
                    assert!(!p.clipboard && !p.audio && !p.file_transfer && !p.admin);
                    break;
                }
                _ => {}
            }
        }
    })
    .await
    .expect("timed out waiting for StatsPong");

    // RL-04 #3 & #5 + Scenario #11: Drop network abruptly -> reconnect using ONLY resume_token!
    sess1.drop_abruptly().await;
    tokio::time::sleep(Duration::from_millis(350)).await;

    let mut ws_res = ws_connect_and_send(
        &ws_url,
        SignalMessage::ClientConnect {
            protocol_version: PROTOCOL_VERSION,
            device_id: device_id.clone(),
            password: String::new(),
            client_name: "QA01-Phone".into(),
            client_platform: ClientPlatform::Android,
            server_token: Some(server_token.into()),
            invite_token: None, // NEVER re-submitting single-use invite!
            trust_token: None,
            resume_token: Some(resume_token.clone()),
            client_device_id: Some("qa01-client-dev-1".into()),
        },
    )
    .await;

    let (sid_res, ice_res) = match ws_next_signal(&mut ws_res, 6).await {
        SignalMessage::SessionApproved {
            session_id,
            ice_servers,
            ..
        } => (session_id, ice_servers),
        other => panic!("expected SessionApproved on resume, got {:?}", other),
    };

    // Host MUST NOT pop any approval request AND MUST send SdpOffer immediately!
    let mut sess_res = LiveClientSession::complete_webrtc(ws_res, sid_res.clone(), ice_res).await;
    let st_after_res = wait_for_state(&state_file, 6, |st| {
        st["activeSessions"]
            .as_array()
            .map(|a| a.iter().any(|s| s["sessionId"].as_str() == Some(sid_res.as_str())))
            .unwrap_or(false)
    })
    .await;
    assert!(
        st_after_res["pendingRequests"]
            .as_array()
            .unwrap()
            .is_empty(),
        "RL-04 #5 violated: auto-resume created a duplicate approval request!"
    );
    assert_eq!(
        st_after_res["activeSessions"].as_array().unwrap().len(),
        1,
        "5.2 violated: auto-resume left a duplicate session!"
    );

    // Verify resumed permissions stayed minimal (NO escalation, RL-04 #4)
    let resumed_perms = timeout(Duration::from_secs(6), async {
        while let Some(cmsg) = sess_res.ctrl_rx.recv().await {
            if let ControlMessage::SessionPermissionsSync {
                role, permissions, ..
            } = cmsg
            {
                return (role, permissions);
            }
        }
        panic!("closed before permissions sync");
    })
    .await
    .unwrap();
    assert_eq!(resumed_perms.0, SessionRole::Controller);
    assert_eq!(resumed_perms.1, SessionPermissions::standard_control());

    // RL-04 #6 + Scenario #12: Revoking permissions (downgrade to Viewer) immediately invalidates resume_token!
    drop_action(
        &actions_dir,
        serde_json::json!({
            "action": "update_session_permissions",
            "sessionId": sid_res,
            "role": "viewer",
            "permissions": SessionPermissions::view_only()
        }),
    );
    tokio::time::sleep(Duration::from_millis(450)).await;
    sess_res.drop_abruptly().await;
    tokio::time::sleep(Duration::from_millis(250)).await;

    let mut ws_after_revoke = ws_connect_and_send(
        &ws_url,
        SignalMessage::ClientConnect {
            protocol_version: PROTOCOL_VERSION,
            device_id: device_id.clone(),
            password: String::new(),
            client_name: "QA01-Phone".into(),
            client_platform: ClientPlatform::Android,
            server_token: Some(server_token.into()),
            invite_token: None,
            trust_token: None,
            resume_token: Some(resume_token.clone()),
            client_device_id: Some("qa01-client-dev-1".into()),
        },
    )
    .await;
    match ws_next_signal(&mut ws_after_revoke, 6).await {
        SignalMessage::Error { code, .. } => assert_eq!(
            code, "resume_revoked",
            "RL-04 #6 violated: old resume_token must be rejected after permission revocation!"
        ),
        other => panic!("expected resume_revoked, got {:?}", other),
    }

    // ==================== SCENARIO 2: Rejected invite NEVER establishes media (QA-01 #2) ====================
    drop_action(
        &actions_dir,
        serde_json::json!({
            "action": "create_invite",
            "label": "将被拒绝",
            "role": "controller",
            "permissions": SessionPermissions::standard_control(),
            "ttlSecs": 300,
            "singleUse": true
        }),
    );
    let st_inv2 = wait_for_state(&state_file, 6, |st| {
        st["activeInvites"]
            .as_array()
            .map(|a| !a.is_empty())
            .unwrap_or(false)
    })
    .await;
    let inv2_tok = st_inv2["activeInvites"][0]["inviteToken"]
        .as_str()
        .unwrap()
        .to_string();
    tokio::time::sleep(Duration::from_millis(200)).await;

    let mut ws_rej = ws_connect_and_send(
        &ws_url,
        SignalMessage::ClientConnect {
            protocol_version: PROTOCOL_VERSION,
            device_id: device_id.clone(),
            password: String::new(),
            client_name: "RejectedPeer".into(),
            client_platform: ClientPlatform::Windows,
            server_token: Some(server_token.into()),
            invite_token: Some(inv2_tok),
            trust_token: None,
            resume_token: None,
            client_device_id: Some("qa01-rej-dev".into()),
        },
    )
    .await;
    let sid_rej = match ws_next_signal(&mut ws_rej, 5).await {
        SignalMessage::SessionApproved { session_id, .. } => session_id,
        other => panic!("expected SessionApproved, got {:?}", other),
    };
    wait_for_state(&state_file, 6, |st| {
        st["pendingRequests"]
            .as_array()
            .map(|a| a.iter().any(|r| r["sessionId"].as_str() == Some(sid_rej.as_str())))
            .unwrap_or(false)
    })
    .await;
    drop_action(
        &actions_dir,
        serde_json::json!({
            "action": "reject_session",
            "sessionId": sid_rej,
            "reason": "host_rejected"
        }),
    );
    match ws_next_signal(&mut ws_rej, 6).await {
        SignalMessage::SessionEnd { reason, .. } => assert_eq!(reason, "host_rejected"),
        other => panic!("expected SessionEnd(host_rejected) without SdpOffer, got {:?}", other),
    }

    // ==================== SCENARIO 3: Viewer trusted device NEVER escalates in unattended mode (AUTH-06 #2 & Scenario #14) ====================
    let mut ws_v = ws_connect_and_send(
        &ws_url,
        SignalMessage::ClientConnect {
            protocol_version: PROTOCOL_VERSION,
            device_id: device_id.clone(),
            password: "Qa01PassWord!".into(),
            client_name: "ViewerTablet".into(),
            client_platform: ClientPlatform::Android,
            server_token: Some(server_token.into()),
            invite_token: None,
            trust_token: None,
            resume_token: None,
            client_device_id: Some("qa01-viewer-dev".into()),
        },
    )
    .await;
    let (sid_v, ice_v) = match ws_next_signal(&mut ws_v, 6).await {
        SignalMessage::SessionApproved {
            session_id,
            ice_servers,
            ..
        } => (session_id, ice_servers),
        other => panic!("expected SessionApproved, got {:?}", other),
    };
    wait_for_state(&state_file, 6, |st| {
        st["pendingRequests"]
            .as_array()
            .map(|a| a.iter().any(|r| r["sessionId"].as_str() == Some(sid_v.as_str())))
            .unwrap_or(false)
    })
    .await;

    // Approve as VIEWER + trustDevice=true (even attempting unattendedAllowed=true must be sanitized to false!)
    drop_action(
        &actions_dir,
        serde_json::json!({
            "action": "approve_session",
            "sessionId": sid_v,
            "role": "viewer",
            "permissions": SessionPermissions::view_only(),
            "trustDevice": true,
            "unattendedAllowed": true
        }),
    );

    let mut sess_v = LiveClientSession::complete_webrtc(ws_v, sid_v, ice_v).await;
    let mut trust_token_v: Option<String> = None;
    let mut trust_key_id_v: Option<String> = None;
    let mut resume_token_v: Option<String> = None;
    timeout(Duration::from_secs(8), async {
        while trust_token_v.is_none() || resume_token_v.is_none() {
            if let Some(cmsg) = sess_v.ctrl_rx.recv().await {
                match cmsg {
                    ControlMessage::TrustGrant {
                        device_key_id,
                        trust_token,
                        ..
                    } => {
                        trust_key_id_v = Some(device_key_id);
                        trust_token_v = Some(trust_token);
                    }
                    ControlMessage::SessionResumeGrant { resume_token, .. } => {
                        resume_token_v = Some(resume_token);
                    }
                    _ => {}
                }
            }
        }
    })
    .await
    .expect("timed out waiting for TrustGrant & SessionResumeGrant");
    let trust_token_v = trust_token_v.unwrap();
    let trust_key_id_v = trust_key_id_v.unwrap();
    let resume_token_v = resume_token_v.unwrap();

    // Explicit user disconnect MUST immediately invalidate resume_token (RL-04 #2)
    sess_v.disconnect_explicitly().await;
    tokio::time::sleep(Duration::from_millis(350)).await;
    let mut ws_after_user_stop = ws_connect_and_send(
        &ws_url,
        SignalMessage::ClientConnect {
            protocol_version: PROTOCOL_VERSION,
            device_id: device_id.clone(),
            password: String::new(),
            client_name: "ViewerTablet".into(),
            client_platform: ClientPlatform::Android,
            server_token: Some(server_token.into()),
            invite_token: None,
            trust_token: None,
            resume_token: Some(resume_token_v),
            client_device_id: Some("qa01-viewer-dev".into()),
        },
    )
    .await;
    match ws_next_signal(&mut ws_after_user_stop, 5).await {
        SignalMessage::Error { code, .. } => assert_eq!(code, "resume_revoked"),
        other => panic!("explicit user stop must revoke resume token, got {:?}", other),
    }

    // Switch host to unattended mode (`requireApproval: false`)
    std::fs::write(
        &policy_file,
        serde_json::json!({
            "disableRemoteMouse": false,
            "disableRemoteKeyboard": false,
            "allowMultiClient": true,
            "maxClients": 4,
            "requireApproval": false,
            "multiControllerCollab": false,
            "resumeWindowSecs": 180
        })
        .to_string(),
    )
    .unwrap();
    wait_for_state(&state_file, 6, |st| {
        st["requireApproval"].as_bool() == Some(false)
    })
    .await;

    // Viewer-trusted device connects in unattended mode -> MUST STAY VIEWER (no mouse/keyboard/admin!)
    let mut ws_unatt = ws_connect_and_send(
        &ws_url,
        SignalMessage::ClientConnect {
            protocol_version: PROTOCOL_VERSION,
            device_id: device_id.clone(),
            password: String::new(),
            client_name: "ViewerTablet".into(),
            client_platform: ClientPlatform::Android,
            server_token: Some(server_token.into()),
            invite_token: None,
            trust_token: Some(trust_token_v.clone()),
            resume_token: None,
            client_device_id: Some("qa01-viewer-dev".into()),
        },
    )
    .await;
    let (sid_u, ice_u) = match ws_next_signal(&mut ws_unatt, 6).await {
        SignalMessage::SessionApproved {
            session_id,
            ice_servers,
            ..
        } => (session_id, ice_servers),
        other => panic!("expected SessionApproved for trusted viewer, got {:?}", other),
    };
    let mut sess_u = LiveClientSession::complete_webrtc(ws_unatt, sid_u, ice_u).await;
    let mut unatt_perms: Option<(SessionRole, SessionPermissions)> = None;
    let mut unatt_resume: Option<String> = None;
    timeout(Duration::from_secs(6), async {
        while unatt_perms.is_none() || unatt_resume.is_none() {
            if let Some(cmsg) = sess_u.ctrl_rx.recv().await {
                match cmsg {
                    ControlMessage::SessionPermissionsSync {
                        role, permissions, ..
                    } => unatt_perms = Some((role, permissions)),
                    ControlMessage::SessionResumeGrant { resume_token, .. } => {
                        unatt_resume = Some(resume_token)
                    }
                    _ => {}
                }
            }
        }
    })
    .await
    .unwrap();
    let (u_role, u_perms) = unatt_perms.unwrap();
    assert_eq!(
        u_role,
        SessionRole::Viewer,
        "AUTH-06 #2 VIOLATED: viewer trusted device escalated to Controller in unattended mode!"
    );
    assert!(!u_perms.mouse && !u_perms.keyboard && !u_perms.admin);

    // AUTH-06 #5: Removing trusted device immediately kicks active session AND revokes both trust & resume!
    drop_action(
        &actions_dir,
        serde_json::json!({
            "action": "remove_trusted_device",
            "deviceKeyId": trust_key_id_v
        }),
    );
    match ws_next_signal(&mut sess_u.ws, 6).await {
        SignalMessage::SessionEnd { reason, .. } => assert_eq!(reason, "trust_revoked"),
        other => panic!("expected SessionEnd(trust_revoked), got {:?}", other),
    }
    tokio::time::sleep(Duration::from_millis(250)).await;

    let mut ws_dead_trust = ws_connect_and_send(
        &ws_url,
        SignalMessage::ClientConnect {
            protocol_version: PROTOCOL_VERSION,
            device_id: device_id.clone(),
            password: String::new(),
            client_name: "ViewerTablet".into(),
            client_platform: ClientPlatform::Android,
            server_token: Some(server_token.into()),
            invite_token: None,
            trust_token: Some(trust_token_v),
            resume_token: None,
            client_device_id: Some("qa01-viewer-dev".into()),
        },
    )
    .await;
    match ws_next_signal(&mut ws_dead_trust, 5).await {
        SignalMessage::Error { code, .. } => assert_eq!(code, "trust_revoked"),
        other => panic!("expected trust_revoked, got {:?}", other),
    }

    let mut ws_dead_res = ws_connect_and_send(
        &ws_url,
        SignalMessage::ClientConnect {
            protocol_version: PROTOCOL_VERSION,
            device_id: device_id.clone(),
            password: String::new(),
            client_name: "ViewerTablet".into(),
            client_platform: ClientPlatform::Android,
            server_token: Some(server_token.into()),
            invite_token: None,
            trust_token: None,
            resume_token: Some(unatt_resume.unwrap()),
            client_device_id: Some("qa01-viewer-dev".into()),
        },
    )
    .await;
    match ws_next_signal(&mut ws_dead_res, 5).await {
        SignalMessage::Error { code, .. } => assert_eq!(code, "resume_revoked"),
        other => panic!("expected resume_revoked after removing trusted device, got {:?}", other),
    }

    let _ = std::fs::remove_dir_all(&tmp);
}
