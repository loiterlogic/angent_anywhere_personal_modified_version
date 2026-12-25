package com.agentary.app.ui.designsystem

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
 * Design tokens mirror DESIGN.md §1–3 (Warm Alabaster Parchment).
 * Values are kept 1:1 with the `--*` CSS custom properties in
 * `desktop/ui/style.css` so both clients share one visual language.
 */
object AAColor {
    // Surface ladder
    val Canvas = Color(0xFFF4F1EA)
    val Sidebar = Color(0xFFECE8DF)
    val Surface = Color(0xFFFFFEFB)
    val SurfaceElevated = Color(0xFFFFFEFB)
    val SurfaceSubtle = Color(0xFFF7F4EE)
    val Surface2 = Color(0xFFEAE5DB)
    val SurfaceHover = Color(0xFFF1ECE3)
    val ActiveNav = Color(0xFFFFFEFB)
    val Input = Color(0xFFFFFEFB)
    val Subtle = Surface2
    val Well = SurfaceSubtle
    val Border = Color(0x162D261C)
    val BorderStrong = Color(0x292D261C)
    val BorderSubtle = Color(0x0E2D261C)

    // Text ladder
    val Ink = Color(0xFF1D1A16)
    val InkSoft = Color(0xFF4A443C)
    val Muted = Color(0xFF787166)
    val Faint = Color(0xFFA79F93)

    // Terracotta accent
    val Accent = Color(0xFFC96442)
    val AccentHover = Color(0xFFB55434)
    val AccentInk = Color(0xFFFFFEFB)
    val AccentSoft = Color(0x1AC96442)
    val AccentBorder = Color(0x47C96442)

    // Semantic signals
    val SignalLive = Color(0xFF2F7A52)
    val SignalLiveSoft = Color(0x172F7A52)
    val SignalWarm = Color(0xFFB86E1D)
    val SignalWarmSoft = Color(0x1AB86E1D)
    val SignalWarmBorder = Color(0x47B86E1D)
    val SignalInfo = Color(0xFF787166)
    val SignalDanger = Color(0xFFBD3E37)
    val SignalDangerSoft = Color(0x17BD3E37)
    val SignalDangerBorder = Color(0x47BD3E37)

    // Tooltip
    val TooltipBg = Color(0xFF221E1A)
    val TooltipInk = Color(0xFFFAF7F2)
    val TooltipMuted = Color(0xFFB1A79B)

    // Legacy aliases kept for existing call sites.
    val ToolSurface = Well
    val Done = Subtle
    val UserBubble = Surface2
}

data class AgentaryColors(
    val isDark: Boolean,
    // Surface ladder
    val canvas: Color,
    val sidebar: Color,
    val surface: Color,
    val well: Color,
    val borderStrong: Color,
    val borderSubtle: Color,
    // Text ladder
    val ink: Color,
    val inkSoft: Color,
    val muted: Color,
    val faint: Color,
    val border: Color,
    val subtle: Color,
    val surfaceHover: Color,
    val activeNav: Color,
    val input: Color,
    val raisedSurface: Color,
    val dialogSurface: Color,
    val onRaisedSurface: Color,
    // Terracotta accent
    val accent: Color,
    val accentHover: Color,
    val accentBorder: Color,
    val accentInk: Color,
    val onDanger: Color,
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
    // Tooltip
    val tooltipBg: Color,
    val tooltipInk: Color,
    val tooltipMuted: Color,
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
    // Agent + chart palette
    val chart1: Color,
    val chart2: Color,
    val chart3: Color,
    val chart4: Color,
    val chart5: Color,
    val claudeOrange: Color,
    val splitInput: Color,
    val splitCache: Color,
    val splitOutput: Color,
)

