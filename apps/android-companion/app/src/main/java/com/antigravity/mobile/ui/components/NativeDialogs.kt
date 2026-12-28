package com.antigravity.mobile.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.ContentPaste
import androidx.compose.material.icons.rounded.QrCodeScanner
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.antigravity.mobile.model.BridgeConfig
import com.antigravity.mobile.util.PairingLinkParser

@Composable
fun BridgeServerConfigDialog(
    current: BridgeConfig,
    onDismiss: () -> Unit,
    onScanQr: () -> Unit,
    onDisconnect: () -> Unit,
    onSaveAndConnect: (serverUrl: String, token: String, serverName: String) -> Unit
) {
    val clipboard = LocalClipboardManager.current
    var serverUrl by remember(current) { mutableStateOf(current.serverUrl) }
    var token by remember(current) { mutableStateOf(current.token) }
    var serverName by remember(current) { mutableStateOf(current.serverName) }

    val normalizedUrl = remember(serverUrl) { PairingLinkParser.normalizeServerUrl(serverUrl) }

    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(24.dp),
        title = {
            Text("配置云服务器 / 电脑桥接", fontWeight = FontWeight.SemiBold)
        },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    OutlinedButton(
                        onClick = {
                            onDismiss()
                            onScanQr()
                        },
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier.weight(1f)
                    ) {
                        Icon(Icons.Rounded.QrCodeScanner, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(modifier = Modifier.width(6.dp))
                        Text("扫码填入")
                    }
                    OutlinedButton(
                        onClick = {
                            val clip = clipboard.getText()?.text
                            val parsed = PairingLinkParser.extractPairingPayload(clip)
                            if (parsed != null) {
                                serverUrl = parsed.serverUrl
                                token = parsed.token
                                serverName = parsed.serverName
                            } else if (!clip.isNullOrBlank()) {
                                serverUrl = clip.trim()
                            }
                        },
                        shape = RoundedCornerShape(12.dp),
                        modifier = Modifier.weight(1f)
                    ) {
                        Icon(Icons.Rounded.ContentPaste, contentDescription = null, modifier = Modifier.size(16.dp))
                        Spacer(modifier = Modifier.width(6.dp))
                        Text("粘贴配对码")
                    }
                }

                OutlinedTextField(
                    value = serverUrl,
                    onValueChange = { serverUrl = it },
                    label = { Text("服务地址（云服务器 / 局域网）") },
                    placeholder = { Text("https://ota.example.com:8765") },
                    singleLine = true,
                    supportingText = {
                        Text("用于同步 LiteDesk 远程控制配置与检查 App 更新")
                    },
                    modifier = Modifier.fillMaxWidth()
                )

                OutlinedTextField(
                    value = token,
                    onValueChange = { token = it },
                    label = { Text("访问令牌（Token）") },
                    placeholder = { Text("粘贴电脑端 Mobile Tunnel 显示的 Token") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth()
                )

                OutlinedTextField(
                    value = serverName,
                    onValueChange = { serverName = it },
                    label = { Text("电脑名称（可选）") },
                    placeholder = { Text("例如：家里电脑 / 笔记本") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth()
                )

                if (current.isConfigured) {
                    TextButton(onClick = onDisconnect) {
                        Text("断开并清除当前配置", color = MaterialTheme.colorScheme.error)
                    }
                }
            }
        },
        confirmButton = {
            Button(
                enabled = normalizedUrl != null && token.isNotBlank(),
                onClick = {
                    onSaveAndConnect(normalizedUrl!!, token.trim(), serverName.trim())
                }
            ) {
                Text("保存并连接")
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text("取消")
            }
        }
    )
}
