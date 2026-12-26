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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.AccessibilityNew
import androidx.compose.material.icons.rounded.ContentCopy
import androidx.compose.material.icons.rounded.Pause
import androidx.compose.material.icons.rounded.PlayArrow
import androidx.compose.material.icons.rounded.QrCode2
import androidx.compose.material.icons.rounded.Refresh
import androidx.compose.material.icons.rounded.Stop
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Card
import androidx.compose.material3.CardDefaults
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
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
import com.litedesk.mobile.model.AndroidHostConfig
import com.litedesk.mobile.ui.LiteDeskUiState
import com.litedesk.mobile.ui.theme.AmberWarn
import com.litedesk.mobile.ui.theme.EmeraldOk
import com.litedesk.mobile.ui.theme.RoseDanger

@Composable
fun HostScreen(
    state: LiteDeskUiState,
    onOpenAccessibilitySettings: () -> Unit,
    onRequestStartHost: () -> Unit,
    onStopHost: () -> Unit,
    onSaveHostConfig: (AndroidHostConfig) -> Unit,
    onRegeneratePassword: () -> Unit,
    onCreateInviteQr: (String) -> Unit,
    onApprovePending: (String, String) -> Unit,
    onRejectPending: (String) -> Unit,
    onToggleInputPaused: (Boolean) -> Unit,
    onKickSession: (String) -> Unit,
    onKickAll: () -> Unit,
    onCopyText: (String, String) -> Unit
) {
    val cfg = state.hostConfig
    val rt = state.hostRuntime

    var deviceName by remember(cfg.deviceName) { mutableStateOf(cfg.deviceName) }
    var deviceId by remember(cfg.deviceId) { mutableStateOf(cfg.deviceId) }
    var password by remember(cfg.password) { mutableStateOf(cfg.password) }
    var serverUrl by remember(cfg.serverUrl) { mutableStateOf(cfg.serverUrl) }
    var serverToken by remember(cfg.serverToken) { mutableStateOf(cfg.serverToken) }
    var certFp by remember(cfg.certFingerprint) { mutableStateOf(cfg.certFingerprint) }
    var requireApproval by remember(cfg.requireApproval) { mutableStateOf(cfg.requireApproval) }
    var insecureTls by remember(cfg.insecureTls) { mutableStateOf(cfg.insecureTls) }

    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp)
    ) {
        item {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    text = "共享本机（电脑控手机）",
                    style = MaterialTheme.typography.headlineSmall,
                    fontWeight = FontWeight.Bold
                )
                Text(
                    text = "免 Root 屏幕硬件推流 + 无障碍远端触控，电脑端 LiteDesk 填入设备 ID 或粘贴邀请即可操控本手机",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant
                )
            }
        }

        // Prerequisite 1: Accessibility Service Status
        item {
            val accColor = if (state.accessibilityReady) EmeraldOk else AmberWarn
            Surface(
                shape = RoundedCornerShape(16.dp),
                color = accColor.copy(alpha = 0.12f),
                border = BorderStroke(1.dp, accColor.copy(alpha = 0.45f)),
                modifier = Modifier.fillMaxWidth()
            ) {
                Row(
                    modifier = Modifier.padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(10.dp),
                        modifier = Modifier.weight(1f)
                    ) {
                        Icon(Icons.Rounded.AccessibilityNew, contentDescription = null, tint = accColor)
                        Column {
                            Text(
                                text = if (state.accessibilityReady) "远端触控服务：已就绪" else "远端触控服务：未开启（仅可投屏）",
                                fontWeight = FontWeight.SemiBold,
                                color = accColor
                            )
                            Text(
                                text = if (state.accessibilityReady) {
                                    "已授权无障碍手势注入，电脑端可点击、滑动、输入与返回/主页"
                                } else {
                                    "开启系统无障碍「LiteDesk 远控触控服务」后，电脑才能点击与滑动手机"
                                },
                                style = MaterialTheme.typography.bodySmall
                            )
                        }
                    }
                    if (!state.accessibilityReady) {
                        OutlinedButton(onClick = onOpenAccessibilitySettings) {
                            Text("去开启")
                        }
                    }
                }
            }
        }

        // Hero Start/Stop Host Card
        item {
            val statusColor = when {
                rt.isOnline -> EmeraldOk
                rt.isRunning -> AmberWarn
                else -> MaterialTheme.colorScheme.onSurfaceVariant
            }
            Card(
                shape = RoundedCornerShape(18.dp),
                colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surfaceVariant),
                border = BorderStroke(1.dp, if (rt.isOnline) EmeraldOk.copy(alpha = 0.5f) else MaterialTheme.colorScheme.outlineVariant)
            ) {
                Column(
                    modifier = Modifier.fillMaxWidth().padding(14.dp),
                    verticalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.SpaceBetween,
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(rt.statusText, fontWeight = FontWeight.SemiBold, color = statusColor)
                            Text(
                                text = "本机设备 ID：${cfg.deviceId.ifBlank { "未生成" }}",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant
                            )
                        }
                        OutlinedButton(onClick = { onCopyText("本机设备 ID", cfg.deviceId) }) {
                            Icon(Icons.Rounded.ContentCopy, contentDescription = null)
                            Spacer(Modifier.width(4.dp))
                            Text("复制 ID")
                        }
                    }

                    if (!rt.isRunning) {
                        Button(
                            onClick = {
                                onSaveHostConfig(
                                    cfg.copy(
                                        deviceName = deviceName,
                                        deviceId = deviceId,
                                        password = password,
                                        serverUrl = serverUrl,
                                        serverToken = serverToken,
                                        certFingerprint = certFp,
                                        requireApproval = requireApproval,
                                        insecureTls = insecureTls
                                    )
                                )
                                onRequestStartHost()
                            },
                            modifier = Modifier.fillMaxWidth().heightIn(min = 50.dp)
                        ) {
                            Icon(Icons.Rounded.PlayArrow, contentDescription = null)
                            Spacer(Modifier.width(6.dp))
                            Text("开启手机共享（授予屏幕捕获权限）")
                        }
                    } else {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp)
                        ) {
                            Button(
                                onClick = { onCreateInviteQr("controller") },
                                enabled = rt.isOnline,
                                modifier = Modifier.weight(1f).heightIn(min = 48.dp)
                            ) {
                                Icon(Icons.Rounded.QrCode2, contentDescription = null)
                                Spacer(Modifier.width(6.dp))
                                Text("临时邀请码")
                            }
                            Button(
                                onClick = onStopHost,
                                colors = ButtonDefaults.buttonColors(containerColor = RoseDanger),
                                modifier = Modifier.weight(1f).heightIn(min = 48.dp)
                            ) {
                                Icon(Icons.Rounded.Stop, contentDescription = null)
                                Spacer(Modifier.width(6.dp))
                                Text("停止共享")
                            }
                        }
                    }
                }
            }
        }

        // Pending Approval Requests (AUTH-01 default-safe)
        if (rt.pendingRequests.isNotEmpty()) {
            items(rt.pendingRequests, key = { it.sessionId }) { req ->
                Card(
                    shape = RoundedCornerShape(16.dp),
                    colors = CardDefaults.cardColors(containerColor = AmberWarn.copy(alpha = 0.16f)),
                    border = BorderStroke(1.5.dp, AmberWarn)
                ) {
                    Column(
                        modifier = Modifier.fillMaxWidth().padding(14.dp),
                        verticalArrangement = Arrangement.spacedBy(10.dp)
                    ) {
                        Text("🔔 新连接申请待你确认", fontWeight = FontWeight.Bold, color = AmberWarn)
                        Text(
                            text = "来源：${req.clientName}（${req.clientPlatform} · 验证方式：${req.authMethod}）",
                            style = MaterialTheme.typography.bodyMedium
                        )
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(6.dp)
                        ) {
                            OutlinedButton(
                                onClick = { onRejectPending(req.sessionId) },
                                modifier = Modifier.weight(1f).heightIn(min = 46.dp)
                            ) { Text("拒绝") }
                            OutlinedButton(
                                onClick = { onApprovePending(req.sessionId, "viewer") },
                                modifier = Modifier.weight(1f).heightIn(min = 46.dp)
                            ) { Text("仅查看") }
                            Button(
                                onClick = { onApprovePending(req.sessionId, "controller") },
                                modifier = Modifier.weight(1.2f).heightIn(min = 46.dp)
                            ) { Text("允许控制") }
                        }
                    }
                }
            }
        }

        // Active Connected Controllers Card
        if (rt.activeSessions.isNotEmpty()) {
            item {
                Card(
                    shape = RoundedCornerShape(16.dp),
                    colors = CardDefaults.cardColors(containerColor = EmeraldOk.copy(alpha = 0.1f)),
                    border = BorderStroke(1.dp, EmeraldOk.copy(alpha = 0.45f))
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
                            Text("在线控制端 (${rt.activeSessions.size})", fontWeight = FontWeight.SemiBold, color = EmeraldOk)
                            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                                OutlinedButton(onClick = { onToggleInputPaused(!rt.inputPaused) }) {
                                    Icon(if (rt.inputPaused) Icons.Rounded.PlayArrow else Icons.Rounded.Pause, contentDescription = null)
                                    Spacer(Modifier.width(4.dp))
                                    Text(if (rt.inputPaused) "恢复输入" else "暂停输入")
                                }
                                Button(
                                    onClick = onKickAll,
                                    colors = ButtonDefaults.buttonColors(containerColor = RoseDanger)
                                ) { Text("全部断开") }
                            }
                        }
                        rt.activeSessions.forEach { s ->
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween,
                                verticalAlignment = Alignment.CenterVertically
                            ) {
                                Text("${s.clientName} (${if (s.role == "viewer") "仅查看" else "控制中"})")
                                OutlinedButton(onClick = { onKickSession(s.sessionId) }) { Text("断开") }
                            }
                        }
                    }
                }
            }
        }

        // Host Configuration Form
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
                    Text("手机被控参数配置", fontWeight = FontWeight.SemiBold)
                    OutlinedTextField(
                        value = deviceName,
                        onValueChange = { deviceName = it },
                        label = { Text("本机显示名称") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth()
                    )
                    OutlinedTextField(
                        value = deviceId,
                        onValueChange = { deviceId = it },
                        label = { Text("本机设备 ID") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth()
                    )
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        OutlinedTextField(
                            value = password,
                            onValueChange = { password = it },
                            label = { Text("访问密码（Argon2id 加密注册）") },
                            singleLine = true,
                            modifier = Modifier.weight(1f)
                        )
                        OutlinedButton(onClick = onRegeneratePassword) {
                            Icon(Icons.Rounded.Refresh, contentDescription = "随机生成")
                        }
                    }
                    OutlinedTextField(
                        value = serverUrl,
                        onValueChange = { serverUrl = it },
                        label = { Text("信令服务器地址（留空使用设置页默认）") },
                        placeholder = { Text(state.settings.defaultServerUrl.ifBlank { "wss://your-server.example.com:9443" }) },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth()
                    )
                    OutlinedTextField(
                        value = serverToken,
                        onValueChange = { serverToken = it },
                        label = { Text("服务器 Token（可选）") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth()
                    )
                    OutlinedTextField(
                        value = certFp,
                        onValueChange = { certFp = it },
                        label = { Text("TLS SHA-256 证书指纹（可选）") },
                        singleLine = true,
                        modifier = Modifier.fillMaxWidth()
                    )
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Text("每次连接需本机手动同意（推荐）", style = MaterialTheme.typography.bodySmall)
                        Switch(checked = requireApproval, onCheckedChange = { requireApproval = it })
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Text("局域网调试：跳过自签 TLS 校验", style = MaterialTheme.typography.bodySmall)
                        Switch(checked = insecureTls, onCheckedChange = { insecureTls = it })
                    }
                    Button(
                        onClick = {
                            onSaveHostConfig(
                                cfg.copy(
                                    deviceName = deviceName,
                                    deviceId = deviceId,
                                    password = password,
                                    serverUrl = serverUrl,
                                    serverToken = serverToken,
                                    certFingerprint = certFp,
                                    requireApproval = requireApproval,
                                    insecureTls = insecureTls
                                )
                            )
                        },
                        modifier = Modifier.fillMaxWidth()
                    ) {
                        Text("保存配置")
                    }
                }
            }
        }

        // Live Logs
        if (rt.logs.isNotEmpty()) {
            item {
                Card(
                    shape = RoundedCornerShape(14.dp),
                    colors = CardDefaults.cardColors(containerColor = MaterialTheme.colorScheme.surface),
                    border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant)
                ) {
                    Column(
                        modifier = Modifier.fillMaxWidth().padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(4.dp)
                    ) {
                        Text("运行日志", fontWeight = FontWeight.SemiBold)
                        rt.logs.takeLast(8).forEach { line ->
                            Text(
                                text = line,
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant
                            )
                        }
                    }
                }
            }
        }

        item { Spacer(Modifier.height(16.dp)) }
    }
}
