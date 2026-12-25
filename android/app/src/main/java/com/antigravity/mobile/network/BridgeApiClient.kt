package com.antigravity.mobile.network

import com.antigravity.mobile.model.AppUpdateInfo
import com.antigravity.mobile.model.BridgeVerifyResponse
import com.antigravity.mobile.model.ErrorEnvelope
import com.antigravity.mobile.remote.LiteDeskRemoteInfo
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.File
import java.io.FileOutputStream
import java.security.MessageDigest
import java.util.concurrent.TimeUnit

class BridgeApiClient {

    private val json = Json {
        ignoreUnknownKeys = true
        isLenient = true
        encodeDefaults = true
    }

    private val apiClient = OkHttpClient.Builder()
        .connectTimeout(10, TimeUnit.SECONDS)
        .readTimeout(20, TimeUnit.SECONDS)
        .writeTimeout(15, TimeUnit.SECONDS)
        .build()

    private val downloadClient = OkHttpClient.Builder()
        .connectTimeout(15, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .writeTimeout(15, TimeUnit.SECONDS)
        .build()

    suspend fun verifyConnection(
        serverUrl: String,
        token: String
    ): Result<BridgeVerifyResponse> = withContext(Dispatchers.IO) {
        val base = serverUrl.trimEnd('/')
        executeJson<BridgeVerifyResponse>(
            Request.Builder()
                .url("$base/api/auth/verify")
                .header("Authorization", "Bearer $token")
                .get()
                .build()
        )
    }

    suspend fun getRemoteDesktopInfo(
        serverUrl: String,
        token: String
    ): Result<LiteDeskRemoteInfo> = withContext(Dispatchers.IO) {
        val base = serverUrl.trimEnd('/')
        executeJson<LiteDeskRemoteInfo>(
            Request.Builder()
                .url("$base/api/remote-desktop/info")
                .header("Authorization", "Bearer $token")
                .get()
                .build()
        )
    }

    suspend fun checkAppUpdate(
        serverUrl: String,
        token: String
    ): Result<AppUpdateInfo> = withContext(Dispatchers.IO) {
        val base = serverUrl.trimEnd('/')
        executeJson<AppUpdateInfo>(
            Request.Builder()
                .url("$base/api/app/latest")
                .header("Authorization", "Bearer $token")
                .get()
                .build()
        )
    }

    suspend fun downloadAppUpdate(
        serverUrl: String,
        token: String,
        downloadPath: String,
        destFile: File,
        expectedSha256: String,
        onProgress: (downloadedBytes: Long, totalBytes: Long) -> Unit
    ): Result<File> = withContext(Dispatchers.IO) {
        runCatching {
            val base = serverUrl.trimEnd('/')
            val relPath = if (downloadPath.startsWith("/")) downloadPath else "/$downloadPath"
            val request = Request.Builder()
                .url("$base$relPath")
                .header("Authorization", "Bearer $token")
                .get()
                .build()

            destFile.parentFile?.mkdirs()
            val partFile = File(destFile.parentFile, "${destFile.name}.part")
            if (partFile.exists()) partFile.delete()

            downloadClient.newCall(request).execute().use { resp ->
                if (!resp.isSuccessful) {
                    throw IllegalStateException(parseErrorMessage(resp.body?.string(), resp.code))
                }
                val body = resp.body ?: throw IllegalStateException("服务器返回空安装包")
                val totalBytes = body.contentLength()
                val digest = MessageDigest.getInstance("SHA-256")
                var downloaded = 0L
                var lastEmit = 0L
                val buffer = ByteArray(32 * 1024)

                body.byteStream().use { input ->
                    FileOutputStream(partFile).use { output ->
                        while (true) {
                            val read = input.read(buffer)
                            if (read <= 0) break
                            output.write(buffer, 0, read)
                            digest.update(buffer, 0, read)
                            downloaded += read
                            val now = System.currentTimeMillis()
                            if (now - lastEmit >= 120L || (totalBytes > 0 && downloaded >= totalBytes)) {
                                lastEmit = now
                                onProgress(downloaded, totalBytes)
                            }
                        }
                        output.flush()
                    }
                }

                val actualSha = digest.digest().joinToString("") { b -> "%02X".format(b) }
                val expectedClean = expectedSha256.trim().uppercase()
                if (expectedClean.length == 64 && actualSha != expectedClean) {
                    partFile.delete()
                    throw IllegalStateException("安装包 SHA-256 校验不匹配，下载可能损坏，请重试")
                }

                if (destFile.exists()) destFile.delete()
                if (!partFile.renameTo(destFile)) {
                    partFile.copyTo(destFile, overwrite = true)
                    partFile.delete()
                }
                onProgress(downloaded, if (totalBytes > 0) totalBytes else downloaded)
                destFile
            }
        }
    }

    private inline fun <reified T> executeJson(request: Request): Result<T> {
        return runCatching {
            apiClient.newCall(request).execute().use { resp ->
                val raw = resp.body?.string().orEmpty()
                if (!resp.isSuccessful) {
                    throw IllegalStateException(parseErrorMessage(raw, resp.code))
                }
                json.decodeFromString<T>(raw)
            }
        }
    }

    private fun parseErrorMessage(raw: String?, statusCode: Int): String {
        if (!raw.isNullOrBlank()) {
            val env = runCatching { json.decodeFromString<ErrorEnvelope>(raw) }.getOrNull()
            if (!env?.error.isNullOrBlank()) return env!!.error
        }
        return when (statusCode) {
            401 -> "访问令牌无效，请重新扫码或检查 Token"
            404 -> "目标接口不存在"
            else -> "请求失败 (HTTP $statusCode)"
        }
    }
}