private val LightAgentaryColors = AgentaryColors(
    isDark = false,
    canvas = Color(0xFFF4F1EA),
    sidebar = Color(0xFFECE8DF),
    surface = Color(0xFFFFFEFB),
    well = Color(0xFFF7F4EE),
    borderStrong = Color(0x292D261C),
    borderSubtle = Color(0x0E2D261C),
    ink = Color(0xFF1D1A16),
    inkSoft = Color(0xFF4A443C),
    muted = Color(0xFF787166),
    faint = Color(0xFFA79F93),
    border = Color(0x162D261C),
    subtle = Color(0xFFEAE5DB),
    surfaceHover = Color(0xFFF1ECE3),
    activeNav = Color(0xFFFFFEFB),
    input = Color(0xFFFFFEFB),
    raisedSurface = Color(0xFFFFFEFB),
    dialogSurface = Color(0xFFFFFEFB),
    onRaisedSurface = Color(0xFF1D1A16),
    accent = Color(0xFFC96442),
    accentHover = Color(0xFFB55434),
    accentBorder = Color(0x47C96442),
    accentInk = Color(0xFFFFFEFB),
    onDanger = Color(0xFFFFFEFB),
    primaryAction = Color(0xFFC96442),
    onPrimaryAction = Color(0xFFFFFEFB),
    accentSoft = Color(0x1AC96442),
    secondaryActionSurface = Color(0xFFFFFEFB),
    secondaryActionBorder = Color(0x292D261C),
    matchedAccountSurface = Color(0xFFF7F4EE),
    signalLive = Color(0xFF2F7A52),
    signalLiveSoft = Color(0x172F7A52),
    signalWarm = Color(0xFFB86E1D),
    signalWarmSoft = Color(0x1AB86E1D),
    signalWarmBorder = Color(0x47B86E1D),
    signalInfo = Color(0xFF787166),
    signalDanger = Color(0xFFBD3E37),
    signalDangerSoft = Color(0x17BD3E37),
    signalDangerBorder = Color(0x47BD3E37),
    tooltipBg = Color(0xFF221E1A),
    tooltipInk = Color(0xFFFAF7F2),
    tooltipMuted = Color(0xFFB1A79B),
    errorSurface = Color(0x17BD3E37),
    errorBorder = Color(0x47BD3E37),
    errorText = Color(0xFFBD3E37),
    errorIcon = Color(0xFFBD3E37),
    runtimeRunning = Color(0xFF2F7A52),
    runtimeTransitioning = Color(0xFF787166),
    runtimeActive = Color(0xFFB86E1D),
    runtimeInactive = Color(0xFFA79F93),
    runtimeSwitchCheckedTrack = Color(0xFFC96442),
    runtimeSwitchUncheckedTrack = Color(0xFFEAE5DB),
    runtimeSwitchCheckedThumb = Color(0xFFFFFEFB),
    runtimeSwitchUncheckedThumb = Color(0xFFFFFEFB),
    sessionStatusAccent = Color(0xFF2F7A52),
    sessionStatusAccentText = Color(0xFF2F7A52),
    noticeWarning = Color(0xFFB86E1D),
    noticeSuccess = Color(0xFF2F7A52),
    sessionMessageBubble = Color(0xFFEAE5DB),
    sessionMessageText = Color(0xFF1D1A16),
    sessionTimelineActivitySurface = Color(0xFFF7F4EE),
    sessionCodeSurface = Color(0xFFF7F4EE),
    sessionStatusNeutralSurface = Color(0xFFEAE5DB),
    sessionStatusNeutralText = Color(0xFF787166),
    appShadow = Color(0x1A1D1912),
    chart1 = Color(0xFF2B2521),
    chart2 = Color(0xFF9279D8),
    chart3 = Color(0xFF5FB6E2),
    chart4 = Color(0xFF2D6D42),
    chart5 = Color(0xFFD871A1),
    claudeOrange = Color(0xFFD97757),
    splitInput = Color(0xFFDA8663),
    splitCache = Color(0xFF4CB2A8),
    splitOutput = Color(0xFF8B77C7),
)

