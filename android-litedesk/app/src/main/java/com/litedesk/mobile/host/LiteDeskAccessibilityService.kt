package com.litedesk.mobile.host

import android.accessibilityservice.AccessibilityService
import android.accessibilityservice.GestureDescription
import android.content.Context
import android.graphics.Path
import android.graphics.PointF
import android.media.AudioManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.view.WindowManager
import android.view.accessibility.AccessibilityEvent
import android.view.accessibility.AccessibilityNodeInfo
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlin.math.hypot

/**
 * Rootless Android remote touch, swipe, text & system-navigation injector.
 * Strictly inert unless `LiteDeskAndroidHostService` has an approved controller session.
 */
class LiteDeskAccessibilityService : AccessibilityService() {

    companion object {
        @Volatile
        var instance: LiteDeskAccessibilityService? = null
            private set

        private val _serviceRunning = MutableStateFlow(false)
        val serviceRunning: StateFlow<Boolean> = _serviceRunning.asStateFlow()
    }

    private val mainHandler = Handler(Looper.getMainLooper())

    // Active left-button touch gesture tracking
    @Volatile
    private var leftDown = false
    private var leftDownTimeMs = 0L
    private var lastXNorm = 32768
    private var lastYNorm = 32768
    private val dragPoints = ArrayList<PointF>(64)

    override fun onServiceConnected() {
        super.onServiceConnected()
        instance = this
        _serviceRunning.value = true
    }

    override fun onUnbind(intent: android.content.Intent?): Boolean {
        instance = null
        _serviceRunning.value = false
        return super.onUnbind(intent)
    }

    override fun onDestroy() {
        instance = null
        _serviceRunning.value = false
        super.onDestroy()
    }

    override fun onAccessibilityEvent(event: AccessibilityEvent?) = Unit
    override fun onInterrupt() = Unit

