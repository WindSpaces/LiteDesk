package com.antigravity.mobile.ui.screens

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.rounded.ArrowBack
import androidx.compose.material.icons.automirrored.rounded.KeyboardArrowRight
import androidx.compose.material.icons.rounded.Backup
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.DesktopWindows
import androidx.compose.material.icons.rounded.Dns
import androidx.compose.material.icons.rounded.Download
import androidx.compose.material.icons.rounded.Info
import androidx.compose.material.icons.rounded.Palette
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material.icons.rounded.RadioButtonUnchecked
import androidx.compose.material.icons.rounded.Restore
import androidx.compose.material.icons.rounded.SystemUpdate
import androidx.compose.material.icons.rounded.Tune
import androidx.compose.material.icons.rounded.Upload
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.antigravity.mobile.BuildConfig
import com.antigravity.mobile.model.ThemeMode
import com.antigravity.mobile.ui.MainUiState
import com.antigravity.mobile.ui.theme.ElectricIndigo
import com.antigravity.mobile.ui.theme.EmeraldOk
import com.antigravity.mobile.ui.theme.LuminousCyan
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

enum class SettingsSection(val title: String) {
    BRIDGE("电脑桥接服务"),
    REMOTE_DESKTOP("远程控制电脑"),
    EXPERIENCE("连接与浏览体验"),
    BROWSER_THEME("浏览器内核与外观"),
    APP_UPDATE("检查更新"),
    DATA_BACKUP("数据备份与关于")
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun SettingsScreen(
    state: MainUiState,
    activeSection: SettingsSection?,
    onSelectSection: (SettingsSection) -> Unit,
    onNavigateBackFromSection: () -> Unit,
    onOpenBridgeConfig: () -> Unit,
    onScanBridgeQr: () -> Unit,
    onRefreshBridge: () -> Unit,
    onOpenRemoteDesktop: () -> Unit,
    onRemoteDesktopAutoLandscapeChange: (Boolean) -> Unit,
    onAutoLaunchChange: (Boolean) -> Unit,
    onAutoOpenAfterScanChange: (Boolean) -> Unit,
    onHideUrlBarChange: (Boolean) -> Unit,
    onShowShareChange: (Boolean) -> Unit,
    onThemeModeChange: (ThemeMode) -> Unit,
    onPreferredBrowserChange: (String?) -> Unit,
    onCheckAppUpdate: () -> Unit,
    onDownloadAndInstallUpdate: () -> Unit,
    onInstallDownloadedApk: () -> Unit,
    onExportBackup: () -> Unit,
    onOpenImportDialog: () -> Unit,
    onResetOfficialDefault: () -> Unit
) {
    if (activeSection == null) {
        SettingsDirectoryHome(
            state = state,
            onSelectSection = onSelectSection
        )
        return
    }

    BackHandler(onBack = onNavigateBackFromSection)

    Column(modifier = Modifier.fillMaxSize()) {
        TopAppBar(
            title = {
                Text(
                    text = activeSection.title,
                    style = MaterialTheme.typography.titleMedium,
                    fontWeight = FontWeight.SemiBold
                )
            },
            navigationIcon = {
                IconButton(onClick = onNavigateBackFromSection) {
                    Icon(
                        imageVector = Icons.AutoMirrored.Rounded.ArrowBack,
                        contentDescription = "返回设置列表"
                    )
                }
            },
            colors = TopAppBarDefaults.topAppBarColors(
                containerColor = MaterialTheme.colorScheme.background
            ),
            windowInsets = WindowInsets(0, 0, 0, 0)
        )

        LazyColumn(
            modifier = Modifier.fillMaxSize(),
            contentPadding = PaddingValues(horizontal = 16.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp)
        ) {
            when (activeSection) {
                SettingsSection.BRIDGE -> {
                    item {
                        SettingsGroupCard(title = "云服务器与电脑桥接 (agy-bridge)") {
                            val cfg = state.bridgeState.bridgeConfig
                            val info = state.bridgeState.serverInfo
                            val remote = state.bridgeState.remoteInfo
                            Text(
                                text = if (cfg.isConfigured) {
                                    val hostName = info?.hostname?.ifBlank { cfg.serverName } ?: cfg.serverName.ifBlank { "未验证" }
                                    val remoteStatus = when {
                                        remote?.hostRunning == true -> "远程控制在线"
                                        remote != null -> "远程被控端未运行"
                                        state.bridgeState.connectionError != null -> state.bridgeState.connectionError
                                        info?.ok == true -> "桥接已连接"
                                        else -> "待检测"
                                    }
                                    "当前地址：${cfg.serverUrl}\n主机：$hostName · $remoteStatus"
                                } else {
                                    "尚未配对电脑端桥接服务。在电脑打开 Antigravity（内置 Mobile Tunnel 插件）后，扫码或手动填写地址与令牌，即可自动同步远程桌面配置并支持应用在线检查更新。"
                                },
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant
                            )
                            Spacer(modifier = Modifier.height(12.dp))
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(8.dp)
                            ) {
                                OutlinedButton(
                                    onClick = onScanBridgeQr,
                                    shape = RoundedCornerShape(12.dp),
                                    modifier = Modifier.weight(1f)
                                ) {
                                    Icon(Icons.Rounded.QrCodeScanner, contentDescription = null, modifier = Modifier.size(16.dp))
                                    Spacer(modifier = Modifier.width(6.dp))
                                    Text("扫码配对")
                                }
                                OutlinedButton(
                                    onClick = onOpenBridgeConfig,
                                    shape = RoundedCornerShape(12.dp),
                                    modifier = Modifier.weight(1f)
                                ) {
                                    Icon(Icons.Rounded.Dns, contentDescription = null, modifier = Modifier.size(16.dp))
                                    Spacer(modifier = Modifier.width(6.dp))
                                    Text("地址与令牌")
                                }
                            }
                            if (cfg.isConfigured) {
                                Spacer(modifier = Modifier.height(8.dp))
                                OutlinedButton(
                                    onClick = onRefreshBridge,
                                    shape = RoundedCornerShape(12.dp),
                                    modifier = Modifier.fillMaxWidth()
                                ) {
                                    Text("刷新服务器与远程控制状态")
                                }
                            }
                        }
                    }
                }

                SettingsSection.REMOTE_DESKTOP -> {
                    item {
                        SettingsGroupCard(title = "远程控制电脑 · LiteDesk WebRTC 引擎") {
                            Text(
                                text = "内置 LiteDesk 高帧率远程桌面客户端（H.264 硬件编码 + Opus 音频 + 二进制低延迟键鼠 + 中文输入法），支持从电脑端桥接服务一键同步连接地址、设备 ID、密码与 TLS 证书指纹。",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant
                            )
                            Spacer(modifier = Modifier.height(6.dp))
                            SettingToggleRow(
                                title = "进入远程控制时自动横屏全屏",
                                subtitle = "以 16:9 横屏沉浸模式查看电脑画面，退出后自动恢复竖屏/系统旋转",
                                checked = state.settings.remoteDesktopAutoLandscape,
                                onCheckedChange = onRemoteDesktopAutoLandscapeChange
                            )
                            Spacer(modifier = Modifier.height(8.dp))
                            OutlinedButton(
                                onClick = onOpenRemoteDesktop,
                                shape = RoundedCornerShape(12.dp),
                                modifier = Modifier.fillMaxWidth()
                            ) {
                                Icon(Icons.Rounded.DesktopWindows, contentDescription = null, modifier = Modifier.size(16.dp))
                                Spacer(modifier = Modifier.width(6.dp))
                                Text("立即打开远程控制电脑")
                            }
                        }
                    }
                }

                SettingsSection.EXPERIENCE -> {
                    item {
                        SettingsGroupCard(title = "连接与浏览体验") {
                            SettingToggleRow(
                                title = "启动时自动直连默认入口",
                                subtitle = "点击桌面图标直接拉起置顶的 Antigravity 链接；按返回键回到首页",
                                checked = state.settings.autoLaunchOnStart,
                                onCheckedChange = onAutoLaunchChange
                            )
                            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                            SettingToggleRow(
                                title = "扫码后自动保存并打开",
                                subtitle = "关闭后，扫码结果会先弹出确认框方便修改设备名称",
                                checked = state.settings.autoOpenAfterScan,
                                onCheckedChange = onAutoOpenAfterScanChange
                            )
                            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                            SettingToggleRow(
                                title = "滚动时自动隐藏地址栏",
                                subtitle = "在网页向下滚动时收起顶部工具栏，获得近全屏沉浸体验",
                                checked = state.settings.hideUrlBarOnScroll,
                                onCheckedChange = onHideUrlBarChange
                            )
                            HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                            SettingToggleRow(
                                title = "在连接页顶部显示分享按钮",
                                subtitle = "方便快速复制或转发当前会话链接",
                                checked = state.settings.showShareInCustomTab,
                                onCheckedChange = onShowShareChange
                            )
                        }
                    }
                }

                SettingsSection.BROWSER_THEME -> {
                    item {
                        SettingsGroupCard(title = "浏览器内核（Chrome Custom Tabs）") {
                            Text(
                                text = "使用系统受信任 Custom Tabs 内核可复用 Google 账号登录态并避免 WebView 登录拦截，同时完整保留网页端流式对话、代码评审和文件上传能力。",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant,
                                modifier = Modifier.padding(bottom = 8.dp)
                            )

                            val selectedPkg = state.settings.preferredBrowserPackage
                            BrowserOptionRow(
                                title = "自动选择最佳内核（推荐）",
                                subtitle = state.engineStatus.activeBrowser?.let {
                                    "当前已选用：${it.displayName}"
                                } ?: "未检测到 Custom Tabs 内核，将回退到系统默认浏览器",
                                selected = selectedPkg == null,
                                onClick = { onPreferredBrowserChange(null) }
                            )

                            state.engineStatus.availableBrowsers.forEach { browser ->
                                HorizontalDivider(color = MaterialTheme.colorScheme.outlineVariant)
                                BrowserOptionRow(
                                    title = browser.displayName + if (browser.isRecommendedChrome) " · 推荐" else "",
                                    subtitle = browser.packageName,
                                    selected = selectedPkg == browser.packageName,
                                    onClick = { onPreferredBrowserChange(browser.packageName) }
                                )
                            }
                        }
                    }

                    item {
                        SettingsGroupCard(title = "外观主题") {
                            Text(
                                text = "同时同步设置主界面与连接页顶部工具栏的深浅色方案",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant
                            )
                            Spacer(modifier = Modifier.height(8.dp))
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(8.dp)
                            ) {
                                val modes = listOf(
                                    ThemeMode.DARK to "深色",
                                    ThemeMode.LIGHT to "浅色",
                                    ThemeMode.SYSTEM to "跟随系统"
                                )
                                modes.forEach { (mode, label) ->
                                    FilterChip(
                                        selected = state.settings.themeMode == mode,
                                        onClick = { onThemeModeChange(mode) },
                                        label = { Text(label) },
                                        modifier = Modifier.weight(1f)
                                    )
                                }
                            }
                        }
                    }
                }

                SettingsSection.APP_UPDATE -> {
                    item {
                        val upd = state.appUpdateState
                        val cfg = state.bridgeState.bridgeConfig
                        val remote = upd.latestInfo
                        val downloadedReady = !upd.downloadedApkPath.isNullOrBlank() &&
                            File(upd.downloadedApkPath).exists()

                        SettingsGroupCard(title = "云端应用更新（OTA）") {
                            Text(
                                text = "当前版本：v${BuildConfig.VERSION_NAME} (Build ${BuildConfig.VERSION_CODE})",
                                style = MaterialTheme.typography.titleSmall,
                                fontWeight = FontWeight.SemiBold
                            )
                            Spacer(modifier = Modifier.height(4.dp))
                            Text(
                                text = if (cfg.isConfigured) {
                                    "更新源：${cfg.serverUrl}/api/app/latest（已启用令牌鉴权与 SHA-256 校验）"
                                } else {
                                    "尚未配置云服务器 / 电脑桥接地址，请先在「电脑桥接服务」中扫码配对。"
                                },
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant
                            )

                            if (!cfg.isConfigured) {
                                Spacer(modifier = Modifier.height(12.dp))
                                OutlinedButton(
                                    onClick = onOpenBridgeConfig,
                                    shape = RoundedCornerShape(12.dp),
                                    modifier = Modifier.fillMaxWidth()
                                ) {
                                    Icon(Icons.Rounded.Dns, contentDescription = null, modifier = Modifier.size(16.dp))
                                    Spacer(modifier = Modifier.width(6.dp))
                                    Text("前往配置云服务器地址")
                                }
                            } else {
                                Spacer(modifier = Modifier.height(14.dp))

                                if (upd.hasUpdate && remote != null) {
                                    Card(
                                        shape = RoundedCornerShape(14.dp),
                                        colors = CardDefaults.cardColors(
                                            containerColor = ElectricIndigo.copy(alpha = 0.12f)
                                        ),
                                        border = BorderStroke(1.dp, ElectricIndigo.copy(alpha = 0.35f)),
                                        modifier = Modifier.fillMaxWidth()
                                    ) {
                                        Column(
                                            modifier = Modifier.padding(14.dp),
                                            verticalArrangement = Arrangement.spacedBy(6.dp)
                                        ) {
                                            Text(
                                                text = "发现新版本：v${remote.versionName} (Build ${remote.versionCode})",
                                                style = MaterialTheme.typography.titleSmall,
                                                fontWeight = FontWeight.Bold,
                                                color = ElectricIndigo
                                            )
                                            val sizeMb = String.format(Locale.US, "%.2f MB", remote.sizeBytes / (1024.0 * 1024.0))
                                            val pubDate = if (remote.publishedAt > 0L) {
                                                SimpleDateFormat("yyyy-MM-dd HH:mm", Locale.getDefault())
                                                    .format(Date(remote.publishedAt))
                                            } else {
                                                ""
                                            }
                                            Text(
                                                text = buildString {
                                                    append("安装包大小：$sizeMb")
                                                    if (pubDate.isNotEmpty()) append(" · 发布时间：$pubDate")
                                                },
                                                style = MaterialTheme.typography.labelSmall,
                                                color = MaterialTheme.colorScheme.onSurfaceVariant
                                            )
                                            if (remote.changelog.isNotBlank()) {
                                                Text(
                                                    text = remote.changelog,
                                                    style = MaterialTheme.typography.bodySmall,
                                                    color = MaterialTheme.colorScheme.onSurface
                                                )
                                            }
                                            if (remote.sha256.length >= 16) {
                                                Text(
                                                    text = "SHA-256: ${remote.sha256.take(16)}…",
                                                    style = MaterialTheme.typography.labelSmall,
                                                    color = MaterialTheme.colorScheme.onSurfaceVariant
                                                )
                                            }
                                        }
                                    }
                                    Spacer(modifier = Modifier.height(12.dp))
                                } else if (upd.hasCheckedOnce && upd.errorMessage == null && remote != null && remote.available) {
                                    Card(
                                        shape = RoundedCornerShape(14.dp),
                                        colors = CardDefaults.cardColors(
                                            containerColor = EmeraldOk.copy(alpha = 0.12f)
                                        ),
                                        border = BorderStroke(1.dp, EmeraldOk.copy(alpha = 0.35f)),
                                        modifier = Modifier.fillMaxWidth()
                                    ) {
                                        Row(
                                            modifier = Modifier.padding(12.dp),
                                            verticalAlignment = Alignment.CenterVertically
                                        ) {
                                            Icon(
                                                imageVector = Icons.Rounded.CheckCircle,
                                                contentDescription = null,
                                                tint = EmeraldOk,
                                                modifier = Modifier.size(18.dp)
                                            )
                                            Spacer(modifier = Modifier.width(8.dp))
                                            Text(
                                                text = "当前已是云端最新版本 (v${remote.versionName})",
                                                style = MaterialTheme.typography.bodySmall,
                                                fontWeight = FontWeight.Medium,
                                                color = EmeraldOk
                                            )
                                        }
                                    }
                                    Spacer(modifier = Modifier.height(12.dp))
                                }

                                if (upd.isDownloading) {
                                    val dlMb = String.format(Locale.US, "%.2f", upd.downloadedBytes / (1024.0 * 1024.0))
                                    val totalMb = if (upd.totalBytes > 0L) {
                                        String.format(Locale.US, "%.2f", upd.totalBytes / (1024.0 * 1024.0))
                                    } else {
                                        "?"
                                    }
                                    val pct = (upd.downloadProgress * 100f).toInt()
                                    Column(
                                        modifier = Modifier.fillMaxWidth(),
                                        verticalArrangement = Arrangement.spacedBy(6.dp)
                                    ) {
                                        if (upd.totalBytes > 0L) {
                                            LinearProgressIndicator(
                                                progress = { upd.downloadProgress },
                                                modifier = Modifier
                                                    .fillMaxWidth()
                                                    .height(8.dp)
                                                    .clip(RoundedCornerShape(999.dp))
                                            )
                                        } else {
                                            LinearProgressIndicator(
                                                modifier = Modifier
                                                    .fillMaxWidth()
                                                    .height(8.dp)
                                                    .clip(RoundedCornerShape(999.dp))
                                            )
                                        }
                                        Text(
                                            text = "正在下载安装包：$dlMb MB / $totalMb MB ($pct%)",
                                            style = MaterialTheme.typography.labelSmall,
                                            color = MaterialTheme.colorScheme.onSurfaceVariant
                                        )
                                    }
                                    Spacer(modifier = Modifier.height(12.dp))
                                }

                                if (!upd.errorMessage.isNullOrBlank()) {
                                    Text(
                                        text = upd.errorMessage,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.error
                                    )
                                    Spacer(modifier = Modifier.height(10.dp))
                                } else if (!upd.statusMessage.isNullOrBlank() && !upd.isDownloading) {
                                    Text(
                                        text = upd.statusMessage,
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant
                                    )
                                    Spacer(modifier = Modifier.height(10.dp))
                                }

                                if (upd.hasUpdate && !upd.isDownloading) {
                                    Button(
                                        onClick = {
                                            if (downloadedReady) onInstallDownloadedApk()
                                            else onDownloadAndInstallUpdate()
                                        },
                                        shape = RoundedCornerShape(12.dp),
                                        modifier = Modifier.fillMaxWidth()
                                    ) {
                                        Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(18.dp))
                                        Spacer(modifier = Modifier.width(6.dp))
                                        Text(
                                            if (downloadedReady) {
                                                "立即安装已下载的 v${remote?.versionName.orEmpty()}"
                                            } else {
                                                "立即下载并安装 v${remote?.versionName.orEmpty()}"
                                            }
                                        )
                                    }
                                    Spacer(modifier = Modifier.height(8.dp))
                                }

                                OutlinedButton(
                                    onClick = onCheckAppUpdate,
                                    enabled = !upd.isChecking && !upd.isDownloading,
                                    shape = RoundedCornerShape(12.dp),
                                    modifier = Modifier.fillMaxWidth()
                                ) {
                                    if (upd.isChecking) {
                                        CircularProgressIndicator(
                                            modifier = Modifier.size(16.dp),
                                            strokeWidth = 2.dp
                                        )
                                        Spacer(modifier = Modifier.width(8.dp))
                                        Text("正在检查云端版本...")
                                    } else {
                                        Icon(Icons.Rounded.SystemUpdate, contentDescription = null, modifier = Modifier.size(16.dp))
                                        Spacer(modifier = Modifier.width(6.dp))
                                        Text("检查更新")
                                    }
                                }
                            }
                        }
                    }
                }

                SettingsSection.DATA_BACKUP -> {
                    item {
                        SettingsGroupCard(title = "数据备份与恢复") {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.spacedBy(10.dp)
                            ) {
                                OutlinedButton(
                                    onClick = onExportBackup,
                                    shape = RoundedCornerShape(14.dp),
                                    modifier = Modifier.weight(1f)
                                ) {
                                    Icon(Icons.Rounded.Upload, contentDescription = null, modifier = Modifier.size(18.dp))
                                    Spacer(modifier = Modifier.width(6.dp))
                                    Text("导出备份")
                                }
                                OutlinedButton(
                                    onClick = onOpenImportDialog,
                                    shape = RoundedCornerShape(14.dp),
                                    modifier = Modifier.weight(1f)
                                ) {
                                    Icon(Icons.Rounded.Download, contentDescription = null, modifier = Modifier.size(18.dp))
                                    Spacer(modifier = Modifier.width(6.dp))
                                    Text("导入备份")
                                }
                            }
                            Spacer(modifier = Modifier.height(10.dp))
                            OutlinedButton(
                                onClick = onResetOfficialDefault,
                                shape = RoundedCornerShape(14.dp),
                                modifier = Modifier.fillMaxWidth()
                            ) {
                                Icon(Icons.Rounded.Restore, contentDescription = null, modifier = Modifier.size(18.dp))
                                Spacer(modifier = Modifier.width(6.dp))
                                Text("恢复并置顶官方入口（antigravity.google.com）")
                            }
                        }
                    }

                    item {
                        Card(
                            shape = RoundedCornerShape(18.dp),
                            colors = CardDefaults.cardColors(
                                containerColor = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.55f)
                            ),
                            modifier = Modifier.fillMaxWidth()
                        ) {
                            Row(
                                modifier = Modifier.padding(16.dp),
                                verticalAlignment = Alignment.Top
                            ) {
                                Icon(
                                    imageVector = Icons.Rounded.Info,
                                    contentDescription = null,
                                    tint = MaterialTheme.colorScheme.secondary,
                                    modifier = Modifier.size(20.dp)
                                )
                                Spacer(modifier = Modifier.width(10.dp))
                                Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                                    Text(
                                        text = "Antigravity Mobile v${BuildConfig.VERSION_NAME}",
                                        style = MaterialTheme.typography.titleSmall,
                                        fontWeight = FontWeight.SemiBold
                                    )
                                    Text(
                                        text = "所有链接与设置仅保存在本地设备中，不经过任何第三方中转服务器；安全配对令牌在列表预览中默认打码保护。",
                                        style = MaterialTheme.typography.bodySmall,
                                        color = MaterialTheme.colorScheme.onSurfaceVariant
                                    )
                                }
                            }
                        }
                    }
                }
            }

            item {
                Spacer(modifier = Modifier.height(12.dp))
            }
        }
    }
}

