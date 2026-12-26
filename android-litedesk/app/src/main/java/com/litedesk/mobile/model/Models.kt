package com.litedesk.mobile.model

import kotlinx.serialization.Serializable

@Serializable
data class RemoteTargetPreset(
    val id: String,
    val name: String,
    val targetType: String = "pc", // "pc" or "android"
    val deviceId: String,
    val password: String = "",
    val serverUrl: String = "",
    val serverToken: String = "",
    val certFingerprint: String = "",
    val insecureTls: Boolean = false,
    val qualityPreset: String = "hd", // "ultra" | "hd" | "sd" | "smooth"
    val targetFps: Int = 60,
    val autoAdapt: Boolean = true,
    val updatedAt: Long = System.currentTimeMillis(),
    val lastConnectedAt: Long? = null
)

@Serializable
data class AndroidHostConfig(
    val deviceId: String = "",
    val deviceName: String = "",
    val password: String = "",
    val serverUrl: String = "",
    val serverToken: String = "",
    val certFingerprint: String = "",
    val insecureTls: Boolean = false,
    val requireApproval: Boolean = true,
    val targetFps: Int = 30,
    val maxBitrateKbps: Int = 3500
)

@Serializable
data class LiteDeskAppSettings(
    val autoLandscape: Boolean = true,
    val defaultServerUrl: String = "",
    val defaultServerToken: String = "",
    val defaultCertFingerprint: String = "",
    val defaultInsecureTls: Boolean = false,
    val updateBaseUrl: String = "",
    val selectedPresetId: String? = null,
    val gamepadRumbleEnabled: Boolean = true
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
    val downloadPath: String = "/api/litedesk-mobile/download"
)

enum class ScreenOrientationMode {
    AUTO,
    LANDSCAPE,
    PORTRAIT;

    fun next(): ScreenOrientationMode = when (this) {
        AUTO -> LANDSCAPE
        LANDSCAPE -> PORTRAIT
        PORTRAIT -> AUTO
    }
}
