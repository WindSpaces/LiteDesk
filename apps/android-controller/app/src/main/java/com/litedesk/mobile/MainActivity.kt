package com.litedesk.mobile

import android.Manifest
import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.media.projection.MediaProjectionManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.Settings
import android.view.KeyEvent
import android.view.MotionEvent
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ScreenShare
import androidx.compose.material.icons.rounded.DesktopWindows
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
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import com.litedesk.mobile.gamepad.GamepadInputManager
import com.litedesk.mobile.model.ScreenOrientationMode
import com.litedesk.mobile.scanner.QrScannerScreen
import com.litedesk.mobile.ui.LiteDeskTab
import com.litedesk.mobile.ui.LiteDeskUiEvent
import com.litedesk.mobile.ui.LiteDeskViewModel
import com.litedesk.mobile.ui.components.HostInviteQrDialog
import com.litedesk.mobile.ui.components.InviteConfirmDialog
import com.litedesk.mobile.ui.components.InviteErrorDialog
import com.litedesk.mobile.ui.components.TargetPresetDialog
import com.litedesk.mobile.ui.screens.ControllerScreen
import com.litedesk.mobile.ui.screens.HostScreen
import com.litedesk.mobile.ui.screens.RemoteDesktopScreen
import com.litedesk.mobile.ui.screens.SettingsScreen
import com.litedesk.mobile.ui.theme.LiteDeskTheme
import java.io.File

class MainActivity : ComponentActivity() {

    private lateinit var gamepadManager: GamepadInputManager
    private var pendingInstallApkPath: String? = null

    private val viewModel: LiteDeskViewModel by viewModels {
        LiteDeskViewModel.Factory(applicationContext, gamepadManager.connectedPads)
    }

