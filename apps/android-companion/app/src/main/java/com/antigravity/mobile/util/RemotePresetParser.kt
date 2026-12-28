package com.antigravity.mobile.util

import com.litedesk.core.invite.InviteLinkParser
import com.litedesk.core.invite.InviteValidationResult
import com.litedesk.core.invite.ParsedLiteDeskInvite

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

/**
 * Antigravity Companion preset share-text parser.
 * Invite link parsing & validation delegates directly to shared `:invite` module (`InviteLinkParser`).
 */
object RemotePresetParser {

    const val INVITE_LINK_VERSION = InviteLinkParser.INVITE_LINK_VERSION

    private val deviceIdRegex = Regex("""^(?:设备\s*ID|device[_\s-]*id)\s*[:：=]\s*(\S+)""", RegexOption.IGNORE_CASE)
    private val passwordRegex = Regex("""^(?:访问密码|连接密码|密码|password)\s*[:：=]\s*(.+)$""", RegexOption.IGNORE_CASE)
    private val serverUrlRegex = Regex("""^(?:信令服务器|服务器地址|服务器|server[_\s-]*url)\s*[:：=]\s*(\S+)""", RegexOption.IGNORE_CASE)
    private val serverTokenRegex = Regex("""^(?:服务器\s*Token|server[_\s-]*token|token)\s*[:：=]\s*(\S+)""", RegexOption.IGNORE_CASE)
    private val certFpRegex = Regex("""^(?:证书指纹|指纹|cert[_\s-]*fingerprint|fingerprint)\s*[:：=]\s*(\S+)""", RegexOption.IGNORE_CASE)

    fun looksLikeInviteLink(raw: String?): Boolean = InviteLinkParser.looksLikeInviteLink(raw)

    fun validateInviteLink(
        raw: String?,
        nowMs: Long = System.currentTimeMillis()
    ): InviteValidationResult = InviteLinkParser.validateInviteLink(raw, nowMs)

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

    fun extractServerHostLabel(serverUrl: String, fallbackLabel: String = "继承云端信令"): String =
        InviteLinkParser.extractServerHostLabel(serverUrl, fallbackLabel)
}
