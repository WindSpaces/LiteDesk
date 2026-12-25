package com.antigravity.mobile.ui.components

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ContentPaste
import androidx.compose.material.icons.rounded.ExpandLess
import androidx.compose.material.icons.rounded.ExpandMore
import androidx.compose.material.icons.rounded.Visibility
import androidx.compose.material.icons.rounded.VisibilityOff
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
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
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.antigravity.mobile.model.RemoteComputerPreset
import com.antigravity.mobile.ui.theme.LuminousCyan
import com.antigravity.mobile.util.RemotePresetParser

@Composable
fun RemotePresetDialog(
    editing: RemoteComputerPreset?,
    defaultServerHint: String,
    onDismiss: () -> Unit,
    onSave: (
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
    ) -> Unit
) {
    val clipboard = LocalClipboardManager.current
    var name by remember(editing) { mutableStateOf(editing?.name.orEmpty()) }
    var deviceId by remember(editing) { mutableStateOf(editing?.deviceId.orEmpty()) }
    var password by remember(editing) { mutableStateOf(editing?.password.orEmpty()) }
    var qualityPreset by remember(editing) {
        mutableStateOf(
            when (editing?.qualityPreset) {
                "ultra", "hd", "sd", "smooth" -> editing.qualityPreset
                else -> if (editing?.defaultMode == "office_clarity") "ultra" else "hd"
            }
        )
    }
    var targetFps by remember(editing) {
        mutableStateOf(
            when (editing?.targetFps) {
                30, 60, 90 -> editing.targetFps
                else -> if (editing?.defaultMode == "office_clarity") 30 else 60
            }
        )
    }
    var autoAdapt by remember(editing) { mutableStateOf(editing?.autoAdapt ?: true) }
    var serverUrl by remember(editing) { mutableStateOf(editing?.serverUrl.orEmpty()) }
    var serverToken by remember(editing) { mutableStateOf(editing?.serverToken.orEmpty()) }
    var certFingerprint by remember(editing) { mutableStateOf(editing?.certFingerprint.orEmpty()) }
    var insecureTls by remember(editing) { mutableStateOf(editing?.insecureTls ?: false) }

    var showPassword by remember { mutableStateOf(false) }
    var showAdvanced by remember(editing) {
        mutableStateOf(
            editing != null &&
                editing.serverUrl.isNotBlank() &&
                !editing.isBridgeSynced &&
                editing.serverUrl != defaultServerHint
        )
    }
    var pasteHint by remember { mutableStateOf<String?>(null) }

    val serverUrlValid = serverUrl.trim().isEmpty() ||
        serverUrl.trim().startsWith("wss://", ignoreCase = true) ||
        serverUrl.trim().startsWith("ws://", ignoreCase = true)

    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(24.dp),
        title = {
            Text(
                text = if (editing != null) "编辑被控电脑预设" else "添加被控电脑预设",
                fontWeight = FontWeight.SemiBold
            )
        },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                OutlinedButton(
                    onClick = {
                        val clip = clipboard.getText()?.text
                        val parsed = RemotePresetParser.parseShareText(clip)
                        if (parsed.hasAnyField) {
                            if (!parsed.deviceId.isNullOrBlank()) {
                                deviceId = parsed.deviceId
                                if (name.isBlank()) name = parsed.deviceId
                            }
                            if (!parsed.password.isNullOrBlank()) {
                                password = parsed.password
                            }
                            if (!parsed.serverUrl.isNullOrBlank()) {
                                serverUrl = parsed.serverUrl
                            }
                            if (!parsed.serverToken.isNullOrBlank()) {
                                serverToken = parsed.serverToken
                            }
                            if (!parsed.certFingerprint.isNullOrBlank()) {
                                certFingerprint = parsed.certFingerprint
                            }
                            pasteHint = "已自动识别并填入剪贴板中的电脑连接信息"
                        } else {
                            pasteHint = "剪贴板未包含 LiteDesk 连接信息（可在电脑端「允许控制本机」点击复制）"
                        }
                    },
                    shape = RoundedCornerShape(12.dp),
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Icon(
                        imageVector = Icons.Rounded.ContentPaste,
                        contentDescription = null,
                        modifier = Modifier.size(16.dp)
                    )
                    Spacer(modifier = Modifier.width(6.dp))
                    Text("粘贴电脑连接信息自动填入")
                }

                if (!pasteHint.isNullOrBlank()) {
                    Text(
                        text = pasteHint.orEmpty(),
                        style = MaterialTheme.typography.bodySmall,
                        color = LuminousCyan
                    )
                }

                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("电脑名称") },
                    placeholder = { Text("例如：家里台式机 / 公司笔记本") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth()
                )

                OutlinedTextField(
                    value = deviceId,
                    onValueChange = { deviceId = it },
                    label = { Text("被控电脑设备 ID（必填）") },
                    placeholder = { Text("例如：pc-office-1a2b") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth()
                )

                OutlinedTextField(
                    value = password,
                    onValueChange = { password = it },
                    label = { Text("访问密码") },
                    placeholder = { Text("输入该电脑设置的自定义密码") },
                    singleLine = true,
                    visualTransformation = if (showPassword) {
                        VisualTransformation.None
                    } else {
                        PasswordVisualTransformation()
                    },
                    trailingIcon = {
                        IconButton(onClick = { showPassword = !showPassword }) {
                            Icon(
                                imageVector = if (showPassword) {
                                    Icons.Rounded.VisibilityOff
                                } else {
                                    Icons.Rounded.Visibility
                                },
                                contentDescription = if (showPassword) "隐藏密码" else "显示密码"
                            )
                        }
                    },
                    modifier = Modifier.fillMaxWidth()
                )

                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(
                        text = "默认画质",
                        style = MaterialTheme.typography.labelMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant
                    )
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        listOf(
                            "ultra" to "原画",
                            "hd" to "清晰",
                            "sd" to "普通",
                            "smooth" to "流畅"
                        ).forEach { (id, label) ->
                            ModeOptionTile(
                                label = label,
                                selected = qualityPreset == id,
                                onClick = { qualityPreset = id },
                                modifier = Modifier.weight(1f)
                            )
                        }
                    }
                }

                Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                    Text(
                        text = "默认帧率",
                        style = MaterialTheme.typography.labelMedium,
                        color = MaterialTheme.colorScheme.onSurfaceVariant
                    )
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        listOf(30, 60, 90).forEach { fps ->
                            ModeOptionTile(
                                label = "${fps}帧",
                                selected = targetFps == fps,
                                onClick = { targetFps = fps },
                                modifier = Modifier.weight(1f)
                            )
                        }
                    }
                }

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.SpaceBetween
                ) {
                    Column(modifier = Modifier.weight(1f)) {
                        Text(
                            text = "优先保持低延迟",
                            style = MaterialTheme.typography.labelLarge,
                            fontWeight = FontWeight.Medium
                        )
                        Text(
                            text = "弱网波动时自动调节画质与帧率，保持操作跟手",
                            style = MaterialTheme.typography.bodySmall,
                            color = MaterialTheme.colorScheme.onSurfaceVariant
                        )
                    }
                    Spacer(modifier = Modifier.width(8.dp))
                    Switch(
                        checked = autoAdapt,
                        onCheckedChange = { autoAdapt = it }
                    )
                }

                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.45f),
                    modifier = Modifier
                        .fillMaxWidth()
                        .clickable { showAdvanced = !showAdvanced }
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 12.dp, vertical = 10.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Column(modifier = Modifier.weight(1f)) {
                            Text(
                                text = "自定义信令服务器（可选）",
                                style = MaterialTheme.typography.labelLarge,
                                fontWeight = FontWeight.Medium
                            )
                            Text(
                                text = if (defaultServerHint.isNotBlank()) {
                                    "留空默认复用：$defaultServerHint"
                                } else {
                                    "留空自动继承云端 VPS 配置"
                                },
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant
                            )
                        }
                        Icon(
                            imageVector = if (showAdvanced) {
                                Icons.Rounded.ExpandLess
                            } else {
                                Icons.Rounded.ExpandMore
                            },
                            contentDescription = null
                        )
                    }
                }

                AnimatedVisibility(visible = showAdvanced) {
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        OutlinedTextField(
                            value = serverUrl,
                            onValueChange = { serverUrl = it },
                            label = { Text("信令服务器地址") },
                            placeholder = {
                                Text(defaultServerHint.ifBlank { "wss://your-server.example.com:9443" })
                            },
                            isError = !serverUrlValid,
                            supportingText = if (!serverUrlValid) {
                                { Text("地址需以 wss:// 或 ws:// 开头") }
                            } else {
                                null
                            },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth()
                        )
                        OutlinedTextField(
                            value = serverToken,
                            onValueChange = { serverToken = it },
                            label = { Text("服务器 Token（可选）") },
                            placeholder = { Text("留空继承云端默认 Token") },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth()
                        )
                        OutlinedTextField(
                            value = certFingerprint,
                            onValueChange = { certFingerprint = it },
                            label = { Text("TLS 证书指纹（可选）") },
                            placeholder = { Text("留空继承云端默认指纹") },
                            singleLine = true,
                            modifier = Modifier.fillMaxWidth()
                        )
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween
                        ) {
                            Text(
                                text = "开发调试：跳过自签 TLS 校验",
                                style = MaterialTheme.typography.bodySmall,
                                color = MaterialTheme.colorScheme.onSurfaceVariant
                            )
                            Switch(
                                checked = insecureTls,
                                onCheckedChange = { insecureTls = it }
                            )
                        }
                    }
                }
            }
        },
        confirmButton = {
            Button(
                enabled = deviceId.trim().isNotEmpty() && serverUrlValid,
                onClick = {
                    onSave(
                        editing?.id,
                        name.trim(),
                        deviceId.trim(),
                        password,
                        serverUrl.trim(),
                        serverToken.trim(),
                        certFingerprint.trim(),
                        insecureTls,
                        qualityPreset,
                        targetFps,
                        autoAdapt
                    )
                }
            ) {
                Text(if (editing != null) "保存修改" else "添加预设")
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text("取消")
            }
        }
    )
}

@Composable
private fun ModeOptionTile(
    label: String,
    selected: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier
) {
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(12.dp),
        color = if (selected) {
            LuminousCyan.copy(alpha = 0.16f)
        } else {
            MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.4f)
        },
        border = BorderStroke(
            width = 1.dp,
            color = if (selected) LuminousCyan else MaterialTheme.colorScheme.outlineVariant
        ),
        modifier = modifier
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelMedium,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
            color = if (selected) LuminousCyan else MaterialTheme.colorScheme.onSurfaceVariant,
            textAlign = TextAlign.Center,
            maxLines = 1,
            modifier = Modifier
                .fillMaxWidth()
                .padding(vertical = 10.dp, horizontal = 8.dp)
        )
    }
}