    private val mediaProjectionLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult()
    ) { result ->
        if (result.resultCode == Activity.RESULT_OK && result.data != null) {
            viewModel.startAndroidHost(this, result.resultCode, result.data!!)
        } else {
            viewModel.postToast("未授予屏幕共享权限，已取消开启")
        }
    }

    private val notifPermLauncher = registerForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) {
        launchMediaProjectionPrompt()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        gamepadManager = GamepadInputManager(applicationContext)
        gamepadManager.startListening()

        handleIncomingIntent(intent)

        setContent {
            val state by viewModel.uiState.collectAsStateWithLifecycle()
            val snackbarHostState = remember { SnackbarHostState() }
            val remote = state.remoteSession

            LaunchedEffect(remote.isFullscreen) {
                applyImmersiveFullscreen(remote.isFullscreen)
            }

            LaunchedEffect(remote.orientationMode) {
                requestedOrientation = when (remote.orientationMode) {
                    ScreenOrientationMode.AUTO -> ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
                    ScreenOrientationMode.LANDSCAPE -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
                    ScreenOrientationMode.PORTRAIT -> ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
                }
            }

            LaunchedEffect(Unit) {
                viewModel.events.collect { ev ->
                    when (ev) {
                        is LiteDeskUiEvent.Snackbar -> snackbarHostState.showSnackbar(ev.message)
                        is LiteDeskUiEvent.CopyText -> {
                            copyToClipboard(ev.label, ev.text)
                            snackbarHostState.showSnackbar("已复制：${ev.label}")
                        }
                        is LiteDeskUiEvent.ShareText -> {
                            val send = Intent(Intent.ACTION_SEND).apply {
                                type = "text/plain"
                                putExtra(Intent.EXTRA_TEXT, ev.text)
                            }
                            startActivity(Intent.createChooser(send, "分享 LiteDesk 邀请"))
                        }
                        is LiteDeskUiEvent.InstallApk -> {
                            launchApkInstaller(ev.filePath) { hint ->
                                snackbarHostState.showSnackbar(hint)
                            }
                        }
                    }
                }
            }

            LiteDeskTheme {
                Box(modifier = Modifier.fillMaxSize()) {
                    val hideBottom = remote.isOpen || state.isScannerOpen || remote.isFullscreen
                    Scaffold(
                        snackbarHost = { SnackbarHost(snackbarHostState) },
                        bottomBar = {
                            if (!hideBottom) {
                                NavigationBar {
                                    NavigationBarItem(
                                        selected = state.tab == LiteDeskTab.CONTROLLER,
                                        onClick = { viewModel.selectTab(LiteDeskTab.CONTROLLER) },
                                        icon = { Icon(Icons.Rounded.DesktopWindows, contentDescription = null) },
                                        label = { Text("远程控制") }
                                    )
                                    NavigationBarItem(
                                        selected = state.tab == LiteDeskTab.HOST,
                                        onClick = { viewModel.selectTab(LiteDeskTab.HOST) },
                                        icon = { Icon(Icons.AutoMirrored.Rounded.ScreenShare, contentDescription = null) },
                                        label = { Text("共享本机") }
                                    )
                                    NavigationBarItem(
                                        selected = state.tab == LiteDeskTab.SETTINGS,
                                        onClick = { viewModel.selectTab(LiteDeskTab.SETTINGS) },
                                        icon = { Icon(Icons.Rounded.Settings, contentDescription = null) },
                                        label = { Text("设置") }
                                    )
                                }
                            }
                        }
                    ) { innerPadding ->
                        Box(modifier = Modifier.fillMaxSize().padding(innerPadding)) {
                            when (state.tab) {
                                LiteDeskTab.CONTROLLER -> ControllerScreen(
                                    state = state,
                                    onScanQr = { viewModel.openScanner() },
                                    onPasteInvite = {
                                        viewModel.handleIncomingInviteText(readClipboardText(), "剪贴板粘贴")
                                    },
                                    onAddPreset = { viewModel.openAddPreset() },
                                    onEditPreset = { viewModel.openEditPreset(it) },
                                    onDeletePreset = { viewModel.deletePreset(it) },
                                    onConnectPreset = { viewModel.connectPreset(it) },
                                    onOpenUpdateCheck = {
                                        viewModel.selectTab(LiteDeskTab.SETTINGS)
                                        viewModel.checkForUpdate(silent = false)
                                    }
                                )

                                LiteDeskTab.HOST -> HostScreen(
                                    state = state,
                                    onOpenAccessibilitySettings = {
                                        runCatching {
                                            startActivity(Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS))
                                        }
                                    },
                                    onRequestStartHost = { requestStartHostFlow() },
                                    onStopHost = { viewModel.stopAndroidHost(this@MainActivity) },
                                    onSaveHostConfig = { viewModel.saveHostConfig(it) },
                                    onRegeneratePassword = { viewModel.regenerateHostPassword() },
                                    onCreateInviteQr = { viewModel.createAndShowHostInvite(it) },
                                    onApprovePending = { sid, role -> viewModel.approveHostPending(sid, role) },
                                    onRejectPending = { sid -> viewModel.rejectHostPending(sid) },
                                    onToggleInputPaused = { viewModel.setHostInputPaused(it) },
                                    onKickSession = { viewModel.kickHostSession(it) },
                                    onKickAll = { viewModel.kickAllHostSessions() },
                                    onCopyText = { lbl, txt -> viewModel.copyText(lbl, txt) }
                                )

                                LiteDeskTab.SETTINGS -> SettingsScreen(
                                    state = state,
                                    onSaveSettings = { viewModel.saveAppSettings(it) },
                                    onCheckUpdate = { viewModel.checkForUpdate(silent = false) },
                                    onDownloadAndInstall = { viewModel.downloadAndInstallUpdate(cacheDir) },
                                    onInstallDownloaded = { viewModel.installDownloadedApk() }
                                )
                            }
                        }
                    }

                    if (remote.isOpen) {
                        RemoteDesktopScreen(
                            initialProfileJson = remote.initialProfileJson,
                            pushedProfileJson = remote.pushedProfileJson,
                            gamepadManager = gamepadManager,
                            onProfilePushedConsumed = { viewModel.consumePushedProfile() },
                            onSetFullscreen = { viewModel.setFullscreen(it) },
                            onToggleOrientation = { viewModel.cycleOrientation() },
                            onExit = { viewModel.closeRemoteView() }
                        )
                    }

                    if (state.isScannerOpen) {
                        QrScannerScreen(
                            onQrScanned = { viewModel.handleIncomingInviteText(it, "二维码扫描") },
                            onClose = { viewModel.closeScanner() }
                        )
                    }

                    if (state.isPresetDialogOpen) {
                        TargetPresetDialog(
                            editing = state.editingPreset,
                            defaultServerHint = state.settings.defaultServerUrl,
                            onDismiss = { viewModel.dismissPresetDialog() },
                            onSave = { viewModel.savePreset(it) }
                        )
                    }

                    state.pendingInvite?.let { modal ->
                        InviteConfirmDialog(
                            invite = modal.invite,
                            sourceLabel = modal.sourceLabel,
                            onDismiss = { viewModel.dismissPendingInvite() },
                            onConfirm = { viewModel.confirmConnectInvite(modal) }
                        )
                    }

                    state.pendingInviteError?.let { err ->
                        InviteErrorDialog(
                            title = err.title,
                            detail = err.detail,
                            onDismiss = { viewModel.dismissInviteError() }
                        )
                    }

                    state.showHostQrUri?.let { uri ->
                        HostInviteQrDialog(
                            inviteUri = uri,
                            onCopy = { viewModel.copyText("手机被控邀请链接", uri) },
                            onShare = { viewModel.shareText(uri) },
                            onDismiss = { viewModel.dismissHostQr() }
                        )
                    }
                }
            }
        }
    }

    override fun onStart() {
        super.onStart()
        if (!viewModel.uiState.value.updateState.hasCheckedOnce) {
            viewModel.checkForUpdate(silent = true)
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

    private suspend fun launchApkInstaller(filePath: String, onHint: suspend (String) -> Unit) {
        val file = File(filePath)
        if (!file.exists()) {
            onHint("安装包文件不存在，请重新下载")
            return
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !packageManager.canRequestPackageInstalls()) {
            pendingInstallApkPath = filePath
            onHint("请开启「允许来自此来源的应用」，开启后返回将自动继续安装")
            runCatching {
                startActivity(
                    Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:$packageName"))
                )
            }
            return
        }
        launchApkInstallerImmediate(filePath)
    }

    private fun launchApkInstallerImmediate(filePath: String) {
        val file = File(filePath)
        if (!file.exists()) return
        val contentUri = FileProvider.getUriForFile(this, "${BuildConfig.APPLICATION_ID}.fileprovider", file)
        val installIntent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(contentUri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        runCatching { startActivity(installIntent) }
            .onFailure { err -> viewModel.postToast("无法唤起系统安装器：${err.message}") }
    }

    override fun onDestroy() {
        if (::gamepadManager.isInitialized) {
            gamepadManager.stopListening()
        }
        super.onDestroy()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        handleIncomingIntent(intent)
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

    private fun handleIncomingIntent(intent: Intent?) {
        if (intent == null) return
        when (intent.action) {
            Intent.ACTION_VIEW -> {
                intent.dataString?.takeIf { it.isNotBlank() }?.let {
                    viewModel.handleIncomingInviteText(it, "系统深链接")
                }
            }
            Intent.ACTION_SEND -> {
                intent.getStringExtra(Intent.EXTRA_TEXT)?.takeIf { it.isNotBlank() }?.let {
                    viewModel.handleIncomingInviteText(it, "系统分享")
                }
            }
        }
    }

    private fun requestStartHostFlow() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) !=
            PackageManager.PERMISSION_GRANTED
        ) {
            notifPermLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
            return
        }
        launchMediaProjectionPrompt()
    }

    private fun launchMediaProjectionPrompt() {
        val mpm = getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
        mediaProjectionLauncher.launch(mpm.createScreenCaptureIntent())
    }

    private fun applyImmersiveFullscreen(enabled: Boolean) {
        val ctrl = WindowCompat.getInsetsController(window, window.decorView)
        ctrl.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        if (enabled) ctrl.hide(WindowInsetsCompat.Type.systemBars())
        else ctrl.show(WindowInsetsCompat.Type.systemBars())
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
}
