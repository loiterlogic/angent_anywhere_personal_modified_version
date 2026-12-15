package com.agentsanywhere.app.ui.designsystem

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.toArgb

import androidx.core.view.WindowCompat

/**
 * Design tokens mirror [DESIGN.md] §2 (Quiet Monochrome Editorial).
 * Values are kept 1:1 with the `--aa-*` CSS custom properties in `src/index.css`
 * so the Android client and the web prototype stay visually identical.
 */
object AAColor {
    // Surface ladder (§2.1)
    val Canvas = Color(0xFFF7F7F5)
    val Surface = Color(0xFFFFFFFF)
    val SurfaceElevated = Color(0xFFFFFFFF)
    val Subtle = Color(0xFFEEEEEA)
    val Well = Color(0xFFF2F2EE)
    val Border = Color(0x16111113)
    val BorderStrong = Color(0x29111113)

    // Text ladder (§2.2)
    val Ink = Color(0xFF111113)
    val InkSoft = Color(0xFF323238)
    val Muted = Color(0xFF5A5A63)
    val Faint = Color(0xFF6C6C75)

    // Monochrome primary CTA (§2.3)
    val Accent = Color(0xFF111113)
    val AccentInk = Color(0xFFFFFFFF)
    val AccentSoft = Color(0x11111113)

    // Semantic signals (§2.4)
    val SignalLive = Color(0xFF15803D)
    val SignalLiveSoft = Color(0x1415803D)
    val SignalWarm = Color(0xFFB45309)
    val SignalWarmSoft = Color(0x10B45309)
    val SignalWarmBorder = Color(0x3DB45309)
    val SignalInfo = Color(0xFF3F3F46)
    val SignalDanger = Color(0xFFB91C1C)
    val SignalDangerSoft = Color(0x13B91C1C)
    val SignalDangerBorder = Color(0x3DB91C1C)

    // Legacy aliases kept for existing call sites.
    val ToolSurface = Well
    val Done = Subtle
    val UserBubble = Well
}

data class AgentsAnywhereColors(
    val isDark: Boolean,
    // Surface ladder
    val canvas: Color,
    val surface: Color,
    val well: Color,
    val borderStrong: Color,
    // Text ladder
    val ink: Color,
    val inkSoft: Color,
    val muted: Color,
    val faint: Color,
    val border: Color,
    val subtle: Color,
    val raisedSurface: Color,
    val dialogSurface: Color,
    val onRaisedSurface: Color,
    // Primary CTA
    val primaryAction: Color,
    val onPrimaryAction: Color,
    val accentSoft: Color,
    val secondaryActionSurface: Color,
    val secondaryActionBorder: Color,
    val matchedAccountSurface: Color,
    // Semantic signals
    val signalLive: Color,
    val signalLiveSoft: Color,
    val signalWarm: Color,
    val signalWarmSoft: Color,
    val signalWarmBorder: Color,
    val signalInfo: Color,
    val signalDanger: Color,
    val signalDangerSoft: Color,
    val signalDangerBorder: Color,
    // Error surfaces
    val errorSurface: Color,
    val errorBorder: Color,
    val errorText: Color,
    val errorIcon: Color,
    // Runtime + status
    val runtimeRunning: Color,
    val runtimeTransitioning: Color,
    val runtimeActive: Color,
    val runtimeInactive: Color,
    val runtimeSwitchCheckedTrack: Color,
    val runtimeSwitchUncheckedTrack: Color,
    val runtimeSwitchCheckedThumb: Color,
    val runtimeSwitchUncheckedThumb: Color,
    val sessionStatusAccent: Color,
    val sessionStatusAccentText: Color,
    val noticeWarning: Color,
    val noticeSuccess: Color,
    val sessionMessageBubble: Color,
    val sessionMessageText: Color,
    val sessionTimelineActivitySurface: Color,
    val sessionCodeSurface: Color,
    val sessionStatusNeutralSurface: Color,
    val sessionStatusNeutralText: Color,
    val appShadow: Color,
)

