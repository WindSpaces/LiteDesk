package com.litedesk.mobile.host

import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.projection.MediaProjection
import android.os.Build
import android.os.IBinder
import android.view.WindowManager
import androidx.core.app.NotificationCompat
import com.litedesk.mobile.MainActivity
import com.litedesk.mobile.model.AndroidHostConfig
import com.litedesk.mobile.remote.CertificatePinningHelper
import com.litedesk.mobile.util.Argon2idHasher
import com.litedesk.mobile.util.InviteLinkParser
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONArray
import org.json.JSONObject
import org.webrtc.DataChannel
import org.webrtc.DefaultVideoDecoderFactory
import org.webrtc.DefaultVideoEncoderFactory
import org.webrtc.EglBase
import org.webrtc.IceCandidate
import org.webrtc.MediaConstraints
import org.webrtc.MediaStream
import org.webrtc.PeerConnection
import org.webrtc.PeerConnectionFactory
import org.webrtc.RtpReceiver
import org.webrtc.RtpTransceiver
import org.webrtc.ScreenCapturerAndroid
import org.webrtc.SdpObserver
import org.webrtc.SessionDescription
import org.webrtc.SurfaceTextureHelper
import org.webrtc.VideoSource
import org.webrtc.VideoTrack
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.concurrent.ConcurrentHashMap

data class AndroidPendingRequest(
    val sessionId: String,
    val clientName: String,
    val clientPlatform: String,
    val authMethod: String,
    val requestedAtMs: Long,
    val iceServersJson: String
)

data class AndroidActiveSessionInfo(
    val sessionId: String,
    val clientName: String,
    val clientPlatform: String,
    val role: String,
    val connectedAtMs: Long
)

data class AndroidHostRuntimeSnapshot(
    val isRunning: Boolean = false,
    val isOnline: Boolean = false,
    val statusText: String = "未开启共享",
    val deviceId: String = "",
    val deviceName: String = "",
    val serverUrl: String = "",
    val inputPaused: Boolean = false,
    val activeInviteUri: String = "",
    val activeInviteExpiresAtMs: Long = 0L,
    val pendingRequests: List<AndroidPendingRequest> = emptyList(),
    val activeSessions: List<AndroidActiveSessionInfo> = emptyList(),
    val logs: List<String> = emptyList()
)

/**
 * Foreground Android Host Service powering PC-to-Android (and Android-to-Android) remote control.
 * - Captures screen via Android `MediaProjection` + WebRTC `ScreenCapturerAndroid` (Hardware H.264)
 * - Registers with LiteDesk signaling server using RFC 9106 Argon2id & SHA-256 single-use invites
 * - Enforces explicit per-session approval, role boundaries, pause input & one-click stop
 * - Dispatches approved remote mouse/touch/scroll/text/nav events to `LiteDeskAccessibilityService`
 */
class LiteDeskAndroidHostService : Service() {

    companion object {
        private const val CHANNEL_ID = "litedesk_android_host"
        private const val NOTIF_ID = 7001
        private const val APPROVAL_NOTIF_ID = 7002

        const val ACTION_START = "com.litedesk.mobile.host.START"
        const val ACTION_STOP = "com.litedesk.mobile.host.STOP"

        const val EXTRA_RESULT_CODE = "result_code"
        const val EXTRA_RESULT_DATA = "result_data"
        const val EXTRA_DEVICE_ID = "device_id"
        const val EXTRA_DEVICE_NAME = "device_name"
        const val EXTRA_PASSWORD = "password"
        const val EXTRA_SERVER_URL = "server_url"
        const val EXTRA_SERVER_TOKEN = "server_token"
        const val EXTRA_CERT_FP = "cert_fp"
        const val EXTRA_INSECURE_TLS = "insecure_tls"
        const val EXTRA_REQUIRE_APPROVAL = "require_approval"
        const val EXTRA_TARGET_FPS = "target_fps"
        const val EXTRA_MAX_BITRATE = "max_bitrate"

        private val _state = MutableStateFlow(AndroidHostRuntimeSnapshot())
        val state: StateFlow<AndroidHostRuntimeSnapshot> = _state.asStateFlow()

        @Volatile
        private var runningInstance: LiteDeskAndroidHostService? = null

        fun start(context: Context, resultCode: Int, resultData: Intent, cfg: AndroidHostConfig) {
            val intent = Intent(context, LiteDeskAndroidHostService::class.java).apply {
                action = ACTION_START
                putExtra(EXTRA_RESULT_CODE, resultCode)
                putExtra(EXTRA_RESULT_DATA, resultData)
                putExtra(EXTRA_DEVICE_ID, cfg.deviceId)
                putExtra(EXTRA_DEVICE_NAME, cfg.deviceName)
                putExtra(EXTRA_PASSWORD, cfg.password)
                putExtra(EXTRA_SERVER_URL, cfg.serverUrl)
                putExtra(EXTRA_SERVER_TOKEN, cfg.serverToken)
                putExtra(EXTRA_CERT_FP, cfg.certFingerprint)
                putExtra(EXTRA_INSECURE_TLS, cfg.insecureTls)
                putExtra(EXTRA_REQUIRE_APPROVAL, cfg.requireApproval)
                putExtra(EXTRA_TARGET_FPS, cfg.targetFps)
                putExtra(EXTRA_MAX_BITRATE, cfg.maxBitrateKbps)
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(intent)
            } else {
                context.startService(intent)
            }
        }

        fun stop(context: Context) {
            val intent = Intent(context, LiteDeskAndroidHostService::class.java).apply {
                action = ACTION_STOP
            }
            runCatching { context.startService(intent) }
        }

        fun approvePending(sessionId: String, role: String) {
            runningInstance?.approvePendingSession(sessionId, role)
        }

        fun rejectPending(sessionId: String) {
            runningInstance?.rejectPendingSession(sessionId)
        }

        fun kickSession(sessionId: String) {
            runningInstance?.endActiveSession(sessionId, "host_kicked")
        }

        fun kickAll() {
            runningInstance?.endAllActiveSessions("host_stopped_all")
        }

        fun setInputPaused(paused: Boolean) {
            runningInstance?.updateInputPaused(paused)
        }

        fun generateInvite(role: String = "controller", ttlMinutes: Int = 15): String? {
            return runningInstance?.createSingleUseInvite(role, ttlMinutes)
        }
    }

