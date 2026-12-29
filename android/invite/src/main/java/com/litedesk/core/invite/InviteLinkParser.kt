package com.litedesk.core.invite

import java.net.URI
import java.net.URLDecoder
import java.net.URLEncoder
import java.nio.charset.StandardCharsets
import kotlin.math.ceil

data class ParsedLiteDeskInvite(
    val version: Int = InviteLinkParser.INVITE_LINK_VERSION,
    val deviceId: String,
    val inviteToken: String,
    val serverUrl: String = "",
    val hostName: String = "",
    val role: String = "controller",
    val certFingerprint: String = "",
    val serverToken: String = "",
    val expiresAtMs: Long? = null,
    val allowMouse: Boolean = role != "viewer",
    val allowKeyboard: Boolean = role != "viewer",
    val allowClipboard: Boolean = false,
    val allowAudio: Boolean = false,
    val allowFileTransfer: Boolean = false,
    val allowAdmin: Boolean = false
) {
    fun summarizePermissionsNatural(): String {
        if (role == "viewer" || (!allowMouse && !allowKeyboard)) {
            val extras = buildList {
                if (allowAudio) add("声音")
                if (allowClipboard) add("剪贴板")
                if (allowFileTransfer) add("文件传输")
            }
            return if (extras.isEmpty()) {
                "仅可查看屏幕，不可操作鼠标键盘、剪贴板或文件"
            } else {
                "仅可查看屏幕（附加：${extras.joinToString("、")}），不可操作鼠标键盘"
            }
        }
        val granted = buildList {
            add("查看屏幕")
            if (allowMouse) add("鼠标/触控")
            if (allowKeyboard) add("键盘")
            if (allowClipboard) add("剪贴板")
            if (allowAudio) add("声音")
            if (allowFileTransfer) add("文件传输")
            if (allowAdmin) add("管理员操作")
        }
        val denied = buildList {
            if (!allowClipboard) add("剪贴板")
            if (!allowAudio) add("声音")
            if (!allowFileTransfer) add("文件传输")
            if (!allowAdmin) add("管理员操作")
        }
        return if (denied.isEmpty()) {
            "请求范围：${granted.joinToString("、")}"
        } else {
            "请求范围：${granted.joinToString("、")}（不含${denied.joinToString("、")}）"
        }
    }

    fun formatRemainingValidity(nowMs: Long = System.currentTimeMillis()): String {
        val exp = expiresAtMs ?: return "临时有效（以被控端倒计时为准）"
        val remMs = exp - nowMs
        if (remMs <= 0L) return "已过期"
        val mins = ceil(remMs / 60_000.0).toInt().coerceAtLeast(1)
        return if (mins >= 60) {
            val hrs = mins / 60
            val rMin = mins % 60
            if (rMin > 0) "剩余约 ${hrs} 小时 ${rMin} 分钟" else "剩余约 ${hrs} 小时"
        } else {
            "剩余约 ${mins} 分钟"
        }
    }
}

data class ParsedRemoteShareInfo(
    val deviceId: String? = null,
    val password: String? = null,
    val serverUrl: String? = null,
    val serverToken: String? = null,
    val certFingerprint: String? = null
) {
    val hasAnyField: Boolean
        get() = !deviceId.isNullOrBlank() ||
            !password.isNullOrBlank() ||
            !serverUrl.isNullOrBlank() ||
            !serverToken.isNullOrBlank() ||
            !certFingerprint.isNullOrBlank()
}

sealed class InviteValidationResult {
    data class Valid(val invite: ParsedLiteDeskInvite) : InviteValidationResult()
    data class Invalid(val title: String, val detail: String) : InviteValidationResult()
}

object InviteLinkParser {

    const val INVITE_LINK_VERSION = 1

