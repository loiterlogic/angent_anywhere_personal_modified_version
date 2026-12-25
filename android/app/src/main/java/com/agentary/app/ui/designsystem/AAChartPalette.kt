package com.agentary.app.ui.designsystem

import androidx.compose.ui.graphics.Color

/**
 * Desktop chart tokens (DESIGN.md §1.3.5) mapped onto Android. The same agent
 * always resolves to the same colour across lines, legends, share bars and
 * rankings; unknown keys fall back to the server-provided shade order.
 */
object AAChartPalette {
    fun forAgent(key: String?, colors: AgentaryColors): Color? {
        val normalized = key?.trim()?.lowercase().orEmpty()
        return when {
            normalized.contains("codex") -> colors.chart1
            normalized.contains("antigravity") || normalized == "agy" -> colors.chart2
            normalized.contains("dsh") -> colors.chart3
            normalized.contains("claude") -> colors.claudeOrange
            else -> null
        }
    }

    fun forAgent(key: String?, shade: Int?, colors: AgentaryColors): Color =
        forAgent(key, colors) ?: shadeColor(shade, colors)

    fun shadeColor(shade: Int?, colors: AgentaryColors): Color {
        val palette = listOf(colors.chart1, colors.chart2, colors.chart3, colors.chart4, colors.chart5)
        return palette[(shade ?: 0).coerceIn(0, palette.lastIndex)]
    }
}
