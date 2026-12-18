package fr.ytmusicnative.app.ui.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

/** Couleurs du client de bureau (`native/src/ui/mod.rs`, `widgets.rs`). */
object YtColors {
    val Accent = Color(0xFFFF635B)
    val Background = Color(0xFF121214)
    val Surface = Color(0xFF18181B)
    val SurfaceHigh = Color(0xFF1C1C20)
    val SurfaceHighest = Color(0xFF26262B)
    val TextDim = Color(0xFF969696)
    val Error = Color(0xFFF0786E)
}

private val scheme = darkColorScheme(
    primary = YtColors.Accent,
    onPrimary = Color.White,
    primaryContainer = Color(0xFF5A2421),
    onPrimaryContainer = Color(0xFFFFDAD6),
    secondary = YtColors.Accent,
    onSecondary = Color.White,
    secondaryContainer = Color(0xFF3A2A29),
    onSecondaryContainer = Color.White,
    background = YtColors.Background,
    onBackground = Color.White,
    surface = YtColors.Background,
    onSurface = Color.White,
    surfaceVariant = YtColors.SurfaceHigh,
    onSurfaceVariant = YtColors.TextDim,
    surfaceContainerLowest = YtColors.Background,
    surfaceContainerLow = YtColors.Surface,
    surfaceContainer = YtColors.Surface,
    surfaceContainerHigh = YtColors.SurfaceHigh,
    surfaceContainerHighest = YtColors.SurfaceHighest,
    outline = Color(0xFF4A4A50),
    outlineVariant = Color(0xFF2E2E33),
    error = YtColors.Error,
)

@Composable
fun YtMusicTheme(content: @Composable () -> Unit) {
    MaterialTheme(colorScheme = scheme, content = content)
}
