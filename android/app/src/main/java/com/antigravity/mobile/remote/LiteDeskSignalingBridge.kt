package com.antigravity.mobile.remote

import android.annotation.SuppressLint
import android.content.ContentValues
import android.content.Context
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.Handler
import android.os.Looper
import android.provider.MediaStore
import android.util.Base64
import android.webkit.JavascriptInterface
import android.webkit.WebView
import android.widget.Toast
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONObject
import java.io.File
import java.io.FileOutputStream
import java.io.OutputStream
import java.security.MessageDigest
import java.security.SecureRandom
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import java.util.Locale
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import javax.net.ssl.HostnameVerifier
import javax.net.ssl.SSLContext
import javax.net.ssl.TrustManager
import javax.net.ssl.X509TrustManager

@Serializable
data class LiteDeskConnectParams(
    val serverUrl: String = "",
    val deviceId: String = "",
    val password: String = "",
    val clientName: String = "Antigravity Android",
    val serverToken: String? = null,
    val certFingerprint: String? = null,
    val insecureTls: Boolean = false,
    val inviteToken: String? = null,
    val trustToken: String? = null,
    val resumeToken: String? = null,
    val clientDeviceId: String? = null
)

@Serializable
data class LiteDeskRemoteInfo(
    val available: Boolean = false,
    val serverUrl: String = "",
    val publicServerUrl: String = "",
    val deviceId: String = "",
    val password: String = "",
    val serverToken: String = "",
    val certFingerprint: String = "",
    val insecureTls: Boolean = false,
    val hostRunning: Boolean = false,
    val serverRunning: Boolean = false
)

object CertificatePinningHelper {

    fun normalizeSha256Hex(raw: String?): String {
        if (raw.isNullOrBlank()) return ""
        return raw.trim()
            .replace(":", "")
            .replace("-", "")
            .replace(" ", "")
            .uppercase(Locale.ROOT)
    }

    fun computeSha256Hex(certBytes: ByteArray): String {
        val digest = MessageDigest.getInstance("SHA-256").digest(certBytes)
        return digest.joinToString("") { "%02X".format(it) }
    }

    fun matchesPin(certBytes: ByteArray, expectedFingerprint: String): Boolean {
        val normExpected = normalizeSha256Hex(expectedFingerprint)
        if (normExpected.length != 64) return false
        val actual = computeSha256Hex(certBytes)
        return MessageDigest.isEqual(actual.toByteArray(), normExpected.toByteArray())
    }
}

/**
 * Native OkHttp WebSocket signaling bridge exposed to the embedded LiteDesk WebRTC client
 * as `window.AndroidLiteDesk`. Supports SHA-256 self-signed cert pinning, insecureTls LAN debug,
 * and standard CA-verified WSS (e.g. Cloudflare Tunnel / Let's Encrypt).
 */
