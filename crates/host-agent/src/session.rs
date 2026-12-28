use anyhow::{Context, Result};
use bytes::Bytes;
use litedesk_protocol::{
    ControlMessage, FastInputEvent, IceServerConfig, QualityMode, SessionPermissions, SessionRole,
    SignalMessage, DC_CONTROL_RELIABLE, DC_FILE_TRANSFER, DC_INPUT_FAST,
};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};
use tracing::{debug, error, info, warn};
use webrtc::api::interceptor_registry::register_default_interceptors;
use webrtc::api::media_engine::{MediaEngine, MIME_TYPE_H264, MIME_TYPE_OPUS};
use webrtc::api::APIBuilder;
use webrtc::data_channel::data_channel_init::RTCDataChannelInit;
use webrtc::data_channel::data_channel_message::DataChannelMessage;
use webrtc::data_channel::RTCDataChannel;
use webrtc::ice_transport::ice_candidate::RTCIceCandidateInit;
use webrtc::ice_transport::ice_connection_state::RTCIceConnectionState;
use webrtc::ice_transport::ice_server::RTCIceServer;
use webrtc::interceptor::registry::Registry;
use webrtc::media::Sample;
use webrtc::peer_connection::configuration::RTCConfiguration;
use webrtc::peer_connection::sdp::session_description::RTCSessionDescription;
use webrtc::peer_connection::RTCPeerConnection;
use webrtc::rtcp::payload_feedbacks::full_intra_request::FullIntraRequest;
use webrtc::rtcp::payload_feedbacks::picture_loss_indication::PictureLossIndication;
use webrtc::rtp_transceiver::rtp_codec::{RTCRtpCodecCapability, RTCRtpCodecParameters, RTPCodecType};
use webrtc::rtp_transceiver::{RTCPFeedback, TYPE_RTCP_FB_CCM, TYPE_RTCP_FB_NACK};
use webrtc::track::track_local::track_local_static_sample::TrackLocalStaticSample;
use webrtc::track::track_local::TrackLocal;

use crate::audio::spawn_audio_capture;
use crate::clipboard::ClipboardBridge;
use crate::file_transfer::{FileScopeConfig, SessionFileHandler};
use crate::input::InputInjector;

#[derive(Debug, Clone)]
pub struct QualityTarget {
    pub mode: QualityMode,
    pub max_bitrate_kbps: u32,
    pub max_fps: u8,
    pub scale: f32,
    pub auto_adapt: bool,
}

