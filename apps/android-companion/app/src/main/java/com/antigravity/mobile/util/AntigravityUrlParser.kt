package com.antigravity.mobile.util

import java.net.URI
import java.util.Locale

data class NormalizedUrl(
    val url: String,
    val host: String,
    val path: String,
    val hasQuery: Boolean,
    val isOfficial: Boolean,
    val isPairingLink: Boolean
)

object AntigravityUrlParser {
    const val OFFICIAL_PORTAL_URL = "https://antigravity.google.com"
    const val OFFICIAL_PORTAL_NAME = "Antigravity 官方入口"

    private val OFFICIAL_HOSTS = setOf(
        "antigravity.google.com",
        "antigravity.google"
    )

    private val SENSITIVE_QUERY_KEYS = setOf(
        "token",
        "code",
        "auth",
        "key",
        "secret",
        "ticket",
        "session_token",
        "access_token"
    )

    private val EXPLICIT_URL_REGEX = Regex(
        """https?://[^\s<>'"\u3000-\u303F\uFF00-\uFFEF]+""",
        RegexOption.IGNORE_CASE
    )

    private val BARE_ANTIGRAVITY_REGEX = Regex(
        """(?<![A-Za-z0-9@.-])(?:[a-z0-9-]+\.)*antigravity\.google(?:\.com)?(?:/[^\s<>'"\u3000-\u303F\uFF00-\uFFEF]*)?""",
        RegexOption.IGNORE_CASE
    )

    private val TRAILING_PUNCTUATION = setOf(
        '.', ',', ';', ':', '!', '?', ')', ']', '}', '"', '\'', '>',
        '。', '，', '；', '：', '！', '？', '）', '】', '」', '』', '》', '”', '’'
    )

    /**
     * Extracts the first plausible HTTP(S) or bare Antigravity URL from arbitrary pasted/shared text.
     */
    fun extractFirstUrl(rawText: String?): String? {
        if (rawText.isNullOrBlank()) return null
        val trimmed = rawText.trim()

        val explicitMatch = EXPLICIT_URL_REGEX.find(trimmed)?.value
        if (explicitMatch != null) {
            return stripTrailingPunctuation(explicitMatch)
        }

        val bareMatch = BARE_ANTIGRAVITY_REGEX.find(trimmed)?.value
        if (bareMatch != null) {
            return "https://" + stripTrailingPunctuation(bareMatch)
        }

        // Handle bare host/path when user typed a single token without spaces
        if (!trimmed.any { it.isWhitespace() } && trimmed.contains('.') && !trimmed.contains("://")) {
            val cleaned = stripTrailingPunctuation(trimmed)
            if (cleaned.isNotEmpty() && !cleaned.contains(':')) {
                return "https://$cleaned"
            }
        }

        return null
    }

    /**
     * Normalizes and validates a user-provided URL, allowing only http and https schemes.
     */
    fun normalizeAndValidate(rawInput: String): Result<NormalizedUrl> {
        val trimmed = rawInput.trim()
        if (trimmed.isEmpty()) {
            return Result.failure(IllegalArgumentException("链接不能为空"))
        }

        val candidate = extractFirstUrl(trimmed) ?: stripTrailingPunctuation(trimmed)
        val withScheme = when {
            candidate.contains("://") -> candidate
            else -> "https://$candidate"
        }

        val uri = try {
            URI(withScheme)
        } catch (_: Exception) {
            return Result.failure(IllegalArgumentException("链接格式不正确，请输入有效的网址"))
        }

        val scheme = uri.scheme?.lowercase(Locale.ROOT)
        if (scheme != "https" && scheme != "http") {
            return Result.failure(IllegalArgumentException("仅支持 https:// 或 http:// 链接"))
        }

        val host = uri.host?.lowercase(Locale.ROOT)
        if (host.isNullOrBlank() || (!host.contains('.') && host != "localhost")) {
            return Result.failure(IllegalArgumentException("未能识别有效的域名或主机地址"))
        }

        val normalizedPath = uri.rawPath.orEmpty().let { p ->
            if (p == "/") "" else p
        }
        val query = uri.rawQuery
        val fragment = uri.rawFragment
        val portPart = if (uri.port != -1 &&
            !((scheme == "https" && uri.port == 443) || (scheme == "http" && uri.port == 80))
        ) {
            ":${uri.port}"
        } else {
            ""
        }

        val canonicalUrl = buildString {
            append(scheme)
            append("://")
            append(host)
            append(portPart)
            append(normalizedPath)
            if (!query.isNullOrEmpty()) {
                append('?')
                append(query)
            }
            if (!fragment.isNullOrEmpty()) {
                append('#')
                append(fragment)
            }
        }

        val isOfficial = isOfficialHost(host)
        val isPairingLink = isOfficial && (
            normalizedPath.contains("connect", ignoreCase = true) ||
                normalizedPath.contains("pair", ignoreCase = true) ||
                normalizedPath.contains("remote", ignoreCase = true) ||
                hasSensitiveParam(query)
            )

        return Result.success(
            NormalizedUrl(
                url = canonicalUrl,
                host = host,
                path = normalizedPath,
                hasQuery = !query.isNullOrEmpty(),
                isOfficial = isOfficial,
                isPairingLink = isPairingLink
            )
        )
    }