@Composable
private fun SettingsDirectoryHome(
    state: MainUiState,
    onSelectSection: (SettingsSection) -> Unit
) {
    val cfg = state.bridgeState.bridgeConfig
    val info = state.bridgeState.serverInfo
    val remote = state.bridgeState.remoteInfo
    val bridgeSummary = if (cfg.isConfigured) {
        val hostLabel = info?.hostname?.ifBlank { cfg.serverName } ?: cfg.serverName.ifBlank { cfg.serverUrl }
        when {
            remote?.hostRunning == true -> "电脑在线 · $hostLabel"
            info?.ok == true -> "已连接 · $hostLabel"
            else -> "已配置 · $hostLabel"
        }
    } else {
        "尚未配对，点击扫码或填写地址"
    }

    val remoteSummary = if (state.settings.remoteDesktopAutoLandscape) {
        "LiteDesk 60fps · 默认横屏全屏"
    } else {
        "LiteDesk 60fps · 跟随系统旋转"
    }

    val enabledExpCount = listOf(
        state.settings.autoLaunchOnStart,
        state.settings.autoOpenAfterScan,
        state.settings.hideUrlBarOnScroll,
        state.settings.showShareInCustomTab
    ).count { it }
    val experienceSummary = "已开启 $enabledExpCount/4 项连接与浏览优化"

    val themeLabel = when (state.settings.themeMode) {
        ThemeMode.DARK -> "深色"
        ThemeMode.LIGHT -> "浅色"
        ThemeMode.SYSTEM -> "跟随系统"
    }
    val browserLabel = state.engineStatus.activeBrowser?.displayName ?: "自动选择内核"
    val browserThemeSummary = "$browserLabel · $themeLabel"

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(horizontal = 16.dp, vertical = 14.dp),
        verticalArrangement = Arrangement.spacedBy(14.dp)
    ) {
        item {
            Column {
                Text(
                    text = "设置",
                    style = MaterialTheme.typography.headlineSmall,
                    fontWeight = FontWeight.Bold
                )
                Text(
                    text = "选择分类进入对应设置页面",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant
                )
            }
        }

        item {
            Card(
                shape = RoundedCornerShape(20.dp),
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
                modifier = Modifier.fillMaxWidth()
            ) {
                Column(modifier = Modifier.fillMaxWidth()) {
                    SettingsNavItemRow(
                        icon = Icons.Rounded.Dns,
                        iconTint = ElectricIndigo,
                        title = SettingsSection.BRIDGE.title,
                        summary = bridgeSummary,
                        onClick = { onSelectSection(SettingsSection.BRIDGE) }
                    )
                    HorizontalDivider(
                        modifier = Modifier.padding(horizontal = 16.dp),
                        color = MaterialTheme.colorScheme.outlineVariant
                    )
                    SettingsNavItemRow(
                        icon = Icons.Rounded.DesktopWindows,
                        iconTint = LuminousCyan,
                        title = SettingsSection.REMOTE_DESKTOP.title,
                        summary = remoteSummary,
                        onClick = { onSelectSection(SettingsSection.REMOTE_DESKTOP) }
                    )
                    HorizontalDivider(
                        modifier = Modifier.padding(horizontal = 16.dp),
                        color = MaterialTheme.colorScheme.outlineVariant
                    )
                    SettingsNavItemRow(
                        icon = Icons.Rounded.Tune,
                        iconTint = EmeraldOk,
                        title = SettingsSection.EXPERIENCE.title,
                        summary = experienceSummary,
                        onClick = { onSelectSection(SettingsSection.EXPERIENCE) }
                    )
                    HorizontalDivider(
                        modifier = Modifier.padding(horizontal = 16.dp),
                        color = MaterialTheme.colorScheme.outlineVariant
                    )
                    SettingsNavItemRow(
                        icon = Icons.Rounded.Palette,
                        iconTint = ElectricIndigo,
                        title = SettingsSection.BROWSER_THEME.title,
                        summary = browserThemeSummary,
                        onClick = { onSelectSection(SettingsSection.BROWSER_THEME) }
                    )
                    HorizontalDivider(
                        modifier = Modifier.padding(horizontal = 16.dp),
                        color = MaterialTheme.colorScheme.outlineVariant
                    )
                    val upd = state.appUpdateState
                    val updateSummary = when {
                        upd.hasUpdate && upd.latestInfo != null -> "发现新版本 v${upd.latestInfo.versionName} · 点击一键升级"
                        upd.isChecking -> "正在检查云端更新..."
                        else -> "当前 v${BuildConfig.VERSION_NAME} · 从云服务器检查更新"
                    }
                    SettingsNavItemRow(
                        icon = Icons.Rounded.SystemUpdate,
                        iconTint = if (upd.hasUpdate) EmeraldOk else LuminousCyan,
                        title = SettingsSection.APP_UPDATE.title,
                        summary = updateSummary,
                        onClick = { onSelectSection(SettingsSection.APP_UPDATE) }
                    )
                    HorizontalDivider(
                        modifier = Modifier.padding(horizontal = 16.dp),
                        color = MaterialTheme.colorScheme.outlineVariant
                    )
                    SettingsNavItemRow(
                        icon = Icons.Rounded.Backup,
                        iconTint = MaterialTheme.colorScheme.secondary,
                        title = SettingsSection.DATA_BACKUP.title,
                        summary = "备份恢复与关于 · v${BuildConfig.VERSION_NAME}",
                        onClick = { onSelectSection(SettingsSection.DATA_BACKUP) }
                    )
                }
            }
        }

        item {
            Spacer(modifier = Modifier.height(8.dp))
        }
    }
}

