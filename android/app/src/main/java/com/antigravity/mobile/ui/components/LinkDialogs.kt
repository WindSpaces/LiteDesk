package com.antigravity.mobile.ui.components

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.rounded.CheckCircle
import androidx.compose.material.icons.rounded.ContentPaste
import androidx.compose.material.icons.rounded.Link
import androidx.compose.material.icons.rounded.OpenInBrowser
import androidx.compose.material.icons.rounded.Public
import androidx.compose.material.icons.rounded.VerifiedUser
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Surface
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
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.antigravity.mobile.model.LinkItem
import com.antigravity.mobile.ui.PendingIncomingLink
import com.antigravity.mobile.ui.theme.EmeraldOk
import com.antigravity.mobile.util.AntigravityUrlParser

@Composable
fun AddEditLinkDialog(
    editingItem: LinkItem?,
    initialUrl: String,
    onDismiss: () -> Unit,
    onSave: (
        id: String?,
        name: String,
        url: String,
        note: String,
        pinAsDefault: Boolean,
        openImmediately: Boolean
    ) -> Unit
) {
    val clipboard = LocalClipboardManager.current
    var name by remember(editingItem) { mutableStateOf(editingItem?.name.orEmpty()) }
    var url by remember(editingItem, initialUrl) {
        mutableStateOf(editingItem?.url ?: initialUrl)
    }
    var note by remember(editingItem) { mutableStateOf(editingItem?.note.orEmpty()) }
    var pinAsDefault by remember(editingItem) { mutableStateOf(editingItem?.isPinned ?: false) }

    val validation = remember(url) {
        if (url.isBlank()) null else AntigravityUrlParser.normalizeAndValidate(url)
    }
    val parsed = validation?.getOrNull()
    val errorMsg = validation?.exceptionOrNull()?.message

    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(24.dp),
        title = {
            Text(
                text = if (editingItem == null) "添加连接" else "编辑连接",
                fontWeight = FontWeight.SemiBold
            )
        },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(12.dp)
            ) {
                OutlinedTextField(
                    value = url,
                    onValueChange = { newVal ->
                        url = newVal
                        if (name.isBlank()) {
                            AntigravityUrlParser.normalizeAndValidate(newVal).getOrNull()?.let {
                                name = AntigravityUrlParser.suggestTitle(it)
                            }
                        }
                    },
                    label = { Text("Antigravity 链接") },
                    placeholder = { Text("https://antigravity.google.com/...") },
                    singleLine = true,
                    isError = errorMsg != null,
                    supportingText = {
                        when {
                            errorMsg != null -> Text(errorMsg)
                            parsed?.isOfficial == true -> Text(
                                text = if (parsed.isPairingLink) "已识别为官方 Remote Control 配对链接" else "已识别为 Antigravity 官方域名",
                                color = EmeraldOk
                            )
                            parsed != null -> Text("自定义网址（将通过受信任浏览器内核打开）")
                            else -> Text("支持粘贴整段文字，将自动提取其中链接")
                        }
                    },
                    trailingIcon = {
                        IconButton(
                            onClick = {
                                val clipText = clipboard.getText()?.text
                                val extracted = AntigravityUrlParser.extractFirstUrl(clipText) ?: clipText
                                if (!extracted.isNullOrBlank()) {
                                    url = extracted
                                    if (name.isBlank()) {
                                        AntigravityUrlParser.normalizeAndValidate(extracted).getOrNull()?.let {
                                            name = AntigravityUrlParser.suggestTitle(it)
                                        }
                                    }
                                }
                            }
                        ) {
                            Icon(Icons.Rounded.ContentPaste, contentDescription = "从剪贴板粘贴")
                        }
                    },
                    modifier = Modifier.fillMaxWidth()
                )

                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("名称 / 设备备注") },
                    placeholder = { Text("例如：家里台式机 / 公司 MacBook") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth()
                )

                OutlinedTextField(
                    value = note,
                    onValueChange = { note = it },
                    label = { Text("说明（可选）") },
                    placeholder = { Text("例如：用于主项目远程审批与对话") },
                    maxLines = 2,
                    modifier = Modifier.fillMaxWidth()
                )

                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Checkbox(
                        checked = pinAsDefault,
                        onCheckedChange = { pinAsDefault = it }
                    )
                    Text(
                        text = "设为默认置顶连接（首页一键直达）",
                        style = MaterialTheme.typography.bodyMedium
                    )
                }
            }
        },
        confirmButton = {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                TextButton(
                    enabled = parsed != null,
                    onClick = {
                        onSave(editingItem?.id, name, url, note, pinAsDefault, false)
                    }
                ) {
                    Text("仅保存")
                }
                Button(
                    enabled = parsed != null,
                    onClick = {
                        onSave(editingItem?.id, name, url, note, pinAsDefault, true)
                    }
                ) {
                    Text("保存并打开")
                }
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
fun IncomingLinkDialog(
    pending: PendingIncomingLink,
    onDismiss: () -> Unit,
    onOpenOnly: () -> Unit,
    onSaveAndOpen: (name: String, pinAsDefault: Boolean) -> Unit
) {
    var name by remember(pending) { mutableStateOf(pending.suggestedName) }
    var pinAsDefault by remember(pending) { mutableStateOf(false) }

    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(24.dp),
        icon = {
            Icon(
                imageVector = if (pending.normalized.isOfficial) Icons.Rounded.VerifiedUser else Icons.Rounded.Link,
                contentDescription = null,
                tint = if (pending.normalized.isOfficial) EmeraldOk else MaterialTheme.colorScheme.primary
            )
        },
        title = {
            Text(
                text = "检测到链接（${pending.sourceLabel}）",
                fontWeight = FontWeight.SemiBold
            )
        },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = MaterialTheme.colorScheme.surfaceVariant
                ) {
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(12.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        Icon(
                            imageVector = if (pending.normalized.isOfficial) Icons.Rounded.CheckCircle else Icons.Rounded.Public,
                            contentDescription = null,
                            tint = if (pending.normalized.isOfficial) EmeraldOk else MaterialTheme.colorScheme.secondary,
                            modifier = Modifier.size(18.dp)
                        )
                        Spacer(modifier = Modifier.width(8.dp))
                        Text(
                            text = AntigravityUrlParser.displaySafeUrl(pending.normalized.url),
                            style = MaterialTheme.typography.bodySmall,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                }

                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it },
                    label = { Text("保存名称") },
                    singleLine = true,
                    modifier = Modifier.fillMaxWidth()
                )

                Row(verticalAlignment = Alignment.CenterVertically) {
                    Checkbox(
                        checked = pinAsDefault,
                        onCheckedChange = { pinAsDefault = it }
                    )
                    Text(
                        text = "同时设为默认置顶连接",
                        style = MaterialTheme.typography.bodyMedium
                    )
                }
            }
        },
        confirmButton = {
            Button(onClick = { onSaveAndOpen(name, pinAsDefault) }) {
                Icon(Icons.Rounded.OpenInBrowser, contentDescription = null, modifier = Modifier.size(18.dp))
                Spacer(modifier = Modifier.width(6.dp))
                Text("保存并连接")
            }
        },
        dismissButton = {
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                TextButton(onClick = onDismiss) {
                    Text("取消")
                }
                OutlinedButton(onClick = onOpenOnly) {
                    Text("仅本次打开")
                }
            }
        }
    )
}