    private data class StoredInvite(
        val tokenId: String,
        val secretHashHex: String,
        val role: String,
        val expiresAtMs: Long
    )

    private data class LivePeerSession(
        val sessionId: String,
        val clientName: String,
        val clientPlatform: String,
        @Volatile var role: String,
        val connectedAtMs: Long,
        val pc: PeerConnection,
        var dcFast: DataChannel?,
        var dcCtrl: DataChannel?
    )

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val rng = SecureRandom()

    @Volatile
    private var config = AndroidHostConfig()
    @Volatile
    private var projectionData: Intent? = null
    @Volatile
    private var passwordHashPhc: String = ""
    @Volatile
    private var ws: WebSocket? = null
    @Volatile
    private var okHttpClient: OkHttpClient? = null
    @Volatile
    private var stopping = false
    @Volatile
    private var inputPaused = false

    private var captureWidth = 720
    private var captureHeight = 1280
    private var captureFps = 30

    private var eglBase: EglBase? = null
    private var pcFactory: PeerConnectionFactory? = null
    private var screenCapturer: ScreenCapturerAndroid? = null
    private var surfaceTextureHelper: SurfaceTextureHelper? = null
    private var videoSource: VideoSource? = null
    private var videoTrack: VideoTrack? = null

    private val invites = ConcurrentHashMap<String, StoredInvite>()
    private val pendingMap = ConcurrentHashMap<String, AndroidPendingRequest>()
    private val activePeers = ConcurrentHashMap<String, LivePeerSession>()
    private val logLines = ArrayDeque<String>(40)

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                shutdownAndStop()
                return START_NOT_STICKY
            }
            ACTION_START -> {
                val resCode = intent.getIntExtra(EXTRA_RESULT_CODE, Activity.RESULT_CANCELED)
                @Suppress("DEPRECATION")
                val resData: Intent? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                    intent.getParcelableExtra(EXTRA_RESULT_DATA, Intent::class.java)
                } else {
                    intent.getParcelableExtra(EXTRA_RESULT_DATA)
                }
                if (resCode != Activity.RESULT_OK || resData == null) {
                    appendLog("未获得屏幕录制授权，无法开启共享")
                    stopSelf()
                    return START_NOT_STICKY
                }
                config = AndroidHostConfig(
                    deviceId = intent.getStringExtra(EXTRA_DEVICE_ID).orEmpty().trim(),
                    deviceName = intent.getStringExtra(EXTRA_DEVICE_NAME).orEmpty().trim().ifBlank { Build.MODEL ?: "Android 手机" },
                    password = intent.getStringExtra(EXTRA_PASSWORD).orEmpty(),
                    serverUrl = intent.getStringExtra(EXTRA_SERVER_URL).orEmpty().trim(),
                    serverToken = intent.getStringExtra(EXTRA_SERVER_TOKEN).orEmpty().trim(),
                    certFingerprint = intent.getStringExtra(EXTRA_CERT_FP).orEmpty().trim(),
                    insecureTls = intent.getBooleanExtra(EXTRA_INSECURE_TLS, false),
                    requireApproval = intent.getBooleanExtra(EXTRA_REQUIRE_APPROVAL, true),
                    targetFps = intent.getIntExtra(EXTRA_TARGET_FPS, 30).coerceIn(15, 60),
                    maxBitrateKbps = intent.getIntExtra(EXTRA_MAX_BITRATE, 3500).coerceIn(800, 12_000)
                )
                projectionData = resData
                captureFps = config.targetFps
                stopping = false
                runningInstance = this

                createNotificationChannel()
                val notif = buildForegroundNotification("正在连接信令服务器...")
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    startForeground(
                        NOTIF_ID,
                        notif,
                        ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
                    )
                } else {
                    startForeground(NOTIF_ID, notif)
                }

                startHostEngine()
            }
        }
        return START_NOT_STICKY
    }

    private fun startHostEngine() {
        publishSnapshot(isRunning = true, isOnline = false, statusText = "正在初始化硬件编码与安全密钥...")
        appendLog("正在启动 Android 被控端 (${config.deviceId})...")

        scope.launch {
            try {
                computeCaptureDimensions()
                initWebRtcCapture()
                passwordHashPhc = Argon2idHasher.hashPasswordPhc(config.password)
                appendLog("已初始化屏幕捕获 (${captureWidth}x${captureHeight}@${captureFps}fps) 与 Argon2id 哈希")
                connectSignalingLoop()
            } catch (e: Exception) {
                appendLog("启动失败：${e.message}")
                publishSnapshot(isRunning = false, isOnline = false, statusText = "启动失败：${e.message}")
                shutdownAndStop()
            }
        }
    }

    private fun computeCaptureDimensions() {
        val wm = getSystemService(Context.WINDOW_SERVICE) as WindowManager
        val (rawW, rawH) = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val b = wm.currentWindowMetrics.bounds
            Pair(b.width().coerceAtLeast(360), b.height().coerceAtLeast(640))
        } else {
            val dm = resources.displayMetrics
            Pair(dm.widthPixels.coerceAtLeast(360), dm.heightPixels.coerceAtLeast(640))
        }
        // Keep aspect ratio and scale longest edge <= 1280 for crisp low-latency mobile streaming
        val maxEdge = 1280f
        val scale = minOf(1f, maxEdge / maxOf(rawW, rawH).toFloat())
        captureWidth = ((rawW * scale).toInt() / 2) * 2
        captureHeight = ((rawH * scale).toInt() / 2) * 2
    }

    private fun initWebRtcCapture() {
        if (pcFactory != null) return
        PeerConnectionFactory.initialize(
            PeerConnectionFactory.InitializationOptions.builder(applicationContext)
                .setEnableInternalTracer(false)
                .createInitializationOptions()
        )
        val egl = EglBase.create()
        eglBase = egl
        val encoderFactory = DefaultVideoEncoderFactory(egl.eglBaseContext, true, true)
        val decoderFactory = DefaultVideoDecoderFactory(egl.eglBaseContext)
        val factory = PeerConnectionFactory.builder()
            .setVideoEncoderFactory(encoderFactory)
            .setVideoDecoderFactory(decoderFactory)
            .createPeerConnectionFactory()
        pcFactory = factory

        val capturer = ScreenCapturerAndroid(
            projectionData!!,
            object : MediaProjection.Callback() {
                override fun onStop() {
                    appendLog("系统已停止屏幕捕获，自动关闭共享")
                    shutdownAndStop()
                }
            }
        )
        screenCapturer = capturer
        val helper = SurfaceTextureHelper.create("LiteDeskCaptureThread", egl.eglBaseContext)
        surfaceTextureHelper = helper
        val source = factory.createVideoSource(capturer.isScreencast)
        videoSource = source
        capturer.initialize(helper, applicationContext, source.capturerObserver)
        capturer.startCapture(captureWidth, captureHeight, captureFps)
        videoTrack = factory.createVideoTrack("litedesk-android-video", source).apply {
            setEnabled(true)
        }
    }

    private suspend fun connectSignalingLoop() {
        while (!stopping && scope.isActive) {
            val url = config.serverUrl
            if (!url.startsWith("ws://", true) && !url.startsWith("wss://", true)) {
                appendLog("无效的信令服务器地址：$url")
                publishSnapshot(isRunning = true, isOnline = false, statusText = "信令地址无效")
                delay(5000)
                continue
            }

            val closedSignal = kotlinx.coroutines.CompletableDeferred<String>()
            try {
                val client = CertificatePinningHelper.buildOkHttpClient(config.certFingerprint, config.insecureTls)
                okHttpClient = client
                val req = Request.Builder().url(url).build()
                publishSnapshot(isRunning = true, isOnline = false, statusText = "正在连接信令服务器...")

                val socket = client.newWebSocket(
                    req,
                    object : WebSocketListener() {
                        override fun onOpen(webSocket: WebSocket, response: Response) {
                            sendHostRegister(webSocket)
                        }

                        override fun onMessage(webSocket: WebSocket, text: String) {
                            handleSignalMessage(webSocket, text)
                        }

                        override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                            if (!closedSignal.isCompleted) closedSignal.complete("closed:$code/$reason")
                        }

                        override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                            if (!closedSignal.isCompleted) closedSignal.complete("error:${t.message}")
                        }
                    }
                )
                ws = socket

                // Ping keepalive coroutine for this connection
                val pingJob = scope.launch {
                    while (isActive && !closedSignal.isCompleted) {
                        delay(20_000)
                        val ping = JSONObject().put("type", "ping").put("ts_ms", System.currentTimeMillis())
                        ws?.send(ping.toString())
                    }
                }
                val reason = closedSignal.await()
                pingJob.cancel()
                ws = null
                if (!stopping) {
                    appendLog("信令断开 ($reason)，3 秒后重连...")
                    publishSnapshot(isRunning = true, isOnline = false, statusText = "连接断开，正在重连...")
                    delay(3000)
                }
            } catch (e: Exception) {
                appendLog("信令连接异常：${e.message}")
                publishSnapshot(isRunning = true, isOnline = false, statusText = "连接失败：${e.message}")
                delay(4000)
            }
        }
    }

    private fun sendHostRegister(webSocket: WebSocket) {
        val caps = JSONObject().apply {
            put("os", "android")
            put("encoders", JSONArray().put("H264"))
            put("has_audio", false)
            put("uac_supported", false)
            put("width", captureWidth)
            put("height", captureHeight)
        }
        val msg = JSONObject().apply {
            put("type", "host_register")
            put("protocol_version", 1)
            put("device_id", config.deviceId)
            put("device_name", config.deviceName)
            put("password_hash", passwordHashPhc)
            if (config.serverToken.isNotBlank()) {
                put("server_token", config.serverToken)
            }
            put("capabilities", caps)
        }
        webSocket.send(msg.toString())
    }

    private fun syncCredentialsToServer() {
        val socket = ws ?: return
        val now = System.currentTimeMillis()
        invites.entries.removeIf { it.value.expiresAtMs <= now }
        val invArr = JSONArray()
        invites.values.forEach { inv ->
            invArr.put(
                JSONObject().apply {
                    put("token_id", inv.tokenId)
                    put("secret_hash", inv.secretHashHex)
                    put("expires_at_ms", inv.expiresAtMs)
                    put("single_use", true)
                }
            )
        }
        val msg = JSONObject().apply {
            put("type", "host_sync_credentials")
            put("invites", invArr)
            put("trusted_devices", JSONArray())
            put("resumes", JSONArray())
        }
        socket.send(msg.toString())
    }

    private fun handleSignalMessage(webSocket: WebSocket, raw: String) {
        val obj = runCatching { JSONObject(raw) }.getOrNull() ?: return
        when (obj.optString("type")) {
            "host_registered" -> {
                appendLog("已上线！设备 ID：${config.deviceId}，等待远端连接")
                updateForegroundNotification("共享在线 · 设备 ID: ${config.deviceId}")
                publishSnapshot(isRunning = true, isOnline = true, statusText = "共享在线，等待连接")
                syncCredentialsToServer()
            }
            "incoming_session" -> {
                val sid = obj.optString("session_id")
                val cName = obj.optString("client_name", "远端设备")
                val cPlat = obj.optString("client_platform", "windows")
                val authMethod = obj.optString("auth_method", "password")
                val inviteId = obj.optString("invite_id", "")
                val iceArr = obj.optJSONArray("ice_servers") ?: JSONArray()
                val invitedRole = if (inviteId.isNotBlank()) invites.remove(inviteId)?.role else null

                appendLog("收到连接请求：$cName ($cPlat) [$authMethod]")
                if (config.requireApproval) {
                    val req = AndroidPendingRequest(
                        sessionId = sid,
                        clientName = cName,
                        clientPlatform = cPlat,
                        authMethod = authMethod,
                        requestedAtMs = System.currentTimeMillis(),
                        iceServersJson = iceArr.toString()
                    )
                    pendingMap[sid] = req
                    publishSnapshot()
                    showApprovalHeadsUpNotification(cName)
                } else {
                    val role = invitedRole ?: "controller"
                    startWebRtcPeerSession(sid, cName, cPlat, role, iceArr)
                }
            }
            "sdp_answer" -> {
                val sid = obj.optString("session_id")
                val sdp = obj.optString("sdp")
                val peer = activePeers[sid] ?: return
                peer.pc.setRemoteDescription(
                    SimpleSdpObserver("setRemoteAnswer"),
                    SessionDescription(SessionDescription.Type.ANSWER, sdp)
                )
            }
            "ice_candidate" -> {
                val sid = obj.optString("session_id")
                val cand = obj.optString("candidate")
                val mid = obj.optString("sdp_mid", "")
                val idx = obj.optInt("sdp_mline_index", 0)
                activePeers[sid]?.pc?.addIceCandidate(IceCandidate(mid, idx, cand))
            }
            "session_end" -> {
                val sid = obj.optString("session_id")
                val reason = obj.optString("reason", "peer_closed")
                pendingMap.remove(sid)
                endActiveSession(sid, reason, notifyServer = false)
            }
            "error" -> {
                val code = obj.optString("code")
                val msg = obj.optString("message")
                appendLog("信令错误 [$code]：$msg")
            }
        }
    }

    fun createSingleUseInvite(role: String, ttlMinutes: Int): String {
        val tokenId = "inv_${randomHex(4)}"
        val secret = randomHex(12)
        val secretHash = sha256Hex(secret)
        val exp = System.currentTimeMillis() + ttlMinutes.coerceIn(5, 60) * 60_000L
        invites[tokenId] = StoredInvite(tokenId, secretHash, role, exp)
        syncCredentialsToServer()
        val uri = InviteLinkParser.buildInviteUri(
            serverUrl = config.serverUrl,
            deviceId = config.deviceId,
            inviteToken = "$tokenId.$secret",
            hostName = config.deviceName,
            role = role,
            expiresAtMs = exp,
            certFingerprint = config.certFingerprint,
            serverToken = config.serverToken
        )
        _state.value = _state.value.copy(
            activeInviteUri = uri,
            activeInviteExpiresAtMs = exp
        )
        appendLog("已生成一次性临时邀请（$ttlMinutes 分钟有效）")
        return uri
    }

    fun approvePendingSession(sessionId: String, role: String) {
        val req = pendingMap.remove(sessionId) ?: return
        publishSnapshot()
        val iceArr = runCatching { JSONArray(req.iceServersJson) }.getOrElse { JSONArray() }
        appendLog("已批准 ${req.clientName} (${if (role == "viewer") "仅查看" else "允许控制"})")
        scope.launch {
            startWebRtcPeerSession(req.sessionId, req.clientName, req.clientPlatform, role, iceArr)
        }
    }

    fun rejectPendingSession(sessionId: String) {
        val req = pendingMap.remove(sessionId) ?: return
        appendLog("已拒绝 ${req.clientName} 的连接请求")
        sendSignal(
            JSONObject()
                .put("type", "session_end")
                .put("session_id", sessionId)
                .put("reason", "host_rejected")
        )
        publishSnapshot()
    }

    fun updateInputPaused(paused: Boolean) {
        inputPaused = paused
        if (paused) LiteDeskAccessibilityService.instance?.releaseAll()
        activePeers.values.forEach { sendPermissionsSync(it) }
        appendLog(if (paused) "已暂停所有远端触控输入" else "已恢复远端触控输入")
        publishSnapshot()
    }

    fun endActiveSession(sessionId: String, reason: String, notifyServer: Boolean = true) {
        val peer = activePeers.remove(sessionId)
        if (peer != null) {
            runCatching { peer.dcFast?.close() }
            runCatching { peer.dcCtrl?.close() }
            runCatching { peer.pc.close() }
            LiteDeskAccessibilityService.instance?.releaseAll()
            appendLog("会话结束：${peer.clientName} ($reason)")
        }
        if (notifyServer) {
            sendSignal(
                JSONObject()
                    .put("type", "session_end")
                    .put("session_id", sessionId)
                    .put("reason", reason)
            )
        }
        publishSnapshot()
    }

    fun endAllActiveSessions(reason: String) {
        pendingMap.keys.toList().forEach { rejectPendingSession(it) }
        activePeers.keys.toList().forEach { endActiveSession(it, reason, notifyServer = true) }
    }

    private fun startWebRtcPeerSession(
        sessionId: String,
        clientName: String,
        clientPlatform: String,
        role: String,
        iceArr: JSONArray
    ) {
        val factory = pcFactory ?: return
        val vTrack = videoTrack ?: return

        val iceServers = ArrayList<PeerConnection.IceServer>()
        for (i in 0 until iceArr.length()) {
            val s = iceArr.optJSONObject(i) ?: continue
            val urlsArr = s.optJSONArray("urls") ?: continue
            val urls = (0 until urlsArr.length()).mapNotNull { urlsArr.optString(it).takeIf { u -> u.isNotBlank() } }
            if (urls.isEmpty()) continue
            val builder = PeerConnection.IceServer.builder(urls)
            s.optString("username").takeIf { it.isNotBlank() }?.let { builder.setUsername(it) }
            s.optString("credential").takeIf { it.isNotBlank() }?.let { builder.setPassword(it) }
            iceServers.add(builder.createIceServer())
        }
        if (iceServers.isEmpty()) {
            iceServers.add(PeerConnection.IceServer.builder("stun:stun.l.google.com:19302").createIceServer())
        }

        val rtcCfg = PeerConnection.RTCConfiguration(iceServers).apply {
            sdpSemantics = PeerConnection.SdpSemantics.UNIFIED_PLAN
            continualGatheringPolicy = PeerConnection.ContinualGatheringPolicy.GATHER_CONTINUALLY
        }

        val pc = factory.createPeerConnection(
            rtcCfg,
            object : PeerConnection.Observer {
                override fun onIceCandidate(candidate: IceCandidate) {
                    sendSignal(
                        JSONObject().apply {
                            put("type", "ice_candidate")
                            put("session_id", sessionId)
                            put("candidate", candidate.sdp)
                            put("sdp_mid", candidate.sdpMid)
                            put("sdp_mline_index", candidate.sdpMLineIndex)
                        }
                    )
                }

                override fun onConnectionChange(newState: PeerConnection.PeerConnectionState) {
                    if (newState == PeerConnection.PeerConnectionState.CONNECTED) {
                        appendLog("已建立加密视频通道：$clientName")
                        publishSnapshot()
                    } else if (newState == PeerConnection.PeerConnectionState.FAILED ||
                        newState == PeerConnection.PeerConnectionState.CLOSED
                    ) {
                        endActiveSession(sessionId, "webrtc_${newState.name.lowercase()}", notifyServer = false)
                    }
                }

                override fun onSignalingChange(p0: PeerConnection.SignalingState?) = Unit
                override fun onIceConnectionChange(p0: PeerConnection.IceConnectionState?) = Unit
                override fun onIceConnectionReceivingChange(p0: Boolean) = Unit
                override fun onIceGatheringChange(p0: PeerConnection.IceGatheringState?) = Unit
                override fun onIceCandidatesRemoved(p0: Array<out IceCandidate>?) = Unit
                override fun onAddStream(p0: MediaStream?) = Unit
                override fun onRemoveStream(p0: MediaStream?) = Unit
                override fun onDataChannel(p0: DataChannel?) = Unit
                override fun onRenegotiationNeeded() = Unit
                override fun onAddTrack(p0: RtpReceiver?, p1: Array<out MediaStream>?) = Unit
                override fun onTrack(transceiver: RtpTransceiver?) = Unit
            }
        ) ?: return

        pc.addTrack(vTrack, listOf("litedesk-android-stream"))

        val dcFast = pc.createDataChannel(
            "input-fast",
            DataChannel.Init().apply {
                ordered = false
                maxRetransmits = 0
            }
        )
        val dcCtrl = pc.createDataChannel(
            "control-reliable",
            DataChannel.Init().apply {
                ordered = true
            }
        )

        val liveSession = LivePeerSession(
            sessionId = sessionId,
            clientName = clientName,
            clientPlatform = clientPlatform,
            role = role,
            connectedAtMs = System.currentTimeMillis(),
            pc = pc,
            dcFast = dcFast,
            dcCtrl = dcCtrl
        )
        activePeers[sessionId] = liveSession
        publishSnapshot()

        dcFast?.registerObserver(object : DataChannel.Observer {
            override fun onBufferedAmountChange(previousAmount: Long) = Unit
            override fun onStateChange() = Unit
            override fun onMessage(buffer: DataChannel.Buffer) {
                if (liveSession.role != "controller" || inputPaused) return
                val bytes = ByteArray(buffer.data.remaining())
                buffer.data.get(bytes)
                handleFastBinaryInput(bytes)
            }
        })

        dcCtrl?.registerObserver(object : DataChannel.Observer {
            override fun onBufferedAmountChange(previousAmount: Long) = Unit
            override fun onStateChange() {
                if (dcCtrl.state() == DataChannel.State.OPEN) {
                    sendPermissionsSync(liveSession)
                }
            }

            override fun onMessage(buffer: DataChannel.Buffer) {
                val bytes = ByteArray(buffer.data.remaining())
                buffer.data.get(bytes)
                val text = String(bytes, Charsets.UTF_8)
                handleReliableControlMessage(liveSession, text)
            }
        })

        val constraints = MediaConstraints().apply {
            mandatory.add(MediaConstraints.KeyValuePair("OfferToReceiveAudio", "false"))
            mandatory.add(MediaConstraints.KeyValuePair("OfferToReceiveVideo", "false"))
        }
        pc.createOffer(
            object : SimpleSdpObserver("createOffer") {
                override fun onCreateSuccess(desc: SessionDescription) {
                    pc.setLocalDescription(SimpleSdpObserver("setLocalOffer"), desc)
                    sendSignal(
                        JSONObject().apply {
                            put("type", "sdp_offer")
                            put("session_id", sessionId)
                            put("sdp", desc.description)
                        }
                    )
                }
            },
            constraints
        )
    }

    private fun handleFastBinaryInput(bytes: ByteArray) {
        if (bytes.size < 5) return
        val acc = LiteDeskAccessibilityService.instance ?: return
        val bb = ByteBuffer.wrap(bytes).order(ByteOrder.LITTLE_ENDIAN)
        when (bb.get().toInt() and 0xFF) {
            0x01 -> { // MouseMoveAbs
                val xNorm = bb.short.toInt() and 0xFFFF
                val yNorm = bb.short.toInt() and 0xFFFF
                acc.onMouseMoveAbs(xNorm, yNorm)
            }
            0x03 -> { // MouseWheel
                val dx = bb.short.toInt()
                val dy = bb.short.toInt()
                acc.onMouseWheel(dx, dy)
            }
        }
    }

    private fun handleReliableControlMessage(session: LivePeerSession, raw: String) {
        val obj = runCatching { JSONObject(raw) }.getOrNull() ?: return
        val allowInput = session.role == "controller" && !inputPaused
        val acc = LiteDeskAccessibilityService.instance

        when (obj.optString("type")) {
            "mouse_button" -> {
                if (!allowInput || acc == null) return
                val btn = obj.optString("button", "left")
                val pressed = obj.optBoolean("pressed", false)
                val xNorm = if (obj.has("x_norm") && !obj.isNull("x_norm")) obj.optInt("x_norm") else null
                val yNorm = if (obj.has("y_norm") && !obj.isNull("y_norm")) obj.optInt("y_norm") else null
                acc.onMouseButton(btn, pressed, xNorm, yNorm)
            }
            "key_event" -> {
                if (!allowInput || acc == null) return
                acc.onKeyEvent(obj.optString("code"), obj.optBoolean("pressed"))
            }
            "text_input" -> {
                if (!allowInput || acc == null) return
                acc.onTextInput(obj.optString("text"))
            }
            "android_action" -> {
                if (!allowInput || acc == null) return
                acc.onAndroidAction(obj.optString("action"))
            }
            "release_all_keys" -> {
                acc?.releaseAll()
            }
            "set_quality_mode" -> {
                val maxBps = obj.optInt("max_bitrate_kbps", config.maxBitrateKbps).coerceIn(500, 12_000) * 1000
                val maxFps = obj.optInt("max_fps", captureFps).coerceIn(15, 60)
                runCatching {
                    session.pc.senders.firstOrNull { it.track()?.kind() == "video" }?.let { sender ->
                        val p = sender.parameters
                        p.encodings.forEach { enc ->
                            enc.maxBitrateBps = maxBps
                            enc.maxFramerate = maxFps
                        }
                        sender.parameters = p
                    }
                }
            }
            "stats_ping" -> {
                val seq = obj.optInt("seq", 0)
                val ts = obj.optLong("client_ts_ms", System.currentTimeMillis())
                val perms = buildPermissionsJson(session.role)
                val pong = JSONObject().apply {
                    put("type", "stats_pong")
                    put("seq", seq)
                    put("client_ts_ms", ts)
                    put("encode_ms", 6.0)
                    put("fps", captureFps.toDouble())
                    put("bitrate_kbps", config.maxBitrateKbps)
                    put("encoder_name", "Android H.264 HW")
                    put("width", captureWidth)
                    put("height", captureHeight)
                    put("is_secure_desktop", false)
                    put("remote_mouse_disabled", false)
                    put("remote_keyboard_disabled", false)
                    put("active_clients", activePeers.size.coerceAtLeast(1))
                    put("role", session.role)
                    put("permissions", perms)
                    put("controller_name", if (session.role == "controller") session.clientName else JSONObject.NULL)
                    put("input_paused", inputPaused)
                    put("gamepad_vigem_available", false)
                }
                sendDataChannelText(session.dcCtrl, pong.toString())
            }
        }
    }

    private fun buildPermissionsJson(role: String): JSONObject {
        val isCtrl = role == "controller"
        return JSONObject().apply {
            put("view", true)
            put("mouse", isCtrl)
            put("keyboard", isCtrl)
            put("clipboard", false)
            put("audio", false)
            put("admin", false)
            put("fileTransfer", false)
        }
    }

    private fun sendPermissionsSync(session: LivePeerSession) {
        val msg = JSONObject().apply {
            put("type", "session_permissions_sync")
            put("role", session.role)
            put("permissions", buildPermissionsJson(session.role))
            put("controller_name", if (session.role == "controller") session.clientName else JSONObject.NULL)
            put("input_paused", inputPaused)
        }
        sendDataChannelText(session.dcCtrl, msg.toString())
    }

    private fun sendDataChannelText(dc: DataChannel?, text: String) {
        if (dc == null || dc.state() != DataChannel.State.OPEN) return
        val bytes = text.toByteArray(Charsets.UTF_8)
        dc.send(DataChannel.Buffer(ByteBuffer.wrap(bytes), false))
    }

    private fun sendSignal(obj: JSONObject) {
        ws?.send(obj.toString())
    }

    private fun shutdownAndStop() {
        if (stopping) return
        stopping = true
        runningInstance = null
        endAllActiveSessions("host_shutdown")
        runCatching { ws?.close(1000, "host_stopped") }
        ws = null
        runCatching { okHttpClient?.dispatcher?.executorService?.shutdown() }
        okHttpClient = null
        runCatching { screenCapturer?.stopCapture() }
        runCatching { screenCapturer?.dispose() }
        screenCapturer = null
        runCatching { videoTrack?.dispose() }
        videoTrack = null
        runCatching { videoSource?.dispose() }
        videoSource = null
        runCatching { surfaceTextureHelper?.dispose() }
        surfaceTextureHelper = null
        runCatching { pcFactory?.dispose() }
        pcFactory = null
        runCatching { eglBase?.release() }
        eglBase = null
        LiteDeskAccessibilityService.instance?.releaseAll()
        scope.cancel()
        _state.value = AndroidHostRuntimeSnapshot(
            isRunning = false,
            isOnline = false,
            statusText = "已停止共享",
            logs = synchronized(logLines) { logLines.toList() }
        )
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    override fun onDestroy() {
        shutdownAndStop()
        super.onDestroy()
    }

    private fun publishSnapshot(
        isRunning: Boolean = !stopping,
        isOnline: Boolean = _state.value.isOnline,
        statusText: String = _state.value.statusText
    ) {
        _state.value = _state.value.copy(
            isRunning = isRunning,
            isOnline = isOnline,
            statusText = statusText,
            deviceId = config.deviceId,
            deviceName = config.deviceName,
            serverUrl = config.serverUrl,
            inputPaused = inputPaused,
            pendingRequests = pendingMap.values.sortedByDescending { it.requestedAtMs },
            activeSessions = activePeers.values.map {
                AndroidActiveSessionInfo(it.sessionId, it.clientName, it.clientPlatform, it.role, it.connectedAtMs)
            },
            logs = synchronized(logLines) { logLines.toList() }
        )
    }

    private fun appendLog(line: String) {
        val ts = java.text.SimpleDateFormat("HH:mm:ss", java.util.Locale.ROOT).format(java.util.Date())
        synchronized(logLines) {
            if (logLines.size >= 36) logLines.removeFirst()
            logLines.addLast("[$ts] $line")
        }
        publishSnapshot()
    }

    private fun createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
            nm.createNotificationChannel(
                NotificationChannel(CHANNEL_ID, "LiteDesk 手机被控共享", NotificationManager.IMPORTANCE_LOW)
            )
            nm.createNotificationChannel(
                NotificationChannel("${CHANNEL_ID}_req", "LiteDesk 连接审批提醒", NotificationManager.IMPORTANCE_HIGH)
            )
        }
    }

    private fun buildForegroundNotification(content: String): Notification {
        val openIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )
        val stopIntent = PendingIntent.getService(
            this,
            1,
            Intent(this, LiteDeskAndroidHostService::class.java).apply { action = ACTION_STOP },
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(android.R.drawable.stat_sys_data_bluetooth)
            .setContentTitle("LiteDesk 正在共享手机屏幕")
            .setContentText(content)
            .setOngoing(true)
            .setContentIntent(openIntent)
            .addAction(android.R.drawable.ic_menu_close_clear_cancel, "立即停止", stopIntent)
            .build()
    }

    private fun updateForegroundNotification(content: String) {
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        nm.notify(NOTIF_ID, buildForegroundNotification(content))
    }

    private fun showApprovalHeadsUpNotification(clientName: String) {
        val openIntent = PendingIntent.getActivity(
            this,
            2,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT
        )
        val notif = NotificationCompat.Builder(this, "${CHANNEL_ID}_req")
            .setSmallIcon(android.R.drawable.ic_dialog_alert)
            .setContentTitle("LiteDesk 远端连接申请")
            .setContentText("「$clientName」请求控制你的手机，请点击打开确认")
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .setAutoCancel(true)
            .setContentIntent(openIntent)
            .build()
        val nm = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        nm.notify(APPROVAL_NOTIF_ID, notif)
    }

    private fun randomHex(bytes: Int): String {
        val b = ByteArray(bytes)
        rng.nextBytes(b)
        return b.joinToString("") { "%02x".format(it) }
    }

    private fun sha256Hex(raw: String): String {
        return MessageDigest.getInstance("SHA-256")
            .digest(raw.toByteArray(Charsets.UTF_8))
            .joinToString("") { "%02x".format(it) }
    }

    private open class SimpleSdpObserver(private val tag: String) : SdpObserver {
        override fun onCreateSuccess(desc: SessionDescription) = Unit
        override fun onSetSuccess() = Unit
        override fun onCreateFailure(err: String?) = Unit
        override fun onSetFailure(err: String?) = Unit
    }
}