class LiteDeskJsBridge(
    private val appContext: Context,
    private val webViewProvider: () -> WebView?,
    private val initialProfileProvider: () -> String,
    private val onSetFullscreen: (Boolean) -> Unit,
    private val onToggleOrientation: () -> Unit,
    private val onExitRemote: () -> Unit,
    private val onRequestAutoFill: () -> Unit
) {
    private data class ActiveAndroidDownload(
        val uri: Uri?,
        val file: File?,
        val out: OutputStream,
        val displayName: String
    )

    private val mainHandler = Handler(Looper.getMainLooper())
    private val activeDownloads = ConcurrentHashMap<String, ActiveAndroidDownload>()
    private val json = Json {
        ignoreUnknownKeys = true
        isLenient = true
    }

    @Volatile
    private var activeWebSocket: WebSocket? = null

    @Volatile
    private var activeClient: OkHttpClient? = null

    @JavascriptInterface
    fun getInitialProfileJson(): String = initialProfileProvider()

    @JavascriptInterface
    fun setFullscreen(fullscreen: Boolean) {
        mainHandler.post { onSetFullscreen(fullscreen) }
    }

    @JavascriptInterface
    fun toggleOrientation() {
        mainHandler.post { onToggleOrientation() }
    }

    @JavascriptInterface
    fun exitRemote() {
        mainHandler.post { onExitRemote() }
    }

    @JavascriptInterface
    fun requestAutoFill() {
        mainHandler.post { onRequestAutoFill() }
    }

    @JavascriptInterface
    fun connectSignaling(paramsJson: String) {
        disconnectSignaling()

        val params = runCatching { json.decodeFromString<LiteDeskConnectParams>(paramsJson) }
            .getOrElse { err ->
                notifyConnectResult(false, "参数解析失败：${err.message}")
                return
            }

        val url = params.serverUrl.trim()
        if (!url.startsWith("ws://", ignoreCase = true) && !url.startsWith("wss://", ignoreCase = true)) {
            notifyConnectResult(false, "信令地址必须以 wss:// 或 ws:// 开头")
            return
        }

        val client = try {
            buildOkHttpClient(params.certFingerprint, params.insecureTls)
        } catch (e: Exception) {
            notifyConnectResult(false, "TLS 配置错误：${e.message}")
            return
        }
        activeClient = client

        val request = try {
            Request.Builder().url(url).build()
        } catch (e: Exception) {
            notifyConnectResult(false, "无效的信令地址：${e.message}")
            return
        }

        var connected = false
        val ws = client.newWebSocket(
            request,
            object : WebSocketListener() {
                override fun onOpen(webSocket: WebSocket, response: Response) {
                    connected = true
                    val handshake = buildJsonObject {
                        put("type", "client_connect")
                        put("protocol_version", 1)
                        put("device_id", params.deviceId.trim())
                        put("password", params.password)
                        put("client_name", params.clientName.trim().ifBlank { "Antigravity Android" })
                        put("client_platform", "android")
                        val token = params.serverToken?.trim()
                        if (!token.isNullOrEmpty()) {
                            put("server_token", token)
                        }
                        val inv = params.inviteToken?.trim()
                        if (!inv.isNullOrEmpty()) {
                            put("invite_token", inv)
                        }
                        val tr = params.trustToken?.trim()
                        if (!tr.isNullOrEmpty()) {
                            put("trust_token", tr)
                        }
                        val res = params.resumeToken?.trim()
                        if (!res.isNullOrEmpty()) {
                            put("resume_token", res)
                        }
                        val cid = params.clientDeviceId?.trim()
                        if (!cid.isNullOrEmpty()) {
                            put("client_device_id", cid)
                        }
                    }.toString()
                    webSocket.send(handshake)
                    notifyConnectResult(true, "")
                }

                override fun onMessage(webSocket: WebSocket, text: String) {
                    evalJs("window.__onLiteDeskSignal && window.__onLiteDeskSignal(${JSONObject.quote(text)});")
                }

                override fun onClosing(webSocket: WebSocket, code: Int, reason: String) {
                    webSocket.close(1000, null)
                }

                override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                    if (activeWebSocket === webSocket) {
                        activeWebSocket = null
                    }
                    val msg = reason.ifBlank { "code=$code" }
                    evalJs("window.__onLiteDeskClosed && window.__onLiteDeskClosed(${JSONObject.quote(msg)});")
                }

                override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                    if (activeWebSocket === webSocket) {
                        activeWebSocket = null
                    }
                    val detail = t.message ?: t.javaClass.simpleName
                    if (!connected) {
                        notifyConnectResult(false, "信令连接失败：$detail")
                    } else {
                        evalJs("window.__onLiteDeskClosed && window.__onLiteDeskClosed(${JSONObject.quote(detail)});")
                    }
                }
            }
        )
        activeWebSocket = ws
    }

    @JavascriptInterface
    fun sendSignal(msgJson: String) {
        activeWebSocket?.send(msgJson)
    }

    @JavascriptInterface
    fun disconnectSignaling() {
        val ws = activeWebSocket
        activeWebSocket = null
        runCatching { ws?.close(1000, "client_disconnect") }
        runCatching { activeClient?.dispatcher?.executorService?.shutdown() }
        activeClient = null
        activeDownloads.keys.toList().forEach { abortFileDownload(it) }
    }

    private fun sanitizeFileName(raw: String): String {
        val cleaned = raw.trim()
            .replace(Regex("""[/\\:*?"<>|\u0000-\u001F]"""), "_")
            .trim('.')
        return if (cleaned.isBlank()) "litedesk_file" else cleaned.take(180)
    }

    @JavascriptInterface
    fun beginFileDownload(transferId: String, rawFileName: String): String {
        abortFileDownload(transferId)
        val cleanName = sanitizeFileName(rawFileName)
        return runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                val resolver = appContext.contentResolver
                val values = ContentValues().apply {
                    put(MediaStore.Downloads.DISPLAY_NAME, cleanName)
                    put(MediaStore.Downloads.RELATIVE_PATH, "${Environment.DIRECTORY_DOWNLOADS}/LiteDesk")
                    put(MediaStore.Downloads.IS_PENDING, 1)
                }
                val uri = resolver.insert(MediaStore.Downloads.EXTERNAL_CONTENT_URI, values)
                    ?: return ""
                val out = resolver.openOutputStream(uri) ?: run {
                    resolver.delete(uri, null, null)
                    return ""
                }
                var actualName = cleanName
                resolver.query(uri, arrayOf(MediaStore.Downloads.DISPLAY_NAME), null, null, null)?.use { c ->
                    if (c.moveToFirst()) {
                        c.getString(0)?.takeIf { it.isNotBlank() }?.let { actualName = it }
                    }
                }
                activeDownloads[transferId] = ActiveAndroidDownload(uri, null, out, actualName)
                actualName
            } else {
                val baseDir = File(
                    appContext.getExternalFilesDir(Environment.DIRECTORY_DOWNLOADS),
                    "LiteDesk"
                ).apply { mkdirs() }
                var target = File(baseDir, cleanName)
                if (target.exists()) {
                    val dot = cleanName.lastIndexOf('.')
                    val stem = if (dot > 0) cleanName.substring(0, dot) else cleanName
                    val ext = if (dot > 0) cleanName.substring(dot) else ""
                    var idx = 1
                    while (target.exists() && idx < 9999) {
                        target = File(baseDir, "$stem ($idx)$ext")
                        idx++
                    }
                }
                val out = FileOutputStream(target)
                activeDownloads[transferId] = ActiveAndroidDownload(null, target, out, target.name)
                target.name
            }
        }.getOrDefault("")
    }

    @JavascriptInterface
    fun appendFileDownloadChunk(transferId: String, base64Data: String): Boolean {
        val dl = activeDownloads[transferId] ?: return false
        return runCatching {
            val bytes = Base64.decode(base64Data, Base64.DEFAULT)
            dl.out.write(bytes)
            true
        }.getOrDefault(false)
    }

    @JavascriptInterface
    fun finishFileDownload(transferId: String): String {
        val dl = activeDownloads.remove(transferId) ?: return ""
        return runCatching {
            dl.out.flush()
            dl.out.close()
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && dl.uri != null) {
                val done = ContentValues().apply { put(MediaStore.Downloads.IS_PENDING, 0) }
                appContext.contentResolver.update(dl.uri, done, null, null)
            }
            val displayPath = "Downloads/LiteDesk/${dl.displayName}"
            mainHandler.post {
                Toast.makeText(appContext, "已保存文件：$displayPath", Toast.LENGTH_LONG).show()
            }
            displayPath
        }.getOrDefault("")
    }

    @JavascriptInterface
    fun abortFileDownload(transferId: String) {
        val dl = activeDownloads.remove(transferId) ?: return
        runCatching { dl.out.close() }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q && dl.uri != null) {
            runCatching { appContext.contentResolver.delete(dl.uri, null, null) }
        }
        dl.file?.let { f -> runCatching { f.delete() } }
    }

    fun pushProfileToJs(profileJson: String) {
        evalJs("window.__onLiteDeskProfilePush && window.__onLiteDeskProfilePush(${JSONObject.quote(profileJson)});")
    }

    private fun notifyConnectResult(ok: Boolean, errMsg: String) {
        evalJs("window.__onLiteDeskConnectResult && window.__onLiteDeskConnectResult($ok, ${JSONObject.quote(errMsg)});")
    }

    private fun evalJs(script: String) {
        mainHandler.post {
            webViewProvider()?.evaluateJavascript(script, null)
        }
    }

    @SuppressLint("TrustAllX509TrustManager", "CustomX509TrustManager")
    private fun buildOkHttpClient(certFingerprint: String?, insecureTls: Boolean): OkHttpClient {
        val builder = OkHttpClient.Builder()
            .connectTimeout(12, TimeUnit.SECONDS)
            .readTimeout(0, TimeUnit.SECONDS)
            .pingInterval(20, TimeUnit.SECONDS)

        val normalizedPin = CertificatePinningHelper.normalizeSha256Hex(certFingerprint)
        if (normalizedPin.isNotEmpty()) {
            if (normalizedPin.length != 64) {
                throw IllegalArgumentException("SHA-256 证书指纹长度应为 64 位十六进制字符")
            }
            val pinningTrustManager = object : X509TrustManager {
                override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) = Unit
                override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
                    val leaf = chain?.firstOrNull()
                        ?: throw CertificateException("服务端未提供 TLS 证书")
                    if (!CertificatePinningHelper.matchesPin(leaf.encoded, normalizedPin)) {
                        val actual = CertificatePinningHelper.computeSha256Hex(leaf.encoded)
                        throw CertificateException("服务端证书指纹不匹配！实际：$actual")
                    }
                }
                override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
            }
            val sslContext = SSLContext.getInstance("TLS").apply {
                init(null, arrayOf<TrustManager>(pinningTrustManager), SecureRandom())
            }
            builder.sslSocketFactory(sslContext.socketFactory, pinningTrustManager)
            builder.hostnameVerifier(HostnameVerifier { _, _ -> true })
        } else if (insecureTls) {
            val trustAll = object : X509TrustManager {
                override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) = Unit
                override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) = Unit
                override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
            }
            val sslContext = SSLContext.getInstance("TLS").apply {
                init(null, arrayOf<TrustManager>(trustAll), SecureRandom())
            }
            builder.sslSocketFactory(sslContext.socketFactory, trustAll)
            builder.hostnameVerifier(HostnameVerifier { _, _ -> true })
        }

        return builder.build()
    }
}