private val DarkAgentaryColors = AgentaryColors(
    isDark = true,
    canvas = Color(0xFF181614),
    sidebar = Color(0xFF13110F),
    surface = Color(0xFF211E1B),
    well = Color(0xFF1C1A17),
    borderStrong = Color(0x29FFF4E6),
    borderSubtle = Color(0x0DFFF4E6),
    ink = Color(0xFFF4EFE7),
    inkSoft = Color(0xFFC2B9AC),
    muted = Color(0xFF8F877B),
    faint = Color(0xFF605A51),
    border = Color(0x16FFF4E6),
    subtle = Color(0xFF2A2622),
    surfaceHover = Color(0xFF2E2A25),
    activeNav = Color(0xFF292521),
    input = Color(0xFF1A1815),
    raisedSurface = Color(0xFF211E1B),
    dialogSurface = Color(0xFF211E1B),
    onRaisedSurface = Color(0xFFF4EFE7),
    accent = Color(0xFFDF7B57),
    accentHover = Color(0xFFEA8E6C),
    accentBorder = Color(0x5CDF7B57),
    accentInk = Color(0xFF171310),
    onDanger = Color(0xFF171310),
    primaryAction = Color(0xFFDF7B57),
    onPrimaryAction = Color(0xFF171310),
    accentSoft = Color(0x26DF7B57),
    secondaryActionSurface = Color(0xFF211E1B),
    secondaryActionBorder = Color(0x29FFF4E6),
    matchedAccountSurface = Color(0xFF1C1A17),
    signalLive = Color(0xFF5CC48B),
    signalLiveSoft = Color(0x215CC48B),
    signalWarm = Color(0xFFEAB056),
    signalWarmSoft = Color(0x24EAB056),
    signalWarmBorder = Color(0x5CEAB056),
    signalInfo = Color(0xFF8F877B),
    signalDanger = Color(0xFFEB726B),
    signalDangerSoft = Color(0x24EB726B),
    signalDangerBorder = Color(0x5CEB726B),
    tooltipBg = Color(0xFF2A2520),
    tooltipInk = Color(0xFFF5F0E8),
    tooltipMuted = Color(0xFFADA397),
    errorSurface = Color(0x24EB726B),
    errorBorder = Color(0x5CEB726B),
    errorText = Color(0xFFEB726B),
    errorIcon = Color(0xFFEB726B),
    runtimeRunning = Color(0xFF5CC48B),
    runtimeTransitioning = Color(0xFF8F877B),
    runtimeActive = Color(0xFFEAB056),
    runtimeInactive = Color(0xFF605A51),
    runtimeSwitchCheckedTrack = Color(0xFFDF7B57),
    runtimeSwitchUncheckedTrack = Color(0xFF2A2622),
    runtimeSwitchCheckedThumb = Color(0xFFF4EFE7),
    runtimeSwitchUncheckedThumb = Color(0xFF8F877B),
    sessionStatusAccent = Color(0xFF5CC48B),
    sessionStatusAccentText = Color(0xFF5CC48B),
    noticeWarning = Color(0xFFEAB056),
    noticeSuccess = Color(0xFF5CC48B),
    sessionMessageBubble = Color(0xFF2A2622),
    sessionMessageText = Color(0xFFF4EFE7),
    sessionTimelineActivitySurface = Color(0xFF1C1A17),
    sessionCodeSurface = Color(0xFF1C1A17),
    sessionStatusNeutralSurface = Color(0xFF2A2622),
    sessionStatusNeutralText = Color(0xFF8F877B),
    appShadow = Color(0x00000000),
    chart1 = Color(0xFFDBD7D0),
    chart2 = Color(0xFFA48CEC),
    chart3 = Color(0xFF6CC3EF),
    chart4 = Color(0xFF5A9E6E),
    chart5 = Color(0xFFED83B4),
    claudeOrange = Color(0xFFE08A6C),
    splitInput = Color(0xFFDA8663),
    splitCache = Color(0xFF4CB2A8),
    splitOutput = Color(0xFF8B77C7),
)

val LocalAAColors = staticCompositionLocalOf { LightAgentaryColors }

object AAAppearanceMode {
    const val System = "system"
    const val Light = "light"
    const val Dark = "dark"
}

/**
 * Every Material role is mapped onto the AA palette. Leaving any of them at its
 * baseline default is what lets Material's purple-grey leak into a warm app
 * through `FilterChip`, `Switch`, `AlertDialog` and friends.
 */
