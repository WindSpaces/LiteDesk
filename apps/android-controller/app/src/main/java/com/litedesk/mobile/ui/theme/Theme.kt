package com.litedesk.mobile.ui.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

val CyanAccent = Color(0xFF38BDF8)
val SlateBg = Color(0xFF0B0F17)
val SlateSurface = Color(0xFF111827)
val SlateCard = Color(0xFF172033)
val EmeraldOk = Color(0xFF22C55E)
val AmberWarn = Color(0xFFF59E0B)
val RoseDanger = Color(0xFFEF4444)

private val LiteDeskDarkColors = darkColorScheme(
    primary = CyanAccent,
    onPrimary = Color(0xFF042F2E),
    primaryContainer = Color(0xFF0C4A6E),
    onPrimaryContainer = Color(0xFFE0F2FE),
    secondary = Color(0xFF818CF8),
    background = SlateBg,
    onBackground = Color(0xFFF1F5F9),
    surface = SlateSurface,
    onSurface = Color(0xFFF1F5F9),
    surfaceVariant = SlateCard,
    onSurfaceVariant = Color(0xFF94A3B8),
    outlineVariant = Color(0xFF273449),
    error = RoseDanger
)

@Composable
fun LiteDeskTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = LiteDeskDarkColors,
        content = content
    )
}
