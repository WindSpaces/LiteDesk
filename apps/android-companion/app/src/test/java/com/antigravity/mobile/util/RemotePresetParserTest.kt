package com.antigravity.mobile.util

import com.litedesk.core.invite.InviteValidationResult
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RemotePresetParserTest {

    @Test
    fun `valid custom scheme invite with default minimal permissions`() {
        val now = 1_700_000_000_000L
        val exp = now + 15 * 60_000L
        val uri = "litedesk://invite?v=1&d=pc-home01&i=inv_ab12cd34.deadbeef01234567&s=wss%3A%2F%2Frelay.example.com%3A9443&r=controller&p=vmk&exp=$exp&n=Workstation"
        assertTrue(RemotePresetParser.looksLikeInviteLink(uri))

        val res = RemotePresetParser.validateInviteLink(uri, now)
        assertTrue(res is InviteValidationResult.Valid)
        val invite = (res as InviteValidationResult.Valid).invite
        assertEquals(1, invite.version)
        assertEquals("pc-home01", invite.deviceId)
        assertEquals("inv_ab12cd34.deadbeef01234567", invite.inviteToken)
        assertEquals("wss://relay.example.com:9443", invite.serverUrl)
        assertEquals("Workstation", invite.hostName)
        assertEquals("controller", invite.role)
        assertTrue(invite.allowMouse)
        assertTrue(invite.allowKeyboard)
        assertFalse(invite.allowClipboard)
        assertFalse(invite.allowAudio)
        assertFalse(invite.allowFileTransfer)
        assertFalse(invite.allowAdmin)
        assertTrue(invite.summarizePermissionsNatural().contains("不含剪贴板"))
    }

    @Test
    fun `valid https app link viewer role never escalates input or admin`() {
        val now = 1_700_000_000_000L
        val exp = now + 600_000L
        val uri = "https://litedesk.app/invite?v=1&d=pc-demo_2&i=inv_99aa.0123456789abcdef&s=wss%3A%2F%2Frelay.example.com%3A9443&r=viewer&p=vmkcx&exp=$exp"
        assertTrue(RemotePresetParser.looksLikeInviteLink(uri))

        val res = RemotePresetParser.validateInviteLink(uri, now)
        assertTrue(res is InviteValidationResult.Valid)
        val invite = (res as InviteValidationResult.Valid).invite
        assertEquals("viewer", invite.role)
        assertFalse(invite.allowMouse)
        assertFalse(invite.allowKeyboard)
        assertFalse(invite.allowAdmin)
        assertTrue(invite.allowClipboard)
        assertTrue(invite.summarizePermissionsNatural().contains("仅可查看屏幕"))
    }

    @Test
    fun `rejects expired invite link`() {
        val now = 1_700_000_000_000L
        val expired = now - 5_000L
        val uri = "litedesk://invite?v=1&d=pc-home01&i=inv_ab12.deadbeef01234567&s=wss%3A%2F%2Frelay.example.com%3A9443&exp=$expired"

        val res = RemotePresetParser.validateInviteLink(uri, now)
        assertTrue(res is InviteValidationResult.Invalid)
        assertTrue((res as InviteValidationResult.Invalid).title.contains("有效期"))
    }

    @Test
    fun `rejects unsupported future invite version`() {
        val uri = "litedesk://invite?v=99&d=pc-home01&i=inv_ab12.deadbeef01234567&s=wss%3A%2F%2Frelay.example.com%3A9443"
        val res = RemotePresetParser.validateInviteLink(uri)
        assertTrue(res is InviteValidationResult.Invalid)
        assertTrue((res as InviteValidationResult.Invalid).title.contains("版本过新"))
    }

    @Test
    fun `rejects truncated invite token and unsafe server scheme`() {
        val badToken = "litedesk://invite?v=1&d=pc-home01&i=inv_short&s=wss%3A%2F%2Frelay.example.com%3A9443"
        assertTrue(RemotePresetParser.validateInviteLink(badToken) is InviteValidationResult.Invalid)

        val badScheme = "litedesk://invite?v=1&d=pc-home01&i=inv_ab12.deadbeef01234567&s=http%3A%2F%2Fevil.example.com"
        val schemeRes = RemotePresetParser.validateInviteLink(badScheme)
        assertTrue(schemeRes is InviteValidationResult.Invalid)
        assertTrue((schemeRes as InviteValidationResult.Invalid).title.contains("协议不受支持"))
    }

    @Test
    fun `normal urls do not match looksLikeInviteLink`() {
        assertFalse(RemotePresetParser.looksLikeInviteLink("https://antigravity.google.com/"))
        assertFalse(RemotePresetParser.looksLikeInviteLink("antigravity://pair?url=https://a.com&token=xyz"))
        assertTrue(RemotePresetParser.looksLikeInviteLink("https://antigravity.google.com/litedesk/invite?v=1&d=abc"))
    }
}
