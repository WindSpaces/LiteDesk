package com.antigravity.mobile.scanner

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.net.Uri
import androidx.camera.core.ImageProxy
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.LuminanceSource
import com.google.zxing.MultiFormatReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.RGBLuminanceSource
import com.google.zxing.common.GlobalHistogramBinarizer
import com.google.zxing.common.HybridBinarizer
import kotlin.math.max
import kotlin.math.roundToInt

/**
 * Pure offline QR decoder powered by ZXing Core (zero Google Play Services dependency).
 * Handles CameraX YUV_420_888 frames (with proper rowStride handling) and gallery images.
 */
class QrCodeDecoder {

    private val reader = MultiFormatReader().apply {
        setHints(
            mapOf(
                DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
                DecodeHintType.TRY_HARDER to true,
                DecodeHintType.ALSO_INVERTED to true,
                DecodeHintType.CHARACTER_SET to "UTF-8"
            )
        )
    }

    fun decodeImageProxy(imageProxy: ImageProxy): String? {
        val plane = imageProxy.planes.firstOrNull() ?: return null
        val width = imageProxy.width
        val height = imageProxy.height
        val rowStride = plane.rowStride
        val pixelStride = plane.pixelStride
        val buffer = plane.buffer
        buffer.rewind()

        val yBytes = ByteArray(width * height)
        if (pixelStride == 1 && rowStride == width) {
            buffer.get(yBytes, 0, yBytes.size)
        } else {
            val rowBuffer = ByteArray(rowStride)
            for (row in 0 until height) {
                val remaining = buffer.remaining()
                if (remaining <= 0) break
                val toRead = minOf(rowStride, remaining)
                buffer.get(rowBuffer, 0, toRead)
                if (pixelStride == 1) {
                    System.arraycopy(rowBuffer, 0, yBytes, row * width, minOf(width, toRead))
                } else {
                    for (col in 0 until width) {
                        val srcIdx = col * pixelStride
                        if (srcIdx < toRead) {
                            yBytes[row * width + col] = rowBuffer[srcIdx]
                        }
                    }
                }
            }
        }

        // First try the centered 75% viewfinder crop (faster and cleaner)
        val cropW = (width * 0.75f).roundToInt().coerceAtLeast(1)
        val cropH = (height * 0.75f).roundToInt().coerceAtLeast(1)
        val left = (width - cropW) / 2
        val top = (height - cropH) / 2

        val croppedSource = PlanarYUVLuminanceSource(
            yBytes,
            width,
            height,
            left,
            top,
            cropW,
            cropH,
            false
        )
        decodeLuminance(croppedSource)?.let { return it }

        // Fallback to full frame
        val fullSource = PlanarYUVLuminanceSource(
            yBytes,
            width,
            height,
            0,
            0,
            width,
            height,
            false
        )
        return decodeLuminance(fullSource)
    }

    fun decodeFromUri(context: Context, uri: Uri): String? {
        val boundsOptions = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        context.contentResolver.openInputStream(uri)?.use { stream ->
            BitmapFactory.decodeStream(stream, null, boundsOptions)
        }

        val maxDim = max(boundsOptions.outWidth, boundsOptions.outHeight)
        var sampleSize = 1
        while (maxDim / sampleSize > 1600) {
            sampleSize *= 2
        }

        val decodeOptions = BitmapFactory.Options().apply {
            inSampleSize = sampleSize
            inPreferredConfig = Bitmap.Config.ARGB_8888
        }

        val bitmap = context.contentResolver.openInputStream(uri)?.use { stream ->
            BitmapFactory.decodeStream(stream, null, decodeOptions)
        } ?: return null

        return try {
            decodeBitmap(bitmap)
        } finally {
            bitmap.recycle()
        }
    }

    fun decodeBitmap(bitmap: Bitmap): String? {
        val safeBitmap = if (bitmap.config != Bitmap.Config.ARGB_8888) {
            bitmap.copy(Bitmap.Config.ARGB_8888, false)
        } else {
            bitmap
        }
        val w = safeBitmap.width
        val h = safeBitmap.height
        val pixels = IntArray(w * h)
        safeBitmap.getPixels(pixels, 0, w, 0, 0, w, h)
        if (safeBitmap !== bitmap) {
            safeBitmap.recycle()
        }
        val source = RGBLuminanceSource(w, h, pixels)
        return decodeLuminance(source)
    }

    private fun decodeLuminance(source: LuminanceSource): String? {
        return try {
            reader.decodeWithState(BinaryBitmap(HybridBinarizer(source))).text
        } catch (_: Exception) {
            try {
                reader.reset()
                reader.decodeWithState(BinaryBitmap(GlobalHistogramBinarizer(source))).text
            } catch (_: Exception) {
                null
            }
        } finally {
            reader.reset()
        }
    }
}
