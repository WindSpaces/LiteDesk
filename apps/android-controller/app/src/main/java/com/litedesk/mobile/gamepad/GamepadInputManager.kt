package com.litedesk.mobile.gamepad

import android.content.Context
import android.hardware.input.InputManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.webkit.JavascriptInterface
import android.webkit.WebView
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import org.json.JSONArray
import org.json.JSONObject
import kotlin.math.abs
import kotlin.math.roundToInt

data class AndroidGamepadInfo(
    val deviceId: Int,
    val name: String,
    val padIndex: Int
)

/**
 * Universal Android Physical Gamepad adapter (Xbox, PS DualSense/DS4, Switch Pro,
 * Beitong, Flydigi, GameSir & generic Bluetooth/USB-OTG XInput/DInput controllers).
 * Normalizes Android KeyEvent + MotionEvent into standard XInput bitmask + 16-bit axes
 * and bridges them seamlessly to WebView (`window.__onNativeGamepadState` & `AndroidLiteDeskGamepad`).
 */
class GamepadInputManager(private val appContext: Context) : InputManager.InputDeviceListener {

    companion object {
        const val DPAD_UP = 0x0001
        const val DPAD_DOWN = 0x0002
        const val DPAD_LEFT = 0x0004
        const val DPAD_RIGHT = 0x0008
        const val START = 0x0010
        const val BACK = 0x0020
        const val LEFT_THUMB = 0x0040
        const val RIGHT_THUMB = 0x0080
        const val LB = 0x0100
        const val RB = 0x0200
        const val GUIDE = 0x0400
        const val A = 0x1000
        const val B = 0x2000
        const val X = 0x4000
        const val Y = 0x8000

        fun isGamepadDevice(device: InputDevice?): Boolean {
            if (device == null || device.isVirtual) return false
            val sources = device.sources
            return (sources and InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD ||
                (sources and InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK
        }

        fun mapKeyCodeToXInputMask(keyCode: Int): Int = when (keyCode) {
            KeyEvent.KEYCODE_BUTTON_A -> A
            KeyEvent.KEYCODE_BUTTON_B -> B
            KeyEvent.KEYCODE_BUTTON_X -> X
            KeyEvent.KEYCODE_BUTTON_Y -> Y
            KeyEvent.KEYCODE_BUTTON_L1 -> LB
            KeyEvent.KEYCODE_BUTTON_R1 -> RB
            KeyEvent.KEYCODE_BUTTON_THUMBL -> LEFT_THUMB
            KeyEvent.KEYCODE_BUTTON_THUMBR -> RIGHT_THUMB
            KeyEvent.KEYCODE_BUTTON_START -> START
            KeyEvent.KEYCODE_BUTTON_SELECT -> BACK
            KeyEvent.KEYCODE_BUTTON_MODE -> GUIDE
            KeyEvent.KEYCODE_DPAD_UP -> DPAD_UP
            KeyEvent.KEYCODE_DPAD_DOWN -> DPAD_DOWN
            KeyEvent.KEYCODE_DPAD_LEFT -> DPAD_LEFT
            KeyEvent.KEYCODE_DPAD_RIGHT -> DPAD_RIGHT
            else -> 0
        }

        fun floatAxisToI16(value: Float): Int {
            val clamped = value.coerceIn(-1f, 1f)
            return (clamped * 32767f).roundToInt().coerceIn(-32768, 32767)
        }

        fun floatTriggerToU8(value: Float): Int {
            return (value.coerceIn(0f, 1f) * 255f).roundToInt().coerceIn(0, 255)
        }
    }

    private data class PadState(
        val deviceId: Int,
        val name: String,
        val padIndex: Int,
        var keyButtons: Int = 0,
        var hatButtons: Int = 0,
        var lt: Int = 0,
        var rt: Int = 0,
        var digitalLt: Boolean = false,
        var digitalRt: Boolean = false,
        var lx: Int = 0,
        var ly: Int = 0,
        var rx: Int = 0,
        var ry: Int = 0
    )

    private val inputManager = appContext.getSystemService(Context.INPUT_SERVICE) as InputManager
    private val mainHandler = Handler(Looper.getMainLooper())
    private val pads = LinkedHashMap<Int, PadState>()

    @Volatile
    private var activeWebView: WebView? = null

    private val _connectedPads = MutableStateFlow<List<AndroidGamepadInfo>>(emptyList())
    val connectedPads: StateFlow<List<AndroidGamepadInfo>> = _connectedPads.asStateFlow()

    fun startListening() {
        refreshConnectedDevices()
        inputManager.registerInputDeviceListener(this, mainHandler)
    }

    fun stopListening() {
        runCatching { inputManager.unregisterInputDeviceListener(this) }
    }

    fun attachWebView(webView: WebView?) {
        activeWebView = webView
        if (webView != null) {
            pads.values.forEach { pushStateToJs(it, connected = true) }
        }
    }

    fun refreshConnectedDevices() {
        val ids = InputDevice.getDeviceIds()
        val liveIds = HashSet<Int>()
        for (id in ids) {
            val dev = InputDevice.getDevice(id)
            if (isGamepadDevice(dev)) {
                liveIds.add(id)
                ensurePad(dev!!)
            }
        }
        val removed = pads.keys.filter { it !in liveIds }
        for (id in removed) {
            pads.remove(id)?.let { pushStateToJs(it, connected = false) }
        }
        emitConnectedFlow()
    }

    private fun ensurePad(dev: InputDevice): PadState {
        pads[dev.id]?.let { return it }
        val usedSlots = pads.values.map { it.padIndex }.toSet()
        val nextSlot = (0..3).firstOrNull { it !in usedSlots } ?: 0
        val created = PadState(
            deviceId = dev.id,
            name = dev.name.ifBlank { "手柄 ${nextSlot + 1}" },
            padIndex = nextSlot
        )
        pads[dev.id] = created
        emitConnectedFlow()
        return created
    }

    private fun emitConnectedFlow() {
        _connectedPads.value = pads.values.map { AndroidGamepadInfo(it.deviceId, it.name, it.padIndex) }
    }

    override fun onInputDeviceAdded(deviceId: Int) {
        val dev = InputDevice.getDevice(deviceId)
        if (isGamepadDevice(dev)) {
            val state = ensurePad(dev!!)
            pushStateToJs(state, connected = true)
        }
    }

    override fun onInputDeviceRemoved(deviceId: Int) {
        pads.remove(deviceId)?.let { removed ->
            emitConnectedFlow()
            pushStateToJs(removed, connected = false)
        }
    }

    override fun onInputDeviceChanged(deviceId: Int) {
        refreshConnectedDevices()
    }

    /**
     * Call from `MainActivity.dispatchKeyEvent` when the remote control WebView is active.
     * Returns true if the event came from a physical gamepad and was consumed.
     */
    fun handleKeyEvent(event: KeyEvent): Boolean {
        if (activeWebView == null) return false
        val dev = event.device
        if (!isGamepadDevice(dev)) return false
        val isDown = event.action == KeyEvent.ACTION_DOWN
        val isUp = event.action == KeyEvent.ACTION_UP
        if (!isDown && !isUp) return false

        val pad = ensurePad(dev)
        when (event.keyCode) {
            KeyEvent.KEYCODE_BUTTON_L2 -> {
                pad.digitalLt = isDown
                if (!isDown) pad.lt = 0 else if (pad.lt < 200) pad.lt = 255
                pushStateToJs(pad, connected = true)
                return true
            }
            KeyEvent.KEYCODE_BUTTON_R2 -> {
                pad.digitalRt = isDown
                if (!isDown) pad.rt = 0 else if (pad.rt < 200) pad.rt = 255
                pushStateToJs(pad, connected = true)
                return true
            }
        }
        val mask = mapKeyCodeToXInputMask(event.keyCode)
        if (mask == 0) return false
        pad.keyButtons = if (isDown) (pad.keyButtons or mask) else (pad.keyButtons and mask.inv())
        pushStateToJs(pad, connected = true)
        return true
    }

    /**
     * Call from `MainActivity.dispatchGenericMotionEvent` when the remote control WebView is active.
     */
    fun handleMotionEvent(event: MotionEvent): Boolean {
        if (activeWebView == null) return false
        if ((event.source and InputDevice.SOURCE_JOYSTICK) != InputDevice.SOURCE_JOYSTICK &&
            (event.source and InputDevice.SOURCE_GAMEPAD) != InputDevice.SOURCE_GAMEPAD
        ) {
            return false
        }
        if (event.action != MotionEvent.ACTION_MOVE) return false
        val dev = event.device ?: return false
        if (!isGamepadDevice(dev)) return false

        val pad = ensurePad(dev)
        val lx = readCenteredAxis(event, dev, MotionEvent.AXIS_X)
        val ly = readCenteredAxis(event, dev, MotionEvent.AXIS_Y)
        // Standard Android controllers map right stick to AXIS_Z / AXIS_RZ (fallback AXIS_RX / AXIS_RY)
        val hasZ = dev.getMotionRange(MotionEvent.AXIS_Z, event.source) != null
        val rx = readCenteredAxis(event, dev, if (hasZ) MotionEvent.AXIS_Z else MotionEvent.AXIS_RX)
        val ry = readCenteredAxis(event, dev, if (hasZ) MotionEvent.AXIS_RZ else MotionEvent.AXIS_RY)

        val ltRaw = maxOf(
            event.getAxisValue(MotionEvent.AXIS_LTRIGGER),
            event.getAxisValue(MotionEvent.AXIS_BRAKE)
        )
        val rtRaw = maxOf(
            event.getAxisValue(MotionEvent.AXIS_RTRIGGER),
            event.getAxisValue(MotionEvent.AXIS_GAS)
        )

        val hatX = event.getAxisValue(MotionEvent.AXIS_HAT_X)
        val hatY = event.getAxisValue(MotionEvent.AXIS_HAT_Y)
        var hatBits = 0
        if (hatX <= -0.5f) hatBits = hatBits or DPAD_LEFT
        if (hatX >= 0.5f) hatBits = hatBits or DPAD_RIGHT
        if (hatY <= -0.5f) hatBits = hatBits or DPAD_UP
        if (hatY >= 0.5f) hatBits = hatBits or DPAD_DOWN

        pad.hatButtons = hatBits
        pad.lx = floatAxisToI16(lx)
        // Android Y axis is negative-up; XInput Y axis is positive-up!
        pad.ly = floatAxisToI16(-ly)
        pad.rx = floatAxisToI16(rx)
        pad.ry = floatAxisToI16(-ry)
        pad.lt = if (pad.digitalLt) maxOf(255, floatTriggerToU8(ltRaw)) else floatTriggerToU8(ltRaw)
        pad.rt = if (pad.digitalRt) maxOf(255, floatTriggerToU8(rtRaw)) else floatTriggerToU8(rtRaw)

        pushStateToJs(pad, connected = true)
        return true
    }

    private fun readCenteredAxis(event: MotionEvent, dev: InputDevice, axis: Int): Float {
        val range = dev.getMotionRange(axis, event.source) ?: return 0f
        val value = event.getAxisValue(axis)
        return if (abs(value) > range.flat) value else 0f
    }

    private fun pushStateToJs(pad: PadState, connected: Boolean) {
        val wv = activeWebView ?: return
        val payload = JSONObject().apply {
            put("deviceId", pad.deviceId)
            put("name", pad.name)
            put("padIndex", pad.padIndex)
            put("buttons", pad.keyButtons or pad.hatButtons)
            put("lt", pad.lt)
            put("rt", pad.rt)
            put("lx", pad.lx)
            put("ly", pad.ly)
            put("rx", pad.rx)
            put("ry", pad.ry)
            put("connected", connected)
        }.toString()
        mainHandler.post {
            wv.evaluateJavascript("window.__onNativeGamepadState && window.__onNativeGamepadState($payload);", null)
        }
    }

    @JavascriptInterface
    fun listGamepadsJson(): String {
        val arr = JSONArray()
        pads.values.forEach { p ->
            arr.put(
                JSONObject().apply {
                    put("deviceId", p.deviceId)
                    put("name", p.name)
                    put("padIndex", p.padIndex)
                }
            )
        }
        return arr.toString()
    }

    @JavascriptInterface
    fun vibrate(padIndex: Int, largeMotor: Int, smallMotor: Int) {
        val strength = maxOf(largeMotor, smallMotor).coerceIn(0, 255)
        mainHandler.post {
            runCatching {
                val targetPad = pads.values.firstOrNull { it.padIndex == padIndex }
                val dev = targetPad?.let { InputDevice.getDevice(it.deviceId) }
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && dev != null) {
                    val vm = dev.vibratorManager
                    if (vm.vibratorIds.isNotEmpty()) {
                        if (strength <= 0) {
                            vm.cancel()
                        } else {
                            vm.defaultVibrator.vibrate(
                                VibrationEffect.createOneShot(140L, strength.coerceIn(1, 255))
                            )
                        }
                        return@post
                    }
                }
                // Fallback to phone haptic motor when controller lacks Android rumble support
                val phoneVib: Vibrator? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                    (appContext.getSystemService(Context.VIBRATOR_MANAGER_SERVICE) as? VibratorManager)?.defaultVibrator
                } else {
                    @Suppress("DEPRECATION")
                    appContext.getSystemService(Context.VIBRATOR_SERVICE) as? Vibrator
                }
                if (phoneVib != null && phoneVib.hasVibrator()) {
                    if (strength <= 0) {
                        phoneVib.cancel()
                    } else {
                        phoneVib.vibrate(
                            VibrationEffect.createOneShot(80L, (strength / 2).coerceIn(1, 255))
                        )
                    }
                }
            }
        }
    }
}
