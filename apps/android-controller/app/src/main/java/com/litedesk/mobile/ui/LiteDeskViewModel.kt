package com.litedesk.mobile.ui

import android.content.Context
import android.content.Intent
import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelProvider
import androidx.lifecycle.viewModelScope
import com.litedesk.core.gamepad.AndroidGamepadInfo
import com.litedesk.core.invite.InviteLinkParser
import com.litedesk.core.invite.InviteValidationResult
import com.litedesk.core.invite.ParsedLiteDeskInvite
import com.litedesk.core.updater.SharedAppUpdateInfo
import com.litedesk.core.updater.SharedAppUpdaterClient
import com.litedesk.mobile.BuildConfig
import com.litedesk.mobile.data.LiteDeskRepository
import com.litedesk.mobile.host.AndroidHostRuntimeSnapshot
import com.litedesk.mobile.host.LiteDeskAccessibilityService
import com.litedesk.mobile.host.LiteDeskAndroidHostService
import com.litedesk.mobile.model.AndroidHostConfig
import com.litedesk.mobile.model.LiteDeskAppSettings
import com.litedesk.mobile.model.RemoteTargetPreset
import com.litedesk.mobile.model.ScreenOrientationMode
import kotlinx.coroutines.Job
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.launch
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.put
import java.io.File

enum class LiteDeskTab {
    CONTROLLER,
    HOST,
    SETTINGS
}

data class PendingInviteModal(
    val invite: ParsedLiteDeskInvite,
    val sourceLabel: String
)

data class PendingInviteErrorModal(
    val title: String,
    val detail: String
)

data class RemoteSessionUiState(
    val isOpen: Boolean = false,
    val isFullscreen: Boolean = false,
    val orientationMode: ScreenOrientationMode = ScreenOrientationMode.AUTO,
    val initialProfileJson: String = "",
    val pushedProfileJson: String? = null
)

