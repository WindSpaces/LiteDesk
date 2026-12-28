package com.antigravity.mobile.data

import android.content.Context
import androidx.datastore.core.DataStore
import androidx.datastore.preferences.core.Preferences
import androidx.datastore.preferences.core.edit
import androidx.datastore.preferences.core.stringPreferencesKey
import androidx.datastore.preferences.preferencesDataStore
import com.antigravity.mobile.model.AppSettings
import com.antigravity.mobile.model.BackupPayload
import com.antigravity.mobile.model.BridgeConfig
import com.antigravity.mobile.model.LinkItem
import com.antigravity.mobile.model.RemoteComputerPreset
import com.antigravity.mobile.util.AntigravityUrlParser
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import java.util.UUID

private val Context.antigravityDataStore: DataStore<Preferences> by preferencesDataStore(
    name = "antigravity_mobile_prefs"
)

class LinkRepository(private val context: Context) {

    private val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
        prettyPrint = true
    }

    private object Keys {
        val LINKS_JSON = stringPreferencesKey("links_json")
        val SETTINGS_JSON = stringPreferencesKey("settings_json")
        val BRIDGE_CONFIG_JSON = stringPreferencesKey("bridge_config_json")
        val REMOTE_PRESETS_JSON = stringPreferencesKey("remote_presets_json")
    }

    val linksFlow: Flow<List<LinkItem>> = context.antigravityDataStore.data.map { prefs ->
        val raw = prefs[Keys.LINKS_JSON]
        val parsed = if (raw.isNullOrBlank()) {
            defaultLinks()
        } else {
            runCatching { json.decodeFromString<List<LinkItem>>(raw) }
                .getOrElse { defaultLinks() }
        }
        ensureNormalizedList(parsed)
    }

    val settingsFlow: Flow<AppSettings> = context.antigravityDataStore.data.map { prefs ->
        val raw = prefs[Keys.SETTINGS_JSON]
        if (raw.isNullOrBlank()) {
            AppSettings()
        } else {
            runCatching { json.decodeFromString<AppSettings>(raw) }
                .getOrElse { AppSettings() }
        }
    }

    val bridgeConfigFlow: Flow<BridgeConfig> = context.antigravityDataStore.data.map { prefs ->
        val raw = prefs[Keys.BRIDGE_CONFIG_JSON]
        if (raw.isNullOrBlank()) {
            BridgeConfig()
        } else {
            runCatching { json.decodeFromString<BridgeConfig>(raw) }
                .getOrElse { BridgeConfig() }
        }
    }

    val remotePresetsFlow: Flow<List<RemoteComputerPreset>> = context.antigravityDataStore.data.map { prefs ->
        decodeRemotePresets(prefs[Keys.REMOTE_PRESETS_JSON])
    }

    suspend fun saveRemotePreset(
        id: String? = null,
        name: String,
        deviceId: String,
        password: String,
        serverUrl: String = "",
        serverToken: String = "",
        certFingerprint: String = "",
        insecureTls: Boolean = false,
        qualityPreset: String = "hd",
        targetFps: Int = 60,
        autoAdapt: Boolean = true,
        selectAfterSave: Boolean = true
    ): Result<RemoteComputerPreset> {
        val cleanDeviceId = deviceId.trim()
        if (cleanDeviceId.isEmpty()) {
            return Result.failure(IllegalArgumentException("请填写被控电脑设备 ID"))
        }
        val cleanName = name.trim().ifEmpty { cleanDeviceId }
        val cleanServer = serverUrl.trim()
        if (cleanServer.isNotEmpty() &&
            !cleanServer.startsWith("wss://", ignoreCase = true) &&
            !cleanServer.startsWith("ws://", ignoreCase = true)
        ) {
            return Result.failure(IllegalArgumentException("信令服务器地址需以 wss:// 或 ws:// 开头"))
        }
        val cleanQuality = when (qualityPreset) {
            "ultra", "hd", "sd", "smooth" -> qualityPreset
            else -> "hd"
        }
        val cleanFps = when (targetFps) {
            30, 60, 90 -> targetFps
            else -> 60
        }
        val cleanMode = if (cleanFps >= 60) "smooth_low_latency" else "office_clarity"

        var saved: RemoteComputerPreset? = null
        context.antigravityDataStore.edit { prefs ->
            val current = decodeRemotePresets(prefs[Keys.REMOTE_PRESETS_JSON]).toMutableList()
            val idx = if (id != null) current.indexOfFirst { it.id == id } else -1
            if (idx >= 0) {
                val old = current[idx]
                val updated = old.copy(
                    name = cleanName,
                    deviceId = cleanDeviceId,
                    password = password,
                    serverUrl = cleanServer,
                    serverToken = serverToken.trim(),
                    certFingerprint = certFingerprint.trim(),
                    insecureTls = insecureTls,
                    defaultMode = cleanMode,
                    qualityPreset = cleanQuality,
                    targetFps = cleanFps,
                    autoAdapt = autoAdapt
                )
                current[idx] = updated
                saved = updated
            } else {
                val created = RemoteComputerPreset(
                    id = UUID.randomUUID().toString(),
                    name = cleanName,
                    deviceId = cleanDeviceId,
                    password = password,
                    serverUrl = cleanServer,
                    serverToken = serverToken.trim(),
                    certFingerprint = certFingerprint.trim(),
                    insecureTls = insecureTls,
                    defaultMode = cleanMode,
                    qualityPreset = cleanQuality,
                    targetFps = cleanFps,
                    autoAdapt = autoAdapt,
                    isBridgeSynced = false,
                    createdAt = System.currentTimeMillis()
                )
                current.add(0, created)
                saved = created
            }

            prefs[Keys.REMOTE_PRESETS_JSON] = json.encodeToString(current)
            if (selectAfterSave && saved != null) {
                val currentSettings = decodeSettings(prefs[Keys.SETTINGS_JSON])
                prefs[Keys.SETTINGS_JSON] = json.encodeToString(
                    currentSettings.copy(selectedRemotePresetId = saved!!.id)
                )
            }
        }
        return Result.success(saved!!)
    }

    suspend fun upsertBridgeSyncedPreset(
        defaultName: String,
        deviceId: String,
        password: String,
        serverUrl: String,
        serverToken: String,
        certFingerprint: String,
        insecureTls: Boolean
    ): RemoteComputerPreset? {
        val cleanDeviceId = deviceId.trim()
        if (cleanDeviceId.isEmpty()) return null
        var synced: RemoteComputerPreset? = null
        context.antigravityDataStore.edit { prefs ->
            val current = decodeRemotePresets(prefs[Keys.REMOTE_PRESETS_JSON]).toMutableList()
            val idx = current.indexOfFirst { it.isBridgeSynced }
                .takeIf { it >= 0 }
                ?: current.indexOfFirst { it.deviceId.equals(cleanDeviceId, ignoreCase = true) }

            if (idx >= 0) {
                val old = current[idx]
                val updated = old.copy(
                    name = old.name.ifBlank { defaultName.ifBlank { cleanDeviceId } },
                    deviceId = cleanDeviceId,
                    password = password.ifBlank { old.password },
                    serverUrl = serverUrl.trim().ifBlank { old.serverUrl },
                    serverToken = serverToken.trim().ifBlank { old.serverToken },
                    certFingerprint = certFingerprint.trim().ifBlank { old.certFingerprint },
                    insecureTls = insecureTls,
                    isBridgeSynced = true
                )
                current[idx] = updated
                synced = updated
            } else {
                val created = RemoteComputerPreset(
                    id = "bridge-synced-primary",
                    name = defaultName.ifBlank { cleanDeviceId },
                    deviceId = cleanDeviceId,
                    password = password,
                    serverUrl = serverUrl.trim(),
                    serverToken = serverToken.trim(),
                    certFingerprint = certFingerprint.trim(),
                    insecureTls = insecureTls,
                    defaultMode = "office_clarity",
                    isBridgeSynced = true,
                    createdAt = System.currentTimeMillis()
                )
                current.add(0, created)
                synced = created
            }

            prefs[Keys.REMOTE_PRESETS_JSON] = json.encodeToString(current)
            val currentSettings = decodeSettings(prefs[Keys.SETTINGS_JSON])
            val selectedValid = currentSettings.selectedRemotePresetId != null &&
                current.any { it.id == currentSettings.selectedRemotePresetId }
            if (!selectedValid && synced != null) {
                prefs[Keys.SETTINGS_JSON] = json.encodeToString(
                    currentSettings.copy(selectedRemotePresetId = synced!!.id)
                )
            }
        }
        return synced
    }

    suspend fun selectRemotePreset(id: String) {
        context.antigravityDataStore.edit { prefs ->
            val currentSettings = decodeSettings(prefs[Keys.SETTINGS_JSON])
            prefs[Keys.SETTINGS_JSON] = json.encodeToString(
                currentSettings.copy(selectedRemotePresetId = id)
            )
        }
    }

    suspend fun recordRemotePresetConnected(id: String) {
        context.antigravityDataStore.edit { prefs ->
            val current = decodeRemotePresets(prefs[Keys.REMOTE_PRESETS_JSON]).map { item ->
                if (item.id == id) item.copy(lastConnectedAt = System.currentTimeMillis()) else item
            }
            prefs[Keys.REMOTE_PRESETS_JSON] = json.encodeToString(current)
            val currentSettings = decodeSettings(prefs[Keys.SETTINGS_JSON])
            prefs[Keys.SETTINGS_JSON] = json.encodeToString(
                currentSettings.copy(selectedRemotePresetId = id)
            )
        }
    }

    suspend fun deleteRemotePreset(id: String) {
        context.antigravityDataStore.edit { prefs ->
            val remaining = decodeRemotePresets(prefs[Keys.REMOTE_PRESETS_JSON])
                .filterNot { it.id == id }
            prefs[Keys.REMOTE_PRESETS_JSON] = json.encodeToString(remaining)
            val currentSettings = decodeSettings(prefs[Keys.SETTINGS_JSON])
            if (currentSettings.selectedRemotePresetId == id) {
                prefs[Keys.SETTINGS_JSON] = json.encodeToString(
                    currentSettings.copy(selectedRemotePresetId = remaining.firstOrNull()?.id)
                )
            }
        }
    }

    suspend fun updateBridgeConfig(transform: (BridgeConfig) -> BridgeConfig) {
        context.antigravityDataStore.edit { prefs ->
            val current = prefs[Keys.BRIDGE_CONFIG_JSON]?.let {
                runCatching { json.decodeFromString<BridgeConfig>(it) }.getOrNull()
            } ?: BridgeConfig()
            prefs[Keys.BRIDGE_CONFIG_JSON] = json.encodeToString(transform(current))
        }
    }

    suspend fun clearBridgeConfig() {
        context.antigravityDataStore.edit { prefs ->
            prefs[Keys.BRIDGE_CONFIG_JSON] = json.encodeToString(BridgeConfig())
        }
    }

    suspend fun ensureInitialized() {
        context.antigravityDataStore.edit { prefs ->
            if (prefs[Keys.LINKS_JSON].isNullOrBlank()) {
                prefs[Keys.LINKS_JSON] = json.encodeToString(defaultLinks())
            }
            if (prefs[Keys.SETTINGS_JSON].isNullOrBlank()) {
                prefs[Keys.SETTINGS_JSON] = json.encodeToString(AppSettings())
            }
        }
    }

    suspend fun saveLink(
        id: String? = null,
        name: String,
        url: String,
        note: String = "",
        pinAsDefault: Boolean = false
    ): Result<LinkItem> {
        val parsed = AntigravityUrlParser.normalizeAndValidate(url).getOrElse {
            return Result.failure(it)
        }
        val finalName = name.trim().ifEmpty { AntigravityUrlParser.suggestTitle(parsed) }
        val finalNote = note.trim()
        var savedItem: LinkItem? = null

        context.antigravityDataStore.edit { prefs ->
            val current = decodeLinks(prefs[Keys.LINKS_JSON]).toMutableList()
            val existingIndex = when {
                id != null -> current.indexOfFirst { it.id == id }
                else -> current.indexOfFirst { it.url.equals(parsed.url, ignoreCase = true) }
            }

            if (existingIndex >= 0) {
                val old = current[existingIndex]
                val updated = old.copy(
                    name = finalName,
                    url = parsed.url,
                    note = finalNote,
                    isOfficial = parsed.isOfficial,
                    isPinned = if (pinAsDefault) true else old.isPinned
                )
                current[existingIndex] = updated
                savedItem = updated
            } else {
                val created = LinkItem(
                    id = UUID.randomUUID().toString(),
                    name = finalName,
                    url = parsed.url,
                    note = finalNote,
                    isPinned = pinAsDefault || current.none { it.isPinned },
                    isOfficial = parsed.isOfficial,
                    createdAt = System.currentTimeMillis()
                )
                current.add(0, created)
                savedItem = created
            }

            if (pinAsDefault) {
                val targetId = savedItem!!.id
                for (i in current.indices) {
                    current[i] = current[i].copy(isPinned = current[i].id == targetId)
                }
                savedItem = current.first { it.id == targetId }
            }

            prefs[Keys.LINKS_JSON] = json.encodeToString(ensureNormalizedList(current))
        }

        return Result.success(savedItem!!)
    }

    suspend fun upsertIncomingUrl(
        rawUrl: String,
        customName: String? = null,
        note: String = "",
        pinAsDefault: Boolean = false
    ): Result<LinkItem> {
        val parsed = AntigravityUrlParser.normalizeAndValidate(rawUrl).getOrElse {
            return Result.failure(it)
        }
        val suggested = customName?.trim().takeUnless { it.isNullOrEmpty() }
            ?: AntigravityUrlParser.suggestTitle(parsed)
        return saveLink(
            id = null,
            name = suggested,
            url = parsed.url,
            note = note,
            pinAsDefault = pinAsDefault
        )
    }

    suspend fun recordOpen(id: String) {
        context.antigravityDataStore.edit { prefs ->
            val current = decodeLinks(prefs[Keys.LINKS_JSON]).map { item ->
                if (item.id == id) {
                    item.copy(
                        lastOpenedAt = System.currentTimeMillis(),
                        openCount = item.openCount + 1
                    )
                } else {
                    item
                }
            }
            prefs[Keys.LINKS_JSON] = json.encodeToString(ensureNormalizedList(current))
        }
    }

    suspend fun setPinned(id: String) {
        context.antigravityDataStore.edit { prefs ->
            val current = decodeLinks(prefs[Keys.LINKS_JSON]).map { item ->
                item.copy(isPinned = item.id == id)
            }
            prefs[Keys.LINKS_JSON] = json.encodeToString(ensureNormalizedList(current))
        }
    }

    suspend fun deleteLink(id: String) {
        context.antigravityDataStore.edit { prefs ->
            val remaining = decodeLinks(prefs[Keys.LINKS_JSON]).filterNot { it.id == id }
            prefs[Keys.LINKS_JSON] = json.encodeToString(ensureNormalizedList(remaining))
        }
    }

    suspend fun resetOfficialDefault() {
        context.antigravityDataStore.edit { prefs ->
            val current = decodeLinks(prefs[Keys.LINKS_JSON]).toMutableList()
            val officialIdx = current.indexOfFirst {
                it.url.equals(AntigravityUrlParser.OFFICIAL_PORTAL_URL, ignoreCase = true)
            }
            val officialId: String
            if (officialIdx >= 0) {
                officialId = current[officialIdx].id
                current[officialIdx] = current[officialIdx].copy(
                    name = AntigravityUrlParser.OFFICIAL_PORTAL_NAME,
                    isOfficial = true,
                    isPinned = true
                )
            } else {
                val fresh = defaultOfficialLink()
                officialId = fresh.id
                current.add(0, fresh)
            }
            val updated = current.map { it.copy(isPinned = it.id == officialId) }
            prefs[Keys.LINKS_JSON] = json.encodeToString(ensureNormalizedList(updated))
        }
    }

    suspend fun updateSettings(transform: (AppSettings) -> AppSettings) {
        context.antigravityDataStore.edit { prefs ->
            val current = prefs[Keys.SETTINGS_JSON]?.let {
                runCatching { json.decodeFromString<AppSettings>(it) }.getOrNull()
            } ?: AppSettings()
            prefs[Keys.SETTINGS_JSON] = json.encodeToString(transform(current))
        }
    }

    suspend fun exportBackupJson(): String {
        val links = linksFlow.first()
        val settings = settingsFlow.first()
        val presets = remotePresetsFlow.first()
        return json.encodeToString(
            BackupPayload(
                links = links,
                settings = settings,
                remotePresets = presets
            )
        )
    }

    suspend fun importBackupJson(rawJson: String): Result<Int> {
        val payload = runCatching { json.decodeFromString<BackupPayload>(rawJson.trim()) }
            .getOrElse {
                return Result.failure(IllegalArgumentException("备份 JSON 格式无效"))
            }

        val validLinks = payload.links.mapNotNull { item ->
            val normalized = AntigravityUrlParser.normalizeAndValidate(item.url).getOrNull()
                ?: return@mapNotNull null
            item.copy(
                id = item.id.ifBlank { UUID.randomUUID().toString() },
                name = item.name.ifBlank { AntigravityUrlParser.suggestTitle(normalized) },
                url = normalized.url,
                isOfficial = normalized.isOfficial
            )
        }

        if (validLinks.isEmpty()) {
            return Result.failure(IllegalArgumentException("备份中未包含有效链接"))
        }

        context.antigravityDataStore.edit { prefs ->
            prefs[Keys.LINKS_JSON] = json.encodeToString(ensureNormalizedList(validLinks))
            prefs[Keys.SETTINGS_JSON] = json.encodeToString(payload.settings)
            if (payload.remotePresets.isNotEmpty()) {
                prefs[Keys.REMOTE_PRESETS_JSON] = json.encodeToString(payload.remotePresets)
            }
        }

        return Result.success(validLinks.size)
    }

    private fun decodeSettings(raw: String?): AppSettings {
        if (raw.isNullOrBlank()) return AppSettings()
        return runCatching { json.decodeFromString<AppSettings>(raw) }
            .getOrElse { AppSettings() }
    }

    private fun decodeRemotePresets(raw: String?): List<RemoteComputerPreset> {
        if (raw.isNullOrBlank()) return emptyList()
        return runCatching { json.decodeFromString<List<RemoteComputerPreset>>(raw) }
            .getOrElse { emptyList() }
    }

    private fun decodeLinks(raw: String?): List<LinkItem> {
        if (raw.isNullOrBlank()) return defaultLinks()
        return runCatching { json.decodeFromString<List<LinkItem>>(raw) }
            .getOrElse { defaultLinks() }
    }

    private fun ensureNormalizedList(items: List<LinkItem>): List<LinkItem> {
        val list = items.ifEmpty { defaultLinks() }
        val hasPinned = list.any { it.isPinned }
        val fixed = if (hasPinned) {
            // Ensure only one item is pinned
            var seenPinned = false
            list.map { item ->
                if (item.isPinned && !seenPinned) {
                    seenPinned = true
                    item
                } else {
                    item.copy(isPinned = false)
                }
            }
        } else {
            list.mapIndexed { idx, item -> item.copy(isPinned = idx == 0) }
        }
        return fixed.sortedWith(
            compareByDescending<LinkItem> { it.isPinned }
                .thenByDescending { it.lastOpenedAt ?: 0L }
                .thenByDescending { it.createdAt }
        )
    }

    companion object {
        fun defaultOfficialLink(): LinkItem = LinkItem(
            id = "official-antigravity-portal",
            name = AntigravityUrlParser.OFFICIAL_PORTAL_NAME,
            url = AntigravityUrlParser.OFFICIAL_PORTAL_URL,
            note = "官方 Remote Control 控制台（支持设备切换与全部网页端功能）",
            isPinned = true,
            isOfficial = true,
            createdAt = 1L
        )

        fun defaultLinks(): List<LinkItem> = listOf(defaultOfficialLink())
    }
}