@Composable
fun ImportBackupDialog(
    onDismiss: () -> Unit,
    onImport: (String) -> Unit
) {
    val clipboard = LocalClipboardManager.current
    var rawJson by remember { mutableStateOf("") }

    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(24.dp),
        title = {
            Text("导入配置备份", fontWeight = FontWeight.SemiBold)
        },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                Text(
                    text = "粘贴之前导出的 JSON 备份内容，即可恢复全部已保存链接与设置。",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant
                )
                OutlinedTextField(
                    value = rawJson,
                    onValueChange = { rawJson = it },
                    label = { Text("备份 JSON") },
                    minLines = 4,
                    maxLines = 8,
                    modifier = Modifier.fillMaxWidth()
                )
                OutlinedButton(
                    onClick = {
                        clipboard.getText()?.text?.let { rawJson = it }
                    },
                    modifier = Modifier.fillMaxWidth()
                ) {
                    Icon(Icons.Rounded.ContentPaste, contentDescription = null, modifier = Modifier.size(16.dp))
                    Spacer(modifier = Modifier.width(6.dp))
                    Text("从剪贴板粘贴")
                }
            }
        },
        confirmButton = {
            Button(
                enabled = rawJson.isNotBlank(),
                onClick = { onImport(rawJson) }
            ) {
                Text("确认导入")
            }
        },
        dismissButton = {
            TextButton(onClick = onDismiss) {
                Text("取消")
            }
        }
    )
}