    private val inviteUriRegex = Regex(
        """(?:litedesk://invite|https://[^\s/]+(?:/litedesk)?/invite)\?[^\s<>'"\u3000-\u303F\uFF00-\uFFEF]+""",
        RegexOption.IGNORE_CASE
    )
    private val looksLikeInviteRegex = Regex(
        """(?:litedesk://invite|https://[^\s/]+(?:/litedesk)?/invite)(?:\?|$)""",
        RegexOption.IGNORE_CASE
    )
    private val validDeviceIdRegex = Regex("""^[a-zA-Z0-9_-]{3,48}$""")
    private val validInviteTokenRegex = Regex("""^inv_[a-zA-Z0-9]+\.[a-zA-Z0-9]{8,}$""")
    private val shareDeviceIdRegex = Regex("""^(?:设备\s*ID|device[_\s-]*id)\s*[:：=]\s*(\S+)""", RegexOption.IGNORE_CASE)
    private val sharePasswordRegex = Regex("""^(?:访问密码|连接密码|密码|password)\s*[:：=]\s*(.+)$""", RegexOption.IGNORE_CASE)
    private val shareServerUrlRegex = Regex("""^(?:信令服务器|服务器地址|服务器|server[_\s-]*url)\s*[:：=]\s*(\S+)""", RegexOption.IGNORE_CASE)
    private val shareServerTokenRegex = Regex("""^(?:服务器\s*Token|server[_\s-]*token|token)\s*[:：=]\s*(\S+)""", RegexOption.IGNORE_CASE)
    private val shareCertFpRegex = Regex("""^(?:证书指纹|指纹|cert[_\s-]*fingerprint|fingerprint)\s*[:：=]\s*(\S+)""", RegexOption.IGNORE_CASE)

    fun parseShareText(raw: String?): ParsedRemoteShareInfo {
        val text = raw?.trim().orEmpty()
        if (text.isEmpty()) return ParsedRemoteShareInfo()

        var deviceId: String? = null
        var password: String? = null
        var serverUrl: String? = null
        var serverToken: String? = null
        var certFingerprint: String? = null

        text.lines().forEach { line ->
            val clean = line.trim()
            if (clean.isEmpty()) return@forEach
            shareDeviceIdRegex.find(clean)?.let {
                deviceId = it.groupValues[1].trim()
                return@forEach
            }
            sharePasswordRegex.find(clean)?.let {
                password = it.groupValues[1].trim()
                return@forEach
            }
            shareServerUrlRegex.find(clean)?.let {
                serverUrl = it.groupValues[1].trim()
                return@forEach
            }
            shareServerTokenRegex.find(clean)?.let {
                serverToken = it.groupValues[1].trim()
                return@forEach
            }
            shareCertFpRegex.find(clean)?.let {
                certFingerprint = it.groupValues[1].trim()
                return@forEach
            }
        }

        return ParsedRemoteShareInfo(
            deviceId = deviceId,
            password = password,
            serverUrl = serverUrl,
            serverToken = serverToken,
            certFingerprint = certFingerprint
        )
    }

    fun looksLikeInviteLink(raw: String?): Boolean {
        val text = raw?.trim().orEmpty()
        return text.isNotEmpty() && looksLikeInviteRegex.containsMatchIn(text)
    }

    fun buildInviteUri(
        serverUrl: String,
        deviceId: String,
        inviteToken: String,
        hostName: String,
        role: String = "controller",
        expiresAtMs: Long,
        certFingerprint: String = "",
        serverToken: String = ""
    ): String {
        fun enc(v: String) = URLEncoder.encode(v, StandardCharsets.UTF_8.name())
        val permMask = if (role == "viewer") "v" else "vmk"
        val sb = StringBuilder("litedesk://invite?v=$INVITE_LINK_VERSION")
        sb.append("&d=").append(enc(deviceId.trim()))
        sb.append("&i=").append(enc(inviteToken.trim()))
        sb.append("&s=").append(enc(serverUrl.trim()))
        sb.append("&r=").append(if (role == "viewer") "viewer" else "controller")
        sb.append("&p=").append(permMask)
        sb.append("&exp=").append(expiresAtMs)
        if (hostName.isNotBlank()) sb.append("&n=").append(enc(hostName.trim()))
        if (certFingerprint.isNotBlank()) sb.append("&fp=").append(enc(certFingerprint.trim()))
        if (serverToken.isNotBlank()) sb.append("&st=").append(enc(serverToken.trim()))
        return sb.toString()
    }