data class AppUpdateUiState(
    val isChecking: Boolean = false,
    val isDownloading: Boolean = false,
    val downloadedBytes: Long = 0L,
    val totalBytes: Long = 0L,
    val latestInfo: SharedAppUpdateInfo? = null,
    val downloadedApkPath: String? = null,
    val statusMessage: String? = null,
    val errorMessage: String? = null,
    val hasCheckedOnce: Boolean = false
) {
    val hasUpdate: Boolean
        get() = latestInfo != null && latestInfo.available && (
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

data class LiteDeskUiState(
    val tab: LiteDeskTab = LiteDeskTab.CONTROLLER,
    val presets: List<RemoteTargetPreset> = emptyList(),
    val settings: LiteDeskAppSettings = LiteDeskAppSettings(),
    val hostConfig: AndroidHostConfig = AndroidHostConfig(),
    val hostRuntime: AndroidHostRuntimeSnapshot = AndroidHostRuntimeSnapshot(),
    val accessibilityReady: Boolean = false,
    val connectedGamepads: List<AndroidGamepadInfo> = emptyList(),
    val remoteSession: RemoteSessionUiState = RemoteSessionUiState(),
    val updateState: AppUpdateUiState = AppUpdateUiState(),
    val isScannerOpen: Boolean = false,
    val isPresetDialogOpen: Boolean = false,
    val editingPreset: RemoteTargetPreset? = null,
    val pendingInvite: PendingInviteModal? = null,
    val pendingInviteError: PendingInviteErrorModal? = null,
    val showHostQrUri: String? = null
)

sealed class LiteDeskUiEvent {
    data class Snackbar(val message: String) : LiteDeskUiEvent()
    data class CopyText(val label: String, val text: String) : LiteDeskUiEvent()
    data class ShareText(val text: String) : LiteDeskUiEvent()
    data class InstallApk(val filePath: String) : LiteDeskUiEvent()
}

class LiteDeskViewModel(
    private val repository: LiteDeskRepository,
    connectedPadsFlow: StateFlow<List<AndroidGamepadInfo>>,
    private val updaterClient: SharedAppUpdaterClient = SharedAppUpdaterClient("/api/litedesk-mobile/latest")
) : ViewModel() {

    private val currentTab = MutableStateFlow(LiteDeskTab.CONTROLLER)
    private val remoteSessionFlow = MutableStateFlow(RemoteSessionUiState())
    private val updateStateFlow = MutableStateFlow(AppUpdateUiState())
    private var activeDownloadJob: Job? = null
    private val isScannerOpen = MutableStateFlow(false)
    private val isPresetDialogOpen = MutableStateFlow(false)
    private val editingPreset = MutableStateFlow<RemoteTargetPreset?>(null)
    private val pendingInvite = MutableStateFlow<PendingInviteModal?>(null)
    private val pendingInviteError = MutableStateFlow<PendingInviteErrorModal?>(null)
    private val showHostQrUri = MutableStateFlow<String?>(null)

    private val _events = MutableSharedFlow<LiteDeskUiEvent>(extraBufferCapacity = 12)
    val events: SharedFlow<LiteDeskUiEvent> = _events.asSharedFlow()

    private val dialogsFlow = combine(
        isScannerOpen,
        isPresetDialogOpen,
        editingPreset,
        pendingInvite,
        pendingInviteError
    ) { scan, presetOpen, edit, inv, invErr ->
        DialogBundle(scan, presetOpen, edit, inv, invErr)
    }

    private val hostBundleFlow = combine(
        repository.hostConfigFlow,
        LiteDeskAndroidHostService.state,
        LiteDeskAccessibilityService.serviceRunning,
        showHostQrUri,
        connectedPadsFlow
    ) { cfg, runtime, accReady, qrUri, pads ->
        HostBundle(cfg, runtime, accReady, qrUri, pads)
    }

    val uiState: StateFlow<LiteDeskUiState> = combine(
        currentTab,
        repository.presetsFlow,
        repository.settingsFlow,
        combine(remoteSessionFlow, updateStateFlow) { r, u -> Pair(r, u) },
        combine(dialogsFlow, hostBundleFlow) { d, h -> Pair(d, h) }
    ) { tab, presets, settings, (remote, upd), (d, h) ->
        LiteDeskUiState(
            tab = tab,
            presets = presets,
            settings = settings,
            hostConfig = h.hostConfig,
            hostRuntime = h.hostRuntime,
            accessibilityReady = h.accessibilityReady,
            connectedGamepads = h.connectedPads,
            remoteSession = remote,
            updateState = upd,
            isScannerOpen = d.isScannerOpen,
            isPresetDialogOpen = d.isPresetDialogOpen,
            editingPreset = d.editingPreset,
            pendingInvite = d.pendingInvite,
            pendingInviteError = d.pendingInviteError,
            showHostQrUri = h.showHostQrUri
        )
    }.stateIn(
        scope = viewModelScope,
        started = SharingStarted.WhileSubscribed(5_000),
        initialValue = LiteDeskUiState()
    )

    init {
        viewModelScope.launch {
            repository.ensureInitialized()
        }
    }

    fun selectTab(tab: LiteDeskTab) {
        currentTab.value = tab
    }

    fun openScanner() {
        isScannerOpen.value = true
    }

    fun closeScanner() {
        isScannerOpen.value = false
    }

    fun openAddPreset() {
        editingPreset.value = null
        isPresetDialogOpen.value = true
    }

    fun openEditPreset(preset: RemoteTargetPreset) {
        editingPreset.value = preset
        isPresetDialogOpen.value = true
    }

    fun dismissPresetDialog() {
        isPresetDialogOpen.value = false
        editingPreset.value = null
    }

    fun savePreset(preset: RemoteTargetPreset) {
        viewModelScope.launch {
            val saved = repository.savePreset(preset, select = true)
            dismissPresetDialog()
            _events.emit(LiteDeskUiEvent.Snackbar("已保存设备：${saved.name}"))
        }
    }

    fun deletePreset(preset: RemoteTargetPreset) {
        viewModelScope.launch {
            repository.deletePreset(preset.id)
            _events.emit(LiteDeskUiEvent.Snackbar("已删除设备：${preset.name}"))
        }
    }

    fun handleIncomingInviteText(raw: String?, sourceLabel: String) {
        isScannerOpen.value = false
        if (raw.isNullOrBlank()) {
            _events.tryEmit(LiteDeskUiEvent.Snackbar("未检测到内容"))
            return
        }
        when (val res = InviteLinkParser.validateInviteLink(raw)) {
            is InviteValidationResult.Valid -> {
                pendingInviteError.value = null
                pendingInvite.value = PendingInviteModal(res.invite, sourceLabel)
            }
            is InviteValidationResult.Invalid -> {
                pendingInvite.value = null
                pendingInviteError.value = PendingInviteErrorModal(res.title, res.detail)
            }
        }
    }

    fun dismissPendingInvite() {
        pendingInvite.value = null
    }

    fun dismissInviteError() {
        pendingInviteError.value = null
    }

    fun confirmConnectInvite(modal: PendingInviteModal) {
        pendingInvite.value = null
        val inv = modal.invite
        val settings = uiState.value.settings
        val effUrl = inv.serverUrl.ifBlank { settings.defaultServerUrl }
        val effToken = inv.serverToken.ifBlank { settings.defaultServerToken }
        val effFp = inv.certFingerprint.ifBlank { settings.defaultCertFingerprint }
        val profileJson = buildJsonObject {
            put("serverUrl", effUrl)
            put("deviceId", inv.deviceId)
            put("password", "")
            put("inviteToken", inv.inviteToken)
            put("serverToken", effToken)
            put("certFingerprint", effFp)
            put("insecureTls", effFp.isBlank() && (settings.defaultInsecureTls || effUrl.startsWith("ws://", true)))
            put("clientName", "LiteDesk Mobile")
            put("defaultMode", "smooth_low_latency")
            put("qualityPreset", "hd")
            put("targetFps", 60)
            put("autoAdapt", true)
            put("rememberPassword", false)
            put("presetName", inv.hostName)
            put("autoConnect", effUrl.isNotBlank())
        }.toString()
        openRemoteView(profileJson, autoLandscape = settings.autoLandscape)
    }

    fun connectPreset(preset: RemoteTargetPreset) {
        val settings = uiState.value.settings
        viewModelScope.launch { repository.recordPresetConnected(preset.id) }
        val effUrl = preset.serverUrl.ifBlank { settings.defaultServerUrl }
        val effToken = preset.serverToken.ifBlank { settings.defaultServerToken }
        val effFp = preset.certFingerprint.ifBlank { settings.defaultCertFingerprint }
        val effInsecure = if (preset.serverUrl.isNotBlank()) preset.insecureTls else settings.defaultInsecureTls

        val profileJson = buildJsonObject {
            put("serverUrl", effUrl)
            put("deviceId", preset.deviceId)
            put("password", preset.password)
            put("serverToken", effToken)
            put("certFingerprint", effFp)
            put("insecureTls", effInsecure)
            put("clientName", "LiteDesk Mobile")
            put("defaultMode", if (preset.targetFps >= 60) "smooth_low_latency" else "office_clarity")
            put("qualityPreset", preset.qualityPreset)
            put("targetFps", preset.targetFps)
            put("autoAdapt", preset.autoAdapt)
            put("rememberPassword", true)
            put("presetName", preset.name)
            put("autoConnect", effUrl.isNotBlank() && preset.deviceId.isNotBlank() && preset.password.isNotBlank())
        }.toString()
        openRemoteView(profileJson, autoLandscape = settings.autoLandscape && preset.targetType != "android")
    }

    private fun openRemoteView(profileJson: String, autoLandscape: Boolean) {
        remoteSessionFlow.value = RemoteSessionUiState(
            isOpen = true,
            isFullscreen = true,
            orientationMode = if (autoLandscape) ScreenOrientationMode.LANDSCAPE else ScreenOrientationMode.AUTO,
            initialProfileJson = profileJson,
            pushedProfileJson = profileJson
        )
    }

    fun closeRemoteView() {
        remoteSessionFlow.value = RemoteSessionUiState(
            isOpen = false,
            isFullscreen = false,
            orientationMode = ScreenOrientationMode.AUTO
        )
    }

    fun consumePushedProfile() {
        remoteSessionFlow.value = remoteSessionFlow.value.copy(pushedProfileJson = null)
    }

    fun setFullscreen(enabled: Boolean) {
        remoteSessionFlow.value = remoteSessionFlow.value.copy(isFullscreen = enabled)
    }

    fun cycleOrientation() {
        val next = remoteSessionFlow.value.orientationMode.next()
        remoteSessionFlow.value = remoteSessionFlow.value.copy(orientationMode = next)
        val hint = when (next) {
            ScreenOrientationMode.LANDSCAPE -> "已锁定横屏"
            ScreenOrientationMode.PORTRAIT -> "已锁定竖屏"
            ScreenOrientationMode.AUTO -> "已恢复自动旋转"
        }
        _events.tryEmit(LiteDeskUiEvent.Snackbar(hint))
    }

    // ==================== Android Host (PC-to-Android) ====================

    fun saveHostConfig(cfg: AndroidHostConfig) {
        viewModelScope.launch {
            repository.saveHostConfig(cfg)
            _events.emit(LiteDeskUiEvent.Snackbar("已保存手机被控配置"))
        }
    }

    fun regenerateHostPassword() {
        val cur = uiState.value.hostConfig
        saveHostConfig(cur.copy(password = LiteDeskRepository.generatePassword()))
    }

    fun startAndroidHost(context: Context, resultCode: Int, data: Intent) {
        val st = uiState.value
        val cfg = st.hostConfig.copy(
            serverUrl = st.hostConfig.serverUrl.ifBlank { st.settings.defaultServerUrl },
            serverToken = st.hostConfig.serverToken.ifBlank { st.settings.defaultServerToken },
            certFingerprint = st.hostConfig.certFingerprint.ifBlank { st.settings.defaultCertFingerprint },
            insecureTls = if (st.hostConfig.serverUrl.isNotBlank()) st.hostConfig.insecureTls else st.settings.defaultInsecureTls
        )
        if (cfg.serverUrl.isBlank()) {
            _events.tryEmit(LiteDeskUiEvent.Snackbar("请先填写信令服务器地址（wss://...）"))
            return
        }
        viewModelScope.launch { repository.saveHostConfig(cfg) }
        LiteDeskAndroidHostService.start(context, resultCode, data, cfg)
    }

    fun stopAndroidHost(context: Context) {
        LiteDeskAndroidHostService.stop(context)
    }

    fun approveHostPending(sessionId: String, role: String) {
        LiteDeskAndroidHostService.approvePending(sessionId, role)
    }

    fun rejectHostPending(sessionId: String) {
        LiteDeskAndroidHostService.rejectPending(sessionId)
    }

    fun kickHostSession(sessionId: String) {
        LiteDeskAndroidHostService.kickSession(sessionId)
    }

    fun kickAllHostSessions() {
        LiteDeskAndroidHostService.kickAll()
    }

    fun setHostInputPaused(paused: Boolean) {
        LiteDeskAndroidHostService.setInputPaused(paused)
    }

    fun createAndShowHostInvite(role: String = "controller") {
        val uri = LiteDeskAndroidHostService.generateInvite(role = role, ttlMinutes = 15)
        if (uri.isNullOrBlank()) {
            _events.tryEmit(LiteDeskUiEvent.Snackbar("请先开启本机共享并等待上线"))
        } else {
            showHostQrUri.value = uri
        }
    }

    fun dismissHostQr() {
        showHostQrUri.value = null
    }

    // ==================== Cloud OTA App Update ====================

    fun checkForUpdate(silent: Boolean = false) {
        val curSettings = uiState.value.settings
        val baseUrl = updaterClient.resolveUpdateBaseUrl(
            explicitUpdateUrl = curSettings.updateBaseUrl,
            signalingServerUrl = curSettings.defaultServerUrl,
            buildDefaultUpdateUrl = BuildConfig.DEFAULT_UPDATE_URL
        )
        val token = curSettings.defaultServerToken.ifBlank { uiState.value.hostConfig.serverToken }
        if (baseUrl.isBlank()) {
            if (!silent) {
                updateStateFlow.value = updateStateFlow.value.copy(
                    isChecking = false,
                    errorMessage = "尚未配置更新服务地址，请先在设置中填写服务器地址",
                    statusMessage = null
                )
                _events.tryEmit(LiteDeskUiEvent.Snackbar("请先在「设置」中配置服务器或更新地址"))
            }
            return
        }
        if (updateStateFlow.value.isChecking || updateStateFlow.value.isDownloading) return

        viewModelScope.launch {
            updateStateFlow.value = updateStateFlow.value.copy(
                isChecking = true,
                errorMessage = null,
                statusMessage = if (silent) updateStateFlow.value.statusMessage else "正在连接云服务器检查新版本..."
            )
            updaterClient.checkLatestUpdate(baseUrl, token)
                .onSuccess { info ->
                    val hasNew = info.available && (
                        info.versionCode > BuildConfig.VERSION_CODE ||
                            (info.versionCode == 0 &&
                                info.versionName.isNotBlank() &&
                                info.versionName != BuildConfig.VERSION_NAME)
                        )
                    val msg = when {
                        !info.available -> "云服务器尚未发布 LiteDeskMobile 安装包"
                        hasNew -> "发现新版本 v${info.versionName}"
                        else -> "当前已是最新版本 (v${BuildConfig.VERSION_NAME})"
                    }
                    updateStateFlow.value = updateStateFlow.value.copy(
                        isChecking = false,
                        latestInfo = info,
                        hasCheckedOnce = true,
                        statusMessage = msg,
                        errorMessage = null
                    )
                    if (!silent) _events.emit(LiteDeskUiEvent.Snackbar(msg))
                }
                .onFailure { err ->
                    val errText = err.message ?: "检查更新失败"
                    updateStateFlow.value = updateStateFlow.value.copy(
                        isChecking = false,
                        hasCheckedOnce = true,
                        errorMessage = if (silent) null else errText,
                        statusMessage = if (silent) updateStateFlow.value.statusMessage else null
                    )
                    if (!silent) _events.emit(LiteDeskUiEvent.Snackbar(errText))
                }
        }
    }

    fun downloadAndInstallUpdate(cacheDir: File) {
        val curSettings = uiState.value.settings
        val baseUrl = updaterClient.resolveUpdateBaseUrl(
            explicitUpdateUrl = curSettings.updateBaseUrl,
            signalingServerUrl = curSettings.defaultServerUrl,
            buildDefaultUpdateUrl = BuildConfig.DEFAULT_UPDATE_URL
        )
        val token = curSettings.defaultServerToken.ifBlank { uiState.value.hostConfig.serverToken }
        val info = updateStateFlow.value.latestInfo
        if (baseUrl.isBlank() || info == null || !info.available) {
            checkForUpdate(silent = false)
            return
        }
        if (updateStateFlow.value.isDownloading) return

        activeDownloadJob?.cancel()
        activeDownloadJob = viewModelScope.launch {
            val safeName = info.fileName
                .ifBlank { "LiteDeskMobile-v${info.versionName.ifBlank { "latest" }}-release.apk" }
                .replace(Regex("[^A-Za-z0-9._-]"), "_")
            val destFile = File(File(cacheDir, "updates"), safeName)
            updateStateFlow.value = updateStateFlow.value.copy(
                isDownloading = true,
                downloadedBytes = 0L,
                totalBytes = info.sizeBytes,
                errorMessage = null,
                statusMessage = "正在下载 v${info.versionName}..."
            )
            updaterClient.downloadApk(
                baseUrl = baseUrl,
                token = token,
                downloadPath = info.downloadPath.ifBlank { "/api/litedesk-mobile/download" },
                destFile = destFile,
                expectedSha256 = info.sha256,
                onProgress = { dl, total ->
                    updateStateFlow.value = updateStateFlow.value.copy(
                        downloadedBytes = dl,
                        totalBytes = if (total > 0L) total else info.sizeBytes
                    )
                }
            ).onSuccess { apk ->
                updateStateFlow.value = updateStateFlow.value.copy(
                    isDownloading = false,
                    downloadedApkPath = apk.absolutePath,
                    statusMessage = "校验完成 (v${info.versionName})，正在唤起安装器...",
                    errorMessage = null
                )
                _events.emit(LiteDeskUiEvent.InstallApk(apk.absolutePath))
            }.onFailure { err ->
                val msg = err.message ?: "下载安装包失败"
                updateStateFlow.value = updateStateFlow.value.copy(
                    isDownloading = false,
                    errorMessage = msg,
                    statusMessage = null
                )
                _events.emit(LiteDeskUiEvent.Snackbar(msg))
            }
        }
    }

    fun installDownloadedApk() {
        val path = updateStateFlow.value.downloadedApkPath
        if (path.isNullOrBlank() || !File(path).exists()) {
            updateStateFlow.value = updateStateFlow.value.copy(downloadedApkPath = null)
            _events.tryEmit(LiteDeskUiEvent.Snackbar("安装包不存在，请重新下载"))
            return
        }
        _events.tryEmit(LiteDeskUiEvent.InstallApk(path))
    }

    override fun onCleared() {
        activeDownloadJob?.cancel()
        super.onCleared()
    }

    // ==================== Settings & Helpers ====================

    fun saveAppSettings(settings: LiteDeskAppSettings) {
        viewModelScope.launch {
            repository.updateSettings { settings }
            _events.emit(LiteDeskUiEvent.Snackbar("已保存全局默认设置"))
        }
    }

    fun copyText(label: String, text: String) {
        _events.tryEmit(LiteDeskUiEvent.CopyText(label, text))
    }

    fun shareText(text: String) {
        _events.tryEmit(LiteDeskUiEvent.ShareText(text))
    }

    fun postToast(msg: String) {
        _events.tryEmit(LiteDeskUiEvent.Snackbar(msg))
    }

    private data class DialogBundle(
        val isScannerOpen: Boolean,
        val isPresetDialogOpen: Boolean,
        val editingPreset: RemoteTargetPreset?,
        val pendingInvite: PendingInviteModal?,
        val pendingInviteError: PendingInviteErrorModal?
    )

    private data class HostBundle(
        val hostConfig: AndroidHostConfig,
        val hostRuntime: AndroidHostRuntimeSnapshot,
        val accessibilityReady: Boolean,
        val showHostQrUri: String?,
        val connectedPads: List<AndroidGamepadInfo>
    )

    class Factory(
        private val appContext: Context,
        private val connectedPadsFlow: StateFlow<List<AndroidGamepadInfo>>
    ) : ViewModelProvider.Factory {
        @Suppress("UNCHECKED_CAST")
        override fun <T : ViewModel> create(modelClass: Class<T>): T {
            return LiteDeskViewModel(
                repository = LiteDeskRepository(appContext.applicationContext),
                connectedPadsFlow = connectedPadsFlow
            ) as T
        }
    }
}
