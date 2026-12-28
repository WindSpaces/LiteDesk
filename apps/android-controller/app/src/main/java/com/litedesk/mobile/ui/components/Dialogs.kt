package com.litedesk.mobile.ui.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.litedesk.mobile.model.RemoteTargetPreset
import com.litedesk.mobile.util.InviteLinkParser
import com.litedesk.mobile.util.ParsedLiteDeskInvite
import com.litedesk.mobile.util.QrCodeGenerator

@Composable
fun InviteConfirmDialog(
    invite: ParsedLiteDeskInvite,
    sourceLabel: String,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(22.dp),
        title = {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text("确认临时远程邀请", fontWeight = FontWeight.SemiBold)
                Text(
                    "来源：$sourceLabel",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant
                )
            }
        },
        text = {
            Column(
                modifier = Modifier.fillMaxWidth().verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Surface(
                    shape = RoundedCornerShape(14.dp),
                    color = MaterialTheme.colorScheme.surfaceVariant,
                    border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant)
                ) {
                    Column(
                        modifier = Modifier.fillMaxWidth().padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        MetaRow("目标设备", invite.hostName)
                        MetaRow("设备 ID", invite.deviceId)
                        MetaRow("信令服务器", InviteLinkParser.extractServerHostLabel(invite.serverUrl))
                        MetaRow("邀请角色", if (invite.role == "viewer") "仅查看" else "允许控制")
                        MetaRow("有效期", invite.formatRemainingValidity())
                    }
                }
                Text(
                    invite.summarizePermissionsNatural(),
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.primary
                )
                Text(
                    "不含长期密码；点击确认发起申请后，仍需对方明确批准才会开启画面或控制。",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant
                )
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss, modifier = Modifier.heightIn(min = 48.dp)) {
                Text("取消")
            }
        },
        confirmButton = {
            Button(onClick = onConfirm, modifier = Modifier.heightIn(min = 48.dp)) {
                Text("向对方发起连接申请")
            }
        }
    )
}

@Composable
fun InviteErrorDialog(title: String, detail: String, onDismiss: () -> Unit) {
    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(22.dp),
        title = { Text(title, color = MaterialTheme.colorScheme.error, fontWeight = FontWeight.SemiBold) },
        text = { Text(detail) },
        confirmButton = {
            Button(onClick = onDismiss, modifier = Modifier.heightIn(min = 48.dp)) {
                Text("知道了")
            }
        }
    )
}

