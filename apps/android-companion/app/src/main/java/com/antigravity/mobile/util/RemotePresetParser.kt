package com.antigravity.mobile.util

import java.net.URI
import java.net.URLDecoder
import java.nio.charset.StandardCharsets
import kotlin.math.ceil

data class ParsedLiteDeskInvite(
    val version: Int = RemotePresetParser.INVITE_LINK_VERSION,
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
    /**
     * AUTH-05 #2: Natural-language summary of requested session permissions.
     */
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
            if (allowMouse) add("鼠标")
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

sealed class InviteValidationResult {
    data class Valid(val invite: ParsedLiteDeskInvite) : InviteValidationResult()
    data class Invalid(val title: String, val detail: String) : InviteValidationResult()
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

object RemotePresetParser {

    const val INVITE_LINK_VERSION = 1

    private val deviceIdRegex = Regex("""^(?:设备\s*ID|device[_\s-]*id)\s*[:：=]\s*(\S+)""", RegexOption.IGNORE_CASE)
    private val passwordRegex = Regex("""^(?:访问密码|连接密码|密码|password)\s*[:：=]\s*(.+)$""", RegexOption.IGNORE_CASE)
    private val serverUrlRegex = Regex("""^(?:信令服务器|服务器地址|服务器|server[_\s-]*url)\s*[:：=]\s*(\S+)""", RegexOption.IGNORE_CASE)
    private val serverTokenRegex = Regex("""^(?:服务器\s*Token|server[_\s-]*token|token)\s*[:：=]\s*(\S+)""", RegexOption.IGNORE_CASE)
    private val certFpRegex = Regex("""^(?:证书指纹|指纹|cert[_\s-]*fingerprint|fingerprint)\s*[:：=]\s*(\S+)""", RegexOption.IGNORE_CASE)

    // Matches both custom scheme `litedesk://invite?...` and HTTPS App Links `https://<host>(/litedesk)?/invite?...`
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

    fun looksLikeInviteLink(raw: String?): Boolean {
        val text = raw?.trim().orEmpty()
        if (text.isEmpty()) return false
        return looksLikeInviteRegex.containsMatchIn(text)
    }

    /**
     * LINK-01 #4: Strictly validates an invite URI (custom `litedesk://invite` or HTTPS App Link)
     * before presenting the native confirmation dialog. Never auto-connects on invalid links.
     */
    fun validateInviteLink(
        raw: String?,
        nowMs: Long = System.currentTimeMillis()
    ): InviteValidationResult {
        val text = raw?.trim().orEmpty()
        if (text.isEmpty()) {
            return InviteValidationResult.Invalid(
                title = "未检测到邀请链接",
                detail = "请扫码或粘贴完整的 litedesk://invite?... 或受支持的 HTTPS 邀请链接。"
            )
        }
        val match = inviteUriRegex.find(text)?.value
            ?: return InviteValidationResult.Invalid(
                title = "邀请链接格式无效",
                detail = "链接缺少完整参数或格式不受支持，请确认已复制完整的 LiteDesk 邀请链接。"
            )
        val qIdx = match.indexOf('?')
        if (qIdx < 0) {
            return InviteValidationResult.Invalid(
                title = "邀请链接缺少参数",
                detail = "未找到有效的设备 ID 与临时邀请码参数，请联系对方重新生成。"
            )
        }

        val params = mutableMapOf<String, String>()
        match.substring(qIdx + 1).split('&').forEach { pair ->
            val eq = pair.indexOf('=')
            if (eq > 0) {
                val k = runCatching {
                    URLDecoder.decode(pair.substring(0, eq), StandardCharsets.UTF_8.name())
                }.getOrDefault("")
                val v = runCatching {
                    URLDecoder.decode(pair.substring(eq + 1), StandardCharsets.UTF_8.name())
                }.getOrDefault("")
                if (k.isNotBlank()) params[k] = v
            }
        }

        val rawVer = params["v"]?.trim().orEmpty().ifEmpty { "1" }
        val parsedVer = rawVer.toIntOrNull()
        if (parsedVer == null || parsedVer < 1) {
            return InviteValidationResult.Invalid(
                title = "邀请链接版本格式无效",
                detail = "无法识别的版本标识 (v=$rawVer)，请联系对方重新生成邀请。"
            )
        }
        if (parsedVer > INVITE_LINK_VERSION) {
            return InviteValidationResult.Invalid(
                title = "邀请链接版本过新",
                detail = "该邀请使用协议 v$parsedVer，当前 App 最高支持 v$INVITE_LINK_VERSION，请先检查更新升级客户端。"
            )
        }

        val deviceId = params["d"]?.trim().orEmpty()
        if (deviceId.isBlank() || !validDeviceIdRegex.matches(deviceId)) {
            return InviteValidationResult.Invalid(
                title = "目标设备 ID 格式异常",
                detail = "邀请中的目标设备 ID 缺失或包含非法字符，已拒绝打开以保障安全。"
            )
        }

        val inviteToken = params["i"]?.trim().orEmpty()
        if (inviteToken.isBlank() || !validInviteTokenRegex.matches(inviteToken)) {
            return InviteValidationResult.Invalid(
                title = "临时邀请码格式不正确",
                detail = "邀请码可能被截断或无效，请让对方重新复制完整邀请链接或重扫二维码。"
            )
        }

        val serverUrl = params["s"]?.trim().orEmpty()
        if (serverUrl.isNotBlank()) {
            val lower = serverUrl.lowercase()
            if (!lower.startsWith("wss://") && !lower.startsWith("ws://")) {
                return InviteValidationResult.Invalid(
                    title = "服务器地址协议不受支持",
                    detail = "信令服务器地址必须使用 wss:// 或 ws:// 协议，已拒绝自动连接。"
                )
            }
            val parsedHost = runCatching { URI(serverUrl).host }.getOrNull()
            if (parsedHost.isNullOrBlank()) {
                return InviteValidationResult.Invalid(
                    title = "服务器地址格式无效",
                    detail = "无法解析邀请中的信令服务器地址，请核对后重新生成。"
                )
            }
        }

        val rawExp = params["exp"]?.trim().orEmpty()
        var expiresAtMs: Long? = null
        if (rawExp.isNotEmpty()) {
            val expNum = rawExp.toLongOrNull()
            if (expNum != null && expNum > 0L) {
                expiresAtMs = expNum
                if (nowMs > expNum) {
                    return InviteValidationResult.Invalid(
                        title = "该临时邀请已超过有效期",
                        detail = "邀请链接已过期失效，请联系被控电脑端重新生成新的临时邀请。"
                    )
                }
            }
        }

        val role = if (params["r"]?.trim()?.lowercase() == "viewer") "viewer" else "controller"
        val isViewer = role == "viewer"
        val rawMask = params["p"]?.trim()?.lowercase().orEmpty()
        val allowMouse: Boolean
        val allowKeyboard: Boolean
        val allowClipboard: Boolean
        val allowAudio: Boolean
        val allowFileTransfer: Boolean
        val allowAdmin: Boolean

        if (rawMask.isEmpty()) {
            // AUTH-05: Minimal defaults (ONLY view + mouse + keyboard for controller; view only for viewer)
            allowMouse = !isViewer
            allowKeyboard = !isViewer
            allowClipboard = false
            allowAudio = false
            allowFileTransfer = false
            allowAdmin = false
        } else {
            allowMouse = !isViewer && rawMask.contains('m')
            allowKeyboard = !isViewer && rawMask.contains('k')
            allowClipboard = rawMask.contains('c')
            allowAudio = rawMask.contains('a')
            allowFileTransfer = rawMask.contains('f')
            allowAdmin = !isViewer && rawMask.contains('x')
        }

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
                allowClipboard = allowClipboard,
                allowAudio = allowAudio,
                allowFileTransfer = allowFileTransfer,
                allowAdmin = allowAdmin
            )
        )
    }

    fun parseInviteLink(raw: String?): ParsedLiteDeskInvite? {
        return when (val res = validateInviteLink(raw)) {
            is InviteValidationResult.Valid -> res.invite
            is InviteValidationResult.Invalid -> null
        }
    }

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

            deviceIdRegex.find(clean)?.let {
                deviceId = it.groupValues[1].trim()
                return@forEach
            }
            passwordRegex.find(clean)?.let {
                password = it.groupValues[1].trim()
                return@forEach
            }
            serverUrlRegex.find(clean)?.let {
                serverUrl = it.groupValues[1].trim()
                return@forEach
            }
            serverTokenRegex.find(clean)?.let {
                serverToken = it.groupValues[1].trim()
                return@forEach
            }
            certFpRegex.find(clean)?.let {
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

    fun extractServerHostLabel(serverUrl: String, fallbackLabel: String = "继承云端信令"): String {
        val raw = serverUrl.trim()
        if (raw.isEmpty()) return fallbackLabel
        return runCatching {
            val uri = URI(raw)
            val host = uri.host
            if (!host.isNullOrBlank()) {
                if (uri.port > 0) "$host:${uri.port}" else host
            } else {
                raw.removePrefix("wss://").removePrefix("ws://").substringBefore("/")
            }
        }.getOrElse {
            raw.removePrefix("wss://").removePrefix("ws://").substringBefore("/")
        }.ifBlank { fallbackLabel }
    }
}