private val LightAgentsAnywhereColors = AgentsAnywhereColors(
    isDark = false,
    canvas = Color(0xFFF7F7F5),
    surface = Color(0xFFFFFFFF),
    well = Color(0xFFF2F2EE),
    borderStrong = Color(0x29111113),
    ink = Color(0xFF111113),
    inkSoft = Color(0xFF323238),
    muted = Color(0xFF5A5A63),
    faint = Color(0xFF6C6C75),
    border = Color(0x16111113),
    subtle = Color(0xFFEEEEEA),
    raisedSurface = Color(0xFFFFFFFF),
    dialogSurface = Color(0xFFFFFFFF),
    onRaisedSurface = Color(0xFF111113),
    primaryAction = Color(0xFF111113),
    onPrimaryAction = Color(0xFFFFFFFF),
    accentSoft = Color(0x11111113),
    secondaryActionSurface = Color(0xFFEEEEEA),
    secondaryActionBorder = Color(0x29111113),
    matchedAccountSurface = Color(0xFFF2F2EE),
    signalLive = Color(0xFF15803D),
    signalLiveSoft = Color(0x1415803D),
    signalWarm = Color(0xFFB45309),
    signalWarmSoft = Color(0x10B45309),
    signalWarmBorder = Color(0x3DB45309),
    signalInfo = Color(0xFF3F3F46),
    signalDanger = Color(0xFFB91C1C),
    signalDangerSoft = Color(0x13B91C1C),
    signalDangerBorder = Color(0x3DB91C1C),
    errorSurface = Color(0x13B91C1C),
    errorBorder = Color(0x3DB91C1C),
    errorText = Color(0xFFB91C1C),
    errorIcon = Color(0xFFB91C1C),
    runtimeRunning = Color(0xFF15803D),
    runtimeTransitioning = Color(0xFF3F3F46),
    runtimeActive = Color(0xFFB45309),
    runtimeInactive = Color(0x996C6C75),
    runtimeSwitchCheckedTrack = Color(0xFF111113),
    runtimeSwitchUncheckedTrack = Color(0xFFEEEEEA),
    runtimeSwitchCheckedThumb = Color(0xFFFFFFFF),
    runtimeSwitchUncheckedThumb = Color(0xFFFFFFFF),
    sessionStatusAccent = Color(0xFF15803D),
    sessionStatusAccentText = Color(0xFF15803D),
    noticeWarning = Color(0xFFB45309),
    noticeSuccess = Color(0xFF15803D),
    sessionMessageBubble = Color(0xFFF2F2EE),
    sessionMessageText = Color(0xFF111113),
    sessionTimelineActivitySurface = Color(0xFFF2F2EE),
    sessionCodeSurface = Color(0xFFF2F2EE),
    sessionStatusNeutralSurface = Color(0xFFEEEEEA),
    sessionStatusNeutralText = Color(0xFF5A5A63),
    appShadow = Color(0x0D111113),
)

private val DarkAgentsAnywhereColors = AgentsAnywhereColors(
    isDark = true,
    canvas = Color(0xFF0B0B0D),
    surface = Color(0xFF131317),
    well = Color(0xFF15151A),
    borderStrong = Color(0x28FFFFFF),
    ink = Color(0xFFF5F5F7),
    inkSoft = Color(0xFFD4D4DC),
    muted = Color(0xFF9C9CA8),
    faint = Color(0xFF848492),
    border = Color(0x16FFFFFF),
    subtle = Color(0xFF1C1C22),
    raisedSurface = Color(0xFF131317),
    dialogSurface = Color(0xFF1A1A20),
    onRaisedSurface = Color(0xFFF5F5F7),
    primaryAction = Color(0xFFF5F5F7),
    onPrimaryAction = Color(0xFF0B0B0D),
    accentSoft = Color(0x17FFFFFF),
    secondaryActionSurface = Color(0xFF1C1C22),
    secondaryActionBorder = Color(0x28FFFFFF),
    matchedAccountSurface = Color(0xFF15151A),
    signalLive = Color(0xFF34D399),
    signalLiveSoft = Color(0x1C34D399),
    signalWarm = Color(0xFFFBBF24),
    signalWarmSoft = Color(0x16FBBF24),
    signalWarmBorder = Color(0x47FBBF24),
    signalInfo = Color(0xFFA1A1AA),
    signalDanger = Color(0xFFF87171),
    signalDangerSoft = Color(0x1CF87171),
    signalDangerBorder = Color(0x47F87171),
    errorSurface = Color(0x1CF87171),
    errorBorder = Color(0x47F87171),
    errorText = Color(0xFFF87171),
    errorIcon = Color(0xFFF87171),
    runtimeRunning = Color(0xFF34D399),
    runtimeTransitioning = Color(0xFFA1A1AA),
    runtimeActive = Color(0xFFFBBF24),
    runtimeInactive = Color(0x99848492),
    runtimeSwitchCheckedTrack = Color(0xFFF5F5F7),
    runtimeSwitchUncheckedTrack = Color(0xFF1C1C22),
    runtimeSwitchCheckedThumb = Color(0xFF0B0B0D),
    runtimeSwitchUncheckedThumb = Color(0xFF848492),
    sessionStatusAccent = Color(0xFF34D399),
    sessionStatusAccentText = Color(0xFF34D399),
    noticeWarning = Color(0xFFFBBF24),
    noticeSuccess = Color(0xFF34D399),
    sessionMessageBubble = Color(0xFF15151A),
    sessionMessageText = Color(0xFFF5F5F7),
    sessionTimelineActivitySurface = Color(0xFF15151A),
    sessionCodeSurface = Color(0xFF15151A),
    sessionStatusNeutralSurface = Color(0xFF1C1C22),
    sessionStatusNeutralText = Color(0xFF9C9CA8),
    appShadow = Color(0x00000000),
)

