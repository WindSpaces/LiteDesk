package com.antigravity.mobile.browser

import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Color
import android.net.Uri
import android.os.Build
import android.os.Bundle
import androidx.browser.customtabs.CustomTabColorSchemeParams
import androidx.browser.customtabs.CustomTabsCallback
import androidx.browser.customtabs.CustomTabsClient
import androidx.browser.customtabs.CustomTabsIntent
import androidx.browser.customtabs.CustomTabsService
import androidx.browser.customtabs.CustomTabsServiceConnection
import androidx.browser.customtabs.CustomTabsSession
import com.antigravity.mobile.model.AppSettings
import com.antigravity.mobile.model.ThemeMode

data class BrowserProviderInfo(
    val packageName: String,
    val displayName: String,
    val isRecommendedChrome: Boolean
)

data class EngineStatus(
    val activeBrowser: BrowserProviderInfo?,
    val availableBrowsers: List<BrowserProviderInfo>,
    val isWarmedUp: Boolean
)

sealed class LaunchResult {
    data class CustomTabLaunched(val browserName: String) : LaunchResult()
    data object ExternalBrowserFallback : LaunchResult()
    data class Failed(val reason: String) : LaunchResult()
}

/**
 * Manages Chrome Custom Tabs lifecycle, pre-warming, URL prefetching, and launching.
 * Using Custom Tabs ensures full web parity with antigravity.google.com AND complies with
 * Google Sign-In OAuth policy (avoiding 403 disallowed_useragent blocked in embedded WebViews).
 */
class CustomTabsManager(private val appContext: Context) {

    private var customTabsClient: CustomTabsClient? = null
    private var customTabsSession: CustomTabsSession? = null
    private var serviceConnection: CustomTabsServiceConnection? = null
    private var boundPackageName: String? = null
    private var isBound: Boolean = false

    fun detectAvailableBrowsers(): List<BrowserProviderInfo> {
        val pm = appContext.packageManager
        val activityIntent = Intent(Intent.ACTION_VIEW, Uri.parse("https://antigravity.google.com"))
            .addCategory(Intent.CATEGORY_BROWSABLE)

        val resolvedActivities = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            pm.queryIntentActivities(activityIntent, PackageManager.ResolveInfoFlags.of(PackageManager.MATCH_ALL.toLong()))
        } else {
            @Suppress("DEPRECATION")
            pm.queryIntentActivities(activityIntent, PackageManager.MATCH_ALL)
        }

        val providers = mutableListOf<BrowserProviderInfo>()
        val seen = mutableSetOf<String>()

        for (info in resolvedActivities) {
            val pkg = info.activityInfo?.packageName ?: continue
            if (!seen.add(pkg)) continue

            val serviceIntent = Intent(CustomTabsService.ACTION_CUSTOM_TABS_CONNECTION).setPackage(pkg)
            val hasCustomTabs = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                pm.resolveService(serviceIntent, PackageManager.ResolveInfoFlags.of(0L)) != null
            } else {
                @Suppress("DEPRECATION")
                pm.resolveService(serviceIntent, 0) != null
            }

            if (hasCustomTabs) {
                val label = runCatching {
                    val appInfo = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                        pm.getApplicationInfo(pkg, PackageManager.ApplicationInfoFlags.of(0L))
                    } else {
                        @Suppress("DEPRECATION")
                        pm.getApplicationInfo(pkg, 0)
                    }
                    pm.getApplicationLabel(appInfo).toString()
                }.getOrElse { pkg }

