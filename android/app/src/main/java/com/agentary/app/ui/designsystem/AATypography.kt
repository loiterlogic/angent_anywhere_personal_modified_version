package com.agentary.app.ui.designsystem

import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.LineHeightStyle
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.sp
import com.agentary.app.R

/**
 * Typography ladder from DESIGN.md (Warm Alabaster Parchment), kept in proportion
 * with the desktop tokens.
 *
 * Three families: `Noto Serif SC` for page/display headings, `Fraunces` for
 * the Latin brand and large KPI figures, `Plus Jakarta Sans` for UI text and
 * `JetBrains Mono` for paths, commands, prices and inline numbers. Tabular
 * figures are mandatory for live values so they never jitter while refreshing.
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

    /** 中文页面标题：Noto Serif SC 同时覆盖中英文，避免缺字回退。 */
    val Serif: FontFamily = FontFamily(
        Font(R.font.noto_serif_sc_wght, weight = FontWeight.Normal),
        Font(R.font.noto_serif_sc_wght, weight = FontWeight.Medium),
        Font(R.font.noto_serif_sc_wght, weight = FontWeight.SemiBold),
        Font(R.font.noto_serif_sc_wght, weight = FontWeight.Bold),
    )

    /** 纯拉丁品牌字与大号 KPI 数字：Fraunces。 */
    val SerifDisplay: FontFamily = FontFamily(
        Font(R.font.fraunces_wght, weight = FontWeight.Normal),
        Font(R.font.fraunces_wght, weight = FontWeight.Medium),
        Font(R.font.fraunces_wght, weight = FontWeight.SemiBold),
        Font(R.font.fraunces_wght, weight = FontWeight.Bold),
    )
}

/** Numeric / path / code text: mono + tabular figures. */
object AAText {
    private val tabular = LineHeightStyle(
        alignment = LineHeightStyle.Alignment.Center,
        trim = LineHeightStyle.Trim.None,
    )

    /** 抽屉品牌名 · Fraunces 20sp semibold */
    val wordmark = TextStyle(
        fontFamily = AAFont.SerifDisplay,
        fontSize = 20.sp,
        lineHeight = 24.sp,
        fontWeight = FontWeight.SemiBold,
        letterSpacing = (-0.02).em(),
    )

    /** 登录 / 空态大标题 · Noto Serif SC 24sp semibold */
    val display = TextStyle(
        fontFamily = AAFont.Serif,
        fontSize = 24.sp,
        lineHeight = 32.sp,
        fontWeight = FontWeight.SemiBold,
        letterSpacing = (-0.02).em(),
    )

    /** PageHeader 页面标题 · Noto Serif SC 20sp semibold */
    val pageTitle = TextStyle(
        fontFamily = AAFont.Serif,
        fontSize = 20.sp,
        lineHeight = 26.sp,
        fontWeight = FontWeight.SemiBold,
        letterSpacing = (-0.02).em(),
    )

    /** 页面内区块标题 · Plus Jakarta Sans 14sp semibold */
    val sectionTitle = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 14.sp,
        lineHeight = 20.sp,
        fontWeight = FontWeight.SemiBold,
    )

    /** 卡片主标题 / 弹窗标题 · Plus Jakarta Sans 14.5sp semibold */
    val cardTitle = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 14.5.sp,
        lineHeight = 20.sp,
        fontWeight = FontWeight.SemiBold,
    )

    /** 列表项标题 · Plus Jakarta Sans 14.5sp semibold */
    val rowTitle = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 14.5.sp,
        lineHeight = 20.sp,
        fontWeight = FontWeight.SemiBold,
    )

    /** 用量/详情大号 KPI · Fraunces 24sp medium tabular */
    val heroValue = TextStyle(
        fontFamily = AAFont.SerifDisplay,
        fontSize = 24.sp,
        lineHeight = 28.sp,
        fontWeight = FontWeight.Medium,
        letterSpacing = (-0.03).em(),
        fontFeatureSettings = "tnum",
        lineHeightStyle = tabular,
    )

    /** 遥测/卡片指标 · Fraunces 18sp medium tabular */
    val metricValue = TextStyle(
        fontFamily = AAFont.SerifDisplay,
        fontSize = 18.sp,
        lineHeight = 22.sp,
        fontWeight = FontWeight.Medium,
        letterSpacing = (-0.02).em(),
        fontFeatureSettings = "tnum",
        lineHeightStyle = tabular,
    )

    /** 常规正文 / 输入框 · 13sp / 19sp */
    val body = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 13.sp,
        lineHeight = 19.sp,
        fontWeight = FontWeight.Normal,
    )

    /** 列表摘要 / 副文本 · 12sp / 17sp */
    val secondary = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 12.sp,
        lineHeight = 17.sp,
        fontWeight = FontWeight.Normal,
    )

    /** 分区小标题 / 表头 / eyebrow · 10.5sp semibold + tracking */
    val label = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 10.5.sp,
        lineHeight = 14.sp,
        fontWeight = FontWeight.SemiBold,
        letterSpacing = 0.05.em(),
    )

    /** 状态文字 / 时间戳 · 11sp medium */
    val caption = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 11.sp,
        lineHeight = 14.sp,
        fontWeight = FontWeight.Medium,
    )

    /** 路径 / 命令 / 代码 · mono 11.5sp */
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

    /** 指标值 / 金额 / Token · mono tabular 13sp / 17sp */
    val numericLarge = TextStyle(
        fontFamily = AAFont.Mono,
        fontSize = 13.sp,
        lineHeight = 17.sp,
        fontWeight = FontWeight.Medium,
        fontFeatureSettings = "tnum",
        lineHeightStyle = tabular,
    )

    /** Agent 回复正文 · 14.5sp / 22sp，长文阅读尺寸 */
    val reading = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 14.5.sp,
        lineHeight = 22.sp,
        fontWeight = FontWeight.Normal,
    )

    /** 展开的推理 / 紧凑正文 · 13sp / 20sp */
    val readingCompact = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 13.sp,
        lineHeight = 20.sp,
        fontWeight = FontWeight.Normal,
    )

    /** 用户消息气泡 · 14sp / 21sp */
    val bubble = TextStyle(
        fontFamily = AAFont.Sans,
        fontSize = 14.sp,
        lineHeight = 21.sp,
        fontWeight = FontWeight.Normal,
    )
}

private fun Double.em() = androidx.compose.ui.unit.TextUnit(
    this.toFloat(),
    androidx.compose.ui.unit.TextUnitType.Em,
)
