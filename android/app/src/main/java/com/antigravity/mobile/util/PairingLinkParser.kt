package com.antigravity.mobile.util

import java.net.URI
import java.net.URLDecoder
import java.nio.charset.StandardCharsets

data class BridgePairingPayload(
    val serverUrl: String,
    val token: String,
    val serverName: String
)

object PairingLinkParser {

    private val PAIR_REGEX = Regex(
        """antigravity://pair\?[^\s<>'"\u3000-\u303F\uFF00-\uFFEF]+""",
        RegexOption.IGNORE_CASE
    )

    fun extractPairingPayload(rawText: String?): BridgePairingPayload? {
        if (rawText.isNullOrBlank()) return null
        val match = PAIR_REGEX.find(rawText.trim())?.value ?: return null
        val uri = runCatching { URI(match) }.getOrNull() ?: return null
        val query = uri.rawQuery ?: return null

        val params = mutableMapOf<String, String>()
        query.split('&').forEach { pair ->
            val eq = pair.indexOf('=')
            if (eq > 0) {
                val k = decode(pair.substring(0, eq))
                val v = decode(pair.substring(eq + 1))
                params[k] = v
            }
        }

        val rawUrl = params["url"]?.trim().orEmpty()
        val token = params["token"]?.trim().orEmpty()
        val name = params["name"]?.trim().orEmpty()
        if (rawUrl.isBlank() || token.isBlank()) return null

        val normalizedUrl = normalizeServerUrl(rawUrl) ?: return null
        return BridgePairingPayload(
            serverUrl = normalizedUrl,
            token = token,
            serverName = name.ifBlank { runCatching { URI(normalizedUrl).host.orEmpty() }.getOrDefault("电脑主机") }
        )
    }

    fun normalizeServerUrl(raw: String): String? {
        val trimmed = raw.trim().trimEnd('/')
        if (trimmed.isEmpty()) return null
        val withScheme = if (trimmed.contains("://")) trimmed else "http://$trimmed"
        val uri = runCatching { URI(withScheme) }.getOrNull() ?: return null
        val scheme = uri.scheme?.lowercase() ?: return null
        if (scheme != "http" && scheme != "https") return null
        val host = uri.host ?: return null
        if (host.isBlank()) return null
        return withScheme.trimEnd('/')
    }

    private fun decode(value: String): String =
        runCatching { URLDecoder.decode(value, StandardCharsets.UTF_8.name()) }.getOrDefault(value)
}
