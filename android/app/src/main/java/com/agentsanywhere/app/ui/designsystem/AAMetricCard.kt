package com.agentsanywhere.app.ui.designsystem

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * Compact telemetry card from DESIGN.md §5.2 — large monospace readout on top,
 * a locally-normalised sparkline below, then a thin proportional health bar.
 *
 * The prototype explicitly avoids "big hollow ring gauges": they consume space
 * without adding information density.
 */
@Composable
fun AAMetricCard(
    label: String,
    value: String,
    modifier: Modifier = Modifier,
    detail: String? = null,
    accent: Color = LocalAAColors.current.ink,
    /** 0f..1f used for the health bar and the sparkline's vertical domain. */
    fraction: Float? = null,
    /** Recent samples, oldest first. Locally normalised, so any unit works. */
    samples: List<Float> = emptyList(),
    severity: AAMetricSeverity = AAMetricSeverity.Normal,
    /** Live numbers in the detail line need mono tabular figures. */
    detailStyle: TextStyle = AAText.caption,
) {
    val colors = LocalAAColors.current
    AASurfaceCard(modifier = modifier) {
        Column(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(text = label, style = AAText.caption, color = colors.faint, maxLines = 1)
            Text(
                text = value,
                style = AAText.metricValue,
                color = severity.color(default = accent),
                maxLines = 1,
            )
            detail?.let {
                Text(text = it, style = detailStyle, color = colors.muted, maxLines = 1)
            }
            if (samples.size >= 2) {
                AASparkline(
                    samples = samples,
                    color = severity.color(default = colors.ink),
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(26.dp),
                )
            }
            fraction?.let {
                AAHealthBar(
                    fraction = it.coerceIn(0f, 1f),
                    color = severity.color(default = colors.ink),
                )
            }
        }
    }
}

/**
 * Locally-normalised trend line with a low-alpha area fill and a live endpoint
 * dot. The vertical domain is the sample window itself, not 0..100, so small
 * movements stay visible.
 */
@Composable
fun AASparkline(
    samples: List<Float>,
    modifier: Modifier = Modifier,
    color: Color = LocalAAColors.current.ink,
) {
    if (samples.size < 2) return
    val min = samples.min()
    val max = samples.max()
    val span = (max - min).takeIf { it > 0.0001f } ?: 1f

    Canvas(modifier = modifier) {
        val width = size.width
        val height = size.height
        val stepX = width / (samples.size - 1)
        fun yFor(value: Float): Float = height - ((value - min) / span) * height

        val linePath = Path()
        val areaPath = Path()
        samples.forEachIndexed { index, value ->
            val x = index * stepX
            val y = yFor(value)
            if (index == 0) {
                linePath.moveTo(x, y)
                areaPath.moveTo(x, height)
                areaPath.lineTo(x, y)
            } else {
                linePath.lineTo(x, y)
                areaPath.lineTo(x, y)
            }
        }
        areaPath.lineTo(width, height)
        areaPath.close()

        drawPath(path = areaPath, color = color.copy(alpha = 0.10f))
        drawPath(
            path = linePath,
            color = color,
            style = Stroke(width = 1.5.dp.toPx(), cap = StrokeCap.Round),
        )
        drawCircle(
            color = color,
            radius = 2.5.dp.toPx(),
            center = Offset(width, yFor(samples.last())),
        )
    }
}

/** Thin proportional health bar — the prototype's replacement for ring gauges. */
@Composable
fun AAHealthBar(
    fraction: Float,
    modifier: Modifier = Modifier,
    color: Color = LocalAAColors.current.ink,
    height: androidx.compose.ui.unit.Dp = 3.dp,
) {
    val colors = LocalAAColors.current
    val animated by animateFloatAsState(
        targetValue = fraction.coerceIn(0f, 1f),
        animationSpec = aaSpec(AAMotion.snappy()),
        label = "aa-health-bar",
    )
    Box(
        modifier = modifier
            .fillMaxWidth()
            .height(height)
            .clip(RoundedCornerShape(999.dp))
            .background(colors.subtle),
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth(animated)
                .height(height)
                .clip(RoundedCornerShape(999.dp))
                .background(color),
        )
    }
}