    fun isOfficialHost(host: String): Boolean {
        val lower = host.lowercase(Locale.ROOT)
        if (lower in OFFICIAL_HOSTS) return true
        return OFFICIAL_HOSTS.any { lower.endsWith(".$it") }
    }

    fun suggestTitle(normalized: NormalizedUrl): String {
        return when {
            normalized.isOfficial && normalized.isPairingLink -> "Antigravity 远程配对"
            normalized.isOfficial && normalized.path.isNotBlank() -> {
                val segment = normalized.path.trim('/').split('/').firstOrNull().orEmpty()
                if (segment.isNotBlank()) "Antigravity · $segment" else OFFICIAL_PORTAL_NAME
            }
            normalized.isOfficial -> OFFICIAL_PORTAL_NAME
            else -> normalized.host
        }
    }

    /**
     * Masks sensitive pairing tokens in displayed preview strings to avoid accidental shoulder-surfing / screenshot leaks.
     */
    fun displaySafeUrl(rawUrl: String): String {
        val uri = try {
            URI(rawUrl)
        } catch (_: Exception) {
            return rawUrl
        }

        val host = uri.host ?: return rawUrl
        val portPart = if (uri.port != -1) ":${uri.port}" else ""
        val path = uri.rawPath.orEmpty().let { if (it == "/") "" else it }
        val query = uri.rawQuery

        if (query.isNullOrEmpty()) {
            return "$host$portPart$path"
        }

        val maskedParams = query.split('&').joinToString("&") { pair ->
            val eqIdx = pair.indexOf('=')
            if (eqIdx <= 0) {
                pair
            } else {
                val key = pair.substring(0, eqIdx)
                val value = pair.substring(eqIdx + 1)
                if (key.lowercase(Locale.ROOT) in SENSITIVE_QUERY_KEYS && value.length > 4) {
                    "$key=${value.take(2)}••••${value.takeLast(2)}"
                } else if (key.lowercase(Locale.ROOT) in SENSITIVE_QUERY_KEYS) {
                    "$key=••••"
                } else {
                    pair
                }
            }
        }
        return "$host$portPart$path?$maskedParams"
    }

    private fun hasSensitiveParam(query: String?): Boolean {
        if (query.isNullOrBlank()) return false
        return query.split('&').any { param ->
            val key = param.substringBefore('=').lowercase(Locale.ROOT)
            key in SENSITIVE_QUERY_KEYS
        }
    }

    private fun stripTrailingPunctuation(input: String): String {
        var end = input.length
        while (end > 0 && input[end - 1] in TRAILING_PUNCTUATION) {
            // Keep balanced closing parenthesis if an opening parenthesis exists inside URL
            if (input[end - 1] == ')' && input.substring(0, end).count { it == '(' } >= input.substring(0, end).count { it == ')' }) {
                break
            }
            end--
        }
        return input.substring(0, end)
    }
}