@Composable
fun TargetPresetDialog(
    editing: RemoteTargetPreset?,
    defaultServerHint: String,
    onDismiss: () -> Unit,
    onSave: (RemoteTargetPreset) -> Unit
) {
    var name by remember(editing) { mutableStateOf(editing?.name.orEmpty()) }
    var targetType by remember(editing) { mutableStateOf(editing?.targetType ?: "pc") }
    var deviceId by remember(editing) { mutableStateOf(editing?.deviceId.orEmpty()) }
    var password by remember(editing) { mutableStateOf(editing?.password.orEmpty()) }
    var serverUrl by remember(editing) { mutableStateOf(editing?.serverUrl.orEmpty()) }
    var serverToken by remember(editing) { mutableStateOf(editing?.serverToken.orEmpty()) }
    var certFp by remember(editing) { mutableStateOf(editing?.certFingerprint.orEmpty()) }
    var insecureTls by remember(editing) { mutableStateOf(editing?.insecureTls ?: false) }
    var qualityPreset by remember(editing) { mutableStateOf(editing?.qualityPreset ?: "hd") }
    var targetFps by remember(editing) { mutableStateOf(editing?.targetFps ?: 60) }
    var autoAdapt by remember(editing) { mutableStateOf(editing?.autoAdapt ?: true) }

    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(22.dp),
        title = { Text(if (editing == null) "添加远端设备" else "编辑远端设备", fontWeight = FontWeight.SemiBold) },
        text = {
            Column(
                modifier = Modifier.fillMaxWidth().verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    FilterChip(
                        selected = targetType == "pc",
                        onClick = { targetType = "pc" },
                        label = { Text("Windows 电脑") }
                    )
                    FilterChip(
                        selected = targetType == "android",
                        onClick = { targetType = "android" },
                        label = { Text("Android 手机") }
                    )
                }
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("设备备注名") },
                    placeholder = { Text(if (targetType == "pc") "如：家里台式机" else "如：备用安卓手机") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth()
                )
                OutlinedTextField(
                    value = deviceId,
                    onValueChange = { deviceId = it },
                    label = { Text("设备 ID（必填）") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth()
                )
                OutlinedTextField(
                    value = password,
                    onValueChange = { password = it },
                    label = { Text("访问密码（可选，也可用临时邀请）") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth()
                )
                OutlinedTextField(
                    value = serverUrl,
                    onValueChange = { serverUrl = it },
                    label = { Text("信令服务器（留空使用全局默认）") },
                    placeholder = { Text(defaultServerHint.ifBlank { "wss://your-server.example.com:9443" }) },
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
                    Text("默认帧率 / 弱网智能稳延迟", style = MaterialTheme.typography.bodySmall)
                    Switch(checked = autoAdapt, onCheckedChange = { autoAdapt = it })
                }
                Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    listOf(30, 60, 90).forEach { fps ->
                        FilterChip(
                            selected = targetFps == fps,
                            onClick = { targetFps = fps },
                            label = { Text("${fps}fps") }
                        )
                    }
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Text("开发调试：跳过自签 TLS 校验", style = MaterialTheme.typography.bodySmall)
                    Switch(checked = insecureTls, onCheckedChange = { insecureTls = it })
                }
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) { Text("取消") }
        },
        confirmButton = {
            Button(
                enabled = deviceId.trim().length >= 3,
                onClick = {
                    onSave(
                        RemoteTargetPreset(
                            id = editing?.id.orEmpty(),
                            name = name.trim().ifBlank { deviceId.trim() },
                            targetType = targetType,
                            deviceId = deviceId.trim(),
                            password = password,
                            serverUrl = serverUrl.trim(),
                            serverToken = serverToken.trim(),
                            certFingerprint = certFp.trim(),
                            insecureTls = insecureTls,
                            qualityPreset = qualityPreset,
                            targetFps = targetFps,
                            autoAdapt = autoAdapt
                        )
                    )
                }
            ) {
                Text("保存")
            }
        }
    )
}

@Composable
fun HostInviteQrDialog(
    inviteUri: String,
    onCopy: () -> Unit,
    onShare: () -> Unit,
    onDismiss: () -> Unit
) {
    val bmp = remember(inviteUri) { QrCodeGenerator.generateBitmap(inviteUri, 560) }
    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(22.dp),
        title = { Text("手机被控临时邀请码", fontWeight = FontWeight.SemiBold) },
        text = {
            Column(
                modifier = Modifier.fillMaxWidth(),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                if (bmp != null) {
                    Surface(
                        shape = RoundedCornerShape(14.dp),
                        color = Color.White,
                        modifier = Modifier.padding(4.dp)
                    ) {
                        Image(
                            bitmap = bmp.asImageBitmap(),
                            contentDescription = "Invite QR",
                            modifier = Modifier.size(220.dp).background(Color.White).padding(10.dp)
                        )
                    }
                }
                Text(
                    "电脑端打开 LiteDesk 粘贴链接，或用另一台手机扫码即可申请控制本手机（15 分钟单次有效，不含长期密码）。",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    OutlinedButton(onClick = onCopy, modifier = Modifier.weight(1f)) { Text("复制链接") }
                    Button(onClick = onShare, modifier = Modifier.weight(1f)) { Text("分享") }
                }
            }
        },
        confirmButton = {
            TextButton(onClick = onDismiss) { Text("关闭") }
        }
    )
}

@Composable
private fun MetaRow(label: String, value: String) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween
    ) {
        Text(label, style = MaterialTheme.typography.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        Text(value, style = MaterialTheme.typography.bodyMedium, fontWeight = FontWeight.Medium)
    }
}
