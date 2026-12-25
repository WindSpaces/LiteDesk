package com.antigravity.mobile.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import com.antigravity.mobile.model.ThemeMode

val ObsidianBg = Color(0xFF0B0F19)
val SlateSurface = Color(0xFF131A2A)
val SlateSurfaceVariant = Color(0xFF1B253A)
val ElectricIndigo = Color(0xFF6366F1)
val LuminousCyan = Color(0xFF22D3EE)
val EmeraldOk = Color(0xFF10B981)
val AmberWarn = Color(0xFFF59E0B)

private val AntigravityDarkColors = darkColorScheme(
    primary = Color(0xFF7C83FF),
    onPrimary = Color(0xFF070B14),
    primaryContainer = Color(0xFF252D5C),
    onPrimaryContainer = Color(0xFFE0E7FF),
    secondary = LuminousCyan,
    onSecondary = Color(0xFF04222A),
    secondaryContainer = Color(0xFF123344),
    onSecondaryContainer = Color(0xFFCFFAFE),
    tertiary = Color(0xFFA78BFA),
    background = ObsidianBg,
    onBackground = Color(0xFFF1F5F9),
    surface = SlateSurface,
    onSurface = Color(0xFFF1F5F9),
    surfaceVariant = SlateSurfaceVariant,
    onSurfaceVariant = Color(0xFF94A3B8),
    outline = Color(0xFF2D3A54),
    outlineVariant = Color(0xFF1E293B),
    error = Color(0xFFF87171)
)

private val AntigravityLightColors = lightColorScheme(
    primary = Color(0xFF4F46E5),
    onPrimary = Color.White,
    primaryContainer = Color(0xFFE0E7FF),
    onPrimaryContainer = Color(0xFF1E1B4B),
    secondary = Color(0xFF0891B2),
    onSecondary = Color.White,
    secondaryContainer = Color(0xFFCFFAFE),
    onSecondaryContainer = Color(0xFF083344),
    tertiary = Color(0xFF7C3AED),
    background = Color(0xFFF8FAFC),
    onBackground = Color(0xFF0F172A),
    surface = Color.White,
    onSurface = Color(0xFF0F172A),
    surfaceVariant = Color(0xFFF1F5F9),
    onSurfaceVariant = Color(0xFF475569),
    outline = Color(0xFFCBD5E1),
    outlineVariant = Color(0xFFE2E8F0),
    error = Color(0xFFDC2626)
)

@Composable
fun AntigravityTheme(
    themeMode: ThemeMode,
    content: @Composable () -> Unit
) {
    val darkTheme = when (themeMode) {
        ThemeMode.DARK -> true
        ThemeMode.LIGHT -> false
        ThemeMode.SYSTEM -> isSystemInDarkTheme()
    }

    MaterialTheme(
        colorScheme = if (darkTheme) AntigravityDarkColors else AntigravityLightColors,
        typography = Typography(),
        content = content
    )
}