private val LightAgentaryColorScheme = lightColorScheme(
    primary = AAColor.Accent,
    onPrimary = AAColor.AccentInk,
    primaryContainer = AAColor.AccentSoft.compositeOver(AAColor.Surface),
    onPrimaryContainer = AAColor.Ink,
    inversePrimary = AAColor.Accent,
    secondary = AAColor.InkSoft,
    onSecondary = AAColor.AccentInk,
    secondaryContainer = AAColor.AccentSoft.compositeOver(AAColor.Surface),
    onSecondaryContainer = AAColor.Ink,
    tertiary = AAColor.InkSoft,
    onTertiary = AAColor.AccentInk,
    tertiaryContainer = AAColor.Surface2,
    onTertiaryContainer = AAColor.Ink,
    background = AAColor.Canvas,
    onBackground = AAColor.Ink,
    surface = AAColor.Surface,
    onSurface = AAColor.Ink,
    surfaceVariant = AAColor.Surface2,
    onSurfaceVariant = AAColor.Muted,
    surfaceTint = Color.Transparent,
    inverseSurface = AAColor.TooltipBg,
    inverseOnSurface = AAColor.TooltipInk,
    error = AAColor.SignalDanger,
    onError = Color(0xFFFFFEFB),
    errorContainer = AAColor.SignalDangerSoft.compositeOver(AAColor.Surface),
    onErrorContainer = AAColor.SignalDanger,
    outline = AAColor.BorderStrong.compositeOver(AAColor.Surface),
    outlineVariant = AAColor.Border.compositeOver(AAColor.Surface),
    scrim = Color.Black.copy(alpha = 0.28f),
    surfaceBright = AAColor.Surface,
    surfaceDim = AAColor.Canvas,
    surfaceContainer = AAColor.Surface,
    surfaceContainerHigh = AAColor.Surface,
    surfaceContainerHighest = AAColor.Surface2,
    surfaceContainerLow = AAColor.Surface,
    surfaceContainerLowest = AAColor.Surface,
)

private val DarkAgentaryColorScheme = darkColorScheme(
    primary = DarkAgentaryColors.accent,
    onPrimary = DarkAgentaryColors.accentInk,
    primaryContainer = DarkAgentaryColors.accentSoft.compositeOver(DarkAgentaryColors.surface),
    onPrimaryContainer = DarkAgentaryColors.ink,
    inversePrimary = DarkAgentaryColors.accent,
    secondary = DarkAgentaryColors.inkSoft,
    onSecondary = DarkAgentaryColors.accentInk,
    secondaryContainer = DarkAgentaryColors.accentSoft.compositeOver(DarkAgentaryColors.surface),
    onSecondaryContainer = DarkAgentaryColors.ink,
    tertiary = DarkAgentaryColors.inkSoft,
    onTertiary = DarkAgentaryColors.accentInk,
    tertiaryContainer = DarkAgentaryColors.subtle,
    onTertiaryContainer = DarkAgentaryColors.ink,
    background = DarkAgentaryColors.canvas,
    onBackground = DarkAgentaryColors.ink,
    surface = DarkAgentaryColors.surface,
    onSurface = DarkAgentaryColors.ink,
    surfaceVariant = DarkAgentaryColors.subtle,
    onSurfaceVariant = DarkAgentaryColors.muted,
    surfaceTint = Color.Transparent,
    inverseSurface = DarkAgentaryColors.tooltipBg,
    inverseOnSurface = DarkAgentaryColors.tooltipInk,
    error = DarkAgentaryColors.signalDanger,
    onError = Color(0xFF171310),
    errorContainer = DarkAgentaryColors.signalDangerSoft.compositeOver(DarkAgentaryColors.surface),
    onErrorContainer = DarkAgentaryColors.signalDanger,
    outline = DarkAgentaryColors.borderStrong.compositeOver(DarkAgentaryColors.surface),
    outlineVariant = DarkAgentaryColors.border.compositeOver(DarkAgentaryColors.surface),
    scrim = Color.Black.copy(alpha = 0.56f),
    surfaceBright = DarkAgentaryColors.surface,
    surfaceDim = DarkAgentaryColors.canvas,
    surfaceContainer = DarkAgentaryColors.surface,
    surfaceContainerHigh = DarkAgentaryColors.dialogSurface,
    surfaceContainerHighest = DarkAgentaryColors.subtle,
    surfaceContainerLow = DarkAgentaryColors.surface,
    surfaceContainerLowest = DarkAgentaryColors.well,
)

/**
 * Default Material typography is replaced wholesale with Plus Jakarta Sans
 * (DESIGN.md §1.4) so every `Text` that does not opt into serif/mono picks up
 * the design-system family automatically.
 */
private val AgentaryTypography = Typography().let { base ->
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
fun AgentaryTheme(
    appearanceMode: String = AAAppearanceMode.System,
    content: @Composable () -> Unit,
) {
    val systemDarkTheme = isSystemInDarkTheme()
    val darkTheme = when (appearanceMode) {
        AAAppearanceMode.Light -> false
        AAAppearanceMode.Dark -> true
        else -> systemDarkTheme
    }
    val colors = if (darkTheme) DarkAgentaryColors else LightAgentaryColors
    val colorScheme = if (darkTheme) DarkAgentaryColorScheme else LightAgentaryColorScheme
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
            typography = AgentaryTypography,
            content = content,
        )
    }
}
