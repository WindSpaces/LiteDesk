package com.antigravity.mobile

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.res.Configuration
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.view.KeyEvent
import android.view.MotionEvent
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.viewModels
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.DesktopWindows
import androidx.compose.material.icons.rounded.Hub
import androidx.compose.material.icons.rounded.Settings
import androidx.compose.material3.Icon
import androidx.compose.material3.NavigationBar
import androidx.compose.material3.NavigationBarItem
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.core.content.FileProvider
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.antigravity.mobile.gamepad.GamepadInputManager
import com.antigravity.mobile.scanner.QrScannerScreen
import com.antigravity.mobile.ui.AppTab
import com.antigravity.mobile.ui.MainViewModel
import com.antigravity.mobile.ui.UiEvent
import com.antigravity.mobile.ui.components.AddEditLinkDialog
import com.antigravity.mobile.ui.components.BridgeServerConfigDialog
import com.antigravity.mobile.ui.components.ImportBackupDialog
import com.antigravity.mobile.ui.components.IncomingLinkDialog
import com.antigravity.mobile.ui.components.InviteConfirmDialog
import com.antigravity.mobile.ui.components.InviteErrorDialog
import com.antigravity.mobile.ui.components.RemotePresetDialog
import com.antigravity.mobile.ui.screens.HomeScreen
import com.antigravity.mobile.ui.screens.RemoteControlTabScreen
import com.antigravity.mobile.ui.screens.RemoteDesktopScreen
import com.antigravity.mobile.ui.screens.SettingsScreen
import com.antigravity.mobile.ui.screens.SettingsSection
import com.antigravity.mobile.ui.theme.AntigravityTheme
import com.antigravity.mobile.util.ScreenOrientationMode
import java.io.File

class MainActivity : ComponentActivity() {

    private val viewModel: MainViewModel by viewModels {
        MainViewModel.Factory(applicationContext)
    }

    private lateinit var gamepadManager: GamepadInputManager
    private var hasHandledAutoLaunch = false
    private var pendingInstallApkPath: String? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        gamepadManager = GamepadInputManager(applicationContext)
        gamepadManager.startListening()
        hasHandledAutoLaunch = savedInstanceState?.getBoolean(KEY_HANDLED_AUTO_LAUNCH, false) ?: false

        val handledExplicitIntent = handleIncomingIntent(intent)
        if (!handledExplicitIntent && !hasHandledAutoLaunch) {
            hasHandledAutoLaunch = true
            viewModel.maybeAutoLaunchOnColdStart { target ->
                viewModel.performLaunch(
                    activityContext = this,
                    url = target.url,
                    isSystemDarkTheme = isSystemDarkTheme()
                )
            }
        }

