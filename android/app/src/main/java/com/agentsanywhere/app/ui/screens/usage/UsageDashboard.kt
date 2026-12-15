package com.agentsanywhere.app.ui.screens.usage

import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.drawscope.clipRect
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.UsageDay
import com.agentsanywhere.app.api.UsageDimension
import com.agentsanywhere.app.api.UsageDisplay
import com.agentsanywhere.app.api.UsagePeriod
import com.agentsanywhere.app.api.UsageQuery
import com.agentsanywhere.app.api.UsageReport
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AAMotion
import com.agentsanywhere.app.ui.designsystem.AARadius
import com.agentsanywhere.app.ui.designsystem.AASkeleton
import com.agentsanywhere.app.ui.designsystem.AAStatusDot
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import com.agentsanywhere.app.ui.designsystem.rememberReducedMotion
import com.composables.icons.lucide.ChevronRight
import com.composables.icons.lucide.Coins
import com.composables.icons.lucide.Cpu
import com.composables.icons.lucide.Gauge
import com.composables.icons.lucide.Layers
import com.composables.icons.lucide.Lucide
import java.math.BigDecimal
import kotlin.math.roundToInt

/**
 * Card order: the hero is pinned first, then the widgets in their saved order,
 * then trend, heatmap, daily bills and largest sessions.
 */
internal fun LazyListScope.usageDashboard(
    report: UsageReport,
    display: UsageDisplay,
    query: UsageQuery,
    unpricedModels: Int,
    onRank: (UsageDimension, String) -> Unit,
    onOpenPrices: () -> Unit,
    onClearFilters: () -> Unit,
    onViewAll: () -> Unit,
) {
    if (!report.totals.hasData) {
        item("empty") {
            val filtered = query.filters.isNotEmpty()
            UsageCard {
                UsageHint(stringResource(if (filtered) R.string.usage_empty_filtered else R.string.usage_empty))
                UsageButton(
                    label = stringResource(if (filtered) R.string.usage_reset else R.string.usage_view_all),
                    onClick = if (filtered) onClearFilters else onViewAll,
                    style = AAButtonStyle.Ghost,
                )
            }
        }
        return
    }
    item("hero") { UsageOverview(report, display.sidebarLayout, unpricedModels, onOpenPrices) }
    display.widgets.filter { it.enabled && it.key != "today" }.forEach { widget ->
        item("widget-${widget.key}") {
            when (widget.key) {
                "models" -> UsageRankings(report, query, onRank)
                "peak" -> UsagePeakWidget(report)
            }
        }
    }
    if (report.days.isNotEmpty()) item("trend") { UsageTrend(report.days) }
    // Today has no heatmap; its own card shows the day hour by hour.
    if (query.period == UsagePeriod.Today && (report.dayHours.isNotEmpty() || report.dayOnly.isNotEmpty())) {
        item("hours") { UsageTodayHours(report) }
    }
    if (report.hasHeatmap(query.period)) item("heatmap") { UsageHeatmap(report, query.period) }
    if (report.days.isNotEmpty()) item("daily") { UsageDays(report.days) }
    if (report.sessions.isNotEmpty()) item("largest") { UsageLargestSessions(report.sessions) }
}

/** First load without a cache: three cards the size of the real ones. */
@Composable
internal fun UsageSkeleton() {
    Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
        repeat(3) {
            UsageCard {
                AASkeleton(modifier = Modifier.width(72.dp).height(12.dp))
                AASkeleton(modifier = Modifier.width(160.dp).height(28.dp))
                AASkeleton(modifier = Modifier.fillMaxWidth().height(64.dp))
            }
        }
    }
}

