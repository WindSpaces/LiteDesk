package com.litedesk.mobile.ui.screens

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Button
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.litedesk.mobile.BuildConfig
import com.litedesk.mobile.model.LiteDeskAppSettings
import com.litedesk.mobile.ui.LiteDeskUiState
import com.litedesk.mobile.ui.theme.EmeraldOk
import java.util.Locale

@Composable
fun SettingsScreen(
    state: LiteDeskUiState,
    onSaveSettings: (LiteDeskAppSettings) -> Unit,
    onCheckUpdate: () -> Unit,
    onDownloadAndInstall: () -> Unit,
    onInstallDownloaded: () -> Unit
) {
    val cur = state.settings
    val upd = state.updateState
    var defaultUrl by remember(cur.defaultServerUrl) { mutableStateOf(cur.defaultServerUrl) }
    var defaultToken by remember(cur.defaultServerToken) { mutableStateOf(cur.defaultServerToken) }
    var defaultFp by remember(cur.defaultCertFingerprint) { mutableStateOf(cur.defaultCertFingerprint) }
    var updateUrl by remember(cur.updateBaseUrl) { mutableStateOf(cur.updateBaseUrl) }
    var defaultInsecure by remember(cur.defaultInsecureTls) { mutableStateOf(cur.defaultInsecureTls) }
    var autoLandscape by remember(cur.autoLandscape) { mutableStateOf(cur.autoLandscape) }
    var rumble by remember(cur.gamepadRumbleEnabled) { mutableStateOf(cur.gamepadRumbleEnabled) }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        item {
            Text("设置与更新", style = MaterialTheme.typography.headlineSmall, fontWeight = FontWeight.Bold)
        }

        // Cloud OTA Update Card
        item {
            Card(
                shape = RoundedCornerShape(16.dp),
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceVariant),
                border = BorderStroke(
                    1.dp,
                    if (upd.hasUpdate) MaterialTheme.colorScheme.primary else MaterialTheme.colorScheme.outlineVariant
                )
            ) {
                Column(
                    modifier = Modifier.fillMaxWidth().padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Text("云端检查更新 (OTA)", fontWeight = FontWeight.SemiBold)
                        Text(
                            text = "当前 v${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})",
                            style = MaterialTheme.typography.labelMedium,
                            color = MaterialTheme.colorScheme.onSurfaceVariant
                        )
                    }

                    upd.statusMessage?.let { msg ->
                        Text(
                            text = msg,
                            style = MaterialTheme.typography.bodySmall,
                            color = if (upd.hasUpdate) MaterialTheme.colorScheme.primary else EmeraldOk
                        )
                    }
                    upd.errorMessage?.let { err ->
                        Text(
                            text = err,
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.error
                        )
                    }

                    upd.latestInfo?.takeIf { it.available }?.let { info ->
                        val sizeMb = String.format(Locale.US, "%.2f MB", info.sizeBytes / 1048576.0)
                        Text(
                            text = "云端最新版本：v${info.versionName}（$sizeMb）",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurface
                        )
                        if (info.changelog.isNotBlank()) {
                            Text(
                                text = info.changelog,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant
                            )
                        }
                    }

                    if (upd.isDownloading) {
                        LinearProgressIndicator(
                            progress = { upd.downloadProgress },
                            modifier = Modifier.fillMaxWidth()
                        )
                        Text(
                            text = "下载中 ${String.format(Locale.US, "%.1f", upd.downloadedBytes / 1048576.0)} / ${String.format(Locale.US, "%.1f", upd.totalBytes / 1048576.0)} MB",
                            style = MaterialTheme.typography.labelSmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant
                        )
                    }

                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        OutlinedButton(
                            onClick = onCheckUpdate,
                            enabled = !upd.isChecking && !upd.isDownloading,
                            modifier = Modifier.weight(1f).heightIn(min = 46.dp)
                        ) {
                            Text(if (upd.isChecking) "检查中..." else "检查更新")
                        }
                        if (upd.hasUpdate && !upd.isDownloading) {
                            Button(
                                onClick = onDownloadAndInstall,
                                modifier = Modifier.weight(1.2f).heightIn(min = 46.dp)
                            ) {
                                Text("下载并安装 v${upd.latestInfo?.versionName.orEmpty()}")
                            }
                        } else if (!upd.downloadedApkPath.isNullOrBlank() && !upd.isDownloading) {
                            Button(
                                onClick = onInstallDownloaded,
                                modifier = Modifier.weight(1f).heightIn(min = 46.dp)
                            ) {
                                Text("立即安装")
                            }
                        }
                    }
                }
            }
        }

        item {
            Card(
                shape = RoundedCornerShape(16.dp),
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceVariant),
                border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant)
            ) {
                Column(
                    modifier = Modifier.fillMaxWidth().padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    Text("默认私有信令服务器（控制端与共享本机共用）", fontWeight = FontWeight.SemiBold)
                    OutlinedTextField(
                        value = defaultUrl,
                        onValueChange = { defaultUrl = it },
                        label = { Text("默认信令地址") },
                        placeholder = { Text("wss://your-server.example.com:9443") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth()
                    )
                    OutlinedTextField(
                        value = defaultToken,
                        onValueChange = { defaultToken = it },
                        label = { Text("默认服务器 Token") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth()
                    )
                    OutlinedTextField(
                        value = defaultFp,
                        onValueChange = { defaultFp = it },
                        label = { Text("默认 TLS SHA-256 证书指纹") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth()
                    )
                    OutlinedTextField(
                        value = updateUrl,
                        onValueChange = { updateUrl = it },
                        label = { Text("OTA 更新服务地址（留空自动从信令地址推导 :8765）") },
                        placeholder = { Text("http://your-server.example.com:8765") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth()
                    )
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Text("连接电脑时自动横屏全屏", style = MaterialTheme.typography.bodyMedium)
                        Switch(checked = autoLandscape, onCheckedChange = { autoLandscape = it })
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Text("启用物理手柄游戏震动回传", style = MaterialTheme.typography.bodyMedium)
                        Switch(checked = rumble, onCheckedChange = { rumble = it })
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Text("开发调试：默认跳过自签 TLS 校验", style = MaterialTheme.typography.bodySmall)
                        Switch(checked = defaultInsecure, onCheckedChange = { defaultInsecure = it })
                    }
                    Button(
                        onClick = {
                            onSaveSettings(
                                cur.copy(
                                    defaultServerUrl = defaultUrl.trim(),
                                    defaultServerToken = defaultToken.trim(),
                                    defaultCertFingerprint = defaultFp.trim(),
                                    updateBaseUrl = updateUrl.trim(),
                                    defaultInsecureTls = defaultInsecure,
                                    autoLandscape = autoLandscape,
                                    gamepadRumbleEnabled = rumble
                                )
                            )
                        },
                        modifier = Modifier.fillMaxWidth()
                    ) {
                        Text("保存设置")
                    }
                }
            }
        }

        item {
            Card(
                shape = RoundedCornerShape(16.dp),
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant)
            ) {
                Column(
                    modifier = Modifier.fillMaxWidth().padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    Text("🎮 游戏模式 & 物理手柄说明", fontWeight = FontWeight.SemiBold)
                    Text(
                        "• 进入远程画面后，点击顶部「▼ 工具 → 🎮 开启游戏模式」即可启用动态 WASD 摇杆、3D 滑屏视角及多套 UU 远程风格键位预设，支持自由拖拽改键与调节透明度。\n" +
                            "• 直接通过蓝牙或 USB-OTG 连接 Xbox / PS DualSense / Switch Pro / 北通 / 飞智 / 盖世小鸡手柄，App 将自动识别。\n" +
                            "• 被控 Windows 电脑装有 ViGEmBus 时自动启用原生 Xbox 360 手柄透传与震动反馈；未装驱动时自动降级为免驱动键鼠映射。",
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurfaceVariant
                    )
                }
            }
        }

        item {
            Text(
                text = "LiteDesk Mobile v${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE}) · 独立远控版",
                style = MaterialTheme.typography.labelMedium,
                color = MaterialTheme.colorScheme.onSurfaceVariant
            )
            Spacer(Modifier.height(16.dp))
        }
    }
}
