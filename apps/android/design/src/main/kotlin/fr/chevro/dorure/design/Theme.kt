package fr.chevro.dorure.design

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf

private val LocalDark = staticCompositionLocalOf<Boolean> { error("there is no DorureTheme") }

/** The colours never follow the wallpaper: dynamic colour is off. */
@Composable
fun DorureTheme(dark: Boolean = isSystemInDarkTheme(), content: @Composable () -> Unit) {
    val text = if (dark) DarkColors.text else LightColors.text
    CompositionLocalProvider(LocalDark provides dark, LocalContentColor provides text) {
        MaterialTheme(colorScheme = if (dark) DarkScheme else LightScheme, content = content)
    }
}

object DorureTheme {
    val colors: DorureColors
        @Composable @ReadOnlyComposable
        get() = if (LocalDark.current) DarkColors else LightColors
}

val SwatchColor.color
    @Composable @ReadOnlyComposable
    get() = if (LocalDark.current) dark else light

private val LightScheme = LightColors.on(lightColorScheme())
private val DarkScheme = DarkColors.on(darkColorScheme())

/** So that a Material component without colours of its own fits. */
private fun DorureColors.on(scheme: ColorScheme) = scheme.copy(
    primary = accent,
    onPrimary = onAccent,
    primaryContainer = accentSoft,
    onPrimaryContainer = accent,
    secondary = accent,
    onSecondary = onAccent,
    secondaryContainer = accentSoft,
    onSecondaryContainer = accent,
    tertiary = accent,
    onTertiary = onAccent,
    tertiaryContainer = accentSoft,
    onTertiaryContainer = accent,
    background = background,
    onBackground = text,
    surface = background,
    onSurface = text,
    surfaceVariant = chip,
    onSurfaceVariant = textSecondary,
    surfaceTint = accent,
    surfaceContainerLowest = background,
    surfaceContainerLow = background,
    surfaceContainer = surface,
    surfaceContainerHigh = surface,
    surfaceContainerHighest = chip,
    outline = lineStrong,
    outlineVariant = line,
    error = error,
    onError = onAccent,
    errorContainer = errorSoft,
    onErrorContainer = error,
    inverseSurface = inverse,
    inverseOnSurface = onInverse,
    inversePrimary = inverseAccent
)