impl QualityTarget {
    pub fn from_mode(mode: QualityMode) -> Self {
        match mode {
            QualityMode::OfficeClarity => Self {
                mode,
                max_bitrate_kbps: 4500,
                max_fps: 30,
                scale: 1.0,
                auto_adapt: true,
            },
            QualityMode::SmoothLowLatency => Self {
                mode,
                max_bitrate_kbps: 8000,
                max_fps: 60,
                scale: 1.0,
                auto_adapt: true,
            },
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct LiveTelemetry {
    pub encode_ms: f32,
    pub fps: f32,
    pub bitrate_kbps: u32,
    pub encoder_name: String,
    pub width: u32,
    pub height: u32,
}

struct AudioSub {
    tx: mpsc::Sender<Bytes>,
    enabled: Arc<AtomicBool>,
}

struct HubInner {
    video_subs: HashMap<String, mpsc::Sender<(Bytes, Duration)>>,
    audio_subs: HashMap<String, AudioSub>,
    peer_targets: HashMap<String, (QualityTarget, bool)>,
    pipeline_stop: Option<watch::Sender<bool>>,
}

/// Shared single-capture, single-encode media hub that fans out zero-copy H.264 video
/// and Opus audio frames to any number of simultaneous WebRTC controller sessions.
/// Automatically starts on the 1st controller and shuts down capture threads when the last leaves.
pub struct SharedMediaHub {
    default_mode: QualityMode,
    relay_max_bitrate_kbps: u32,
    inner: Arc<Mutex<HubInner>>,
    force_keyframe: Arc<AtomicBool>,
    quality: Arc<Mutex<QualityTarget>>,
    quality_dirty: Arc<AtomicBool>,
    any_relay: Arc<AtomicBool>,
    any_audio_enabled: Arc<AtomicBool>,
    telemetry: Arc<Mutex<LiveTelemetry>>,
    cursor_visible_tx: watch::Sender<bool>,
}

impl SharedMediaHub {
    pub fn new(default_mode: QualityMode, relay_max_bitrate_kbps: u32) -> Arc<Self> {
        let (cursor_visible_tx, _) = watch::channel(true);
        Arc::new(Self {
            default_mode,
            relay_max_bitrate_kbps,
            inner: Arc::new(Mutex::new(HubInner {
                video_subs: HashMap::new(),
                audio_subs: HashMap::new(),
                peer_targets: HashMap::new(),
                pipeline_stop: None,
            })),
            force_keyframe: Arc::new(AtomicBool::new(true)),
            quality: Arc::new(Mutex::new(QualityTarget::from_mode(default_mode))),
            quality_dirty: Arc::new(AtomicBool::new(false)),
            any_relay: Arc::new(AtomicBool::new(false)),
            // PRIV-02: desktop audio defaults to OFF until an authorized client explicitly enables it.
            any_audio_enabled: Arc::new(AtomicBool::new(false)),
            telemetry: Arc::new(Mutex::new(LiveTelemetry::default())),
            cursor_visible_tx,
        })
    }

    pub fn is_cursor_visible(&self) -> bool {
        *self.cursor_visible_tx.borrow()
    }

    pub fn subscribe_cursor_visible(&self) -> watch::Receiver<bool> {
        self.cursor_visible_tx.subscribe()
    }

    pub fn active_client_count(&self) -> u32 {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        guard.video_subs.len().max(1) as u32
    }

    pub fn request_keyframe(&self) {
        self.force_keyframe.store(true, Ordering::Release);
    }

    pub fn telemetry_snapshot(&self) -> LiveTelemetry {
        self.telemetry
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn attach_peer(
        self: &Arc<Self>,
        session_id: &str,
        peer_audio_enabled: Arc<AtomicBool>,
    ) -> (mpsc::Receiver<(Bytes, Duration)>, mpsc::Receiver<Bytes>) {
        // Shallow 2-frame video buffer per peer so one slow peer never stalls healthy peers.
        let (v_tx, v_rx) = mpsc::channel::<(Bytes, Duration)>(2);
        let (a_tx, a_rx) = mpsc::channel::<Bytes>(8);

        let should_start_pipelines = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.video_subs.insert(session_id.to_string(), v_tx);
            guard.audio_subs.insert(
                session_id.to_string(),
                AudioSub {
                    tx: a_tx,
                    enabled: peer_audio_enabled,
                },
            );
            guard.peer_targets.insert(
                session_id.to_string(),
                (QualityTarget::from_mode(self.default_mode), false),
            );
            self.recompute_locked(&guard, false);

            if guard.pipeline_stop.is_none() {
                let (stop_tx, stop_rx) = watch::channel(false);
                guard.pipeline_stop = Some(stop_tx);
                Some(stop_rx)
            } else {
                None
            }
        };

        // Always emit an immediate IDR keyframe so newly joined controllers render immediately.
        self.force_keyframe.store(true, Ordering::Release);

        if let Some(stop_rx) = should_start_pipelines {
            info!("Starting shared host capture/encode pipeline for remote session(s)");
            self.spawn_shared_pipelines(stop_rx);
        }

        (v_rx, a_rx)
    }

    pub fn detach_peer(&self, session_id: &str) {
        let stop_to_fire = {
            let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            guard.video_subs.remove(session_id);
            guard.audio_subs.remove(session_id);
            guard.peer_targets.remove(session_id);
            if guard.video_subs.is_empty() {
                guard.pipeline_stop.take()
            } else {
                self.recompute_locked(&guard, false);
                None
            }
        };

        if let Some(stop_tx) = stop_to_fire {
            info!("Last remote controller disconnected — stopping shared capture/encode pipeline");
            let _ = stop_tx.send(true);
        }
    }

    pub fn update_peer_quality(&self, session_id: &str, target: QualityTarget) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let is_relay = guard
            .peer_targets
            .get(session_id)
            .map(|(_, r)| *r)
            .unwrap_or(false);
        guard
            .peer_targets
            .insert(session_id.to_string(), (target, is_relay));
        self.recompute_locked(&guard, true);
    }

    pub fn update_peer_relay(&self, session_id: &str, is_relay: bool) {
        let mut guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.peer_targets.get_mut(session_id) {
            entry.1 = is_relay;
            self.recompute_locked(&guard, false);
        }
    }

    pub fn refresh_audio_enabled(&self) {
        let guard = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let any_on = guard
            .audio_subs
            .values()
            .any(|s| s.enabled.load(Ordering::Relaxed));
        self.any_audio_enabled.store(any_on, Ordering::Relaxed);
    }

    fn recompute_locked(&self, guard: &HubInner, allow_kf_on_structural: bool) {
        let any_audio = guard
            .audio_subs
            .values()
            .any(|s| s.enabled.load(Ordering::Relaxed));
        self.any_audio_enabled.store(any_audio, Ordering::Relaxed);

        if guard.peer_targets.is_empty() {
            return;
        }

        let agg = aggregate_peer_targets(&guard.peer_targets, self.relay_max_bitrate_kbps);
        let any_rel = guard.peer_targets.values().any(|(_, r)| *r);
        self.any_relay.store(any_rel, Ordering::Relaxed);

        if let Ok(mut cur) = self.quality.lock() {
            let structural = cur.max_fps != agg.max_fps || (cur.scale - agg.scale).abs() > 0.01;
            let changed = structural
                || cur.max_bitrate_kbps != agg.max_bitrate_kbps
                || cur.auto_adapt != agg.auto_adapt;
            if changed {
                *cur = agg;
                self.quality_dirty.store(true, Ordering::Release);
                if allow_kf_on_structural && structural {
                    self.force_keyframe.store(true, Ordering::Release);
                }
            }
        }
    }

    fn spawn_shared_pipelines(&self, stop_rx: watch::Receiver<bool>) {
        // 1. Shared WASAPI loopback + Opus encoder -> fan-out to every unmuted peer.
        {
            let mut audio_rx =
                spawn_audio_capture(Arc::clone(&self.any_audio_enabled), stop_rx.clone());
            let inner_audio = Arc::clone(&self.inner);
            let mut audio_stop = stop_rx.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = audio_stop.changed() => break,
                        pkt = audio_rx.recv() => {
                            let Some(data) = pkt else { break };
                            let targets: Vec<mpsc::Sender<Bytes>> = {
                                let guard = inner_audio.lock().unwrap_or_else(|e| e.into_inner());
                                guard
                                    .audio_subs
                                    .values()
                                    .filter(|s| s.enabled.load(Ordering::Relaxed))
                                    .map(|s| s.tx.clone())
                                    .collect()
                            };
                            for tx in targets {
                                let _ = tx.try_send(data.clone());
                            }
                        }
                    }
                }
            });
        }

        // 2. Shared DXGI capture + Hardware H.264 MFT encoder -> zero-copy Bytes fan-out.
        let (frame_tx, mut frame_rx) = mpsc::channel::<(Bytes, Duration)>(2);
        {
            let inner_vid = Arc::clone(&self.inner);
            let force_kf = Arc::clone(&self.force_keyframe);
            let mut vid_stop = stop_rx.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = vid_stop.changed() => break,
                        item = frame_rx.recv() => {
                            let Some((data, duration)) = item else { break };
                            let targets: Vec<mpsc::Sender<(Bytes, Duration)>> = {
                                let guard = inner_vid.lock().unwrap_or_else(|e| e.into_inner());
                                guard.video_subs.values().cloned().collect()
                            };
                            let mut any_dropped = false;
                            for tx in targets {
                                if tx.try_send((data.clone(), duration)).is_err() {
                                    any_dropped = true;
                                }
                            }
                            if any_dropped {
                                // Ensure any slow peer that dropped a frame recovers smoothly.
                                force_kf.store(true, Ordering::Release);
                            }
                        }
                    }
                }
            });
        }

        #[cfg(windows)]
        {
            let force_kf = Arc::clone(&self.force_keyframe);
            let quality = Arc::clone(&self.quality);
            let quality_dirty = Arc::clone(&self.quality_dirty);
            let is_relay = Arc::clone(&self.any_relay);
            let relay_cap = self.relay_max_bitrate_kbps;
            let telemetry = Arc::clone(&self.telemetry);
            let cursor_vis_tx = self.cursor_visible_tx.clone();
            std::thread::Builder::new()
                .name("litedesk-video-shared".to_string())
                .spawn(move || {
                    if let Err(e) = run_win_video_loop(
                        frame_tx,
                        stop_rx,
                        force_kf,
                        quality,
                        quality_dirty,
                        is_relay,
                        relay_cap,
                        telemetry,
                        cursor_vis_tx,
                    ) {
                        error!(error = %e, "Shared Windows video capture/encode pipeline exited with error");
                    }
                })
                .expect("failed spawning shared video pipeline thread");
        }
    }
}

pub fn aggregate_peer_targets(
    peers: &HashMap<String, (QualityTarget, bool)>,
    relay_cap_kbps: u32,
) -> QualityTarget {
    let mut min_fps = u8::MAX;
    let mut min_scale = 1.0f32;
    let mut min_bitrate = u32::MAX;
    let mut any_auto = false;

    for (q, is_relay) in peers.values() {
        min_fps = min_fps.min(q.max_fps.clamp(5, 120));
        min_scale = min_scale.min(q.scale.clamp(0.4, 1.0));
        let eff_br = effective_bitrate(q, *is_relay, relay_cap_kbps);
        min_bitrate = min_bitrate.min(eff_br);
        any_auto |= q.auto_adapt;
    }

    if min_fps == u8::MAX {
        return QualityTarget::from_mode(QualityMode::OfficeClarity);
    }

    QualityTarget {
        mode: if min_fps >= 60 {
            QualityMode::SmoothLowLatency
        } else {
            QualityMode::OfficeClarity
        },
        max_bitrate_kbps: min_bitrate.clamp(350, 25_000),
        max_fps: min_fps,
        scale: min_scale,
        auto_adapt: any_auto,
    }
}

