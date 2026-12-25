package com.agentary.app.ui.designsystem

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp

/**
 * Compact telemetry card: small label, large readout, optional detail line.
 *
 * Normal readings use `signalLive`; only values that cross a Warm/Danger
 * threshold switch to the amber/red signal colour. `fraction` and `samples`
 * are retained for call-site compatibility but no longer rendered.
 */
@Composable
fun AAMetricCard(
    label: String,
    value: String,
    modifier: Modifier = Modifier,
    detail: String? = null,
    accent: Color = Color.Unspecified,
    @Suppress("UNUSED_PARAMETER") fraction: Float? = null,
    @Suppress("UNUSED_PARAMETER") samples: List<Float> = emptyList(),
    severity: AAMetricSeverity = AAMetricSeverity.Normal,
    /** Live numbers in the detail line need mono tabular figures. */
    detailStyle: TextStyle = AAText.caption,
) {
    val colors = LocalAAColors.current
    val normalColor = if (accent == Color.Unspecified) colors.signalLive else accent
    AASurfaceCard(modifier = modifier) {
        Column(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(text = label, style = AAText.label, color = colors.muted, maxLines = 1)
            Text(
                text = value,
                style = AAText.metricValue,
                color = severity.color(default = normalColor),
                maxLines = 1,
            )
            detail?.let {
                Text(text = it, style = detailStyle, color = colors.muted, maxLines = 1)
            }
        }
    }
}