    private fun screenSizePx(): Pair<Int, Int> {
        val wm = getSystemService(Context.WINDOW_SERVICE) as WindowManager
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val b = wm.currentWindowMetrics.bounds
            Pair(b.width().coerceAtLeast(1), b.height().coerceAtLeast(1))
        } else {
            val dm = resources.displayMetrics
            Pair(dm.widthPixels.coerceAtLeast(1), dm.heightPixels.coerceAtLeast(1))
        }
    }

    private fun normToPx(xNorm: Int, yNorm: Int): PointF {
        val (w, h) = screenSizePx()
        val px = (xNorm.coerceIn(0, 65535) / 65535f * (w - 1)).coerceIn(1f, (w - 1).toFloat())
        val py = (yNorm.coerceIn(0, 65535) / 65535f * (h - 1)).coerceIn(1f, (h - 1).toFloat())
        return PointF(px, py)
    }

    fun onMouseMoveAbs(xNorm: Int, yNorm: Int) {
        lastXNorm = xNorm.coerceIn(0, 65535)
        lastYNorm = yNorm.coerceIn(0, 65535)
        if (!leftDown) return
        val pt = normToPx(lastXNorm, lastYNorm)
        synchronized(dragPoints) {
            val prev = dragPoints.lastOrNull()
            if (prev == null || hypot(pt.x - prev.x, pt.y - prev.y) >= 8f) {
                if (dragPoints.size < 48) {
                    dragPoints.add(pt)
                } else {
                    dragPoints[dragPoints.lastIndex] = pt
                }
            }
        }
    }

    fun onMouseButton(button: String, pressed: Boolean, xNorm: Int?, yNorm: Int?) {
        if (xNorm != null) lastXNorm = xNorm.coerceIn(0, 65535)
        if (yNorm != null) lastYNorm = yNorm.coerceIn(0, 65535)

        when (button.lowercase()) {
            "left" -> {
                if (pressed) {
                    leftDown = true
                    leftDownTimeMs = System.currentTimeMillis()
                    val startPt = normToPx(lastXNorm, lastYNorm)
                    synchronized(dragPoints) {
                        dragPoints.clear()
                        dragPoints.add(startPt)
                    }
                } else if (leftDown) {
                    leftDown = false
                    val endPt = normToPx(lastXNorm, lastYNorm)
                    val elapsed = (System.currentTimeMillis() - leftDownTimeMs).coerceAtLeast(30L)
                    val pts = synchronized(dragPoints) {
                        if (dragPoints.isEmpty()) listOf(endPt)
                        else {
                            val copy = ArrayList(dragPoints)
                            val last = copy.last()
                            if (hypot(endPt.x - last.x, endPt.y - last.y) >= 4f) {
                                copy.add(endPt)
                            }
                            copy
                        }
                    }
                    dispatchTouchPoints(pts, elapsed)
                }
            }
            "right" -> {
                if (pressed) {
                    mainHandler.post { performGlobalAction(GLOBAL_ACTION_BACK) }
                }
            }
            "middle" -> {
                if (pressed) {
                    mainHandler.post { performGlobalAction(GLOBAL_ACTION_HOME) }
                }
            }
        }
    }

    fun onMouseWheel(dx: Int, dy: Int) {
        val (w, h) = screenSizePx()
        val cx = w * 0.5f
        val cy = h * 0.5f
        val verticalDist = (h * 0.24f).coerceIn(140f, 520f)
        val horizDist = (w * 0.28f).coerceIn(120f, 420f)

        val path = Path()
        if (kotlin.math.abs(dy) >= kotlin.math.abs(dx) && dy != 0) {
            // Wheel up (dy > 0) pulls content down (swipe top -> bottom); wheel down swipes bottom -> top
            val dir = if (dy > 0) 1f else -1f
            path.moveTo(cx, (cy - dir * verticalDist * 0.5f).coerceIn(20f, h - 20f))
            path.lineTo(cx, (cy + dir * verticalDist * 0.5f).coerceIn(20f, h - 20f))
        } else if (dx != 0) {
            val dir = if (dx > 0) -1f else 1f
            path.moveTo((cx - dir * horizDist * 0.5f).coerceIn(20f, w - 20f), cy)
            path.lineTo((cx + dir * horizDist * 0.5f).coerceIn(20f, w - 20f), cy)
        } else {
            return
        }
        dispatchPath(path, 190L)
    }

    fun onAndroidAction(action: String) {
        mainHandler.post {
            when (action.lowercase()) {
                "back" -> performGlobalAction(GLOBAL_ACTION_BACK)
                "home" -> performGlobalAction(GLOBAL_ACTION_HOME)
                "recents" -> performGlobalAction(GLOBAL_ACTION_RECENTS)
                "notifications" -> performGlobalAction(GLOBAL_ACTION_NOTIFICATIONS)
                "quick_settings" -> performGlobalAction(GLOBAL_ACTION_QUICK_SETTINGS)
                "lock_screen" -> {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                        performGlobalAction(GLOBAL_ACTION_LOCK_SCREEN)
                    }
                }
                "volume_up" -> {
                    val am = getSystemService(Context.AUDIO_SERVICE) as? AudioManager
                    am?.adjustVolume(AudioManager.ADJUST_RAISE, AudioManager.FLAG_SHOW_UI)
                }
                "volume_down" -> {
                    val am = getSystemService(Context.AUDIO_SERVICE) as? AudioManager
                    am?.adjustVolume(AudioManager.ADJUST_LOWER, AudioManager.FLAG_SHOW_UI)
                }
            }
        }
    }

    fun onTextInput(text: String) {
        if (text.isEmpty()) return
        mainHandler.post {
            val focused = rootInActiveWindow?.findFocus(AccessibilityNodeInfo.FOCUS_INPUT)
                ?: findFocus(AccessibilityNodeInfo.FOCUS_INPUT)
                ?: return@post
            try {
                val existing = if (focused.isShowingHintText) "" else focused.text?.toString().orEmpty()
                val args = Bundle().apply {
                    putCharSequence(
                        AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE,
                        existing + text
                    )
                }
                focused.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args)
            } finally {
                @Suppress("DEPRECATION")
                focused.recycle()
            }
        }
    }

    fun onKeyEvent(code: String, pressed: Boolean) {
        if (!pressed) return
        when (code) {
            "Escape" -> onAndroidAction("back")
            "Backspace" -> {
                mainHandler.post {
                    val focused = rootInActiveWindow?.findFocus(AccessibilityNodeInfo.FOCUS_INPUT)
                        ?: findFocus(AccessibilityNodeInfo.FOCUS_INPUT)
                        ?: return@post
                    try {
                        val existing = if (focused.isShowingHintText) "" else focused.text?.toString().orEmpty()
                        if (existing.isNotEmpty()) {
                            val args = Bundle().apply {
                                putCharSequence(
                                    AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE,
                                    existing.dropLast(1)
                                )
                            }
                            focused.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args)
                        }
                    } finally {
                        @Suppress("DEPRECATION")
                        focused.recycle()
                    }
                }
            }
            "Enter" -> {
                mainHandler.post {
                    val focused = rootInActiveWindow?.findFocus(AccessibilityNodeInfo.FOCUS_INPUT)
                        ?: findFocus(AccessibilityNodeInfo.FOCUS_INPUT)
                        ?: return@post
                    try {
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                            focused.performAction(AccessibilityNodeInfo.AccessibilityAction.ACTION_IME_ENTER.id)
                        }
                    } finally {
                        @Suppress("DEPRECATION")
                        focused.recycle()
                    }
                }
            }
            "Space" -> onTextInput(" ")
            else -> {
                // Single ASCII character convenience for PC keyboard typing on Android
                if (code.startsWith("Key") && code.length == 4) {
                    onTextInput(code.substring(3).lowercase())
                } else if (code.startsWith("Digit") && code.length == 6) {
                    onTextInput(code.substring(5))
                }
            }
        }
    }

    fun releaseAll() {
        leftDown = false
        synchronized(dragPoints) { dragPoints.clear() }
    }

    private fun dispatchTouchPoints(pts: List<PointF>, elapsedMs: Long) {
        if (pts.isEmpty()) return
        val first = pts.first()
        val last = pts.last()
        val totalDist = hypot(last.x - first.x, last.y - first.y)
        val path = Path()
        path.moveTo(first.x, first.y)

        val durationMs = if (totalDist < 18f) {
            if (elapsedMs >= 420L) {
                elapsedMs.coerceIn(450L, 900L) // Long-press
            } else {
                45L // Crisp single tap
            }
        } else {
            for (i in 1 until pts.size) {
                path.lineTo(pts[i].x, pts[i].y)
            }
            elapsedMs.coerceIn(110L, 480L)
        }
        dispatchPath(path, durationMs)
    }

    private fun dispatchPath(path: Path, durationMs: Long) {
        mainHandler.post {
            runCatching {
                val stroke = GestureDescription.StrokeDescription(path, 0L, durationMs.coerceAtLeast(25L))
                val gesture = GestureDescription.Builder().addStroke(stroke).build()
                dispatchGesture(gesture, null, null)
            }
        }
    }
}
