package com.litedesk.core

object LiteDeskProtocolConstants {
    const val WEBVIEW_ENTRY_URL = "https://appassets.androidplatform.net/assets/litedesk/index.html"
    const val JS_BRIDGE_NAME = "AndroidLiteDesk"
    const val GAMEPAD_BRIDGE_NAME = "AndroidLiteDeskGamepad"
}

enum class SharedScreenOrientationMode {
    AUTO,
    LANDSCAPE,
    PORTRAIT;

    fun next(): SharedScreenOrientationMode = when (this) {
        AUTO -> LANDSCAPE
        LANDSCAPE -> PORTRAIT
        PORTRAIT -> AUTO
    }
}