    fun validateInviteLink(
        raw: String?,
        nowMs: Long = System.currentTimeMillis()
    ): InviteValidationResult {
        val text = raw?.trim().orEmpty()
        if (text.isEmpty()) {
            return InviteValidationResult.Invalid("未检测到邀请链接", "请扫码或粘贴完整的 LiteDesk 邀请链接。")
        }
        val match = inviteUriRegex.find(text)?.value
            ?: return InviteValidationResult.Invalid("邀请链接格式无效", "链接格式不受支持或复制不完整。")
        val qIdx = match.indexOf('?')
        if (qIdx < 0) {
            return InviteValidationResult.Invalid("邀请链接缺少参数", "未找到设备 ID 与邀请码参数。")
        }
        val params = mutableMapOf<String, String>()
        match.substring(qIdx + 1).split('&').forEach { pair ->
            val eq = pair.indexOf('=')
            if (eq > 0) {
                val k = runCatching { URLDecoder.decode(pair.substring(0, eq), StandardCharsets.UTF_8.name()) }.getOrDefault("")
                val v = runCatching { URLDecoder.decode(pair.substring(eq + 1), StandardCharsets.UTF_8.name()) }.getOrDefault("")
                if (k.isNotBlank()) params[k] = v
            }
        }
        val rawVer = params["v"]?.trim().orEmpty().ifEmpty { "1" }
        val parsedVer = rawVer.toIntOrNull()
        if (parsedVer == null || parsedVer < 1) {
            return InviteValidationResult.Invalid("邀请链接版本无效", "无法识别的版本号 v=$rawVer。")
        }
        if (parsedVer > INVITE_LINK_VERSION) {
            return InviteValidationResult.Invalid("邀请链接版本过新", "当前 App 支持最高协议 v$INVITE_LINK_VERSION，请更新客户端。")
        }
        val deviceId = params["d"]?.trim().orEmpty()
        if (!validDeviceIdRegex.matches(deviceId)) {
            return InviteValidationResult.Invalid("目标设备 ID 格式异常", "设备 ID 缺失或包含非法字符。")
        }
        val inviteToken = params["i"]?.trim().orEmpty()
        if (!validInviteTokenRegex.matches(inviteToken)) {
            return InviteValidationResult.Invalid("临时邀请码格式不正确", "邀请码可能被截断或无效，请重新扫码。")
        }
        val serverUrl = params["s"]?.trim().orEmpty()
        if (serverUrl.isNotBlank()) {
            val lower = serverUrl.lowercase()
            if (!lower.startsWith("wss://") && !lower.startsWith("ws://")) {
                return InviteValidationResult.Invalid("服务器协议不受支持", "信令地址必须以 wss:// 或 ws:// 开头。")
            }
            if (runCatching { URI(serverUrl).host }.getOrNull().isNullOrBlank()) {
                return InviteValidationResult.Invalid("服务器地址无效", "无法解析信令服务器主机名。")
            }
        }
        val rawExp = params["exp"]?.trim().orEmpty()
        var expiresAtMs: Long? = null
        if (rawExp.isNotEmpty()) {
            val expNum = rawExp.toLongOrNull()
            if (expNum != null && expNum > 0L) {
                expiresAtMs = expNum
                if (nowMs > expNum) {
                    return InviteValidationResult.Invalid("临时邀请已超过有效期", "请联系被控设备重新生成新的临时邀请。")
                }
            }
        }
        val role = if (params["r"]?.trim()?.lowercase() == "viewer") "viewer" else "controller"
        val isViewer = role == "viewer"
        val mask = params["p"]?.trim()?.lowercase().orEmpty()
        val allowMouse = if (mask.isEmpty()) !isViewer else (!isViewer && mask.contains('m'))
        val allowKeyboard = if (mask.isEmpty()) !isViewer else (!isViewer && mask.contains('k'))
        return InviteValidationResult.Valid(
            ParsedLiteDeskInvite(
                version = parsedVer,
                deviceId = deviceId,
                inviteToken = inviteToken,
                serverUrl = serverUrl,
                hostName = params["n"]?.trim().orEmpty().ifBlank { deviceId },
                role = role,
                certFingerprint = params["fp"]?.trim().orEmpty(),
                serverToken = params["st"]?.trim().orEmpty(),
                expiresAtMs = expiresAtMs,
                allowMouse = allowMouse,
                allowKeyboard = allowKeyboard,
                allowClipboard = mask.contains('c'),
                allowAudio = mask.contains('a'),
                allowFileTransfer = mask.contains('f'),
                allowAdmin = !isViewer && mask.contains('x')
            )
        )
    }

    fun extractServerHostLabel(serverUrl: String, fallback: String = "默认信令服务器"): String {
        val raw = serverUrl.trim()
        if (raw.isEmpty()) return fallback
        return runCatching {
            val uri = URI(raw)
            val host = uri.host
            if (!host.isNullOrBlank()) {
                if (uri.port > 0) "$host:${uri.port}" else host
            } else {
                raw.removePrefix("wss://").removePrefix("ws://").substringBefore("/")
            }
        }.getOrElse { raw }.ifBlank { fallback }
    }
}