        setContent {
            val state by viewModel.uiState.collectAsStateWithLifecycle()
            val snackbarHostState = remember { SnackbarHostState() }
            val displayState = state.displayState

            // Sync immersive fullscreen with Android system bars
            LaunchedEffect(displayState.isImmersiveFullscreen) {
                applyImmersiveFullscreen(displayState.isImmersiveFullscreen)
            }

            // Sync requested orientation (Auto / Landscape / Portrait)
            LaunchedEffect(displayState.orientationMode) {
                requestedOrientation = when (displayState.orientationMode) {
                    ScreenOrientationMode.AUTO -> ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
                    ScreenOrientationMode.LANDSCAPE -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
                    ScreenOrientationMode.PORTRAIT -> ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
                }
            }

            LaunchedEffect(Unit) {
                viewModel.events.collect { event ->
                    when (event) {
                        is UiEvent.Snackbar -> {
                            snackbarHostState.showSnackbar(event.message)
                        }
                        is UiEvent.LaunchUrl -> {
                            viewModel.performLaunch(
                                activityContext = this@MainActivity,
                                url = event.url,
                                isSystemDarkTheme = isSystemDarkTheme()
                            )
                        }
                        is UiEvent.CopyText -> {
                            copyToClipboard(event.label, event.text)
                            snackbarHostState.showSnackbar("已复制：${event.label}")
                        }
                        is UiEvent.ShareText -> {
                            val sendIntent = Intent(Intent.ACTION_SEND).apply {
                                type = "text/plain"
                                putExtra(Intent.EXTRA_TEXT, event.text)
                            }
                            startActivity(Intent.createChooser(sendIntent, "分享 Antigravity 链接"))
                        }
                        is UiEvent.InstallApk -> {
                            launchApkInstaller(event.filePath) { hint ->
                                snackbarHostState.showSnackbar(hint)
                            }
                        }
                    }
                }
            }

            AntigravityTheme(themeMode = state.settings.themeMode) {
                Box(modifier = Modifier.fillMaxSize()) {
                    var activeSettingsSection by rememberSaveable { mutableStateOf<SettingsSection?>(null) }

                    LaunchedEffect(state.currentTab) {
                        if (state.currentTab != AppTab.SETTINGS) {
                            activeSettingsSection = null
                        }
                    }

                    val hideBottomBar = state.isScannerOpen ||
                        displayState.isRemoteDesktopOpen ||
                        displayState.isImmersiveFullscreen ||
                        (state.currentTab == AppTab.SETTINGS && activeSettingsSection != null)

                    Scaffold(
                        snackbarHost = { SnackbarHost(hostState = snackbarHostState) },
                        bottomBar = {
                            if (!hideBottomBar) {
                                NavigationBar {
                                    NavigationBarItem(
                                        selected = state.currentTab == AppTab.PORTAL,
                                        onClick = { viewModel.selectTab(AppTab.PORTAL) },
                                        icon = { Icon(Icons.Rounded.Hub, contentDescription = "官方入口") },
                                        label = { Text("官方入口") }
                                    )
                                    NavigationBarItem(
                                        selected = state.currentTab == AppTab.REMOTE,
                                        onClick = { viewModel.selectTab(AppTab.REMOTE) },
                                        icon = { Icon(Icons.Rounded.DesktopWindows, contentDescription = "远程控制") },
                                        label = { Text("远程控制") }
                                    )
                                    NavigationBarItem(
                                        selected = state.currentTab == AppTab.SETTINGS,
                                        onClick = {
                                            activeSettingsSection = null
                                            viewModel.selectTab(AppTab.SETTINGS)
                                        },
                                        icon = { Icon(Icons.Rounded.Settings, contentDescription = "设置") },
                                        label = { Text("设置") }
                                    )
                                }
                            }
                        }
                    ) { innerPadding ->
                        Box(
                            modifier = Modifier
                                .fillMaxSize()
                                .padding(innerPadding)
                        ) {
                            when (state.currentTab) {
                                AppTab.PORTAL -> HomeScreen(
                                    state = state,
                                    onConnect = { viewModel.connectLink(it) },
                                    onOpenRemoteDesktop = { viewModel.openRemoteDesktop() },
                                    onOpenScanner = { viewModel.openScanner() },
                                    onPasteFromClipboard = {
                                        viewModel.handleClipboardText(readClipboardText())
                                    },
                                    onOpenAddDialog = { viewModel.openAddLinkDialog() },
                                    onSearchChange = { viewModel.updateSearchQuery(it) },
                                    onPinLink = { viewModel.setPinned(it) },
                                    onEditLink = { viewModel.openEditLinkDialog(it) },
                                    onCopyLink = { viewModel.copyLink(it) },
                                    onShareLink = { viewModel.shareLink(it) },
                                    onDeleteLink = { viewModel.deleteLink(it) }
                                )

                                AppTab.REMOTE -> RemoteControlTabScreen(
                                    state = state,
                                    onOpenRemoteDesktop = { preset -> viewModel.openRemoteDesktop(preset) },
                                    onSelectPreset = { viewModel.selectRemotePreset(it) },
                                    onAddPreset = { viewModel.openAddRemotePresetDialog() },
                                    onEditPreset = { viewModel.openEditRemotePresetDialog(it) },
                                    onDeletePreset = { viewModel.deleteRemotePreset(it) },
                                    onSyncRemoteInfo = { viewModel.fetchRemoteDesktopProfileFromBridge(silent = false) },
                                    onScanBridgeQr = { viewModel.openScanner() },
                                    onOpenBridgeConfig = { viewModel.openBridgeConfigDialog() },
                                    onAutoLandscapeChange = { viewModel.updateRemoteDesktopAutoLandscape(it) }
                                )

                                AppTab.SETTINGS -> SettingsScreen(
                                    state = state,
                                    activeSection = activeSettingsSection,
                                    onSelectSection = { section ->
                                        activeSettingsSection = section
                                        if (section == SettingsSection.APP_UPDATE &&
                                            !state.appUpdateState.hasCheckedOnce &&
                                            state.bridgeState.bridgeConfig.isConfigured
                                        ) {
                                            viewModel.checkForAppUpdate(silent = false)
                                        }
                                    },
                                    onNavigateBackFromSection = { activeSettingsSection = null },
                                    onOpenBridgeConfig = { viewModel.openBridgeConfigDialog() },
                                    onScanBridgeQr = { viewModel.openScanner() },
                                    onRefreshBridge = { viewModel.refreshBridge() },
                                    onOpenRemoteDesktop = { viewModel.openRemoteDesktop() },
                                    onRemoteDesktopAutoLandscapeChange = { viewModel.updateRemoteDesktopAutoLandscape(it) },
                                    onAutoLaunchChange = { viewModel.updateAutoLaunchOnStart(it) },
                                    onAutoOpenAfterScanChange = { viewModel.updateAutoOpenAfterScan(it) },
                                    onHideUrlBarChange = { viewModel.updateHideUrlBarOnScroll(it) },
                                    onShowShareChange = { viewModel.updateShowShareInCustomTab(it) },
                                    onThemeModeChange = { viewModel.updateThemeMode(it) },
                                    onPreferredBrowserChange = { viewModel.updatePreferredBrowser(it) },
                                    onCheckAppUpdate = { viewModel.checkForAppUpdate(silent = false) },
                                    onDownloadAndInstallUpdate = {
                                        viewModel.downloadAndInstallAppUpdate(cacheDir)
                                    },
                                    onInstallDownloadedApk = { viewModel.installDownloadedApk() },
                                    onExportBackup = { viewModel.exportBackupToClipboard() },
                                    onOpenImportDialog = { viewModel.openBackupDialog() },
                                    onResetOfficialDefault = { viewModel.resetOfficialDefault() }
                                )
                            }
                        }
                    }

                    if (displayState.isRemoteDesktopOpen) {
                        RemoteDesktopScreen(
                            initialProfileJson = displayState.remoteInitialProfileJson,
                            pushedProfileJson = displayState.remotePushedProfileJson,
                            gamepadManager = gamepadManager,
                            onProfilePushedConsumed = { viewModel.consumePushedRemoteProfile() },
                            onSetFullscreen = { viewModel.setImmersiveFullscreen(it) },
                            onToggleOrientation = { viewModel.cycleOrientation() },
                            onRequestAutoFill = { viewModel.fetchRemoteDesktopProfileFromBridge(silent = false) },
                            onExit = { viewModel.closeRemoteDesktop() }
                        )
                    }

                    if (state.isScannerOpen) {
                        QrScannerScreen(
                            onQrScanned = { viewModel.handleQrScanResult(it) },
                            onMessage = { viewModel.postMessage(it) },
                            onClose = { viewModel.closeScanner() }
                        )
                    }

                    if (state.isAddDialogOpen) {
                        AddEditLinkDialog(
                            editingItem = state.editingLink,
                            initialUrl = state.addDialogPrefillUrl,
                            onDismiss = { viewModel.dismissLinkDialog() },
                            onSave = { id, name, url, note, pin, openNow ->
                                viewModel.saveLink(id, name, url, note, pin, openNow)
                            }
                        )
                    }

                    state.pendingIncomingLink?.let { incoming ->
                        IncomingLinkDialog(
                            pending = incoming,
                            onDismiss = { viewModel.dismissIncomingLink() },
                            onOpenOnly = { viewModel.openIncomingOnly(incoming) },
                            onSaveAndOpen = { name, pin ->
                                viewModel.saveAndOpenIncoming(incoming, name, pin)
                            }
                        )
                    }

                    state.pendingLiteDeskInvite?.let { pendingInvite ->
                        InviteConfirmDialog(
                            invite = pendingInvite.invite,
                            sourceLabel = pendingInvite.sourceLabel,
                            onDismiss = { viewModel.dismissLiteDeskInvite() },
                            onConfirm = { viewModel.confirmConnectLiteDeskInvite(pendingInvite) }
                        )
                    }

                    state.pendingInviteError?.let { err ->
                        InviteErrorDialog(
                            title = err.title,
                            detail = err.detail,
                            onDismiss = { viewModel.dismissInviteError() }
                        )
                    }

                    if (state.isBackupDialogOpen) {
                        ImportBackupDialog(
                            onDismiss = { viewModel.dismissBackupDialog() },
                            onImport = { viewModel.importBackupJson(it) }
                        )
                    }

                    if (state.bridgeState.isBridgeConfigDialogOpen) {
                        BridgeServerConfigDialog(
                            current = state.bridgeState.bridgeConfig,
                            onDismiss = { viewModel.dismissBridgeConfigDialog() },
                            onScanQr = { viewModel.openScanner() },
                            onDisconnect = { viewModel.disconnectBridge() },
                            onSaveAndConnect = { url, token, name ->
                                viewModel.saveBridgeConfig(url, token, name)
                            }
                        )
                    }

                    if (state.isRemotePresetDialogOpen) {
                        val bridgeRemote = state.bridgeState.remoteInfo
                        val defaultServerHint = bridgeRemote?.serverUrl
                            ?.ifBlank { bridgeRemote.publicServerUrl }
                            ?: state.remotePresets.firstOrNull { it.isBridgeSynced }?.serverUrl
                            ?: ""
                        RemotePresetDialog(
                            editing = state.editingRemotePreset,
                            defaultServerHint = defaultServerHint,
                            onDismiss = { viewModel.dismissRemotePresetDialog() },
                            onSave = { id, name, deviceId, password, serverUrl, serverToken, certFp, insecureTls, qualityPreset, targetFps, autoAdapt ->
                                viewModel.saveRemotePreset(
                                    id = id,
                                    name = name,
                                    deviceId = deviceId,
                                    password = password,
                                    serverUrl = serverUrl,
                                    serverToken = serverToken,
                                    certFingerprint = certFp,
                                    insecureTls = insecureTls,
                                    qualityPreset = qualityPreset,
                                    targetFps = targetFps,
                                    autoAdapt = autoAdapt
                                )
                            }
                        )
                    }
                }
            }
        }
    }

    private fun applyImmersiveFullscreen(enabled: Boolean) {
        val controller = WindowCompat.getInsetsController(window, window.decorView)
        controller.systemBarsBehavior =
            WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        if (enabled) {
            controller.hide(WindowInsetsCompat.Type.systemBars())
        } else {
            controller.show(WindowInsetsCompat.Type.systemBars())
        }
    }

    override fun onStart() {
        super.onStart()
        viewModel.warmupBrowser()
        if (viewModel.uiState.value.bridgeState.bridgeConfig.isConfigured) {
            viewModel.refreshBridge()
            if (!viewModel.uiState.value.appUpdateState.hasCheckedOnce) {
                viewModel.checkForAppUpdate(silent = true)
            }
        }
    }

    override fun onResume() {
        super.onResume()
        val pending = pendingInstallApkPath
        if (pending != null &&
            (Build.VERSION.SDK_INT < Build.VERSION_CODES.O || packageManager.canRequestPackageInstalls())
        ) {
            pendingInstallApkPath = null
            launchApkInstallerImmediate(pending)
        }
    }

    private suspend fun launchApkInstaller(
        filePath: String,
        onShowHint: suspend (String) -> Unit
    ) {
        val file = File(filePath)
        if (!file.exists()) {
            onShowHint("安装包文件不存在，请重新下载")
            return
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !packageManager.canRequestPackageInstalls()) {
            pendingInstallApkPath = filePath
            onShowHint("请开启「允许来自此来源的应用」，开启后返回将自动继续安装")
            val permIntent = Intent(
                Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                Uri.parse("package:$packageName")
            )
            runCatching { startActivity(permIntent) }
            return
        }
        launchApkInstallerImmediate(filePath)
    }

    private fun launchApkInstallerImmediate(filePath: String) {
        val file = File(filePath)
        if (!file.exists()) return
        val contentUri = FileProvider.getUriForFile(
            this,
            "${BuildConfig.APPLICATION_ID}.fileprovider",
            file
        )
        val installIntent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(contentUri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        runCatching { startActivity(installIntent) }
            .onFailure { err ->
                viewModel.postMessage("无法唤起系统安装器：${err.message}")
            }
    }

    override fun onStop() {
        super.onStop()
        viewModel.releaseBrowser()
    }

    override fun onDestroy() {
        if (::gamepadManager.isInitialized) {
            gamepadManager.stopListening()
        }
        super.onDestroy()
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (::gamepadManager.isInitialized && gamepadManager.handleKeyEvent(event)) {
            return true
        }
        return super.dispatchKeyEvent(event)
    }

    override fun dispatchGenericMotionEvent(ev: MotionEvent): Boolean {
        if (::gamepadManager.isInitialized && gamepadManager.handleMotionEvent(ev)) {
            return true
        }
        return super.dispatchGenericMotionEvent(ev)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleIncomingIntent(intent)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putBoolean(KEY_HANDLED_AUTO_LAUNCH, hasHandledAutoLaunch)
    }

    private fun handleIncomingIntent(intent: Intent?): Boolean {
        if (intent == null) return false
        return when (intent.action) {
            ACTION_QUICK_CONNECT -> {
                viewModel.connectDefaultLink()
                true
            }
            ACTION_SCAN_QR -> {
                viewModel.openScanner()
                true
            }
            Intent.ACTION_SEND -> {
                val sharedText = intent.getStringExtra(Intent.EXTRA_TEXT)
                if (!sharedText.isNullOrBlank()) {
                    viewModel.handleIncomingExternalText(sharedText, "系统分享")
                    true
                } else {
                    false
                }
            }
            Intent.ACTION_VIEW -> {
                val dataUrl = intent.dataString
                if (!dataUrl.isNullOrBlank()) {
                    viewModel.handleIncomingExternalText(dataUrl, "外部链接")
                    true
                } else {
                    false
                }
            }
            else -> false
        }
    }

    private fun isSystemDarkTheme(): Boolean {
        val uiMode = resources.configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK
        return uiMode == Configuration.UI_MODE_NIGHT_YES
    }

    private fun readClipboardText(): String? {
        val cm = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return null
        val clip = cm.primaryClip ?: return null
        if (clip.itemCount == 0) return null
        return clip.getItemAt(0).coerceToText(this)?.toString()
    }

    private fun copyToClipboard(label: String, text: String) {
        val cm = getSystemService(Context.CLIPBOARD_SERVICE) as? ClipboardManager ?: return
        cm.setPrimaryClip(ClipData.newPlainText(label, text))
    }

    companion object {
        const val ACTION_QUICK_CONNECT = "com.antigravity.mobile.ACTION_QUICK_CONNECT"
        const val ACTION_SCAN_QR = "com.antigravity.mobile.ACTION_SCAN_QR"
        private const val KEY_HANDLED_AUTO_LAUNCH = "handled_auto_launch"
    }
}