@Composable
private fun UsageOverview(
    report: UsageReport,
    layout: String,
    unpricedModels: Int,
    onOpenPrices: () -> Unit,
) {
    val colors = LocalAAColors.current
    UsageCard {
        Text(text = stringResource(R.string.usage_overview), style = AAText.caption, color = colors.faint)
        if (layout == "compact") {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.Bottom,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                Text(
                    text = moneyText(report.totals.cost),
                    style = AAText.metricValue,
                    color = colors.ink,
                )
                Text(
                    text = stringResource(
                        R.string.usage_overview_summary,
                        compactTokens(report.totals.tokens),
                        countText(report.totals["calls"]),
                        percentText(report.cacheHit),
                    ),
                    modifier = Modifier.weight(1f),
                    style = AAText.caption,
                    color = colors.muted,
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        } else {
            UsageNumber(moneyText(report.totals.cost), large = true)
            when (layout) {
                "simple" -> Unit
                "combined" -> UsageHint(
                    stringResource(
                        R.string.usage_overview_summary,
                        compactTokens(report.totals.tokens),
                        countText(report.totals["calls"]),
                        percentText(report.cacheHit),
                    ),
                )
                "icons" -> UsageMetrics(report, icons = true)
                else -> UsageMetrics(report, icons = false)
            }
        }
        if (unpricedModels > 0) UnpricedNotice(unpricedModels, onOpenPrices)
    }
}

@Composable
private fun UsageMetrics(report: UsageReport, icons: Boolean) {
    val colors = LocalAAColors.current
    val metrics = listOf(
        Triple(stringResource(R.string.usage_tokens), compactTokens(report.totals.tokens), Lucide.Layers),
        Triple(stringResource(R.string.usage_calls), countText(report.totals["calls"]), Lucide.Cpu),
        Triple(stringResource(R.string.usage_cache_hit), percentText(report.cacheHit), Lucide.Gauge),
        Triple(stringResource(R.string.usage_average), moneyText(report.averageCost), Lucide.Coins),
    )
    Row(modifier = Modifier.fillMaxWidth().height(IntrinsicSize.Min)) {
        metrics.forEachIndexed { index, (label, value, icon) ->
            if (index > 0) {
                Box(modifier = Modifier.width(1.dp).fillMaxHeight().background(colors.border))
            }
            Column(
                modifier = Modifier
                    .weight(1f)
                    .padding(start = if (index == 0) 0.dp else 10.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = value,
                    style = AAText.numericLarge,
                    color = colors.ink,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (icons) {
                    Icon(icon, contentDescription = label, tint = colors.faint, modifier = Modifier.size(14.dp))
                } else {
                    Text(
                        text = label,
                        style = AAText.caption,
                        color = colors.faint,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
    }
}

/** Without this, a dashboard of ¥0 looks broken rather than unpriced. */
@Composable
private fun UnpricedNotice(count: Int, onOpenPrices: () -> Unit) {
    val colors = LocalAAColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 44.dp)
            .clip(AARadius.Control)
            .background(colors.signalWarmSoft)
            .noRippleClickable(onClick = onOpenPrices)
            .padding(horizontal = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        AAStatusDot(color = colors.signalWarm)
        Text(
            text = stringResource(R.string.usage_unpriced_hint, count),
            modifier = Modifier.weight(1f),
            style = AAText.secondary,
            color = colors.ink,
        )
        Text(text = stringResource(R.string.usage_unpriced_action), style = AAText.label, color = colors.signalWarm)
        Icon(
            imageVector = Lucide.ChevronRight,
            contentDescription = null,
            tint = colors.signalWarm,
            modifier = Modifier.size(16.dp),
        )
    }
}

/** Cost per day: area + line from zero, drawn in, with a scrub readout. */
@Composable
private fun UsageTrend(days: List<UsageDay>) {
    val colors = LocalAAColors.current
    val reduced = rememberReducedMotion()
    val max = days.maxOf { it.metric.cost }
    var selected by remember(days) { mutableIntStateOf(-1) }
    val description = stringResource(
        R.string.usage_trend_summary,
        moneyText(days.first().metric.cost),
        moneyText(days.last().metric.cost),
        moneyText(max),
    )
    val progress = remember { Animatable(if (reduced) 1f else 0f) }
    LaunchedEffect(days, reduced) {
        progress.snapTo(if (reduced) 1f else 0f)
        if (!reduced) progress.animateTo(1f, AAMotion.draw())
    }
    val current = days.getOrNull(selected)
    UsageCard {
        UsageHeading(
            text = stringResource(R.string.usage_trend),
            trailing = stringResource(R.string.usage_trend_max, moneyText(max)),
        )
        Text(
            text = current?.let {
                stringResource(R.string.usage_trend_readout, it.date.toString(), moneyText(it.metric.cost), compactTokens(it.metric.tokens))
            } ?: stringResource(R.string.usage_trend_hint),
            modifier = Modifier.heightIn(min = 16.dp),
            style = AAText.caption,
            color = if (current != null) colors.ink else colors.faint,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Canvas(
            modifier = Modifier
                .fillMaxWidth()
                .height(120.dp)
                .semantics { contentDescription = description }
                .pointerInput(days) {
                    detectTapGestures { offset -> selected = indexAt(offset.x, size.width.toFloat(), days.size) }
                }
                .pointerInput(days) {
                    detectHorizontalDragGestures(
                        onDragStart = { offset -> selected = indexAt(offset.x, size.width.toFloat(), days.size) },
                    ) { change, _ ->
                        selected = indexAt(change.position.x, size.width.toFloat(), days.size)
                    }
                },
        ) {
            val inset = 6.dp.toPx()
            val usable = size.height - inset * 2
            val step = if (days.size > 1) size.width / (days.size - 1) else 0f
            val lastX = if (days.size == 1) size.width / 2f else size.width
            fun xFor(index: Int) = if (days.size == 1) lastX else index * step
            fun yFor(cost: BigDecimal): Float {
                val fraction = if (max.signum() == 0) 0f else (cost.toDouble() / max.toDouble()).toFloat().coerceIn(0f, 1f)
                return size.height - inset - fraction * usable
            }
            val line = Path()
            val area = Path()
            days.forEachIndexed { index, day ->
                val x = xFor(index)
                val y = yFor(day.metric.cost)
                if (index == 0) {
                    line.moveTo(x, y)
                    area.moveTo(x, size.height)
                    area.lineTo(x, y)
                } else {
                    line.lineTo(x, y)
                    area.lineTo(x, y)
                }
            }
            area.lineTo(lastX, size.height)
            area.close()
            clipRect(right = size.width * progress.value) {
                drawPath(area, colors.ink.copy(alpha = if (colors.isDark) 0.12f else 0.10f))
                drawPath(line, colors.ink, style = Stroke(width = 1.5.dp.toPx(), cap = StrokeCap.Round))
            }
            if (progress.value >= 1f) {
                drawCircle(colors.ink, 2.5.dp.toPx(), Offset(lastX, yFor(days.last().metric.cost)))
            }
            if (selected in days.indices) {
                val x = xFor(selected)
                val y = yFor(days[selected].metric.cost)
                drawLine(colors.borderStrong, Offset(x, 0f), Offset(x, size.height), strokeWidth = 1.dp.toPx())
                drawCircle(colors.surface, 4.dp.toPx(), Offset(x, y))
                drawCircle(colors.ink, 4.dp.toPx(), Offset(x, y), style = Stroke(width = 1.5.dp.toPx()))
            }
        }
        Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Text(text = shortDate(days.first().date), style = AAText.caption, color = colors.faint)
            Text(text = shortDate(days.last().date), style = AAText.caption, color = colors.faint)
        }
    }
}

private fun indexAt(x: Float, width: Float, count: Int): Int {
    if (count <= 1 || width <= 0f) return 0
    return ((x / width) * (count - 1)).roundToInt().coerceIn(0, count - 1)
}

@Composable
private fun UsagePeakWidget(report: UsageReport) {
    if (report.peak.isEmpty()) return
    val colors = LocalAAColors.current
    UsageCard {
        UsageHeading(stringResource(R.string.usage_peak_status))
        report.peak.forEach { item ->
            val peak = item.period == "peak"
            Column(
                modifier = Modifier.fillMaxWidth().padding(vertical = 2.dp),
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        text = item.model,
                        modifier = Modifier.weight(1f),
                        style = AAText.secondary,
                        color = colors.ink,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    AAStatusDot(color = if (peak) colors.ink else colors.signalLive)
                    Text(
                        text = stringResource(if (peak) R.string.usage_peak else R.string.usage_offpeak),
                        style = AAText.label,
                        color = colors.ink,
                    )
                }
                item.nextAt?.let { next ->
                    Text(
                        text = stringResource(
                            R.string.usage_peak_next,
                            clockText(next, report.timeZone),
                            stringResource(if (item.nextPeriod == "peak") R.string.usage_peak else R.string.usage_offpeak),
                        ),
                        style = AAText.caption,
                        color = colors.faint,
                    )
                }
            }
        }
    }
}

private data class HourBucket(val tokens: Long, val calls: Long, val cost: BigDecimal)

/** Today: one bar per hour of `toDate`, tokens on a sqrt scale; a tap reads the hour, a second tap clears it. */
@Composable
private fun UsageTodayHours(report: UsageReport) {
    val colors = LocalAAColors.current
    val date = report.to ?: report.dayHours.firstOrNull()?.date ?: report.dayOnly.firstOrNull()?.date ?: return
    val hours = remember(report, date) {
        val byHour = report.dayHours.filter { it.date == date }.groupBy { it.hour }
        List(24) { hour ->
            val facts = byHour[hour].orEmpty()
            HourBucket(
                tokens = facts.sumOf { it.metric.tokens },
                calls = facts.sumOf { it.metric["calls"] ?: 0L },
                cost = facts.fold(BigDecimal.ZERO) { sum, fact -> sum + fact.metric.cost },
            )
        }
    }
    var selected by remember(date, hours) { mutableIntStateOf(-1) }
    val maximum = hours.maxOf { it.tokens }
    val current = hours.getOrNull(selected)
    val unassigned = report.dayOnly.firstOrNull { it.date == date }
    UsageCard {
        UsageHeading(stringResource(R.string.usage_today_hours))
        Row(
            modifier = Modifier.fillMaxWidth().heightIn(min = 44.dp).clip(AARadius.Control).padding(horizontal = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = current?.let {
                    stringResource(R.string.usage_today_hour_readout, selected, compactTokens(it.tokens), countText(it.calls), moneyText(it.cost))
                } ?: stringResource(R.string.usage_today_hour_hint),
                style = AAText.numeric,
                color = if (current != null) colors.ink else colors.muted,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Column(modifier = Modifier.fillMaxWidth()) {
            Row(
                modifier = Modifier.fillMaxWidth().height(120.dp),
                horizontalArrangement = Arrangement.spacedBy(2.dp),
                verticalAlignment = Alignment.Bottom,
            ) {
                hours.forEachIndexed { hour, bucket ->
                    val fraction = if (maximum == 0L) 0f else kotlin.math.sqrt(bucket.tokens.toDouble() / maximum).toFloat()
                    val barHeight = if (bucket.tokens <= 0L) 0.dp else (120.dp * fraction).coerceAtLeast(3.dp)
                    val hourLabel = hour.toString().padStart(2, '0') + ":00"
                    Box(
                        modifier = Modifier
                            .weight(1f)
                            .fillMaxHeight()
                            .semantics { contentDescription = hourLabel }
                            .noRippleClickable { selected = if (selected == hour) -1 else hour },
                        contentAlignment = Alignment.BottomCenter,
                    ) {
                        if (barHeight > 0.dp) {
                            Box(
                                modifier = Modifier.fillMaxWidth().height(barHeight).background(
                                    if (hour == selected) colors.ink else colors.ink.copy(alpha = if (selected >= 0) 0.35f else 1f),
                                ),
                            )
                        }
                    }
                }
            }
            Box(modifier = Modifier.fillMaxWidth().height(1.dp).background(colors.border))
        }
        Row(modifier = Modifier.fillMaxWidth()) {
            Box(modifier = Modifier.weight(1f)) {
                Text(text = "0", modifier = Modifier.align(Alignment.CenterStart), style = AAText.caption, color = colors.faint)
                Text(text = "6", modifier = Modifier.align(Alignment.CenterEnd), style = AAText.caption, color = colors.faint)
            }
            listOf("12", "18", "24").forEach { label ->
                Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.CenterEnd) {
                    Text(text = label, style = AAText.caption, color = colors.faint)
                }
            }
        }
        if (unassigned != null) {
            Text(
                text = stringResource(R.string.usage_today_unassigned, compactTokens(unassigned.metric.tokens)),
                style = AAText.caption,
                color = colors.faint,
            )
        }
    }
}