pub struct ActiveRemoteSession {
    pub session_id: String,
    pub client_name: String,
    pub client_platform: String,
    pub auth_method: String,
    pub client_device_id: Option<String>,
    pub connected_at_ms: u64,
    trusted_device_id: Arc<Mutex<Option<String>>>,
    pending_trust_grant: Arc<Mutex<Option<ControlMessage>>>,
    pending_resume_grant: Arc<Mutex<Option<ControlMessage>>>,
    role: Arc<Mutex<SessionRole>>,
    permissions: Arc<Mutex<SessionPermissions>>,
    controller_name: Arc<Mutex<Option<String>>>,
    clipboard_auto_sync: Arc<AtomicBool>,
    audio_client_wanted: Arc<AtomicBool>,
    audio_effective: Arc<AtomicBool>,
    dc_ctrl: Arc<RTCDataChannel>,
    file_handler: Arc<SessionFileHandler>,
    pc: Arc<RTCPeerConnection>,
    stop_tx: watch::Sender<bool>,
    input: InputInjector,
    media_hub: Arc<SharedMediaHub>,
}

impl ActiveRemoteSession {
    #[allow(clippy::too_many_arguments)]
    pub async fn start(
        session_id: String,
        client_name: String,
        client_platform: String,
        auth_method: String,
        trusted_device_id: Option<String>,
        client_device_id: Option<String>,
        initial_trust_grant: Option<ControlMessage>,
        initial_resume_grant: Option<ControlMessage>,
        initial_role: SessionRole,
        initial_permissions: SessionPermissions,
        initial_controller_name: Option<String>,
        ice_servers: Vec<IceServerConfig>,
        signal_tx: mpsc::UnboundedSender<SignalMessage>,
        session_ended_tx: mpsc::UnboundedSender<String>,
        control_req_tx: mpsc::UnboundedSender<String>,
        input: InputInjector,
        media_hub: Arc<SharedMediaHub>,
        file_scope: Arc<Mutex<FileScopeConfig>>,
    ) -> Result<Self> {
        let mut media_engine = MediaEngine::default();
        media_engine.register_codec(
            RTCRtpCodecParameters {
                capability: RTCRtpCodecCapability {
                    mime_type: MIME_TYPE_H264.to_owned(),
                    clock_rate: 90_000,
                    channels: 0,
                    sdp_fmtp_line:
                        "level-asymmetry-allowed=1;packetization-mode=1;profile-level-id=42e02a"
                            .to_owned(),
                    rtcp_feedback: vec![
                        RTCPFeedback {
                            typ: TYPE_RTCP_FB_NACK.to_owned(),
                            parameter: "".to_owned(),
                        },
                        RTCPFeedback {
                            typ: TYPE_RTCP_FB_NACK.to_owned(),
                            parameter: "pli".to_owned(),
                        },
                        RTCPFeedback {
                            typ: TYPE_RTCP_FB_CCM.to_owned(),
                            parameter: "fir".to_owned(),
                        },
                    ],
                },
                payload_type: 102,
                ..Default::default()
            },
            RTPCodecType::Video,
        )?;
        media_engine.register_codec(
            RTCRtpCodecParameters {
                capability: RTCRtpCodecCapability {
                    mime_type: MIME_TYPE_OPUS.to_owned(),
                    clock_rate: 48_000,
                    channels: 2,
                    sdp_fmtp_line: "minptime=10;useinbandfec=1".to_owned(),
                    rtcp_feedback: vec![],
                },
                payload_type: 111,
                ..Default::default()
            },
            RTPCodecType::Audio,
        )?;

        let mut registry = Registry::new();
        registry = register_default_interceptors(registry, &mut media_engine)?;

        let api = APIBuilder::new()
            .with_media_engine(media_engine)
            .with_interceptor_registry(registry)
            .build();

        let rtc_ice_servers: Vec<RTCIceServer> = ice_servers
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
                ice_servers: rtc_ice_servers,
                ..Default::default()
            })
            .await
            .context("failed creating RTCPeerConnection")?,
        );

        // Use distinct stream IDs so Chromium/Android WebView does NOT engage A/V lip-sync
        // (`RtpStreamsSynchronizer`) between video and intermittent WASAPI loopback audio,
        // which otherwise shifts video playout delay and causes FPS jitter.
        let video_track = Arc::new(TrackLocalStaticSample::new(
            RTCRtpCodecCapability {
                mime_type: MIME_TYPE_H264.to_owned(),
                ..Default::default()
            },
            "video".to_owned(),
            "litedesk-video-stream".to_owned(),
        ));
        let audio_track = Arc::new(TrackLocalStaticSample::new(
            RTCRtpCodecCapability {
                mime_type: MIME_TYPE_OPUS.to_owned(),
                ..Default::default()
            },
            "audio".to_owned(),
            "litedesk-audio-stream".to_owned(),
        ));

        let video_sender = pc
            .add_track(Arc::clone(&video_track) as Arc<dyn TrackLocal + Send + Sync>)
            .await?;
        let audio_sender = pc
            .add_track(Arc::clone(&audio_track) as Arc<dyn TrackLocal + Send + Sync>)
            .await?;

        let (stop_tx, stop_rx) = watch::channel(false);
        let trusted_id_state = Arc::new(Mutex::new(trusted_device_id));
        let pending_grant_state = Arc::new(Mutex::new(initial_trust_grant));
        let pending_resume_state = Arc::new(Mutex::new(initial_resume_grant));
        let role_state = Arc::new(Mutex::new(initial_role));
        let perms_state = Arc::new(Mutex::new(initial_permissions));
        let controller_name_state = Arc::new(Mutex::new(initial_controller_name));
        // PRIV-01 & PRIV-02: both auto clipboard sync and desktop audio start strictly OFF.
        let clipboard_auto_sync = Arc::new(AtomicBool::new(false));
        let audio_client_wanted = Arc::new(AtomicBool::new(false));
        let audio_effective = Arc::new(AtomicBool::new(false));
        let clipboard = ClipboardBridge::new();

        // Attach this peer to the shared zero-copy DXGI/H.264/WASAPI hub.
        let (mut peer_video_rx, mut peer_audio_rx) =
            media_hub.attach_peer(&session_id, Arc::clone(&audio_effective));

        // Listen for RTCP PLI / FIR from this client to trigger immediate IDR keyframes.
        {
            let hub_rtcp = Arc::clone(&media_hub);
            let mut rtcp_stop = stop_rx.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = rtcp_stop.changed() => break,
                        res = video_sender.read_rtcp() => {
                            match res {
                                Ok((pkts, _)) => {
                                    for pkt in pkts {
                                        if pkt.as_any().downcast_ref::<PictureLossIndication>().is_some()
                                            || pkt.as_any().downcast_ref::<FullIntraRequest>().is_some()
                                        {
                                            hub_rtcp.request_keyframe();
                                        }
                                    }
                                }
                                Err(_) => break,
                            }
                        }
                    }
                }
            });
        }

        // Drain audio RTCP to keep buffers clear.
        {
            let mut rtcp_stop = stop_rx.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = rtcp_stop.changed() => break,
                        res = audio_sender.read_rtcp() => {
                            if res.is_err() {
                                break;
                            }
                        }
                    }
                }
            });
        }

        // Fast unordered/unreliable DataChannel for mouse move & scroll.
        let dc_fast = pc
            .create_data_channel(
                DC_INPUT_FAST,
                Some(RTCDataChannelInit {
                    ordered: Some(false),
                    max_retransmits: Some(0),
                    ..Default::default()
                }),
            )
            .await?;
        {
            let input_fast = input.clone();
            let role_fast = Arc::clone(&role_state);
            let perms_fast = Arc::clone(&perms_state);
            dc_fast.on_message(Box::new(move |msg: DataChannelMessage| {
                if let Ok(ev) = FastInputEvent::decode(&msg.data) {
                    let cur_role = role_fast
                        .lock()
                        .map(|g| *g)
                        .unwrap_or(SessionRole::Viewer);
                    let cur_perms = perms_fast
                        .lock()
                        .map(|g| *g)
                        .unwrap_or_else(|_| SessionPermissions::view_only());
                    input_fast.send_fast_authorized(ev, cur_role, &cur_perms);
                }
                Box::pin(async {})
            }));
        }

        // Reliable DataChannel for keys, clicks, Chinese text, clipboard, quality mode & HUD stats.
        let dc_ctrl = pc
            .create_data_channel(
                DC_CONTROL_RELIABLE,
                Some(RTCDataChannelInit {
                    ordered: Some(true),
                    ..Default::default()
                }),
            )
            .await?;

        // Dedicated reliable DataChannel for secure scoped bidirectional file transfer (FILE-01).
        let dc_file = pc
            .create_data_channel(
                DC_FILE_TRANSFER,
                Some(RTCDataChannelInit {
                    ordered: Some(true),
                    ..Default::default()
                }),
            )
            .await?;
        let file_handler = SessionFileHandler::new(
            session_id.clone(),
            Arc::clone(&dc_file),
            Arc::clone(&perms_state),
            file_scope,
            stop_rx.clone(),
        );
        {
            let fh = Arc::clone(&file_handler);
            dc_file.on_message(Box::new(move |msg: DataChannelMessage| {
                let fh = Arc::clone(&fh);
                Box::pin(async move {
                    fh.handle_dc_message(msg).await;
                })
            }));
        }
        {
            let dc_open = Arc::clone(&dc_ctrl);
            let role_open = Arc::clone(&role_state);
            let perms_open = Arc::clone(&perms_state);
            let ctrl_name_open = Arc::clone(&controller_name_state);
            let pending_grant_open = Arc::clone(&pending_grant_state);
            let pending_resume_open = Arc::clone(&pending_resume_state);
            let input_open = input.clone();
            dc_ctrl.on_open(Box::new(move || {
                let dc_open = Arc::clone(&dc_open);
                let cur_role = role_open
                    .lock()
                    .map(|g| *g)
                    .unwrap_or(SessionRole::Viewer);
                let cur_perms = perms_open
                    .lock()
                    .map(|g| *g)
                    .unwrap_or_else(|_| SessionPermissions::view_only());
                let cur_ctrl_name = ctrl_name_open.lock().ok().and_then(|g| g.clone());
                let paused = input_open.is_input_paused();
                let grant_to_send = pending_grant_open.lock().ok().and_then(|mut g| g.take());
                let resume_to_send = pending_resume_open.lock().ok().and_then(|mut g| g.take());
                Box::pin(async move {
                    let sync_msg = ControlMessage::SessionPermissionsSync {
                        role: cur_role,
                        permissions: cur_perms,
                        controller_name: cur_ctrl_name,
                        input_paused: paused,
                    };
                    if let Ok(json) = serde_json::to_string(&sync_msg) {
                        let _ = dc_open.send_text(json).await;
                    }
                    if let Some(grant) = grant_to_send {
                        if let Ok(json) = serde_json::to_string(&grant) {
                            let _ = dc_open.send_text(json).await;
                        }
                    }
                    if let Some(resume) = resume_to_send {
                        if let Ok(json) = serde_json::to_string(&resume) {
                            let _ = dc_open.send_text(json).await;
                        }
                    }
                })
            }));
        }
        {
            let sid_ctrl = session_id.clone();
            let input_ctrl = input.clone();
            let clip_ctrl = clipboard.clone();
            let hub_ctrl = Arc::clone(&media_hub);
            let role_ctrl = Arc::clone(&role_state);
            let perms_ctrl = Arc::clone(&perms_state);
            let ctrl_name_ctrl = Arc::clone(&controller_name_state);
            let clip_auto_ctrl = Arc::clone(&clipboard_auto_sync);
            let audio_wanted_ctrl = Arc::clone(&audio_client_wanted);
            let audio_eff_ctrl = Arc::clone(&audio_effective);
            let dc_reply = Arc::clone(&dc_ctrl);
            let ctrl_req_tx = control_req_tx.clone();

            dc_ctrl.on_message(Box::new(move |msg: DataChannelMessage| {
                let sid_ctrl = sid_ctrl.clone();
                let input_ctrl = input_ctrl.clone();
                let clip_ctrl = clip_ctrl.clone();
                let hub_ctrl = Arc::clone(&hub_ctrl);
                let role_ctrl = Arc::clone(&role_ctrl);
                let perms_ctrl = Arc::clone(&perms_ctrl);
                let ctrl_name_ctrl = Arc::clone(&ctrl_name_ctrl);
                let clip_auto_ctrl = Arc::clone(&clip_auto_ctrl);
                let audio_wanted_ctrl = Arc::clone(&audio_wanted_ctrl);
                let audio_eff_ctrl = Arc::clone(&audio_eff_ctrl);
                let dc_reply = Arc::clone(&dc_reply);
                let ctrl_req_tx = ctrl_req_tx.clone();

                Box::pin(async move {
                    let Ok(text) = std::str::from_utf8(&msg.data) else {
                        return;
                    };
                    let Ok(ctrl) = serde_json::from_str::<ControlMessage>(text) else {
                        return;
                    };

                    let cur_role = role_ctrl
                        .lock()
                        .map(|g| *g)
                        .unwrap_or(SessionRole::Viewer);
                    let cur_perms = perms_ctrl
                        .lock()
                        .map(|g| *g)
                        .unwrap_or_else(|_| SessionPermissions::view_only());

                    match &ctrl {
                        ControlMessage::ClipboardSync { text } => {
                            // PRIV-01: reject automatic sync unless host granted clipboard AND session auto-sync is ON.
                            if cur_perms.clipboard && clip_auto_ctrl.load(Ordering::Acquire) {
                                clip_ctrl.apply_remote_text(text);
                            }
                        }
                        ControlMessage::ClipboardOnce { text } => {
                            // PRIV-01: explicit one-shot send from client to host.
                            if cur_perms.clipboard {
                                clip_ctrl.apply_remote_text(text);
                            }
                        }
                        ControlMessage::RequestClipboardRead => {
                            // PRIV-01: explicit one-shot read of host clipboard.
                            if cur_perms.clipboard {
                                if let Some(local_text) = clip_ctrl.read_local_text() {
                                    let reply = ControlMessage::ClipboardOnce { text: local_text };
                                    if let Ok(json) = serde_json::to_string(&reply) {
                                        let _ = dc_reply.send_text(json).await;
                                    }
                                }
                            }
                        }
                        ControlMessage::SetClipboardAutoSync { enabled } => {
                            let effective = *enabled && cur_perms.clipboard;
                            clip_auto_ctrl.store(effective, Ordering::Release);
                        }
                        ControlMessage::RequestControl => {
                            if cur_role == SessionRole::Viewer {
                                let _ = ctrl_req_tx.send(sid_ctrl.clone());
                            }
                        }
                        ControlMessage::SetQualityMode {
                            mode,
                            max_bitrate_kbps,
                            max_fps,
                            scale,
                            auto_adapt,
                        } => {
                            let mut next = QualityTarget::from_mode(*mode);
                            if let Some(a) = auto_adapt {
                                next.auto_adapt = *a;
                            }
                            if let Some(br) = max_bitrate_kbps {
                                next.max_bitrate_kbps = (*br).clamp(350, 25_000);
                            }
                            if let Some(fps) = max_fps {
                                next.max_fps = (*fps).clamp(5, 120);
                            }
                            if let Some(sc) = scale {
                                next.scale = sc.clamp(0.4, 1.0);
                            }
                            hub_ctrl.update_peer_quality(&sid_ctrl, next);
                        }
                        ControlMessage::SetAudioEnabled { enabled } => {
                            // PRIV-02: host refuses audio streaming unless permissions.audio == true.
                            audio_wanted_ctrl.store(*enabled, Ordering::Release);
                            let effective = *enabled && cur_perms.audio;
                            audio_eff_ctrl.store(effective, Ordering::Release);
                            hub_ctrl.refresh_audio_enabled();
                        }
                        ControlMessage::RequestKeyframe => {
                            hub_ctrl.request_keyframe();
                        }
                        ControlMessage::StatsPing { seq, client_ts_ms } => {
                            let snap = hub_ctrl.telemetry_snapshot();
                            let cur_ctrl_name = ctrl_name_ctrl.lock().ok().and_then(|g| g.clone());
                            let pong = ControlMessage::StatsPong {
                                seq: *seq,
                                client_ts_ms: *client_ts_ms,
                                encode_ms: snap.encode_ms,
                                fps: snap.fps,
                                bitrate_kbps: snap.bitrate_kbps,
                                encoder_name: snap.encoder_name,
                                width: snap.width,
                                height: snap.height,
                                is_secure_desktop: crate::desktop::is_secure_desktop(),
                                remote_mouse_disabled: input_ctrl.is_mouse_disabled(),
                                remote_keyboard_disabled: input_ctrl.is_keyboard_disabled(),
                                active_clients: hub_ctrl.active_client_count(),
                                role: Some(cur_role),
                                permissions: Some(cur_perms),
                                controller_name: cur_ctrl_name,
                                input_paused: input_ctrl.is_input_paused(),
                                gamepad_vigem_available: input_ctrl.is_gamepad_vigem_available(),
                                cursor_visible: Some(hub_ctrl.is_cursor_visible()),
                            };
                            if let Ok(payload) = serde_json::to_string(&pong) {
                                let _ = dc_reply.send_text(payload).await;
                            }
                        }
                        _ => {
                            input_ctrl.handle_control_authorized(&ctrl, cur_role, &cur_perms);
                        }
                    }
                })
            }));
        }

        // Push real-time Windows cursor visibility changes (<10ms) so mobile Game Mode
        // automatically switches between 3D relative camera and direct menu tapping.
        {
            let mut cursor_rx = media_hub.subscribe_cursor_visible();
            let dc_cursor = Arc::clone(&dc_ctrl);
            let mut stop_cursor = stop_rx.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = stop_cursor.changed() => break,
                        res = cursor_rx.changed() => {
                            if res.is_err() {
                                break;
                            }
                            let visible = *cursor_rx.borrow_and_update();
                            let msg = ControlMessage::CursorState { visible };
                            if let Ok(json) = serde_json::to_string(&msg) {
                                let _ = dc_cursor.send_text(json).await;
                            }
                        }
                    }
                }
            });
        }

        // Forward ViGEmBus Xbox 360 rumble feedback back to active controller(s).
        {
            let mut rumble_rx = input.subscribe_gamepad_rumble();
            let dc_rumble = Arc::clone(&dc_ctrl);
            let role_rumble = Arc::clone(&role_state);
            let mut stop_rumble = stop_rx.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = stop_rumble.changed() => break,
                        res = rumble_rx.recv() => {
                            match res {
                                Ok(ev) => {
                                    let is_ctrl = role_rumble
                                        .lock()
                                        .map(|g| *g == SessionRole::Controller)
                                        .unwrap_or(false);
                                    if is_ctrl {
                                        let msg = ControlMessage::GamepadRumble {
                                            pad_index: ev.pad_index,
                                            large_motor: ev.large_motor,
                                            small_motor: ev.small_motor,
                                        };
                                        if let Ok(json) = serde_json::to_string(&msg) {
                                            let _ = dc_rumble.send_text(json).await;
                                        }
                                    }
                                }
                                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                            }
                        }
                    }
                }
            });
        }

        // Forward local Windows clipboard changes ONLY when permission AND auto-sync are enabled (PRIV-01).
        {
            let mut clip_rx = clipboard.spawn_watcher(stop_rx.clone());
            let dc_clip = Arc::clone(&dc_ctrl);
            let perms_clip = Arc::clone(&perms_state);
            let clip_auto_watch = Arc::clone(&clipboard_auto_sync);
            let mut clip_stop = stop_rx.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = clip_stop.changed() => break,
                        Some(text) = clip_rx.recv() => {
                            let allowed = clip_auto_watch.load(Ordering::Acquire)
                                && perms_clip.lock().map(|g| g.clipboard).unwrap_or(false);
                            if !allowed {
                                continue;
                            }
                            let msg = ControlMessage::ClipboardSync { text };
                            if let Ok(json) = serde_json::to_string(&msg) {
                                let _ = dc_clip.send_text(json).await;
                            }
                        }
                    }
                }
            });
        }

        // Forward trickle ICE candidates back to signaling server.
        {
            let sid = session_id.clone();
            let sig_tx = signal_tx.clone();
            pc.on_ice_candidate(Box::new(move |cand| {
                let sid = sid.clone();
                let sig_tx = sig_tx.clone();
                Box::pin(async move {
                    if let Some(c) = cand {
                        if let Ok(init) = c.to_json() {
                            let _ = sig_tx.send(SignalMessage::IceCandidate {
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

        // Watch ICE state: detect P2P vs TURN relay, notify session pruning on failure/close.
        {
            let sid = session_id.clone();
            let pc_ice = Arc::clone(&pc);
            let hub_ice = Arc::clone(&media_hub);
            let stop_tx_ice = stop_tx.clone();
            let ended_tx_ice = session_ended_tx.clone();
            let input_ice = input.clone();

            pc.on_ice_connection_state_change(Box::new(move |state| {
                let sid = sid.clone();
                let pc_ice = Arc::clone(&pc_ice);
                let hub_ice = Arc::clone(&hub_ice);
                let stop_tx_ice = stop_tx_ice.clone();
                let ended_tx_ice = ended_tx_ice.clone();
                let input_ice = input_ice.clone();

                Box::pin(async move {
                    info!(session_id = %sid, ?state, "WebRTC ICE connection state changed");
                    match state {
                        RTCIceConnectionState::Connected | RTCIceConnectionState::Completed => {
                            hub_ice.request_keyframe();
                            if let Some(pair) = pc_ice.sctp().transport().ice_transport().get_selected_candidate_pair().await {
                                let pair_str = pair.to_string();
                                let relayed = pair_str.to_ascii_lowercase().contains("relay");
                                hub_ice.update_peer_relay(&sid, relayed);
                                info!(
                                    session_id = %sid,
                                    relayed,
                                    pair = %pair_str,
                                    "Selected ICE candidate pair"
                                );
                            }
                        }
                        RTCIceConnectionState::Failed | RTCIceConnectionState::Closed => {
                            input_ice.release_all();
                            let _ = stop_tx_ice.send(true);
                            let _ = ended_tx_ice.send(sid);
                        }
                        RTCIceConnectionState::Disconnected => {
                            input_ice.release_all();
                        }
                        _ => {}
                    }
                })
            }));
        }

        // Forward shared Opus audio packets to this peer's audio track.
        {
            let track = Arc::clone(&audio_track);
            let mut audio_stop = stop_rx.clone();
            tokio::spawn(async move {
                let sample_dur = Duration::from_millis(20);
                loop {
                    tokio::select! {
                        _ = audio_stop.changed() => break,
                        pkt = peer_audio_rx.recv() => {
                            let Some(data) = pkt else { break };
                            let _ = track.write_sample(&Sample {
                                data,
                                duration: sample_dur,
                                ..Default::default()
                            }).await;
                        }
                    }
                }
            });
        }

        // Forward shared H.264 access units to this peer's video track.
        {
            let track = Arc::clone(&video_track);
            let mut vid_stop = stop_rx.clone();
            tokio::spawn(async move {
                loop {
                    tokio::select! {
                        _ = vid_stop.changed() => break,
                        item = peer_video_rx.recv() => {
                            let Some((data, duration)) = item else { break };
                            if let Err(e) = track.write_sample(&Sample {
                                data,
                                duration,
                                ..Default::default()
                            }).await {
                                debug!(error = %e, "video_track.write_sample error");
                            }
                        }
                    }
                }
            });
        }

        // Create and send SDP Offer.
        let offer = pc.create_offer(None).await?;
        pc.set_local_description(offer.clone()).await?;
        signal_tx.send(SignalMessage::SdpOffer {
            session_id: session_id.clone(),
            sdp: offer.sdp,
        })?;

        Ok(Self {
            session_id,
            client_name,
            client_platform,
            auth_method,
            client_device_id,
            connected_at_ms: crate::host_ipc::now_unix_ms(),
            trusted_device_id: trusted_id_state,
            pending_trust_grant: pending_grant_state,
            pending_resume_grant: pending_resume_state,
            role: role_state,
            permissions: perms_state,
            controller_name: controller_name_state,
            clipboard_auto_sync,
            audio_client_wanted,
            audio_effective,
            dc_ctrl,
            file_handler,
            pc,
            stop_tx,
            input,
            media_hub,
        })
    }

    pub fn trusted_device_id(&self) -> Option<String> {
        self.trusted_device_id.lock().ok().and_then(|g| g.clone())
    }

    pub async fn grant_trust(
        &self,
        device_key_id: String,
        trust_token: String,
        host_device_id: String,
        host_name: String,
    ) {
        if let Ok(mut g) = self.trusted_device_id.lock() {
            *g = Some(device_key_id.clone());
        }
        let msg = ControlMessage::TrustGrant {
            device_key_id,
            trust_token,
            host_device_id,
            host_name,
        };
        if let Ok(json) = serde_json::to_string(&msg) {
            if self.dc_ctrl.send_text(json).await.is_err() {
                if let Ok(mut pending) = self.pending_trust_grant.lock() {
                    *pending = Some(msg);
                }
            }
        }
    }

    pub async fn send_resume_grant(&self, msg: ControlMessage) {
        if let Ok(json) = serde_json::to_string(&msg) {
            if self.dc_ctrl.send_text(json).await.is_err() {
                if let Ok(mut pending) = self.pending_resume_grant.lock() {
                    *pending = Some(msg);
                }
            }
        }
    }

    pub fn role(&self) -> SessionRole {
        self.role.lock().map(|g| *g).unwrap_or(SessionRole::Viewer)
    }

    pub fn permissions(&self) -> SessionPermissions {
        self.permissions
            .lock()
            .map(|g| *g)
            .unwrap_or_else(|_| SessionPermissions::view_only())
    }

    pub fn set_role_and_permissions(&self, role: SessionRole, mut perms: SessionPermissions) {
        perms.view = true;
        if let Ok(mut r) = self.role.lock() {
            *r = role;
        }
        if let Ok(mut p) = self.permissions.lock() {
            *p = perms;
        }
        if !perms.clipboard {
            self.clipboard_auto_sync.store(false, Ordering::Release);
        }
        let audio_eff = perms.audio && self.audio_client_wanted.load(Ordering::Acquire);
        self.audio_effective.store(audio_eff, Ordering::Release);
        self.media_hub.refresh_audio_enabled();
        if role == SessionRole::Viewer || !perms.mouse || !perms.keyboard {
            self.input.release_all();
        }
        if !perms.file_transfer {
            let fh = Arc::clone(&self.file_handler);
            tokio::spawn(async move {
                fh.revoke_all_transfers("被控端已关闭本次会话的文件传输权限")
                    .await;
            });
        }
    }

    pub async fn push_permissions_sync(
        &self,
        controller_name: Option<String>,
        input_paused: bool,
    ) {
        if let Ok(mut c) = self.controller_name.lock() {
            *c = controller_name.clone();
        }
        let msg = ControlMessage::SessionPermissionsSync {
            role: self.role(),
            permissions: self.permissions(),
            controller_name,
            input_paused,
        };
        if let Ok(json) = serde_json::to_string(&msg) {
            let _ = self.dc_ctrl.send_text(json).await;
        }
    }

    pub async fn apply_answer(&self, sdp: String) -> Result<()> {
        let desc = RTCSessionDescription::answer(sdp)?;
        self.pc.set_remote_description(desc).await?;
        Ok(())
    }

    pub async fn add_ice_candidate(
        &self,
        candidate: String,
        sdp_mid: Option<String>,
        sdp_mline_index: Option<u16>,
    ) -> Result<()> {
        self.pc
            .add_ice_candidate(RTCIceCandidateInit {
                candidate,
                sdp_mid,
                sdp_mline_index,
                username_fragment: None,
            })
            .await?;
        Ok(())
    }

    pub async fn close(self) {
        self.input.release_all();
        self.file_handler
            .revoke_all_transfers("会话已停止，未完成的传输权限已自动撤销")
            .await;
        let _ = self.stop_tx.send(true);
        self.media_hub.detach_peer(&self.session_id);
        let _ = self.pc.close().await;
    }
}

#[cfg(windows)]
struct HighResTimerGuard;

#[cfg(windows)]
impl HighResTimerGuard {
    fn acquire() -> Self {
        #[link(name = "winmm")]
        extern "system" {
            fn timeBeginPeriod(uPeriod: u32) -> u32;
        }
        unsafe {
            let _ = timeBeginPeriod(1);
        }
        Self
    }
}

#[cfg(windows)]
impl Drop for HighResTimerGuard {
    fn drop(&mut self) {
        #[link(name = "winmm")]
        extern "system" {
            fn timeEndPeriod(uPeriod: u32) -> u32;
        }
        unsafe {
            let _ = timeEndPeriod(1);
        }
    }
}

#[cfg(windows)]
fn sleep_until_precise(deadline: Instant) {
    loop {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let remaining = deadline - now;
        if remaining > Duration::from_millis(2) {
            std::thread::sleep(remaining - Duration::from_millis(1));
        } else if remaining > Duration::from_micros(250) {
            std::thread::yield_now();
        } else {
            std::hint::spin_loop();
        }
    }
}

#[cfg(windows)]
fn run_win_video_loop(
    frame_tx: mpsc::Sender<(Bytes, Duration)>,
    stop_rx: watch::Receiver<bool>,
    force_keyframe: Arc<AtomicBool>,
    quality: Arc<Mutex<QualityTarget>>,
    quality_dirty: Arc<AtomicBool>,
    is_relay: Arc<AtomicBool>,
    relay_max_bitrate_kbps: u32,
    telemetry: Arc<Mutex<LiveTelemetry>>,
    cursor_visible_tx: watch::Sender<bool>,
) -> Result<()> {
    use crate::capture::win::{CaptureOutcome, DesktopCapturer};
    use crate::encoder::win::{EncoderConfig, MfH264Encoder};
    use windows::Win32::System::Threading::{
        GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_ABOVE_NORMAL,
    };

    // Request 1 ms Windows scheduler granularity (instead of 15.625 ms default)
    // and elevate capture/encode thread priority so frame intervals stay rock-steady.
    let _timer_guard = HighResTimerGuard::acquire();
    unsafe {
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_ABOVE_NORMAL);
    }

    let init_q = quality
        .lock()
        .map(|g| g.clone())
        .unwrap_or_else(|_| QualityTarget::from_mode(QualityMode::OfficeClarity));

    let mut capturer = DesktopCapturer::new(init_q.scale)?;
    let (w, h) = capturer.out_dimensions();
    let effective_br = effective_bitrate(&init_q, is_relay.load(Ordering::Relaxed), relay_max_bitrate_kbps);

    let mut encoder = MfH264Encoder::new(
        capturer.device(),
        EncoderConfig {
            width: w,
            height: h,
            fps: init_q.max_fps as u32,
            bitrate_kbps: effective_br,
            // Smooth CBR keeps NVENC frame sizes & encode latencies highly uniform.
            low_latency_cbr: true,
        },
    )?;

    let mut cur_q = init_q;
    let mut active_br_kbps = effective_br;
    let mut cpu_nv12_buf = Vec::new();
    let mut has_emitted_first = false;
    let mut last_sample_sent = Instant::now();
    let mut next_deadline = Instant::now();
    let mut stat_window_start = Instant::now();
    let mut stat_frames: u32 = 0;
    let mut stat_bytes: usize = 0;
    let mut stat_encode_ms_sum: f32 = 0.0;
    let mut backpressure_skips: u32 = 0;

    // Publish initial encoder metadata immediately.
    if let Ok(mut t) = telemetry.lock() {
        t.encoder_name = encoder.encoder_name().to_string();
        t.width = w;
        t.height = h;
    }

    while !*stop_rx.borrow() {
        // Apply live quality/fps/bitrate or relay changes without disconnecting.
        if quality_dirty.swap(false, Ordering::AcqRel) {
            if let Ok(next_q) = quality.lock().map(|g| g.clone()) {
                let next_br = effective_bitrate(
                    &next_q,
                    is_relay.load(Ordering::Relaxed),
                    relay_max_bitrate_kbps,
                );
                let dims_changed = capturer.set_scale(next_q.scale).unwrap_or(false);
                if dims_changed || next_q.max_fps != cur_q.max_fps {
                    let (nw, nh) = capturer.out_dimensions();
                    if let Ok(new_enc) = MfH264Encoder::new(
                        capturer.device(),
                        EncoderConfig {
                            width: nw,
                            height: nh,
                            fps: next_q.max_fps as u32,
                            bitrate_kbps: next_br,
                            low_latency_cbr: true,
                        },
                    ) {
                        encoder = new_enc;
                        force_keyframe.store(true, Ordering::Release);
                    }
                    next_deadline = Instant::now();
                } else {
                    // Pure bitrate adjustment: 0ms stutter, zero encoder teardown!
                    encoder.set_bitrate_kbps(next_br);
                }
                active_br_kbps = next_br;
                cur_q = next_q;
            }
        }

        let target_interval = Duration::from_micros(1_000_000 / (cur_q.max_fps.max(5) as u64));

        // Drift-free absolute deadline pacer: wait cleanly until the exact scheduled frame slot.
        sleep_until_precise(next_deadline);
        let tick_now = Instant::now();
        next_deadline += target_interval;
        if tick_now > next_deadline + target_interval * 2 {
            // Resync cleanly after major OS pause / UAC transition instead of emitting a burst.
            next_deadline = tick_now + target_interval;
        }

        // Backpressure check BEFORE encoding: never encode a P-frame only to discard it on a full
        // channel, which would corrupt the H.264 decoder reference chain until the next keyframe.
        if frame_tx.capacity() == 0 {
            backpressure_skips = backpressure_skips.saturating_add(1);
            if cur_q.auto_adapt && backpressure_skips >= 2 {
                let reduced = ((active_br_kbps as f32) * 0.75) as u32;
                let next_br = reduced.max(450);
                if next_br < active_br_kbps {
                    active_br_kbps = next_br;
                    encoder.set_bitrate_kbps(active_br_kbps);
                }
                backpressure_skips = 0;
            }
            continue;
        }

        let force_idr = force_keyframe.swap(false, Ordering::AcqRel);
        // Non-blocking DXGI acquisition once initialized (eliminates 144Hz VSync beating & timeout jitter).
        // Constant Frame Rate (force_emit = true) keeps RTP clock & WebRTC jitter buffer rock-steady,
        // while static ticks hit the zero-copy NV12 cache (zero GDI GetDC flush, tiny skip P-frames).
        let capture_timeout_ms = if has_emitted_first { 0 } else { 16 };

        match capturer.capture_nv12(capture_timeout_ms, true) {
            Ok(CaptureOutcome::Frame(nv12_tex)) => {
                let cursor_menu_vis = capturer.is_cursor_free_for_menu();
                cursor_visible_tx.send_if_modified(|prev| {
                    if *prev != cursor_menu_vis {
                        *prev = cursor_menu_vis;
                        true
                    } else {
                        false
                    }
                });
                let enc_start = Instant::now();
                let encoded = if encoder.is_hardware() {
                    encoder.encode_frame(Some(&nv12_tex), None, force_idr)
                } else {
                    if let Err(e) = capturer.readback_nv12_cpu(&mut cpu_nv12_buf) {
                        warn!(error = %e, "NV12 CPU readback failed");
                        continue;
                    }
                    encoder.encode_frame(None, Some(&cpu_nv12_buf), force_idr)
                };
                let enc_ms = enc_start.elapsed().as_secs_f32() * 1000.0;

                match encoded {
                    Ok(access_units) => {
                        let unit_count = access_units.len();
                        for (idx, h264_bytes) in access_units.into_iter().enumerate() {
                            if h264_bytes.is_empty() {
                                continue;
                            }
                            let now = Instant::now();
                            let rtp_dur = if !has_emitted_first {
                                target_interval
                            } else if idx > 0 {
                                Duration::from_millis(1)
                            } else {
                                now.saturating_duration_since(last_sample_sent)
                                    .clamp(Duration::from_millis(2), Duration::from_millis(200))
                            };
                            last_sample_sent = now;
                            has_emitted_first = true;

                            stat_frames += 1;
                            stat_bytes += h264_bytes.len();
                            if idx == 0 {
                                stat_encode_ms_sum += enc_ms;
                            }

                            if frame_tx.try_send((Bytes::from(h264_bytes), rtp_dur)).is_err() {
                                // Channel saturated unexpectedly -> force IDR so decoder stays intact.
                                force_keyframe.store(true, Ordering::Release);
                                break;
                            }
                        }
                        if unit_count == 0 && force_idr {
                            force_keyframe.store(true, Ordering::Release);
                        }
                    }
                    Err(e) => {
                        warn!(error = %e, "H.264 encode frame error");
                        if force_idr {
                            force_keyframe.store(true, Ordering::Release);
                        }
                    }
                }
            }
            Ok(CaptureOutcome::NoChange) => {
                if force_idr {
                    // Preserve keyframe request until initial desktop frame is captured.
                    force_keyframe.store(true, Ordering::Release);
                }
            }
            Ok(CaptureOutcome::AccessLost) => {
                // Occurs on UAC Secure Desktop transition, Lock Screen, or display mode change.
                info!("DXGI AccessLost (UAC / Lock Screen / display switch) — re-attaching desktop");
                std::thread::sleep(Duration::from_millis(60));
                match capturer.rebuild_duplication(cur_q.scale) {
                    Ok(dims_changed) => {
                        if dims_changed {
                            let (nw, nh) = capturer.out_dimensions();
                            let br = effective_bitrate(
                                &cur_q,
                                is_relay.load(Ordering::Relaxed),
                                relay_max_bitrate_kbps,
                            );
                            if let Ok(new_enc) = MfH264Encoder::new(
                                capturer.device(),
                                EncoderConfig {
                                    width: nw,
                                    height: nh,
                                    fps: cur_q.max_fps as u32,
                                    bitrate_kbps: br,
                                    low_latency_cbr: true,
                                },
                            ) {
                                encoder = new_enc;
                            }
                        }
                        force_keyframe.store(true, Ordering::Release);
                        next_deadline = Instant::now();
                    }
                    Err(e) => {
                        debug!(error = %e, "Waiting for desktop to become ready after AccessLost");
                        std::thread::sleep(Duration::from_millis(120));
                    }
                }
                continue;
            }
            Err(e) => {
                warn!(error = %e, "capture_nv12 failed");
                std::thread::sleep(Duration::from_millis(50));
            }
        }

        // Update 1-second rolling telemetry snapshot for HUD.
        let elapsed_secs = stat_window_start.elapsed().as_secs_f32();
        if elapsed_secs >= 1.0 {
            let (ew, eh) = encoder.dimensions();
            if let Ok(mut t) = telemetry.lock() {
                t.fps = stat_frames as f32 / elapsed_secs;
                t.bitrate_kbps = ((stat_bytes as f32 * 8.0) / elapsed_secs / 1000.0) as u32;
                t.encode_ms = if stat_frames > 0 {
                    stat_encode_ms_sum / stat_frames as f32
                } else {
                    0.0
                };
                t.encoder_name = encoder.encoder_name().to_string();
                t.width = ew;
                t.height = eh;
            }
            stat_window_start = Instant::now();
            stat_frames = 0;
            stat_bytes = 0;
            stat_encode_ms_sum = 0.0;
            backpressure_skips = 0;
        }
    }

    Ok(())
}

fn effective_bitrate(q: &QualityTarget, is_relay: bool, relay_cap_kbps: u32) -> u32 {
    if is_relay {
        q.max_bitrate_kbps.min(relay_cap_kbps.max(500))
    } else {
        q.max_bitrate_kbps
    }
}

/// Helper to query host capabilities before registering with the signaling server.
pub fn probe_host_capabilities() -> litedesk_protocol::HostCapabilities {
    #[cfg(windows)]
    let (width, height) = crate::capture::win::primary_screen_size();
    #[cfg(not(windows))]
    let (width, height) = (1920, 1080);

    let has_nvenc = std::path::Path::new(r"C:\Windows\System32\nvEncodeAPI64.dll").exists();
    let mut encoders = Vec::new();
    if has_nvenc {
        encoders.push("nvenc-mft-h264".to_string());
    }
    encoders.push("ms-mft-h264".to_string());

    litedesk_protocol::HostCapabilities {
        os: std::env::consts::OS.to_string(),
        encoders,
        has_audio: true,
        uac_supported: cfg!(windows),
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_peer_quality_aggregation_protects_weakest_peer() {
        let mut peers = HashMap::new();
        peers.insert(
            "pc-lan".to_string(),
            (
                QualityTarget {
                    mode: QualityMode::SmoothLowLatency,
                    max_bitrate_kbps: 10_000,
                    max_fps: 90,
                    scale: 1.0,
                    auto_adapt: true,
                },
                false,
            ),
        );
        peers.insert(
            "phone-4g".to_string(),
            (
                QualityTarget {
                    mode: QualityMode::OfficeClarity,
                    max_bitrate_kbps: 3000,
                    max_fps: 30,
                    scale: 0.65,
                    auto_adapt: true,
                },
                true,
            ),
        );

        let agg = aggregate_peer_targets(&peers, 2500);
        assert_eq!(agg.max_fps, 30);
        assert!((agg.scale - 0.65).abs() < 0.001);
        assert_eq!(agg.max_bitrate_kbps, 2500);

        // Once slow phone leaves, LAN PC immediately restores full 90fps / 1.0 / 10Mbps.
        peers.remove("phone-4g");
        let restored = aggregate_peer_targets(&peers, 2500);
        assert_eq!(restored.max_fps, 90);
        assert!((restored.scale - 1.0).abs() < 0.001);
        assert_eq!(restored.max_bitrate_kbps, 10_000);
    }
}
