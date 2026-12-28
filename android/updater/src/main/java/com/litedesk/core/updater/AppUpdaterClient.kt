package com.litedesk.core.updater

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import okhttp3.OkHttpClient
import okhttp3.Request
import java.io.File
import java.io.FileOutputStream
import java.net.URI
import java.security.MessageDigest
import java.util.concurrent.TimeUnit

@Serializable
data class SharedAppUpdateInfo(
    val available: Boolean = false,
    val versionCode: Int = 0,
    val versionName: String = "",
    val fileName: String = "",
    val sizeBytes: Long = 0L,
    val sha256: String = "",
    val changelog: String = "",
    val publishedAt: Long = 0L,
    val downloadPath: String = "/api/litedesk-mobile/download"
)

/**
 * Shared Cloud OTA update checker, streaming downloader & SHA-256 integrity verifier.
 */
class SharedAppUpdaterClient(
    private val latestPath: String = "/api/litedesk-mobile/latest"
) {

    private val json = Json {
        ignoreUnknownKeys = true
        isLenient = true
    }

    private val client = OkHttpClient.Builder()
        .connectTimeout(12, TimeUnit.SECONDS)
        .readTimeout(60, TimeUnit.SECONDS)
        .build()

    fun resolveUpdateBaseUrl(
        explicitUpdateUrl: String,
        signalingServerUrl: String,
        buildDefaultUpdateUrl: String = ""
    ): String {
        val explicit = explicitUpdateUrl.trim().trimEnd('/')
        if (explicit.startsWith("http://", true) || explicit.startsWith("https://", true)) {
            return explicit
        }
        val srv = signalingServerUrl.trim()
        if (srv.isNotBlank()) {
            val host = runCatching {
                val norm = srv.replaceFirst(Regex("^wss://", RegexOption.IGNORE_CASE), "https://")
                    .replaceFirst(Regex("^ws://", RegexOption.IGNORE_CASE), "http://")
                URI(norm).host
            }.getOrNull()
            if (!host.isNullOrBlank()) {
                return "http://$host:8765"
            }
        }
        return buildDefaultUpdateUrl.trim().trimEnd('/')
    }

    suspend fun checkLatestUpdate(baseUrl: String, token: String): Result<SharedAppUpdateInfo> =
        withContext(Dispatchers.IO) {
            runCatching {
                val cleanBase = baseUrl.trim().trimEnd('/')
                require(cleanBase.startsWith("http://", true) || cleanBase.startsWith("https://", true)) {
                    "尚未配置有效的更新服务地址（请先在设置中填写服务器地址或更新地址）"
                }
                val rel = if (latestPath.startsWith("/")) latestPath else "/$latestPath"
                val reqBuilder = Request.Builder()
                    .url("$cleanBase$rel")
                    .get()
                if (token.isNotBlank()) {
                    reqBuilder.header("Authorization", "Bearer ${token.trim()}")
                }
                client.newCall(reqBuilder.build()).execute().use { resp ->
                    val body = resp.body?.string().orEmpty()
                    if (!resp.isSuccessful) {
                        val hint = if (resp.code == 401) "更新令牌无效，请核对服务器 Token" else "HTTP ${resp.code}"
                        throw IllegalStateException("检查更新失败：$hint")
                    }
                    json.decodeFromString<SharedAppUpdateInfo>(body)
                }
            }
        }

    suspend fun downloadApk(
        baseUrl: String,
        token: String,
        downloadPath: String,
        destFile: File,
        expectedSha256: String,
        onProgress: (downloaded: Long, total: Long) -> Unit
    ): Result<File> = withContext(Dispatchers.IO) {
        runCatching {
            val cleanBase = baseUrl.trim().trimEnd('/')
            val rel = if (downloadPath.startsWith("/")) downloadPath else "/$downloadPath"
            val reqBuilder = Request.Builder().url("$cleanBase$rel").get()
            if (token.isNotBlank()) {
                reqBuilder.header("Authorization", "Bearer ${token.trim()}")
            }
            destFile.parentFile?.mkdirs()
            val partFile = File(destFile.parentFile, "${destFile.name}.part")
            if (partFile.exists()) partFile.delete()

            client.newCall(reqBuilder.build()).execute().use { resp ->
                if (!resp.isSuccessful) {
                    throw IllegalStateException("下载安装包失败：HTTP ${resp.code}")
                }
                val body = resp.body ?: throw IllegalStateException("服务器返回空安装包")
                val total = body.contentLength()
                val digest = MessageDigest.getInstance("SHA-256")
                var downloaded = 0L
                val buf = ByteArray(32 * 1024)
                body.byteStream().use { input ->
                    FileOutputStream(partFile).use { output ->
                        while (true) {
                            val n = input.read(buf)
                            if (n <= 0) break
                            output.write(buf, 0, n)
                            digest.update(buf, 0, n)
                            downloaded += n
                            onProgress(downloaded, total)
                        }
                        output.flush()
                    }
                }
                val actualSha = digest.digest().joinToString("") { "%02X".format(it) }
                val exp = expectedSha256.trim().uppercase()
                if (exp.length == 64 && actualSha != exp) {
                    partFile.delete()
                    throw IllegalStateException("安装包 SHA-256 校验失败，已自动取消安装")
                }
                if (destFile.exists()) destFile.delete()
                if (!partFile.renameTo(destFile)) {
                    partFile.copyTo(destFile, overwrite = true)
                    partFile.delete()
                }
                destFile
            }
        }
    }
}
