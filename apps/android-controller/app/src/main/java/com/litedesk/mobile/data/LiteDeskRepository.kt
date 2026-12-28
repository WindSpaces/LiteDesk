package com.litedesk.mobile.data

import android.content.Context
import android.os.Build
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import com.litedesk.mobile.BuildConfig
import com.litedesk.mobile.model.AndroidHostConfig
import com.litedesk.mobile.model.LiteDeskAppSettings
import com.litedesk.mobile.model.RemoteTargetPreset
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import java.security.SecureRandom
import java.util.UUID

private val Context.liteDeskStore by preferencesDataStore(name = "litedesk_mobile_store")

class LiteDeskRepository(private val context: Context) {

    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

    private object Keys {
        val PRESETS = stringPreferencesKey("remote_presets_json")
        val HOST_CONFIG = stringPreferencesKey("android_host_config_json")
        val SETTINGS = stringPreferencesKey("app_settings_json")
    }

    val presetsFlow: Flow<List<RemoteTargetPreset>> = context.liteDeskStore.data.map { prefs ->
        val raw = prefs[Keys.PRESETS].orEmpty()
        if (raw.isBlank()) emptyList()
        else runCatching { json.decodeFromString<List<RemoteTargetPreset>>(raw) }.getOrDefault(emptyList())
    }

    val settingsFlow: Flow<LiteDeskAppSettings> = context.liteDeskStore.data.map { prefs ->
        val raw = prefs[Keys.SETTINGS].orEmpty()
        val parsed = if (raw.isBlank()) defaultAppSettings()
        else runCatching { json.decodeFromString<LiteDeskAppSettings>(raw) }.getOrElse { defaultAppSettings() }
        parsed.copy(
            defaultServerUrl = parsed.defaultServerUrl.ifBlank { BuildConfig.DEFAULT_SERVER_URL },
            defaultServerToken = parsed.defaultServerToken.ifBlank { BuildConfig.DEFAULT_SERVER_TOKEN },
            defaultCertFingerprint = parsed.defaultCertFingerprint.ifBlank { BuildConfig.DEFAULT_CERT_FINGERPRINT },
            updateBaseUrl = parsed.updateBaseUrl.ifBlank { BuildConfig.DEFAULT_UPDATE_URL }
        )
    }

    val hostConfigFlow: Flow<AndroidHostConfig> = context.liteDeskStore.data.map { prefs ->
        val raw = prefs[Keys.HOST_CONFIG].orEmpty()
        if (raw.isBlank()) generateDefaultHostConfig()
        else runCatching { json.decodeFromString<AndroidHostConfig>(raw) }.getOrElse { generateDefaultHostConfig() }
    }

    suspend fun ensureInitialized() {
        val prefs = context.liteDeskStore.data.first()
        if (prefs[Keys.HOST_CONFIG].isNullOrBlank()) {
            saveHostConfig(generateDefaultHostConfig())
        }
    }

    suspend fun savePreset(preset: RemoteTargetPreset, select: Boolean = true): RemoteTargetPreset {
        val clean = preset.copy(
            id = preset.id.ifBlank { UUID.randomUUID().toString() },
            name = preset.name.trim().ifBlank { preset.deviceId.trim() },
            deviceId = preset.deviceId.trim(),
            serverUrl = preset.serverUrl.trim(),
            serverToken = preset.serverToken.trim(),
            certFingerprint = preset.certFingerprint.trim(),
            updatedAt = System.currentTimeMillis()
        )
        context.liteDeskStore.edit { prefs ->
            val current = prefs[Keys.PRESETS]?.let {
                runCatching { json.decodeFromString<List<RemoteTargetPreset>>(it) }.getOrNull()
            }.orEmpty().toMutableList()
            val idx = current.indexOfFirst { it.id == clean.id }
            if (idx >= 0) current[idx] = clean else current.add(0, clean)
            prefs[Keys.PRESETS] = json.encodeToString(current)
            if (select) {
                val curSettings = prefs[Keys.SETTINGS]?.let {
                    runCatching { json.decodeFromString<LiteDeskAppSettings>(it) }.getOrNull()
                } ?: LiteDeskAppSettings()
                prefs[Keys.SETTINGS] = json.encodeToString(curSettings.copy(selectedPresetId = clean.id))
            }
        }
        return clean
    }

