package com.agentary.app.ui.designsystem

import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color

/**
 * Hardware telemetry severity thresholds.
 *
 * These decide when a reading switches to the amber `Warm` or red `Danger`
 * signal colour. Normal readings stay green (`signalLive`) so healthy hardware
 * never reads like a warning.
 */
enum class AAMetricSeverity { Normal, Warm, Danger }

object AAMetricSeverityRules {
    fun cpu(percent: Double?): AAMetricSeverity = when {
        percent == null || percent.isNaN() -> AAMetricSeverity.Normal
        percent >= 90.0 -> AAMetricSeverity.Danger
        percent >= 75.0 -> AAMetricSeverity.Warm
        else -> AAMetricSeverity.Normal
    }

    fun memory(percent: Double?): AAMetricSeverity = when {
        percent == null || percent.isNaN() -> AAMetricSeverity.Normal
        percent >= 90.0 -> AAMetricSeverity.Danger
        percent >= 78.0 -> AAMetricSeverity.Warm
        else -> AAMetricSeverity.Normal
    }

    fun temperature(celsius: Double?): AAMetricSeverity = when {
        celsius == null || celsius.isNaN() -> AAMetricSeverity.Normal
        celsius >= 85.0 -> AAMetricSeverity.Danger
        celsius >= 72.0 -> AAMetricSeverity.Warm
        else -> AAMetricSeverity.Normal
    }

    fun battery(percent: Double?, plugged: Boolean?): AAMetricSeverity = when {
        percent == null || percent.isNaN() -> AAMetricSeverity.Normal
        plugged != false -> AAMetricSeverity.Normal
        percent <= 15.0 -> AAMetricSeverity.Danger
        percent <= 25.0 -> AAMetricSeverity.Warm
        else -> AAMetricSeverity.Normal
    }
}

/** Maps a severity to its signal colour; normal readings use `signalLive`. */
@Composable
fun AAMetricSeverity.color(default: Color = LocalAAColors.current.signalLive): Color {
    val colors = LocalAAColors.current
    return when (this) {
        AAMetricSeverity.Normal -> default
        AAMetricSeverity.Warm -> colors.signalWarm
        AAMetricSeverity.Danger -> colors.signalDanger
    }
}