@Composable
private fun SettingsNavItemRow(
    icon: ImageVector,
    iconTint: Color,
    title: String,
    summary: String,
    onClick: () -> Unit
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(horizontal = 16.dp, vertical = 14.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Box(
            modifier = Modifier
                .size(40.dp)
                .clip(RoundedCornerShape(12.dp))
                .background(iconTint.copy(alpha = 0.14f)),
            contentAlignment = Alignment.Center
        ) {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = iconTint,
                modifier = Modifier.size(20.dp)
            )
        }
        Spacer(modifier = Modifier.width(14.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            Spacer(modifier = Modifier.height(2.dp))
            Text(
                text = summary,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
        }
        Spacer(modifier = Modifier.width(8.dp))
        Icon(
            imageVector = Icons.AutoMirrored.Rounded.KeyboardArrowRight,
            contentDescription = null,
            tint = MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.size(20.dp)
        )
    }
}

@Composable
private fun SettingsGroupCard(
    title: String,
    content: @Composable () -> Unit
) {
    Card(
        shape = RoundedCornerShape(20.dp),
        colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
        border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant),
        modifier = Modifier.fillMaxWidth()
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(16.dp)
        ) {
            Text(
                text = title,
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.SemiBold,
                color = MaterialTheme.colorScheme.primary
            )
            Spacer(modifier = Modifier.height(10.dp))
            content()
        }
    }
}

@Composable
private fun SettingToggleRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable { onCheckedChange(!checked) }
            .padding(vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.bodyLarge,
                fontWeight = FontWeight.Medium
            )
            Spacer(modifier = Modifier.height(2.dp))
            Text(
                text = subtitle,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant
            )
        }
        Spacer(modifier = Modifier.width(12.dp))
        Switch(checked = checked, onCheckedChange = onCheckedChange)
    }
}

@Composable
private fun BrowserOptionRow(
    title: String,
    subtitle: String,
    selected: Boolean,
    onClick: () -> Unit
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Icon(
            imageVector = if (selected) Icons.Rounded.CheckCircle else Icons.Rounded.RadioButtonUnchecked,
            contentDescription = null,
            tint = if (selected) EmeraldOk else MaterialTheme.colorScheme.onSurfaceVariant,
            modifier = Modifier.size(20.dp)
        )
        Spacer(modifier = Modifier.width(12.dp))
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.bodyMedium,
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal
            )
            Text(
                text = subtitle,
                style = MaterialTheme.typography.labelSmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant
            )
        }
    }
}
