package com.antigravity.mobile.model

import kotlinx.serialization.Serializable

@Serializable
enum class ThemeMode {
    SYSTEM,
    DARK,
    LIGHT
}

@Serializable
data class LinkItem(
    val id: String,
    val name: String,
    val url: String,
    val note: String = "",
    val isPinned: Boolean = false,
    val isOfficial: Boolean = true,
    val createdAt: Long = System.currentTimeMillis(),
    val lastOpenedAt: Long? = null,
    val openCount: Int = 0
)

@Serializable
enum class PortalOpenEngine {
    CHROME_CUSTOM_TABS,
    IN_APP_FULLSCREEN
}

@Serializable
data class RemoteComputerPreset(
    val id: String,
    val name: String,
    val deviceId: String,
    val password: String = "",
    val serverUrl: String = "",
    val serverToken: String = "",
    val certFingerprint: String = "",
    val insecureTls: Boolean = false,
    val defaultMode: String = "smooth_low_latency",
    val qualityPreset: String = "hd",
    val targetFps: Int = 60,
    val autoAdapt: Boolean = true,
    val isBridgeSynced: Boolean = false,
    val createdAt: Long = System.currentTimeMillis(),
    val lastConnectedAt: Long? = null
)

@Serializable
data class AppSettings(
    val autoLaunchOnStart: Boolean = false,
    val autoOpenAfterScan: Boolean = true,
    val hideUrlBarOnScroll: Boolean = true,
    val showShareInCustomTab: Boolean = true,
    val preferredBrowserPackage: String? = null,
    val themeMode: ThemeMode = ThemeMode.DARK,
    val portalOpenEngine: PortalOpenEngine = PortalOpenEngine.CHROME_CUSTOM_TABS,
    val inAppDesktopViewportDefault: Boolean = true,
    val inAppAutoLandscapeDefault: Boolean = false,
    val remoteDesktopAutoLandscape: Boolean = true,
    val selectedRemotePresetId: String? = null
)

@Serializable
data class BackupPayload(
    val version: Int = 2,
    val exportedAt: Long = System.currentTimeMillis(),
    val links: List<LinkItem>,
    val settings: AppSettings,
    val remotePresets: List<RemoteComputerPreset> = emptyList()
)
