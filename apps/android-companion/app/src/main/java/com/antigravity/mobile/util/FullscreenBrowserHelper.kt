package com.antigravity.mobile.util

import java.net.URI
import java.util.Locale

enum class ScreenOrientationMode {
    AUTO,
    LANDSCAPE,
    PORTRAIT;

    fun next(): ScreenOrientationMode = when (this) {
        AUTO -> LANDSCAPE
        LANDSCAPE -> PORTRAIT
        PORTRAIT -> AUTO
    }

    fun shortLabel(): String = when (this) {
        AUTO -> "自动旋转"
        LANDSCAPE -> "横屏"
        PORTRAIT -> "竖屏"
    }
}

object FullscreenBrowserHelper {

    private val GOOGLE_AUTH_HOSTS = setOf(
        "accounts.google.com",
        "accounts.youtube.com",
        "myaccount.google.com"
    )

    /**
     * Detects Google OAuth / sign-in pages where Google blocks embedded WebViews (403 disallowed_useragent).
     * We never spoof User-Agent to bypass this; instead we prompt the user to hand off to Chrome Custom Tabs.
     */
    fun isGoogleAuthUrl(rawUrl: String?): Boolean {
        if (rawUrl.isNullOrBlank()) return false
        val host = runCatching { URI(rawUrl).host?.lowercase(Locale.ROOT) }.getOrNull() ?: return false
        return host in GOOGLE_AUTH_HOSTS
    }

    /**
     * JavaScript snippet that adjusts only the page's <meta name="viewport"> for desktop-width layout
     * (1280px wide canvas) or restores responsive mobile device-width layout.
     */
    fun buildViewportOverrideJs(desktopMode: Boolean): String {
        val content = if (desktopMode) {
            "width=1280, initial-scale=0.6, minimum-scale=0.25, maximum-scale=3.0, user-scalable=yes"
        } else {
            "width=device-width, initial-scale=1.0, maximum-scale=5.0, user-scalable=yes"
        }
        return """
            (function() {
              try {
                var head = document.head || document.getElementsByTagName('head')[0];
                if (!head) return;
                var meta = document.querySelector('meta[name="viewport"]');
                if (!meta) {
                  meta = document.createElement('meta');
                  meta.name = 'viewport';
                  head.appendChild(meta);
                }
                meta.setAttribute('content', '$content');
              } catch (e) {}
            })();
        """.trimIndent()
    }
}
