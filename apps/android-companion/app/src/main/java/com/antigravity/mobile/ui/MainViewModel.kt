package com.antigravity.mobile.ui

import android.content.Context
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import com.antigravity.mobile.BuildConfig
import com.antigravity.mobile.browser.CustomTabsManager
import com.antigravity.mobile.browser.EngineStatus
import com.antigravity.mobile.browser.LaunchResult
import com.antigravity.mobile.data.LinkRepository
import com.antigravity.mobile.model.AppSettings
import com.antigravity.mobile.model.AppUpdateInfo
import com.antigravity.mobile.model.BridgeConfig
import com.antigravity.mobile.model.BridgeVerifyResponse
import com.antigravity.mobile.model.LinkItem
import com.antigravity.mobile.model.RemoteComputerPreset
import com.antigravity.mobile.model.ThemeMode
import com.antigravity.mobile.network.BridgeApiClient
import com.antigravity.mobile.remote.LiteDeskRemoteInfo
import com.antigravity.mobile.util.AntigravityUrlParser
import com.antigravity.mobile.util.InviteValidationResult
import com.antigravity.mobile.util.NormalizedUrl
import com.antigravity.mobile.util.PairingLinkParser
import com.antigravity.mobile.util.ParsedLiteDeskInvite
import com.antigravity.mobile.util.RemotePresetParser
import com.antigravity.mobile.util.ScreenOrientationMode
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import java.io.File

enum class AppTab {
    PORTAL,
    REMOTE,
    SETTINGS
}

data class PendingIncomingLink(
    val normalized: NormalizedUrl,
    val suggestedName: String,
    val sourceLabel: String
)

data class PendingLiteDeskInvite(
    val invite: ParsedLiteDeskInvite,
    val sourceLabel: String
)

data class PendingInviteError(
    val title: String,
    val detail: String
)

data class InviteOverlayState(
    val pendingInvite: PendingLiteDeskInvite? = null,
    val pendingError: PendingInviteError? = null
)

data class BridgeState(
    val bridgeConfig: BridgeConfig = BridgeConfig(),
    val serverInfo: BridgeVerifyResponse? = null,
    val remoteInfo: LiteDeskRemoteInfo? = null,
    val isConnecting: Boolean = false,
    val isSyncingRemote: Boolean = false,
    val connectionError: String? = null,
    val isBridgeConfigDialogOpen: Boolean = false
)

data class DisplayState(
    val isImmersiveFullscreen: Boolean = false,
    val orientationMode: ScreenOrientationMode = ScreenOrientationMode.AUTO,
    val isRemoteDesktopOpen: Boolean = false,
    val remoteInitialProfileJson: String = "",
    val remotePushedProfileJson: String? = null
)

data class AppUpdateState(
    val isChecking: Boolean = false,
    val isDownloading: Boolean = false,
    val downloadedBytes: Long = 0L,
    val totalBytes: Long = 0L,
    val latestInfo: AppUpdateInfo? = null,
    val downloadedApkPath: String? = null,
    val statusMessage: String? = null,
    val errorMessage: String? = null,
    val hasCheckedOnce: Boolean = false
) {
    val hasUpdate: Boolean
        get() = latestInfo != null &&
            latestInfo.available &&
            (
                latestInfo.versionCode > BuildConfig.VERSION_CODE ||
                    (latestInfo.versionCode == 0 &&
                        latestInfo.versionName.isNotBlank() &&
                        latestInfo.versionName != BuildConfig.VERSION_NAME)
                )

    val downloadProgress: Float
        get() = if (totalBytes > 0L) {
            (downloadedBytes.toFloat() / totalBytes.toFloat()).coerceIn(0f, 1f)
        } else {
            0f
        }
}

data class MainUiState(
    val links: List<LinkItem> = LinkRepository.defaultLinks(),
    val settings: AppSettings = AppSettings(),
    val engineStatus: EngineStatus = EngineStatus(null, emptyList(), false),
    val currentTab: AppTab = AppTab.PORTAL,
    val searchQuery: String = "",
    val isScannerOpen: Boolean = false,
    val editingLink: LinkItem? = null,
    val isAddDialogOpen: Boolean = false,
    val addDialogPrefillUrl: String = "",
    val pendingIncomingLink: PendingIncomingLink? = null,
    val pendingLiteDeskInvite: PendingLiteDeskInvite? = null,
    val pendingInviteError: PendingInviteError? = null,
    val isBackupDialogOpen: Boolean = false,
    val bridgeState: BridgeState = BridgeState(),
    val displayState: DisplayState = DisplayState(),
    val appUpdateState: AppUpdateState = AppUpdateState(),
    val remotePresets: List<RemoteComputerPreset> = emptyList(),
    val isRemotePresetDialogOpen: Boolean = false,
    val editingRemotePreset: RemoteComputerPreset? = null
) {
    val selectedRemotePreset: RemoteComputerPreset?
        get() = remotePresets.firstOrNull { it.id == settings.selectedRemotePresetId }
            ?: remotePresets.firstOrNull()

    val pinnedLink: LinkItem
        get() = links.firstOrNull { it.isPinned }
            ?: links.firstOrNull()
            ?: LinkRepository.defaultOfficialLink()

    val filteredLinks: List<LinkItem>
        get() {
            val q = searchQuery.trim()
            if (q.isEmpty()) return links
            return links.filter {
                it.name.contains(q, ignoreCase = true) ||
                    it.url.contains(q, ignoreCase = true) ||
                    it.note.contains(q, ignoreCase = true)
            }
        }
}

sealed class UiEvent {
    data class Snackbar(val message: String) : UiEvent()
    data class LaunchUrl(val url: String, val linkId: String?) : UiEvent()
    data class CopyText(val label: String, val text: String) : UiEvent()
    data class ShareText(val text: String) : UiEvent()
    data class InstallApk(val filePath: String) : UiEvent()
}