val LocalAAColors = staticCompositionLocalOf { LightAgentsAnywhereColors }

object AAAppearanceMode {
    const val System = "system"
    const val Light = "light"
    const val Dark = "dark"
}

/**
 * Every Material role is mapped onto the AA palette. Leaving any of them at its
 * baseline default is what lets Material's purple-grey leak into a monochrome
 * app through `FilterChip`, `Switch`, `AlertDialog` and friends.
 */
private val LightAgentsAnywhereColorScheme = lightColorScheme(
    primary = AAColor.Ink,
    onPrimary = AAColor.AccentInk,
    primaryContainer = AAColor.Subtle,
    onPrimaryContainer = AAColor.Ink,
    inversePrimary = AAColor.Ink,
    secondary = AAColor.InkSoft,
    onSecondary = AAColor.AccentInk,
    secondaryContainer = AAColor.AccentSoft.compositeOver(AAColor.Surface),
    onSecondaryContainer = AAColor.Ink,
    tertiary = AAColor.InkSoft,
    onTertiary = AAColor.AccentInk,
    tertiaryContainer = AAColor.Subtle,
    onTertiaryContainer = AAColor.Ink,
    background = AAColor.Canvas,
    onBackground = AAColor.Ink,
    surface = AAColor.Surface,
    onSurface = AAColor.Ink,
    surfaceVariant = AAColor.Subtle,
    onSurfaceVariant = AAColor.Muted,
    surfaceTint = Color.Transparent,
    inverseSurface = AAColor.Ink,
    inverseOnSurface = AAColor.Canvas,
    error = AAColor.SignalDanger,
    onError = Color.White,
    errorContainer = AAColor.SignalDangerSoft.compositeOver(AAColor.Surface),
    onErrorContainer = AAColor.SignalDanger,
    outline = AAColor.BorderStrong.compositeOver(AAColor.Surface),
    outlineVariant = AAColor.Border.compositeOver(AAColor.Surface),
    scrim = Color.Black.copy(alpha = 0.28f),
    surfaceBright = AAColor.Surface,
    surfaceDim = AAColor.Canvas,
    surfaceContainer = AAColor.Surface,
    surfaceContainerHigh = AAColor.SurfaceElevated,
    surfaceContainerHighest = AAColor.Subtle,
    surfaceContainerLow = AAColor.Surface,
    surfaceContainerLowest = AAColor.Surface,
)

