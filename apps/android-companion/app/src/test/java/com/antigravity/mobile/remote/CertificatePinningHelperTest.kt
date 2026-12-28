package com.antigravity.mobile.remote

import com.litedesk.core.bridge.CertificatePinningHelper
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class CertificatePinningHelperTest {

    @Test
    fun `normalizes colon-separated and lowercase sha256 fingerprints`() {
        val raw = "aa:bb:cc:dd:ee:ff:00:11"
        assertEquals("AABBCCDDEEFF0011", CertificatePinningHelper.normalizeSha256Hex(raw))
    }

    @Test
    fun `computes and matches exact sha256 certificate pin`() {
        val sampleBytes = "litedesk-self-signed-cert-bytes".toByteArray()
        val fp = CertificatePinningHelper.computeSha256Hex(sampleBytes)
        assertEquals(64, fp.length)

        val colonSeparated = fp.chunked(2).joinToString(":").lowercase()
        assertTrue(CertificatePinningHelper.matchesPin(sampleBytes, colonSeparated))
        assertFalse(CertificatePinningHelper.matchesPin("different-cert".toByteArray(), colonSeparated))
        assertFalse(CertificatePinningHelper.matchesPin(sampleBytes, "short-invalid-pin"))
    }
}
