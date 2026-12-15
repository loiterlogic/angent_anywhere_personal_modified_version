package com.agentsanywhere.app.ui.designsystem

import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.sp
import com.agentsanywhere.app.R

/**
 * Typography ladder from DESIGN.md §3.
 *
 * Two families only: `Plus Jakarta Sans` for UI text and `JetBrains Mono` for any
 * number, path, command or code. Tabular figures are mandatory for live values so
 * they never jitter while refreshing (§3.1).
 */
object AAFont {
    val Sans: FontFamily = FontFamily(
        Font(R.font.plus_jakarta_sans_wght, weight = FontWeight.Normal),
        Font(R.font.plus_jakarta_sans_wght, weight = FontWeight.Medium),
        Font(R.font.plus_jakarta_sans_wght, weight = FontWeight.SemiBold),
        Font(R.font.plus_jakarta_sans_wght, weight = FontWeight.Bold),
    )

    val Mono: FontFamily = FontFamily(
        Font(R.font.jetbrains_mono_wght, weight = FontWeight.Normal),
        Font(R.font.jetbrains_mono_wght, weight = FontWeight.Medium),
        Font(R.font.jetbrains_mono_wght, weight = FontWeight.SemiBold),
        Font(R.font.jetbrains_mono_wght, weight = FontWeight.Bold),
    )
}

/** Numeric / path / code text: mono + tabular figures, per DESIGN.md §3.1. */
object AAText {
    private val tabular = LineHeightStyle(
        alignment = LineHeightStyle.Alignment.Center,
        trim = LineHeightStyle.Trim.None,
    )

    /** 页面标题 / 品牌名 · 15–16sp semibold · tracking -0.02em */
    val pageTitle = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 15.5.sp,
        lineHeight = 20.sp,
        fontWeight = FontWeight.SemiBold,
        letterSpacing = (-0.02).em(),
    )

    /** 卡片主标题 / 弹窗标题 · 14–15sp semibold */
    val cardTitle = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 14.sp,
        lineHeight = 19.sp,
        fontWeight = FontWeight.SemiBold,
        letterSpacing = (-0.01).em(),
    )

    /** 遥测大数值 · 20–22sp semibold mono tabular */
    val metricValue = TextStyle(
        fontFamily = AAFont.Mono,
        fontSize = 20.sp,
        lineHeight = 24.sp,
        fontWeight = FontWeight.SemiBold,
        letterSpacing = (-0.02).em(),
        fontFeatureSettings = "tnum",
        lineHeightStyle = tabular,
    )

    /** 常规正文 / 输入框 · 13–14sp */
    val body = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 13.5.sp,
        lineHeight = 20.sp,
        fontWeight = FontWeight.Normal,
    )

    /** 列表摘要 / 副文本 · 12–12.5sp */
    val secondary = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 12.5.sp,
        lineHeight = 18.sp,
        fontWeight = FontWeight.Normal,
    )

    /** 分区小标题 / 标签 · 11–11.5sp */
    val label = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 11.5.sp,
        lineHeight = 15.sp,
        fontWeight = FontWeight.SemiBold,
        letterSpacing = (-0.01).em(),
    )

    /** 状态文字 / 时间戳 · 11sp medium */
    val caption = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 11.sp,
        lineHeight = 14.sp,
        fontWeight = FontWeight.Medium,
    )

    /** 路径 / 命令 / 代码 · mono 11–12sp */
    val code = TextStyle(
        fontFamily = AAFont.Mono,
        fontSize = 11.5.sp,
        lineHeight = 17.sp,
        fontWeight = FontWeight.Normal,
        fontFeatureSettings = "tnum",
    )

    /** 行内数字（CPU · 内存 · 温度）· mono tabular */
    val numeric = TextStyle(
        fontFamily = AAFont.Mono,
        fontSize = 11.5.sp,
        lineHeight = 15.sp,
        fontWeight = FontWeight.Medium,
        fontFeatureSettings = "tnum",
    )

    /** 指标值 / 金额 / Token · mono tabular 13.5sp */
    val numericLarge = TextStyle(
        fontFamily = AAFont.Mono,
        fontSize = 13.5.sp,
        lineHeight = 17.sp,
        fontWeight = FontWeight.Medium,
        fontFeatureSettings = "tnum",
        lineHeightStyle = tabular,
    )

    /** 用量页主数值 · mono tabular 28sp */
    val heroValue = TextStyle(
        fontFamily = AAFont.Mono,
        fontSize = 28.sp,
        lineHeight = 32.sp,
        fontWeight = FontWeight.SemiBold,
        letterSpacing = (-0.02).em(),
        fontFeatureSettings = "tnum",
        lineHeightStyle = tabular,
    )

    /** Agent 回复正文 · 17sp / 27sp，长文阅读尺寸 */
    val reading = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 17.sp,
        lineHeight = 27.sp,
        fontWeight = FontWeight.Normal,
    )

    /** 展开的推理 / 紧凑正文 · 14sp / 21sp */
    val readingCompact = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 14.sp,
        lineHeight = 21.sp,
        fontWeight = FontWeight.Normal,
    )

    /** 用户消息气泡 · 16.5sp / 24sp */
    val bubble = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 16.5.sp,
        lineHeight = 24.sp,
        fontWeight = FontWeight.Normal,
    )

    /** 登录 / 欢迎页大标题 · 24sp semibold */
    val display = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 24.sp,
        lineHeight = 30.sp,
        fontWeight = FontWeight.SemiBold,
        letterSpacing = (-0.02).em(),
    )
}

private fun Double.em() = androidx.compose.ui.unit.TextUnit(
    this.toFloat(),
    androidx.compose.ui.unit.TextUnitType.Em,
)
