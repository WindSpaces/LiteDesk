package com.antigravity.mobile.util

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class PairingLinkParserTest {

    @Test
    fun `parses antigravity pair qr payload with url encoding`() {
        val qr = "antigravity://pair?url=http%3A%2F%2F192.168.18.141%3A8765&token=abc_XYZ-123456&name=LAPTOP-TEST"
        val parsed = PairingLinkParser.extractPairingPayload(qr)
        assertNotNull(parsed)
        assertEquals("http://192.168.18.141:8765", parsed!!.serverUrl)
        assertEquals("abc_XYZ-123456", parsed.token)
        assertEquals("LAPTOP-TEST", parsed.serverName)
    }

    @Test
    fun `parses https custom public tunnel pairing payload embedded in text`() {
        val shared = "我的电脑配对码：antigravity://pair?url=https%3A%2F%2Fagy.example.com%2F&token=tok999&name=HomePC"
        val parsed = PairingLinkParser.extractPairingPayload(shared)
        assertNotNull(parsed)
        assertEquals("https://agy.example.com", parsed!!.serverUrl)
        assertEquals("tok999", parsed.token)
        assertEquals("HomePC", parsed.serverName)
    }

    @Test
    fun `normalizes manual server url with and without scheme`() {
        assertEquals("http://192.168.1.5:8765", PairingLinkParser.normalizeServerUrl("192.168.1.5:8765/"))
        assertEquals("https://bridge.myhost.dev", PairingLinkParser.normalizeServerUrl("https://bridge.myhost.dev/"))
        assertNull(PairingLinkParser.normalizeServerUrl("   "))
        assertNull(PairingLinkParser.normalizeServerUrl("ftp://192.168.1.5"))
    }

    @Test
    fun `returns null for regular web urls or incomplete pairing uris`() {
        assertNull(PairingLinkParser.extractPairingPayload("https://antigravity.google.com"))
        assertNull(PairingLinkParser.extractPairingPayload("antigravity://pair?url=http://192.168.1.5:8765"))
    }
}
