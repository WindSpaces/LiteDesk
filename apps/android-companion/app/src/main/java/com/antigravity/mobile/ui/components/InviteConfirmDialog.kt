package com.antigravity.mobile.ui.components

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.litedesk.core.invite.InviteLinkParser
import com.litedesk.core.invite.ParsedLiteDeskInvite

/**
 * LINK-01 #2/#4/#5: Unified invite confirmation dialog.
 * Opening a deep-link, scanning an invite QR, or pasting an invite ALWAYS lands here first
 * and NEVER starts a remote connection automatically without explicit user confirmation.
 */
@Composable
fun InviteConfirmDialog(
    invite: ParsedLiteDeskInvite,
    sourceLabel: String,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit
) {
    val serverHost = InviteLinkParser.extractServerHostLabel(invite.serverUrl, fallback = "继承云端信令")
    val roleLabel = if (invite.role == "viewer") "👁 仅查看" else "🎮 允许控制"
    val permSummary = invite.summarizePermissionsNatural()
    val validityLabel = invite.formatRemainingValidity()

    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(24.dp),
        title = {
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = "🎟 确认临时远程邀请",
                    fontWeight = FontWeight.SemiBold
                )
                Text(
                    text = "来源：$sourceLabel",
                    style = MaterialTheme.typography.labelMedium,
                    color = MaterialTheme.colorScheme.onSurfaceVariant
                )
            }
        },
        text = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState()),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Surface(
                    shape = RoundedCornerShape(14.dp),
                    color = MaterialTheme.colorScheme.surfaceVariant.copy(alpha = 0.55f),
                    border = BorderStroke(1.dp, MaterialTheme.colorScheme.outlineVariant)
                ) {
                    Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(12.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        InviteMetaRow(label = "目标电脑", value = invite.hostName)
                        InviteMetaRow(label = "设备 ID", value = invite.deviceId)
                        InviteMetaRow(label = "信令服务器", value = serverHost)
                        InviteMetaRow(label = "邀请角色", value = roleLabel)
                        InviteMetaRow(label = "有效期", value = validityLabel)
                    }
                }

                Surface(
                    shape = RoundedCornerShape(12.dp),
                    color = MaterialTheme.colorScheme.primaryContainer.copy(alpha = 0.45f),
                    border = BorderStroke(1.dp, MaterialTheme.colorScheme.primary.copy(alpha = 0.35f))
                ) {
                    Text(
                        text = permSummary,
                        modifier = Modifier.padding(11.dp),
                        style = MaterialTheme.typography.bodySmall,
                        color = MaterialTheme.colorScheme.onSurface
                    )
                }

                Text(
                    text = "安全提示：此链接仅含短期邀请码，不包含长期密码；点击下方确认发起申请后，仍需对方电脑明确批准才会开启画面或控制权限。",
                    style = MaterialTheme.typography.bodySmall,
                    color = MaterialTheme.colorScheme.onSurfaceVariant
                )
            }
        },
        dismissButton = {
            TextButton(
                onClick = onDismiss,
                modifier = Modifier.heightIn(min = 48.dp)
            ) {
                Text("取消")
            }
        },
        confirmButton = {
            Button(
                onClick = onConfirm,
                modifier = Modifier.heightIn(min = 48.dp)
            ) {
                Text("向对方发起连接申请")
            }
        }
    )
}

@Composable
private fun InviteMetaRow(label: String, value: String) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.bodySmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant
        )
        Text(
            text = value,
            style = MaterialTheme.typography.bodyMedium,
            fontWeight = FontWeight.Medium,
            color = MaterialTheme.colorScheme.onSurface
        )
    }
}

@Composable
fun InviteErrorDialog(
    title: String,
    detail: String,
    onDismiss: () -> Unit
) {
    AlertDialog(
        onDismissRequest = onDismiss,
        shape = RoundedCornerShape(24.dp),
        title = {
            Text(
                text = "⚠️ $title",
                fontWeight = FontWeight.SemiBold,
                color = MaterialTheme.colorScheme.error
            )
        },
        text = {
            Text(
                text = detail,
                style = MaterialTheme.typography.bodyMedium,
                color = MaterialTheme.colorScheme.onSurface
            )
        },
        confirmButton = {
            Button(
                onClick = onDismiss,
                modifier = Modifier.heightIn(min = 48.dp)
            ) {
                Text("知道了")
            }
        }
    )
}
