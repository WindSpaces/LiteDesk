package com.antigravity.mobile.util

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FullscreenBrowserHelperTest {

    @Test
    fun `detects google oauth hosts accurately`() {
        assertTrue(FullscreenBrowserHelper.isGoogleAuthUrl("https://accounts.google.com/o/oauth2/auth?client_id=123"))
        assertTrue(FullscreenBrowserHelper.isGoogleAuthUrl("https://accounts.google.com/ServiceLogin"))
        assertFalse(FullscreenBrowserHelper.isGoogleAuthUrl("https://antigravity.google.com"))
        assertFalse(FullscreenBrowserHelper.isGoogleAuthUrl("http://192.168.18.141:8765/pair"))
        assertFalse(FullscreenBrowserHelper.isGoogleAuthUrl(""))
    }

    @Test
    fun `builds desktop and mobile viewport override javascript`() {
        val desktopJs = FullscreenBrowserHelper.buildViewportOverrideJs(desktopMode = true)
        assertTrue(desktopJs.contains("width=1280"))
        assertTrue(desktopJs.contains("meta[name=\"viewport\"]"))

        val mobileJs = FullscreenBrowserHelper.buildViewportOverrideJs(desktopMode = false)
        assertTrue(mobileJs.contains("width=device-width"))
    }

    @Test
    fun `cycles screen orientation modes cleanly`() {
        assertEquals(ScreenOrientationMode.LANDSCAPE, ScreenOrientationMode.AUTO.next())
        assertEquals(ScreenOrientationMode.PORTRAIT, ScreenOrientationMode.LANDSCAPE.next())
        assertEquals(ScreenOrientationMode.AUTO, ScreenOrientationMode.PORTRAIT.next())
    }
}
