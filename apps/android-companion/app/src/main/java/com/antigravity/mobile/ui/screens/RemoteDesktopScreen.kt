package com.antigravity.mobile.ui.screens

import android.annotation.SuppressLint
import android.net.Uri
import android.view.ViewGroup
import android.webkit.PermissionRequest
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebView
import android.webkit.WebViewClient
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.viewinterop.AndroidView
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.webkit.WebViewAssetLoader
import com.litedesk.core.bridge.LiteDeskJsBridge
import com.litedesk.core.gamepad.GamepadInputManager

private const val LITEDESK_ENTRY_URL = "https://appassets.androidplatform.net/assets/litedesk/index.html"

/**
 * Fullscreen LiteDesk WebRTC Remote Desktop screen backed by local bundled assets
 * served over a secure HTTPS origin via WebViewAssetLoader, paired with a native OkHttp
 * TLS-pinned WebSocket signaling bridge (`window.AndroidLiteDesk`).
 */
@SuppressLint("SetJavaScriptEnabled")
@Composable
fun RemoteDesktopScreen(
    initialProfileJson: String,
    pushedProfileJson: String?,
    gamepadManager: GamepadInputManager,
    onProfilePushedConsumed: () -> Unit,
    onSetFullscreen: (Boolean) -> Unit,
    onToggleOrientation: () -> Unit,
    onRequestAutoFill: () -> Unit,
    onExit: () -> Unit
) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current
    var webViewRef by remember { mutableStateOf<WebView?>(null) }
    var isPageReady by remember { mutableStateOf(false) }
    var pendingFileChooser by remember { mutableStateOf<ValueCallback<Array<Uri>>?>(null) }

    val filePickerLauncher = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.OpenMultipleDocuments()
    ) { uris ->
        pendingFileChooser?.onReceiveValue(uris.toTypedArray())
        pendingFileChooser = null
    }

    val latestInitialProfile by rememberUpdatedState(initialProfileJson)
    val latestSetFullscreen by rememberUpdatedState(onSetFullscreen)
    val latestToggleOrientation by rememberUpdatedState(onToggleOrientation)
    val latestRequestAutoFill by rememberUpdatedState(onRequestAutoFill)
    val latestExit by rememberUpdatedState(onExit)

    val assetLoader = remember(context) {
        WebViewAssetLoader.Builder()
            .addPathHandler("/assets/", WebViewAssetLoader.AssetsPathHandler(context))
            .build()
    }

    val bridge = remember(context) {
        LiteDeskJsBridge(
            appContext = context.applicationContext,
            webViewProvider = { webViewRef },
            initialProfileProvider = { latestInitialProfile },
            defaultClientName = "Antigravity Android",
            onSetFullscreen = { latestSetFullscreen(it) },
            onToggleOrientation = { latestToggleOrientation() },
            onExitRemote = { latestExit() },
            onRequestAutoFill = { latestRequestAutoFill() }
        )
    }

    LaunchedEffect(pushedProfileJson, isPageReady) {
        if (isPageReady && !pushedProfileJson.isNullOrBlank()) {
            bridge.pushProfileToJs(pushedProfileJson)
            onProfilePushedConsumed()
        }
    }

    BackHandler(onBack = onExit)

    DisposableEffect(lifecycleOwner) {
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_RESUME -> {
                    webViewRef?.onResume()
                    webViewRef?.resumeTimers()
                }
                Lifecycle.Event.ON_PAUSE -> {
                    webViewRef?.onPause()
                }
                else -> Unit
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        onDispose {
            lifecycleOwner.lifecycle.removeObserver(observer)
            gamepadManager.attachWebView(null)
            pendingFileChooser?.onReceiveValue(null)
            pendingFileChooser = null
            bridge.disconnectSignaling()
            webViewRef?.let { wv ->
                wv.removeJavascriptInterface("AndroidLiteDesk")
                wv.removeJavascriptInterface("AndroidLiteDeskGamepad")
                wv.stopLoading()
                wv.loadUrl("about:blank")
                wv.destroy()
            }
            webViewRef = null
        }
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(Color(0xFF0B0F17))
    ) {
        AndroidView(
            modifier = Modifier.fillMaxSize(),
            factory = { ctx ->
                WebView(ctx).apply {
                    layoutParams = ViewGroup.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT,
                        ViewGroup.LayoutParams.MATCH_PARENT
                    )
                    isFocusable = true
                    isFocusableInTouchMode = true
                    setBackgroundColor(android.graphics.Color.parseColor("#0B0F17"))

                    settings.apply {
                        javaScriptEnabled = true
                        domStorageEnabled = true
                        mediaPlaybackRequiresUserGesture = false
                        useWideViewPort = true
                        loadWithOverviewMode = true
                        setSupportZoom(false)
                        builtInZoomControls = false
                        displayZoomControls = false
                    }

                    addJavascriptInterface(bridge, "AndroidLiteDesk")
                    addJavascriptInterface(gamepadManager, "AndroidLiteDeskGamepad")

                    webViewClient = object : WebViewClient() {
                        override fun shouldInterceptRequest(
                            view: WebView?,
                            request: WebResourceRequest?
                        ): WebResourceResponse? {
                            val uri = request?.url ?: return null
                            return assetLoader.shouldInterceptRequest(uri)
                        }

                        override fun onPageFinished(view: WebView?, url: String?) {
                            super.onPageFinished(view, url)
                            isPageReady = true
                            gamepadManager.attachWebView(view)
                        }
                    }

                    webChromeClient = object : WebChromeClient() {
                        override fun onPermissionRequest(request: PermissionRequest?) {
                            // LiteDesk only receives desktop video/audio streams; grant protected media if requested
                            request?.grant(request.resources)
                        }

                        override fun onShowFileChooser(
                            webView: WebView?,
                            filePathCallback: ValueCallback<Array<Uri>>?,
                            fileChooserParams: FileChooserParams?
                        ): Boolean {
                            pendingFileChooser?.onReceiveValue(null)
                            pendingFileChooser = filePathCallback
                            return runCatching {
                                filePickerLauncher.launch(arrayOf("*/*"))
                                true
                            }.getOrElse {
                                pendingFileChooser = null
                                false
                            }
                        }
                    }

                    onResume()
                    resumeTimers()
                    webViewRef = this
                    loadUrl(LITEDESK_ENTRY_URL)
                }
            },
            update = { wv ->
                if (wv.layoutParams == null ||
                    wv.layoutParams.width != ViewGroup.LayoutParams.MATCH_PARENT ||
                    wv.layoutParams.height != ViewGroup.LayoutParams.MATCH_PARENT
                ) {
                    wv.layoutParams = ViewGroup.LayoutParams(
                        ViewGroup.LayoutParams.MATCH_PARENT,
                        ViewGroup.LayoutParams.MATCH_PARENT
                    )
                }
            }
        )
    }
}