    suspend fun deletePreset(id: String) {
        context.liteDeskStore.edit { prefs ->
            val current = prefs[Keys.PRESETS]?.let {
                runCatching { json.decodeFromString<List<RemoteTargetPreset>>(it) }.getOrNull()
            }.orEmpty().filterNot { it.id == id }
            prefs[Keys.PRESETS] = json.encodeToString(current)
        }
    }

    suspend fun recordPresetConnected(id: String) {
        context.liteDeskStore.edit { prefs ->
            val current = prefs[Keys.PRESETS]?.let {
                runCatching { json.decodeFromString<List<RemoteTargetPreset>>(it) }.getOrNull()
            }.orEmpty().map {
                if (it.id == id) it.copy(lastConnectedAt = System.currentTimeMillis()) else it
            }
            prefs[Keys.PRESETS] = json.encodeToString(current)
        }
    }

    suspend fun updateSettings(transform: (LiteDeskAppSettings) -> LiteDeskAppSettings) {
        context.liteDeskStore.edit { prefs ->
            val cur = prefs[Keys.SETTINGS]?.let {
                runCatching { json.decodeFromString<LiteDeskAppSettings>(it) }.getOrNull()
            } ?: LiteDeskAppSettings()
            prefs[Keys.SETTINGS] = json.encodeToString(transform(cur))
        }
    }

    suspend fun saveHostConfig(config: AndroidHostConfig) {
        val clean = config.copy(
            deviceId = config.deviceId.trim().ifBlank { generateDeviceId() },
            deviceName = config.deviceName.trim().ifBlank { defaultPhoneName() },
            password = config.password.trim().ifBlank { generatePassword() },
            serverUrl = config.serverUrl.trim(),
            serverToken = config.serverToken.trim(),
            certFingerprint = config.certFingerprint.trim(),
            targetFps = config.targetFps.coerceIn(15, 60),
            maxBitrateKbps = config.maxBitrateKbps.coerceIn(800, 12_000)
        )
        context.liteDeskStore.edit { prefs ->
            prefs[Keys.HOST_CONFIG] = json.encodeToString(clean)
        }
    }

    private fun defaultAppSettings(): LiteDeskAppSettings {
        return LiteDeskAppSettings(
            defaultServerUrl = BuildConfig.DEFAULT_SERVER_URL,
            defaultServerToken = BuildConfig.DEFAULT_SERVER_TOKEN,
            defaultCertFingerprint = BuildConfig.DEFAULT_CERT_FINGERPRINT,
            updateBaseUrl = BuildConfig.DEFAULT_UPDATE_URL
        )
    }

    private fun generateDefaultHostConfig(): AndroidHostConfig {
        return AndroidHostConfig(
            deviceId = generateDeviceId(),
            deviceName = defaultPhoneName(),
            password = generatePassword(),
            requireApproval = true,
            targetFps = 30,
            maxBitrateKbps = 3500
        )
    }

    companion object {
        private val alphabet = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghjkmnpqrstuvwxyz23456789"
        private val rng = SecureRandom()

        fun generateDeviceId(): String {
            val suffix = (1..6).map { "abcdefghijklmnopqrstuvwxyz0123456789"[rng.nextInt(36)] }.joinToString("")
            return "phone-$suffix"
        }

        fun generatePassword(len: Int = 10): String {
            return (1..len).map { alphabet[rng.nextInt(alphabet.length)] }.joinToString("")
        }

        fun defaultPhoneName(): String {
            val model = Build.MODEL?.trim().orEmpty()
            return if (model.isNotEmpty()) model else "Android 手机"
        }
    }
}
