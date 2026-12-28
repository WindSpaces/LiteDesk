package com.antigravity.mobile.util

import com.antigravity.mobile.model.AppSettings
import com.antigravity.mobile.model.BackupPayload
import com.antigravity.mobile.model.LinkItem
import com.antigravity.mobile.model.ThemeMode
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class AntigravityUrlParserTest {

    @Test
    fun `extracts official url from Chinese message with trailing punctuation`() {
        val text = "电脑端已开启远程控制，直接打开这个链接：https://antigravity.google.com/connect?token=secret123456，谢谢！"
        val extracted = AntigravityUrlParser.extractFirstUrl(text)
        assertEquals("https://antigravity.google.com/connect?token=secret123456", extracted)
    }

    @Test
    fun `normalizes bare antigravity domain without scheme`() {
        val result = AntigravityUrlParser.normalizeAndValidate("antigravity.google.com/session/abc")
        assertTrue(result.isSuccess)
        val parsed = result.getOrThrow()
        assertEquals("https://antigravity.google.com/session/abc", parsed.url)
        assertTrue(parsed.isOfficial)
        assertFalse(parsed.isPairingLink)
    }

    @Test
    fun `recognizes official pairing link and masks token in preview`() {
        val raw = "https://antigravity.google.com/connect?token=abcdef1234567890&device=win11"
        val parsed = AntigravityUrlParser.normalizeAndValidate(raw).getOrThrow()
        assertTrue(parsed.isOfficial)
        assertTrue(parsed.isPairingLink)
        assertEquals("Antigravity 远程配对", AntigravityUrlParser.suggestTitle(parsed))

        val preview = AntigravityUrlParser.displaySafeUrl(parsed.url)
        assertTrue(preview.contains("token=ab••••90"))
        assertTrue(preview.contains("device=win11"))
        assertFalse(preview.contains("abcdef1234567890"))
    }

    @Test
    fun `rejects dangerous non-http schemes`() {
        assertTrue(AntigravityUrlParser.normalizeAndValidate("javascript:alert(1)").isFailure)
        assertTrue(AntigravityUrlParser.normalizeAndValidate("file:///etc/passwd").isFailure)
        assertTrue(AntigravityUrlParser.normalizeAndValidate("   ").isFailure)
        assertNull(AntigravityUrlParser.extractFirstUrl("这里没有任何链接"))
    }

    @Test
    fun `distinguishes custom url from official domain`() {
        val parsed = AntigravityUrlParser.normalizeAndValidate("https://evil-antigravity.google.com.example.org/connect").getOrThrow()
        assertFalse(parsed.isOfficial)
        assertEquals("evil-antigravity.google.com.example.org", parsed.host)
    }

    @Test
    fun `backup payload roundtrips cleanly with kotlinx serialization`() {
        val json = Json { encodeDefaults = true; ignoreUnknownKeys = true }
        val payload = BackupPayload(
            links = listOf(
                LinkItem(
                    id = "1",
                    name = "Antigravity 官方入口",
                    url = "https://antigravity.google.com",
                    isPinned = true,
                    isOfficial = true
                )
            ),
            settings = AppSettings(
                autoLaunchOnStart = true,
                themeMode = ThemeMode.DARK
            )
        )
        val encoded = json.encodeToString(payload)
        val decoded = json.decodeFromString<BackupPayload>(encoded)
        assertEquals(1, decoded.links.size)
        assertEquals("https://antigravity.google.com", decoded.links.first().url)
        assertTrue(decoded.settings.autoLaunchOnStart)
    }
}