private val DarkAgentsAnywhereColorScheme = darkColorScheme(
    primary = DarkAgentsAnywhereColors.ink,
    onPrimary = DarkAgentsAnywhereColors.onPrimaryAction,
    primaryContainer = DarkAgentsAnywhereColors.subtle,
    onPrimaryContainer = DarkAgentsAnywhereColors.ink,
    inversePrimary = DarkAgentsAnywhereColors.ink,
    secondary = DarkAgentsAnywhereColors.inkSoft,
    onSecondary = DarkAgentsAnywhereColors.onPrimaryAction,
    secondaryContainer = DarkAgentsAnywhereColors.accentSoft.compositeOver(DarkAgentsAnywhereColors.surface),
    onSecondaryContainer = DarkAgentsAnywhereColors.ink,
    tertiary = DarkAgentsAnywhereColors.inkSoft,
    onTertiary = DarkAgentsAnywhereColors.onPrimaryAction,
    tertiaryContainer = DarkAgentsAnywhereColors.subtle,
    onTertiaryContainer = DarkAgentsAnywhereColors.ink,
    background = DarkAgentsAnywhereColors.canvas,
    onBackground = DarkAgentsAnywhereColors.ink,
    surface = DarkAgentsAnywhereColors.surface,
    onSurface = DarkAgentsAnywhereColors.ink,
    surfaceVariant = DarkAgentsAnywhereColors.subtle,
    onSurfaceVariant = DarkAgentsAnywhereColors.muted,
    surfaceTint = Color.Transparent,
    inverseSurface = DarkAgentsAnywhereColors.ink,
    inverseOnSurface = DarkAgentsAnywhereColors.canvas,
    error = DarkAgentsAnywhereColors.signalDanger,
    onError = DarkAgentsAnywhereColors.canvas,
    errorContainer = DarkAgentsAnywhereColors.signalDangerSoft.compositeOver(DarkAgentsAnywhereColors.surface),
    onErrorContainer = DarkAgentsAnywhereColors.signalDanger,
    outline = DarkAgentsAnywhereColors.borderStrong.compositeOver(DarkAgentsAnywhereColors.surface),
    outlineVariant = DarkAgentsAnywhereColors.border.compositeOver(DarkAgentsAnywhereColors.surface),
    scrim = Color.Black.copy(alpha = 0.56f),
    surfaceBright = DarkAgentsAnywhereColors.surface,
    surfaceDim = DarkAgentsAnywhereColors.canvas,
    surfaceContainer = DarkAgentsAnywhereColors.surface,
    surfaceContainerHigh = DarkAgentsAnywhereColors.dialogSurface,
    surfaceContainerHighest = DarkAgentsAnywhereColors.subtle,
    surfaceContainerLow = DarkAgentsAnywhereColors.surface,
    surfaceContainerLowest = DarkAgentsAnywhereColors.well,
)

/**
 * Default Material typography is replaced wholesale with Plus Jakarta Sans
 * (DESIGN.md §3.1) so every `Text` that does not opt into mono picks up the
 * design-system family automatically.
 */
private val AgentsAnywhereTypography = Typography().let { base ->
    Typography(
        displayLarge = base.displayLarge.copy(fontFamily = AAFont.Sans),
        displayMedium = base.displayMedium.copy(fontFamily = AAFont.Sans),
        displaySmall = base.displaySmall.copy(fontFamily = AAFont.Sans),
        headlineLarge = base.headlineLarge.copy(fontFamily = AAFont.Sans),
        headlineMedium = base.headlineMedium.copy(fontFamily = AAFont.Sans),
        headlineSmall = base.headlineSmall.copy(fontFamily = AAFont.Sans),
        titleLarge = base.titleLarge.copy(fontFamily = AAFont.Sans),
        titleMedium = base.titleMedium.copy(fontFamily = AAFont.Sans),
        titleSmall = base.titleSmall.copy(fontFamily = AAFont.Sans),
        bodyLarge = base.bodyLarge.copy(fontFamily = AAFont.Sans),
        bodyMedium = base.bodyMedium.copy(fontFamily = AAFont.Sans),
        bodySmall = base.bodySmall.copy(fontFamily = AAFont.Sans),
        labelLarge = base.labelLarge.copy(fontFamily = AAFont.Sans),
        labelMedium = base.labelMedium.copy(fontFamily = AAFont.Sans),
        labelSmall = base.labelSmall.copy(fontFamily = AAFont.Sans),
    )
}

@Composable
fun AgentsAnywhereTheme(
    appearanceMode: String = AAAppearanceMode.System,
    content: @Composable () -> Unit,
) {
    val systemDarkTheme = isSystemInDarkTheme()
    val darkTheme = when (appearanceMode) {
        AAAppearanceMode.Light -> false
        AAAppearanceMode.Dark -> true
        else -> systemDarkTheme
    }
    val colors = if (darkTheme) DarkAgentsAnywhereColors else LightAgentsAnywhereColors
    val colorScheme = if (darkTheme) DarkAgentsAnywhereColorScheme else LightAgentsAnywhereColorScheme
    val view = LocalView.current

    SideEffect {
        val window = (view.context as? android.app.Activity)?.window ?: return@SideEffect
        window.statusBarColor = colors.canvas.toArgb()
        window.navigationBarColor = colors.canvas.toArgb()
        WindowCompat.getInsetsController(window, view).isAppearanceLightStatusBars = !darkTheme
        WindowCompat.getInsetsController(window, view).isAppearanceLightNavigationBars = !darkTheme
    }

    CompositionLocalProvider(LocalAAColors provides colors) {
        MaterialTheme(
            colorScheme = colorScheme,
            typography = AgentsAnywhereTypography,
            content = content,
        )
    }
}
