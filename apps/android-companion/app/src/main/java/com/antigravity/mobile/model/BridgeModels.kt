package com.antigravity.mobile.model

import kotlinx.serialization.Serializable

@Serializable
data class BridgeConfig(
    val serverUrl: String = "",
    val token: String = "",
    val serverName: String = "",
    val defaultModel: String = "",
    val defaultEffort: String = "medium",
    val defaultMode: String = "auto",
    val defaultWorkspace: String = ""
) {
    val isConfigured: Boolean
        get() = serverUrl.isNotBlank() && token.isNotBlank()
}

@Serializable
data class BridgeVerifyResponse(
    val ok: Boolean = false,
    val version: String = "",
    val hostname: String = ""
)

@Serializable
data class ErrorEnvelope(
    val error: String = ""
)

@Serializable
data class AppUpdateInfo(
    val available: Boolean = false,
    val versionCode: Int = 0,
    val versionName: String = "",
    val fileName: String = "",
    val sizeBytes: Long = 0L,
    val sha256: String = "",
    val changelog: String = "",
    val publishedAt: Long = 0L,
    val downloadPath: String = "/api/app/download"
)