                providers.add(
                    BrowserProviderInfo(
                        packageName = pkg,
                        displayName = label,
                        isRecommendedChrome = pkg in CHROME_PACKAGES
                    )
                )
            }
        }

        return providers.sortedBy { packagePriority(it.packageName) }
    }

    fun resolveBestBrowser(preferredPackage: String?): Pair<BrowserProviderInfo?, List<BrowserProviderInfo>> {
        val available = detectAvailableBrowsers()
        if (available.isEmpty()) return null to emptyList()

        if (!preferredPackage.isNullOrBlank()) {
            val match = available.firstOrNull { it.packageName == preferredPackage }
            if (match != null) return match to available
        }
        return available.first() to available
    }

    fun bindAndWarmup(
        preferredPackage: String?,
        prefetchUrls: List<String>,
        onStatusUpdated: (EngineStatus) -> Unit
    ) {
        val (best, available) = resolveBestBrowser(preferredPackage)
        if (best == null) {
            unbind()
            onStatusUpdated(EngineStatus(null, available, isWarmedUp = false))
            return
        }

        if (isBound && boundPackageName == best.packageName && customTabsSession != null) {
            prefetch(prefetchUrls)
            onStatusUpdated(EngineStatus(best, available, isWarmedUp = true))
            return
        }

        unbind()
        onStatusUpdated(EngineStatus(best, available, isWarmedUp = false))

        val connection = object : CustomTabsServiceConnection() {
            override fun onCustomTabsServiceConnected(name: ComponentName, client: CustomTabsClient) {
                customTabsClient = client
                client.warmup(0L)
                customTabsSession = client.newSession(CustomTabsCallback())
                prefetch(prefetchUrls)
                onStatusUpdated(EngineStatus(best, available, isWarmedUp = true))
            }

            override fun onServiceDisconnected(name: ComponentName) {
                customTabsClient = null
                customTabsSession = null
                onStatusUpdated(EngineStatus(best, available, isWarmedUp = false))
            }
        }

        val bound = runCatching {
            CustomTabsClient.bindCustomTabsService(appContext, best.packageName, connection)
        }.getOrDefault(false)

        if (bound) {
            serviceConnection = connection
            boundPackageName = best.packageName
            isBound = true
        }
    }

    fun prefetch(urls: List<String>) {
        val session = customTabsSession ?: return
        if (urls.isEmpty()) return

        val primaryUri = runCatching { Uri.parse(urls.first()) }.getOrNull() ?: return
        val secondaryBundles = urls.drop(1).take(4).mapNotNull { raw ->
            runCatching {
                Bundle().apply {
                    putParcelable(CustomTabsService.KEY_URL, Uri.parse(raw))
                }
            }.getOrNull()
        }
        runCatching {
            session.mayLaunchUrl(primaryUri, null, secondaryBundles)
        }
    }

    fun unbind() {
        val conn = serviceConnection
        if (isBound && conn != null) {
            runCatching { appContext.unbindService(conn) }
        }
        serviceConnection = null
        customTabsClient = null
        customTabsSession = null
        boundPackageName = null
        isBound = false
    }

    fun launchUrl(
        activityContext: Context,
        url: String,
        settings: AppSettings,
        isSystemDarkTheme: Boolean
    ): LaunchResult {
        val uri = runCatching { Uri.parse(url) }.getOrNull()
            ?: return LaunchResult.Failed("无法解析链接：$url")

        val (best, _) = resolveBestBrowser(settings.preferredBrowserPackage)

        if (best != null) {
            val useDark = when (settings.themeMode) {
                ThemeMode.DARK -> true
                ThemeMode.LIGHT -> false
                ThemeMode.SYSTEM -> isSystemDarkTheme
            }

            val darkParams = CustomTabColorSchemeParams.Builder()
                .setToolbarColor(Color.parseColor("#0B0F19"))
                .setSecondaryToolbarColor(Color.parseColor("#131A2A"))
                .setNavigationBarColor(Color.parseColor("#0B0F19"))
                .build()

            val lightParams = CustomTabColorSchemeParams.Builder()
                .setToolbarColor(Color.parseColor("#F8FAFC"))
                .setSecondaryToolbarColor(Color.parseColor("#FFFFFF"))
                .setNavigationBarColor(Color.parseColor("#F8FAFC"))
                .build()

            val colorScheme = when (settings.themeMode) {
                ThemeMode.DARK -> CustomTabsIntent.COLOR_SCHEME_DARK
                ThemeMode.LIGHT -> CustomTabsIntent.COLOR_SCHEME_LIGHT
                ThemeMode.SYSTEM -> CustomTabsIntent.COLOR_SCHEME_SYSTEM
            }

            val builder = CustomTabsIntent.Builder(
                if (boundPackageName == best.packageName) customTabsSession else null
            )
                .setColorScheme(colorScheme)
                .setDefaultColorSchemeParams(if (useDark) darkParams else lightParams)
                .setColorSchemeParams(CustomTabsIntent.COLOR_SCHEME_DARK, darkParams)
                .setColorSchemeParams(CustomTabsIntent.COLOR_SCHEME_LIGHT, lightParams)
                .setShowTitle(true)
                .setUrlBarHidingEnabled(settings.hideUrlBarOnScroll)
                .setInstantAppsEnabled(false)
                .setShareState(
                    if (settings.showShareInCustomTab) {
                        CustomTabsIntent.SHARE_STATE_ON
                    } else {
                        CustomTabsIntent.SHARE_STATE_OFF
                    }
                )

            val customTabsIntent = builder.build()
            customTabsIntent.intent.setPackage(best.packageName)

            val launched = runCatching {
                customTabsIntent.launchUrl(activityContext, uri)
            }.isSuccess

            if (launched) {
                return LaunchResult.CustomTabLaunched(best.displayName)
            }
        }

        // Graceful fallback to system browser if no Custom Tabs browser is available
        val fallbackIntent = Intent(Intent.ACTION_VIEW, uri).apply {
            addCategory(Intent.CATEGORY_BROWSABLE)
        }
        val fallbackSuccess = runCatching {
            activityContext.startActivity(fallbackIntent)
        }.isSuccess

        return if (fallbackSuccess) {
            LaunchResult.ExternalBrowserFallback
        } else {
            LaunchResult.Failed("未检测到可用浏览器，建议安装 Google Chrome 后再试")
        }
    }

    companion object {
        private val CHROME_PACKAGES = setOf(
            "com.android.chrome",
            "com.chrome.beta",
            "com.chrome.dev",
            "com.chrome.canary"
        )

        private val PRIORITY_ORDER = listOf(
            "com.android.chrome",
            "com.chrome.beta",
            "com.chrome.dev",
            "com.microsoft.emmx",
            "com.brave.browser",
            "com.sec.android.app.sbrowser",
            "org.mozilla.firefox",
            "com.vivaldi.browser",
            "com.opera.browser"
        )

        private fun packagePriority(pkg: String): Int {
            val idx = PRIORITY_ORDER.indexOf(pkg)
            return if (idx >= 0) idx else PRIORITY_ORDER.size + 1
        }
    }
}
