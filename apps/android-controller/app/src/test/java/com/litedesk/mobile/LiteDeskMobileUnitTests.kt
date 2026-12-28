package com.litedesk.mobile

import android.view.KeyEvent
import com.litedesk.mobile.gamepad.GamepadInputManager
import com.litedesk.mobile.remote.CertificatePinningHelper
import com.litedesk.mobile.util.Argon2idHasher
import com.litedesk.mobile.util.InviteLinkParser
import com.litedesk.mobile.util.InviteValidationResult
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class LiteDeskMobileUnitTests {

    @Test
    fun `argon2id generates valid RFC 9106 PHC string accepted by Rust server`() {
        val salt = ByteArray(16) { (it + 1).toByte() }
        val phc = Argon2idHasher.hashPasswordPhc("TestPass2026!", salt)
        assertTrue(phc.startsWith("\$argon2id\$v=19\$m=19456,t=2,p=1\$"))
        val parts = phc.split('$')
        assertEquals(6, parts.size)
        assertTrue(parts[4].length >= 20)
        assertTrue(parts[5].length >= 40)
        // Deterministic with fixed salt
        assertEquals(phc, Argon2idHasher.hashPasswordPhc("TestPass2026!", salt))
    }

    @Test
    fun `invite link roundtrip and strict validation`() {
        val now = 1_750_000_000_000L
        val exp = now + 900_000L
        val uri = InviteLinkParser.buildInviteUri(
            serverUrl = "wss://relay.example.com:9443",
            deviceId = "phone-ab12cd",
            inviteToken = "inv_1a2b3c4d.0123456789abcdef",
            hostName = "Pixel 9",
            role = "controller",
            expiresAtMs = exp
        )
        val res = InviteLinkParser.validateInviteLink(uri, now)
        assertTrue(res is InviteValidationResult.Valid)
        val inv = (res as InviteValidationResult.Valid).invite
        assertEquals("phone-ab12cd", inv.deviceId)
        assertEquals("Pixel 9", inv.hostName)
        assertTrue(inv.allowMouse && inv.allowKeyboard)
        assertFalse(inv.allowClipboard || inv.allowAdmin)

        // Expired must be rejected
        assertTrue(InviteLinkParser.validateInviteLink(uri, exp + 1000) is InviteValidationResult.Invalid)
    }

    @Test
    fun `gamepad button and axis normalization matches XInput bitmask`() {
        assertEquals(GamepadInputManager.A, GamepadInputManager.mapKeyCodeToXInputMask(KeyEvent.KEYCODE_BUTTON_A))
        assertEquals(GamepadInputManager.RB, GamepadInputManager.mapKeyCodeToXInputMask(KeyEvent.KEYCODE_BUTTON_R1))
        assertEquals(GamepadInputManager.DPAD_UP, GamepadInputManager.mapKeyCodeToXInputMask(KeyEvent.KEYCODE_DPAD_UP))
        assertEquals(32767, GamepadInputManager.floatAxisToI16(1.0f))
        assertEquals(-32767, GamepadInputManager.floatAxisToI16(-1.0f))
        assertEquals(255, GamepadInputManager.floatTriggerToU8(1.0f))
        assertEquals(0, GamepadInputManager.floatTriggerToU8(-0.2f))
    }

    @Test
    fun `certificate pinning normalizes colons and matches SHA-256`() {
        val data = "litedesk-cert-payload".toByteArray()
        val hex = CertificatePinningHelper.computeSha256Hex(data)
        val colonForm = hex.chunked(2).joinToString(":")
        assertTrue(CertificatePinningHelper.matchesPin(data, colonForm))
        assertFalse(CertificatePinningHelper.matchesPin(data, "00".repeat(32)))
    }
}