class MainViewModel(
    private val repository: LinkRepository,
    val customTabsManager: CustomTabsManager,
    private val bridgeApi: BridgeApiClient = BridgeApiClient()
) : ViewModel() {

    private val currentTab = MutableStateFlow(AppTab.PORTAL)
    private val searchQuery = MutableStateFlow("")
    private val isScannerOpen = MutableStateFlow(false)
    private val editingLink = MutableStateFlow<LinkItem?>(null)
    private val isAddDialogOpen = MutableStateFlow(false)
    private val addDialogPrefillUrl = MutableStateFlow("")
    private val pendingIncomingLink = MutableStateFlow<PendingIncomingLink?>(null)
    private val inviteOverlayFlow = MutableStateFlow(InviteOverlayState())
    private val isBackupDialogOpen = MutableStateFlow(false)
    private val engineStatus = MutableStateFlow(EngineStatus(null, emptyList(), false))

    private val bridgeStateFlow = MutableStateFlow(BridgeState())
    private val displayStateFlow = MutableStateFlow(DisplayState())
    private val appUpdateStateFlow = MutableStateFlow(AppUpdateState())
    private val isRemotePresetDialogOpen = MutableStateFlow(false)
    private val editingRemotePreset = MutableStateFlow<RemoteComputerPreset?>(null)
    private var activeUpdateJob: Job? = null

    private val _events = MutableSharedFlow<UiEvent>(extraBufferCapacity = 12)
    val events: SharedFlow<UiEvent> = _events.asSharedFlow()

    private val overlayFlow = combine(
        isScannerOpen,
        editingLink,
        isAddDialogOpen,
        addDialogPrefillUrl,
        pendingIncomingLink
    ) { scanner, editing, addOpen, prefill, incoming ->
        OverlayState(scanner, editing, addOpen, prefill, incoming)
    }

    private val remotePresetStateFlow = combine(
        repository.remotePresetsFlow,
        isRemotePresetDialogOpen,
        editingRemotePreset
    ) { presets, dialogOpen, editing ->
        RemotePresetState(presets, dialogOpen, editing)
    }

    private val stateExtrasFlow = combine(
        bridgeStateFlow,
        displayStateFlow,
        appUpdateStateFlow,
        remotePresetStateFlow
    ) { bridgeSt, disp, upd, rp ->
        ExtrasState(bridgeSt, disp, upd, rp)
    }

    private val miscFlow = combine(
        searchQuery,
        overlayFlow,
        isBackupDialogOpen,
        inviteOverlayFlow,
        stateExtrasFlow
    ) { q, ov, backup, invOv, extras ->
        MiscState(q, ov, backup, invOv, extras.bridgeState, extras.displayState, extras.appUpdateState, extras.remotePresetState)
    }

    val uiState: StateFlow<MainUiState> = combine(
        repository.linksFlow,
        repository.settingsFlow,
        engineStatus,
        currentTab,
        miscFlow
    ) { links, settings, engine, tab, misc ->
        MainUiState(
            links = links,
            settings = settings,
            engineStatus = engine,
            currentTab = tab,
            searchQuery = misc.searchQuery,
            isScannerOpen = misc.overlay.isScannerOpen,
            editingLink = misc.overlay.editingLink,
            isAddDialogOpen = misc.overlay.isAddDialogOpen,
            addDialogPrefillUrl = misc.overlay.addDialogPrefillUrl,
            pendingIncomingLink = misc.overlay.pendingIncomingLink,
            pendingLiteDeskInvite = misc.inviteOverlay.pendingInvite,
            pendingInviteError = misc.inviteOverlay.pendingError,
            isBackupDialogOpen = misc.isBackupDialogOpen,
            bridgeState = misc.bridgeState,
            displayState = misc.displayState,
            appUpdateState = misc.appUpdateState,
            remotePresets = misc.remotePresetState.presets,
            isRemotePresetDialogOpen = misc.remotePresetState.isDialogOpen,
            editingRemotePreset = misc.remotePresetState.editingPreset
        )
    }.stateIn(
        scope = viewModelScope,
        started = SharingStarted.WhileSubscribed(5_000),
        initialValue = MainUiState()
    )

    init {
        viewModelScope.launch {
            repository.ensureInitialized()
            repository.bridgeConfigFlow.collect { cfg ->
                val prev = bridgeStateFlow.value.bridgeConfig
                bridgeStateFlow.value = bridgeStateFlow.value.copy(bridgeConfig = cfg)
                if (cfg.isConfigured && (prev.serverUrl != cfg.serverUrl || prev.token != cfg.token)) {
                    refreshBridge()
                }
            }
        }
    }

    // ==================== Cloud Bridge & Remote Desktop Sync ====================

    fun refreshBridge() {
        val cfg = bridgeStateFlow.value.bridgeConfig
        if (!cfg.isConfigured) return

        viewModelScope.launch {
            bridgeStateFlow.value = bridgeStateFlow.value.copy(
                isConnecting = true,
                connectionError = null
            )
            bridgeApi.verifyConnection(cfg.serverUrl, cfg.token)
                .onSuccess { info ->
                    bridgeStateFlow.value = bridgeStateFlow.value.copy(
                        serverInfo = info,
                        isConnecting = false,
                        connectionError = null
                    )
                    fetchRemoteDesktopProfileFromBridge(silent = true)
                }
                .onFailure { err ->
                    bridgeStateFlow.value = bridgeStateFlow.value.copy(
                        isConnecting = false,
                        connectionError = err.message ?: "无法连接到电脑桥接服务"
                    )
                }
        }
    }

    fun openBridgeConfigDialog() {
        bridgeStateFlow.value = bridgeStateFlow.value.copy(isBridgeConfigDialogOpen = true)
    }

    fun dismissBridgeConfigDialog() {
        bridgeStateFlow.value = bridgeStateFlow.value.copy(isBridgeConfigDialogOpen = false)
    }

    fun saveBridgeConfig(serverUrl: String, token: String, serverName: String) {
        dismissBridgeConfigDialog()
        viewModelScope.launch {
            repository.updateBridgeConfig {
                it.copy(
                    serverUrl = serverUrl,
                    token = token,
                    serverName = serverName.ifBlank { it.serverName }
                )
            }
            currentTab.value = AppTab.REMOTE
            _events.emit(UiEvent.Snackbar("已保存服务器配置，正在同步远程控制状态..."))
        }
    }

    fun disconnectBridge() {
        dismissBridgeConfigDialog()
        viewModelScope.launch {
            repository.clearBridgeConfig()
            bridgeStateFlow.value = BridgeState()
            _events.emit(UiEvent.Snackbar("已断开电脑桥接连接"))
        }
    }

    // ==================== Display, Orientation & LiteDesk Remote Desktop ====================

    fun setImmersiveFullscreen(enabled: Boolean) {
        displayStateFlow.value = displayStateFlow.value.copy(isImmersiveFullscreen = enabled)
    }

    fun cycleOrientation() {
        val next = displayStateFlow.value.orientationMode.next()
        displayStateFlow.value = displayStateFlow.value.copy(orientationMode = next)
        val hint = when (next) {
            ScreenOrientationMode.LANDSCAPE -> "已锁定横屏"
            ScreenOrientationMode.PORTRAIT -> "已锁定竖屏"
            ScreenOrientationMode.AUTO -> "已恢复自动旋转"
        }
        _events.tryEmit(UiEvent.Snackbar(hint))
    }

    fun openAddRemotePresetDialog() {
        editingRemotePreset.value = null
        isRemotePresetDialogOpen.value = true
    }

    fun openEditRemotePresetDialog(preset: RemoteComputerPreset) {
        editingRemotePreset.value = preset
        isRemotePresetDialogOpen.value = true
    }

    fun dismissRemotePresetDialog() {
        isRemotePresetDialogOpen.value = false
        editingRemotePreset.value = null
    }

    fun selectRemotePreset(preset: RemoteComputerPreset) {
        viewModelScope.launch {
            repository.selectRemotePreset(preset.id)
            _events.emit(UiEvent.Snackbar("已选中电脑：${preset.name}"))
        }
    }

    fun saveRemotePreset(
        id: String?,
        name: String,
        deviceId: String,
        password: String,
        serverUrl: String,
        serverToken: String,
        certFingerprint: String,
        insecureTls: Boolean,
        qualityPreset: String,
        targetFps: Int,
        autoAdapt: Boolean
    ) {
        viewModelScope.launch {
            repository.saveRemotePreset(
                id = id,
                name = name,
                deviceId = deviceId,
                password = password,
                serverUrl = serverUrl,
                serverToken = serverToken,
                certFingerprint = certFingerprint,
                insecureTls = insecureTls,
                qualityPreset = qualityPreset,
                targetFps = targetFps,
                autoAdapt = autoAdapt,
                selectAfterSave = true
            ).onSuccess { saved ->
                dismissRemotePresetDialog()
                val verb = if (id == null) "已添加电脑预设" else "已更新电脑预设"
                _events.emit(UiEvent.Snackbar("$verb：${saved.name}"))
            }.onFailure { err ->
                _events.emit(UiEvent.Snackbar(err.message ?: "保存电脑预设失败"))
            }
        }
    }

    fun deleteRemotePreset(preset: RemoteComputerPreset) {
        viewModelScope.launch {
            repository.deleteRemotePreset(preset.id)
            _events.emit(UiEvent.Snackbar("已删除电脑预设：${preset.name}"))
        }
    }

    fun openRemoteDesktop(preset: RemoteComputerPreset? = null) {
        val currentState = uiState.value
        val settings = currentState.settings
        val target = preset ?: currentState.selectedRemotePreset
        val bridgeSt = bridgeStateFlow.value

        val initialJson = if (target != null) {
            viewModelScope.launch {
                repository.recordRemotePresetConnected(target.id)
            }
            val syncedFallback = currentState.remotePresets.firstOrNull { it.isBridgeSynced }
            buildLiteDeskProfileJsonFromPreset(
                preset = target,
                remoteInfo = bridgeSt.remoteInfo,
                syncedFallback = syncedFallback,
                bridgeUrl = bridgeSt.bridgeConfig.serverUrl,
                autoConnect = true
            )
        } else {
            val info = bridgeSt.remoteInfo
            if (info != null && info.available) {
                buildLiteDeskProfileJson(info, bridgeSt.bridgeConfig.serverUrl, autoConnect = false)
            } else {
                displayStateFlow.value.remoteInitialProfileJson
            }
        }

        displayStateFlow.value = displayStateFlow.value.copy(
            isRemoteDesktopOpen = true,
            isImmersiveFullscreen = true,
            remoteInitialProfileJson = initialJson,
            remotePushedProfileJson = null,
            orientationMode = if (settings.remoteDesktopAutoLandscape) {
                ScreenOrientationMode.LANDSCAPE
            } else {
                displayStateFlow.value.orientationMode
            }
        )

        if (target == null || (target.isBridgeSynced && target.serverUrl.isBlank())) {
            fetchRemoteDesktopProfileFromBridge(silent = true)
        }
    }

    fun presentLiteDeskInviteForConfirmation(rawText: String?, sourceLabel: String): Boolean {
        if (!RemotePresetParser.looksLikeInviteLink(rawText)) return false
        when (val res = RemotePresetParser.validateInviteLink(rawText)) {
            is InviteValidationResult.Valid -> {
                inviteOverlayFlow.value = InviteOverlayState(
                    pendingInvite = PendingLiteDeskInvite(invite = res.invite, sourceLabel = sourceLabel),
                    pendingError = null
                )
            }
            is InviteValidationResult.Invalid -> {
                inviteOverlayFlow.value = InviteOverlayState(
                    pendingInvite = null,
                    pendingError = PendingInviteError(title = res.title, detail = res.detail)
                )
            }
        }
        return true
    }

    fun dismissLiteDeskInvite() {
        inviteOverlayFlow.value = inviteOverlayFlow.value.copy(pendingInvite = null)
    }

    fun dismissInviteError() {
        inviteOverlayFlow.value = inviteOverlayFlow.value.copy(pendingError = null)
    }

    fun confirmConnectLiteDeskInvite(pending: PendingLiteDeskInvite) {
        inviteOverlayFlow.value = InviteOverlayState()
        openRemoteDesktopWithInvite(pending.invite)
    }

    fun openRemoteDesktopWithInvite(invite: ParsedLiteDeskInvite) {
        val currentState = uiState.value
        val settings = currentState.settings
        val bridgeSt = bridgeStateFlow.value
        val remoteInfo = bridgeSt.remoteInfo
        val syncedFallback = currentState.remotePresets.firstOrNull { it.isBridgeSynced }

        val effectiveUrl = invite.serverUrl.ifBlank {
            remoteInfo?.let { resolveBridgeLiteDeskUrl(it, bridgeSt.bridgeConfig.serverUrl) }.orEmpty()
        }.ifBlank { syncedFallback?.serverUrl.orEmpty() }
        val effectiveToken = invite.serverToken.ifBlank {
            remoteInfo?.serverToken.orEmpty().ifBlank { syncedFallback?.serverToken.orEmpty() }
        }
        val effectiveFp = invite.certFingerprint.ifBlank {
            remoteInfo?.certFingerprint.orEmpty().ifBlank { syncedFallback?.certFingerprint.orEmpty() }
        }
        val profileJson = buildJsonObject {
            put("serverUrl", effectiveUrl)
            put("deviceId", invite.deviceId)
            put("password", "")
            put("inviteToken", invite.inviteToken)
            put("serverToken", effectiveToken)
            put("certFingerprint", effectiveFp)
            put("insecureTls", effectiveFp.isBlank() && effectiveUrl.startsWith("ws://", ignoreCase = true))
            put("clientName", "Antigravity Android")
            put("defaultMode", "smooth_low_latency")
            put("qualityPreset", "hd")
            put("targetFps", 60)
            put("autoAdapt", true)
            put("rememberPassword", false)
            put("presetName", invite.hostName)
            put("autoConnect", effectiveUrl.isNotBlank())
        }.toString()

        currentTab.value = AppTab.REMOTE
        displayStateFlow.value = displayStateFlow.value.copy(
            isRemoteDesktopOpen = true,
            isImmersiveFullscreen = true,
            remoteInitialProfileJson = profileJson,
            remotePushedProfileJson = profileJson,
            orientationMode = if (settings.remoteDesktopAutoLandscape) {
                ScreenOrientationMode.LANDSCAPE
            } else {
                displayStateFlow.value.orientationMode
            }
        )
        _events.tryEmit(UiEvent.Snackbar("🎟 正在通过临时邀请连接「${invite.hostName}」..."))
    }

    fun closeRemoteDesktop() {
        displayStateFlow.value = displayStateFlow.value.copy(
            isRemoteDesktopOpen = false,
            isImmersiveFullscreen = false,
            orientationMode = ScreenOrientationMode.AUTO
        )
    }

    fun consumePushedRemoteProfile() {
        displayStateFlow.value = displayStateFlow.value.copy(remotePushedProfileJson = null)
    }

    fun fetchRemoteDesktopProfileFromBridge(silent: Boolean = false) {
        val cfg = bridgeStateFlow.value.bridgeConfig
        if (!cfg.isConfigured) {
            if (!silent) {
                _events.tryEmit(UiEvent.Snackbar("请先扫码配对电脑桥接，或直接点击「添加电脑」手动配置"))
            }
            return
        }
        viewModelScope.launch {
            bridgeStateFlow.value = bridgeStateFlow.value.copy(isSyncingRemote = true)
            bridgeApi.getRemoteDesktopInfo(cfg.serverUrl, cfg.token)
                .onSuccess { info ->
                    bridgeStateFlow.value = bridgeStateFlow.value.copy(
                        remoteInfo = info,
                        isSyncingRemote = false,
                        connectionError = null
                    )
                    if (!info.available) {
                        if (!silent) {
                            _events.emit(UiEvent.Snackbar("电脑端尚未启动 LiteDesk 被控端"))
                        }
                        return@onSuccess
                    }

                    val chosenUrl = resolveBridgeLiteDeskUrl(info, cfg.serverUrl)
                    val useSystemCa = chosenUrl.contains(".trycloudflare.com", ignoreCase = true)
                    val effectiveCertFp = if (useSystemCa) "" else info.certFingerprint
                    val effectiveInsecure = if (useSystemCa) false else info.insecureTls
                    val defaultHostName = bridgeStateFlow.value.serverInfo?.hostname?.ifBlank { null }
                        ?: cfg.serverName.ifBlank { null }
                        ?: "我的主电脑"

                    repository.upsertBridgeSyncedPreset(
                        defaultName = defaultHostName,
                        deviceId = info.deviceId,
                        password = info.password,
                        serverUrl = chosenUrl,
                        serverToken = info.serverToken,
                        certFingerprint = effectiveCertFp,
                        insecureTls = effectiveInsecure
                    )

                    val activePreset = uiState.value.selectedRemotePreset
                    val shouldPushToWebView = !silent ||
                        (displayStateFlow.value.isRemoteDesktopOpen && (activePreset == null || activePreset.isBridgeSynced))
                    if (shouldPushToWebView) {
                        val profileJson = buildLiteDeskProfileJson(info, cfg.serverUrl, autoConnect = false)
                        displayStateFlow.value = displayStateFlow.value.copy(
                            remoteInitialProfileJson = profileJson,
                            remotePushedProfileJson = profileJson
                        )
                    }
                    if (!silent) {
                        val stateHint = if (info.hostRunning) {
                            "已同步云端主电脑配置（被控端在线）"
                        } else {
                            "已同步云端主电脑配置（请确认电脑已运行被控端）"
                        }
                        _events.emit(UiEvent.Snackbar(stateHint))
                    }
                }
                .onFailure { err ->
                    bridgeStateFlow.value = bridgeStateFlow.value.copy(
                        isSyncingRemote = false,
                        connectionError = if (silent) bridgeStateFlow.value.connectionError else err.message
                    )
                    if (!silent) {
                        _events.emit(UiEvent.Snackbar("同步电脑 LiteDesk 配置失败：${err.message}"))
                    }
                }
        }
    }

    private fun resolveBridgeLiteDeskUrl(info: LiteDeskRemoteInfo, bridgeUrl: String): String {
        val usingPublicBridge = bridgeUrl.startsWith("https://", ignoreCase = true)
        return when {
            usingPublicBridge && info.publicServerUrl.isNotBlank() -> info.publicServerUrl
            info.serverUrl.isNotBlank() -> info.serverUrl
            else -> info.publicServerUrl
        }
    }

    private fun buildLiteDeskProfileJson(
        info: LiteDeskRemoteInfo,
        bridgeUrl: String,
        autoConnect: Boolean = false
    ): String {
        val chosenUrl = resolveBridgeLiteDeskUrl(info, bridgeUrl)
        val useSystemCa = chosenUrl.contains(".trycloudflare.com", ignoreCase = true)
        return buildJsonObject {
            put("serverUrl", chosenUrl)
            put("deviceId", info.deviceId)
            put("password", info.password)
            put("serverToken", info.serverToken)
            put("certFingerprint", if (useSystemCa) "" else info.certFingerprint)
            put("insecureTls", if (useSystemCa) false else info.insecureTls)
            put("clientName", "Antigravity Android")
            put("defaultMode", "smooth_low_latency")
            put("qualityPreset", "hd")
            put("targetFps", 60)
            put("autoAdapt", true)
            put("rememberPassword", true)
            put("autoConnect", autoConnect && chosenUrl.isNotBlank() && info.deviceId.isNotBlank() && info.password.isNotBlank())
        }.toString()
    }

    private fun buildLiteDeskProfileJsonFromPreset(
        preset: RemoteComputerPreset,
        remoteInfo: LiteDeskRemoteInfo?,
        syncedFallback: RemoteComputerPreset?,
        bridgeUrl: String,
        autoConnect: Boolean
    ): String {
        val fallbackUrl = remoteInfo?.let { resolveBridgeLiteDeskUrl(it, bridgeUrl) }.orEmpty()
            .ifBlank { syncedFallback?.serverUrl.orEmpty() }
        val chosenUrl = preset.serverUrl.trim().ifBlank { fallbackUrl }
        val useSystemCa = chosenUrl.contains(".trycloudflare.com", ignoreCase = true)

        val effectiveToken = preset.serverToken.trim()
            .ifBlank { remoteInfo?.serverToken.orEmpty() }
            .ifBlank { syncedFallback?.serverToken.orEmpty() }
        val effectiveFp = if (useSystemCa) {
            ""
        } else {
            preset.certFingerprint.trim()
                .ifBlank { remoteInfo?.certFingerprint.orEmpty() }
                .ifBlank { syncedFallback?.certFingerprint.orEmpty() }
        }
        val effectiveInsecure = when {
            useSystemCa -> false
            preset.serverUrl.isNotBlank() -> preset.insecureTls
            remoteInfo != null -> remoteInfo.insecureTls
            syncedFallback != null -> syncedFallback.insecureTls
            else -> preset.insecureTls
        }
        val canAutoConnect = autoConnect &&
            chosenUrl.isNotBlank() &&
            preset.deviceId.isNotBlank() &&
            preset.password.isNotBlank()

        val effQuality = when (preset.qualityPreset) {
            "ultra", "hd", "sd", "smooth" -> preset.qualityPreset
            else -> if (preset.defaultMode == "office_clarity") "ultra" else "hd"
        }
        val effFps = when (preset.targetFps) {
            30, 60, 90 -> preset.targetFps
            else -> if (preset.defaultMode == "office_clarity") 30 else 60
        }

        return buildJsonObject {
            put("serverUrl", chosenUrl)
            put("deviceId", preset.deviceId.trim())
            put("password", preset.password)
            put("serverToken", effectiveToken)
            put("certFingerprint", effectiveFp)
            put("insecureTls", effectiveInsecure)
            put("clientName", "Antigravity Android")
            put("defaultMode", if (effFps >= 60) "smooth_low_latency" else "office_clarity")
            put("qualityPreset", effQuality)
            put("targetFps", effFps)
            put("autoAdapt", preset.autoAdapt)
            put("rememberPassword", true)
            put("presetName", preset.name)
            put("autoConnect", canAutoConnect)
        }.toString()
    }

    fun updateRemoteDesktopAutoLandscape(enabled: Boolean) {
        viewModelScope.launch {
            repository.updateSettings { it.copy(remoteDesktopAutoLandscape = enabled) }
        }
    }

    // ==================== Cloud OTA App Update ====================

    fun checkForAppUpdate(silent: Boolean = false) {
        val cfg = bridgeStateFlow.value.bridgeConfig
        if (!cfg.isConfigured) {
            if (!silent) {
                appUpdateStateFlow.value = appUpdateStateFlow.value.copy(
                    isChecking = false,
                    errorMessage = "尚未配置云服务器 / 电脑桥接地址，请先完成扫码配对",
                    statusMessage = null
                )
                _events.tryEmit(UiEvent.Snackbar("请先在「电脑桥接服务」中配对云服务器地址"))
            }
            return
        }
        if (appUpdateStateFlow.value.isChecking || appUpdateStateFlow.value.isDownloading) return

        viewModelScope.launch {
            appUpdateStateFlow.value = appUpdateStateFlow.value.copy(
                isChecking = true,
                errorMessage = null,
                statusMessage = if (silent) appUpdateStateFlow.value.statusMessage else "正在连接云服务器检查最新版本..."
            )
            bridgeApi.checkAppUpdate(cfg.serverUrl, cfg.token)
                .onSuccess { info ->
                    val hasNew = info.available && (
                        info.versionCode > BuildConfig.VERSION_CODE ||
                            (info.versionCode == 0 &&
                                info.versionName.isNotBlank() &&
                                info.versionName != BuildConfig.VERSION_NAME)
                        )
                    val msg = when {
                        !info.available -> "云服务器尚未发布 APK 安装包"
                        hasNew -> "发现新版本 v${info.versionName}"
                        else -> "当前已是最新版本 (v${BuildConfig.VERSION_NAME})"
                    }
                    appUpdateStateFlow.value = appUpdateStateFlow.value.copy(
                        isChecking = false,
                        latestInfo = info,
                        hasCheckedOnce = true,
                        statusMessage = msg,
                        errorMessage = null
                    )
                    if (!silent) {
                        _events.emit(UiEvent.Snackbar(msg))
                    }
                }
                .onFailure { err ->
                    val errText = err.message ?: "检查更新失败，请确认云服务器与电脑端服务在线"
                    appUpdateStateFlow.value = appUpdateStateFlow.value.copy(
                        isChecking = false,
                        hasCheckedOnce = true,
                        errorMessage = if (silent) null else errText,
                        statusMessage = if (silent) appUpdateStateFlow.value.statusMessage else null
                    )
                    if (!silent) {
                        _events.emit(UiEvent.Snackbar("检查更新失败：$errText"))
                    }
                }
        }
    }

    fun downloadAndInstallAppUpdate(cacheDir: File) {
        val cfg = bridgeStateFlow.value.bridgeConfig
        val info = appUpdateStateFlow.value.latestInfo
        if (!cfg.isConfigured || info == null || !info.available) {
            checkForAppUpdate(silent = false)
            return
        }
        if (appUpdateStateFlow.value.isDownloading) return

        activeUpdateJob?.cancel()
        activeUpdateJob = viewModelScope.launch {
            val safeFileName = info.fileName
                .ifBlank { "Antigravity-v${info.versionName.ifBlank { "latest" }}-release.apk" }
                .replace(Regex("[^A-Za-z0-9._-]"), "_")
            val destFile = File(File(cacheDir, "updates"), safeFileName)

            appUpdateStateFlow.value = appUpdateStateFlow.value.copy(
                isDownloading = true,
                downloadedBytes = 0L,
                totalBytes = info.sizeBytes,
                errorMessage = null,
                statusMessage = "正在从云服务器下载 v${info.versionName}..."
            )

            bridgeApi.downloadAppUpdate(
                serverUrl = cfg.serverUrl,
                token = cfg.token,
                downloadPath = info.downloadPath.ifBlank { "/api/app/download" },
                destFile = destFile,
                expectedSha256 = info.sha256,
                onProgress = { dl, total ->
                    appUpdateStateFlow.value = appUpdateStateFlow.value.copy(
                        downloadedBytes = dl,
                        totalBytes = if (total > 0L) total else info.sizeBytes
                    )
                }
            ).onSuccess { apkFile ->
                appUpdateStateFlow.value = appUpdateStateFlow.value.copy(
                    isDownloading = false,
                    downloadedApkPath = apkFile.absolutePath,
                    statusMessage = "下载并校验完成 (v${info.versionName})，正在唤起系统安装器...",
                    errorMessage = null
                )
                _events.emit(UiEvent.InstallApk(apkFile.absolutePath))
            }.onFailure { err ->
                val msg = err.message ?: "下载安装包失败"
                appUpdateStateFlow.value = appUpdateStateFlow.value.copy(
                    isDownloading = false,
                    errorMessage = msg,
                    statusMessage = null
                )
                _events.emit(UiEvent.Snackbar("更新下载失败：$msg"))
            }
        }
    }

    fun installDownloadedApk() {
        val path = appUpdateStateFlow.value.downloadedApkPath
        if (path.isNullOrBlank() || !File(path).exists()) {
            _events.tryEmit(UiEvent.Snackbar("安装包不存在，请重新点击下载"))
            appUpdateStateFlow.value = appUpdateStateFlow.value.copy(downloadedApkPath = null)
            return
        }
        _events.tryEmit(UiEvent.InstallApk(path))
    }

    // ==================== Official Portal & Common Operations ====================

    fun warmupBrowser() {
        viewModelScope.launch {
            val settings = repository.settingsFlow.first()
            val links = repository.linksFlow.first()
            val urls = links.map { it.url }
            customTabsManager.bindAndWarmup(
                preferredPackage = settings.preferredBrowserPackage,
                prefetchUrls = urls
            ) { status ->
                engineStatus.value = status
            }
        }
    }

    fun releaseBrowser() {
        customTabsManager.unbind()
        engineStatus.value = engineStatus.value.copy(isWarmedUp = false)
    }

    fun selectTab(tab: AppTab) {
        currentTab.value = tab
        if (tab == AppTab.REMOTE && bridgeStateFlow.value.bridgeConfig.isConfigured) {
            fetchRemoteDesktopProfileFromBridge(silent = true)
        }
    }

    fun updateSearchQuery(query: String) {
        searchQuery.value = query
    }

    fun openScanner() {
        isScannerOpen.value = true
    }

    fun closeScanner() {
        isScannerOpen.value = false
    }

    fun openAddLinkDialog(prefillUrl: String = "") {
        editingLink.value = null
        addDialogPrefillUrl.value = prefillUrl
        isAddDialogOpen.value = true
    }

    fun openEditLinkDialog(item: LinkItem) {
        editingLink.value = item
        addDialogPrefillUrl.value = item.url
        isAddDialogOpen.value = true
    }

    fun dismissLinkDialog() {
        isAddDialogOpen.value = false
        editingLink.value = null
        addDialogPrefillUrl.value = ""
    }

    fun openBackupDialog() {
        isBackupDialogOpen.value = true
    }

    fun dismissBackupDialog() {
        isBackupDialogOpen.value = false
    }

    fun dismissIncomingLink() {
        pendingIncomingLink.value = null
    }

    fun postMessage(msg: String) {
        _events.tryEmit(UiEvent.Snackbar(msg))
    }

    fun connectLink(item: LinkItem) {
        viewModelScope.launch {
            repository.recordOpen(item.id)
            _events.emit(UiEvent.LaunchUrl(item.url, item.id))
        }
    }

    fun connectDefaultLink() {
        viewModelScope.launch {
            val links = repository.linksFlow.first()
            val target = links.firstOrNull { it.isPinned }
                ?: links.firstOrNull()
                ?: LinkRepository.defaultOfficialLink()
            repository.recordOpen(target.id)
            _events.emit(UiEvent.LaunchUrl(target.url, target.id))
        }
    }

    fun maybeAutoLaunchOnColdStart(onShouldLaunch: (LinkItem) -> Unit) {
        viewModelScope.launch {
            val settings = repository.settingsFlow.first()
            if (settings.autoLaunchOnStart) {
                val links = repository.linksFlow.first()
                val target = links.firstOrNull { it.isPinned }
                    ?: links.firstOrNull()
                    ?: LinkRepository.defaultOfficialLink()
                repository.recordOpen(target.id)
                onShouldLaunch(target)
            }
        }
    }

    fun saveLink(
        id: String?,
        name: String,
        url: String,
        note: String,
        pinAsDefault: Boolean,
        openImmediately: Boolean
    ) {
        viewModelScope.launch {
            val res = repository.saveLink(
                id = id,
                name = name,
                url = url,
                note = note,
                pinAsDefault = pinAsDefault
            )
            res.onSuccess { saved ->
                dismissLinkDialog()
                warmupBrowser()
                if (openImmediately) {
                    repository.recordOpen(saved.id)
                    _events.emit(UiEvent.LaunchUrl(saved.url, saved.id))
                } else {
                    _events.emit(UiEvent.Snackbar("已保存连接：${saved.name}"))
                }
            }.onFailure { err ->
                _events.emit(UiEvent.Snackbar(err.message ?: "保存失败"))
            }
        }
    }

    fun setPinned(item: LinkItem) {
        viewModelScope.launch {
            repository.setPinned(item.id)
            warmupBrowser()
            _events.emit(UiEvent.Snackbar("已设为默认连接：${item.name}"))
        }
    }

    fun deleteLink(item: LinkItem) {
        viewModelScope.launch {
            repository.deleteLink(item.id)
            _events.emit(UiEvent.Snackbar("已删除：${item.name}"))
        }
    }

    fun copyLink(item: LinkItem) {
        _events.tryEmit(UiEvent.CopyText(item.name, item.url))
    }

    fun shareLink(item: LinkItem) {
        _events.tryEmit(UiEvent.ShareText(item.url))
    }

    fun handleQrScanResult(rawPayload: String) {
        isScannerOpen.value = false

        // 1. Check if it is a desktop bridge pairing QR (`antigravity://pair?...`)
        val bridgePairing = PairingLinkParser.extractPairingPayload(rawPayload)
        if (bridgePairing != null) {
            saveBridgeConfig(bridgePairing.serverUrl, bridgePairing.token, bridgePairing.serverName)
            return
        }

        // 1.5 LINK-01: Check if it is a temporary LiteDesk invite QR (`litedesk://invite?...` or HTTPS App Link)
        // Always open the confirmation dialog first; NEVER auto-connect immediately.
        if (presentLiteDeskInviteForConfirmation(rawPayload, "二维码扫描")) {
            return
        }

        // 2. Otherwise handle as Official Antigravity / Web URL
        val parsed = AntigravityUrlParser.normalizeAndValidate(rawPayload).getOrElse {
            _events.tryEmit(UiEvent.Snackbar("二维码内容无法识别：${rawPayload.take(40)}"))
            return
        }

        viewModelScope.launch {
            val settings = repository.settingsFlow.first()
            val suggested = AntigravityUrlParser.suggestTitle(parsed)
            if (settings.autoOpenAfterScan) {
                val saved = repository.upsertIncomingUrl(
                    rawUrl = parsed.url,
                    customName = suggested,
                    note = if (parsed.isPairingLink) "扫码导入的远程配对链接" else "扫码导入"
                ).getOrNull()
                if (saved != null) {
                    repository.recordOpen(saved.id)
                    warmupBrowser()
                    _events.emit(UiEvent.LaunchUrl(saved.url, saved.id))
                } else {
                    _events.emit(UiEvent.LaunchUrl(parsed.url, null))
                }
            } else {
                pendingIncomingLink.value = PendingIncomingLink(
                    normalized = parsed,
                    suggestedName = suggested,
                    sourceLabel = "二维码扫描"
                )
            }
        }
    }

    fun handleClipboardText(rawText: String?) {
        val bridgePairing = PairingLinkParser.extractPairingPayload(rawText)
        if (bridgePairing != null) {
            saveBridgeConfig(bridgePairing.serverUrl, bridgePairing.token, bridgePairing.serverName)
            return
        }

        if (presentLiteDeskInviteForConfirmation(rawText, "剪贴板识别")) {
            return
        }

        val extracted = AntigravityUrlParser.extractFirstUrl(rawText)
        if (extracted == null) {
            _events.tryEmit(UiEvent.Snackbar("剪贴板中未检测到有效链接或配对码"))
            return
        }
        val parsed = AntigravityUrlParser.normalizeAndValidate(extracted).getOrElse {
            _events.tryEmit(UiEvent.Snackbar(it.message ?: "剪贴板链接格式不正确"))
            return
        }
        pendingIncomingLink.value = PendingIncomingLink(
            normalized = parsed,
            suggestedName = AntigravityUrlParser.suggestTitle(parsed),
            sourceLabel = "剪贴板识别"
        )
    }

    fun handleIncomingExternalText(rawText: String?, sourceLabel: String) {
        val bridgePairing = PairingLinkParser.extractPairingPayload(rawText)
        if (bridgePairing != null) {
            saveBridgeConfig(bridgePairing.serverUrl, bridgePairing.token, bridgePairing.serverName)
            return
        }

        if (presentLiteDeskInviteForConfirmation(rawText, sourceLabel)) {
            return
        }

        val extracted = AntigravityUrlParser.extractFirstUrl(rawText) ?: return
        val parsed = AntigravityUrlParser.normalizeAndValidate(extracted).getOrNull() ?: return
        pendingIncomingLink.value = PendingIncomingLink(
            normalized = parsed,
            suggestedName = AntigravityUrlParser.suggestTitle(parsed),
            sourceLabel = sourceLabel
        )
    }

    fun openIncomingOnly(pending: PendingIncomingLink) {
        pendingIncomingLink.value = null
        _events.tryEmit(UiEvent.LaunchUrl(pending.normalized.url, null))
    }

    fun saveAndOpenIncoming(pending: PendingIncomingLink, customName: String, pinAsDefault: Boolean) {
        pendingIncomingLink.value = null
        viewModelScope.launch {
            val saved = repository.upsertIncomingUrl(
                rawUrl = pending.normalized.url,
                customName = customName.ifBlank { pending.suggestedName },
                note = "来自${pending.sourceLabel}",
                pinAsDefault = pinAsDefault
            ).getOrNull()

            if (saved != null) {
                repository.recordOpen(saved.id)
                warmupBrowser()
                _events.emit(UiEvent.LaunchUrl(saved.url, saved.id))
            } else {
                _events.emit(UiEvent.LaunchUrl(pending.normalized.url, null))
            }
        }
    }

    fun updateAutoLaunchOnStart(enabled: Boolean) {
        viewModelScope.launch {
            repository.updateSettings { it.copy(autoLaunchOnStart = enabled) }
        }
    }

    fun updateAutoOpenAfterScan(enabled: Boolean) {
        viewModelScope.launch {
            repository.updateSettings { it.copy(autoOpenAfterScan = enabled) }
        }
    }

    fun updateHideUrlBarOnScroll(enabled: Boolean) {
        viewModelScope.launch {
            repository.updateSettings { it.copy(hideUrlBarOnScroll = enabled) }
        }
    }

    fun updateShowShareInCustomTab(enabled: Boolean) {
        viewModelScope.launch {
            repository.updateSettings { it.copy(showShareInCustomTab = enabled) }
        }
    }

    fun updateThemeMode(mode: ThemeMode) {
        viewModelScope.launch {
            repository.updateSettings { it.copy(themeMode = mode) }
        }
    }

    fun updatePreferredBrowser(packageName: String?) {
        viewModelScope.launch {
            repository.updateSettings { it.copy(preferredBrowserPackage = packageName) }
            warmupBrowser()
        }
    }

    fun resetOfficialDefault() {
        viewModelScope.launch {
            repository.resetOfficialDefault()
            warmupBrowser()
            _events.emit(UiEvent.Snackbar("已恢复并置顶 Antigravity 官方入口"))
        }
    }

    fun exportBackupToClipboard() {
        viewModelScope.launch {
            val payload = repository.exportBackupJson()
            _events.emit(UiEvent.CopyText("Antigravity 链接备份", payload))
            _events.emit(UiEvent.Snackbar("已将全部链接与设置导出为 JSON 并复制到剪贴板"))
        }
    }

    fun importBackupJson(rawJson: String) {
        viewModelScope.launch {
            repository.importBackupJson(rawJson)
                .onSuccess { count ->
                    dismissBackupDialog()
                    warmupBrowser()
                    _events.emit(UiEvent.Snackbar("成功导入 $count 条连接配置"))
                }
                .onFailure { err ->
                    _events.emit(UiEvent.Snackbar(err.message ?: "导入失败"))
                }
        }
    }

    fun performLaunch(
        activityContext: Context,
        url: String,
        isSystemDarkTheme: Boolean
    ) {
        val result = customTabsManager.launchUrl(
            activityContext = activityContext,
            url = url,
            settings = uiState.value.settings,
            isSystemDarkTheme = isSystemDarkTheme
        )
        when (result) {
            is LaunchResult.CustomTabLaunched -> Unit
            is LaunchResult.ExternalBrowserFallback -> {
                _events.tryEmit(UiEvent.Snackbar("未检测到 Custom Tabs 内核，已回退到系统浏览器打开"))
            }
            is LaunchResult.Failed -> {
                _events.tryEmit(UiEvent.Snackbar(result.reason))
            }
        }
    }

    override fun onCleared() {
        super.onCleared()
        activeUpdateJob?.cancel()
        customTabsManager.unbind()
    }

    private data class OverlayState(
        val isScannerOpen: Boolean,
        val editingLink: LinkItem?,
        val isAddDialogOpen: Boolean,
        val addDialogPrefillUrl: String,
        val pendingIncomingLink: PendingIncomingLink?
    )

    private data class RemotePresetState(
        val presets: List<RemoteComputerPreset>,
        val isDialogOpen: Boolean,
        val editingPreset: RemoteComputerPreset?
    )

    private data class ExtrasState(
        val bridgeState: BridgeState,
        val displayState: DisplayState,
        val appUpdateState: AppUpdateState,
        val remotePresetState: RemotePresetState
    )

    private data class MiscState(
        val searchQuery: String,
        val overlay: OverlayState,
        val isBackupDialogOpen: Boolean,
        val inviteOverlay: InviteOverlayState,
        val bridgeState: BridgeState,
        val displayState: DisplayState,
        val appUpdateState: AppUpdateState,
        val remotePresetState: RemotePresetState
    )

    class Factory(private val appContext: Context) : ViewModelProvider.Factory {
        @Suppress("UNCHECKED_CAST")
        override fun <T : ViewModel> create(modelClass: Class<T>): T {
            return MainViewModel(
                repository = LinkRepository(appContext.applicationContext),
                customTabsManager = CustomTabsManager(appContext.applicationContext)
            ) as T
        }
    }
}
