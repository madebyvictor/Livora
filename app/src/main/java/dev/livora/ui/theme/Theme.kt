package dev.livora.ui.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable

private val ObsidianColors = darkColorScheme(
    primary          = TextPrimary,
    onPrimary        = BackgroundDeep,
    primaryContainer = BackgroundElevated,
    onPrimaryContainer = TextPrimary,
    secondary        = TextSecondary,
    onSecondary      = BackgroundDeep,
    background       = BackgroundDeep,
    onBackground     = TextPrimary,
    surface          = BackgroundCard,
    onSurface        = TextPrimary,
    surfaceVariant   = BackgroundElevated,
    onSurfaceVariant = TextSecondary,
    outline          = SurfaceStroke,
    error            = TextPrimary,
    onError          = BackgroundDeep,
)

@Composable
fun LivoraTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = ObsidianColors,
        typography = LivoraTypography,
        content = content
    )
}
