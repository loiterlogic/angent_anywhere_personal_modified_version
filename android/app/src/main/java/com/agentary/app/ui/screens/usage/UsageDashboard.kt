package com.agentary.app.ui.screens.usage

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.DrawScope
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentary.app.R
import com.agentary.app.api.UsageDimension
import com.agentary.app.api.UsagePeriod
import com.agentary.app.api.UsageQuery
import com.agentary.app.api.UsageReport
import com.agentary.app.ui.designsystem.AAButtonStyle
import com.agentary.app.ui.designsystem.AAChartPalette
import com.agentary.app.ui.designsystem.AARadius
import com.agentary.app.ui.designsystem.AASegmentedControl
import com.agentary.app.ui.designsystem.AASkeleton
import com.agentary.app.ui.designsystem.AASpace
import com.agentary.app.ui.designsystem.AASurfaceCard
import com.agentary.app.ui.designsystem.AASurfacePanel
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.noRippleClickable
import java.math.BigDecimal
import java.time.LocalDate
import java.util.Locale
import kotlin.math.roundToInt
import kotlin.math.roundToLong

private enum class TrendMetric { Tokens, Cost }

private data class TrendSeries(
    val key: String,
    val tokens: List<Long>,
    val cost: List<BigDecimal>,
)

private data class TrendPayload(
    val dates: List<String>,
    val labels: List<String>,
    val series: List<TrendSeries>,
    val totalTokens: List<Long>,
    val totalCost: List<BigDecimal>,
    val isHourly: Boolean,
    val unassignedTokens: Long,
    val unassignedCost: BigDecimal,
)

private data class SplitSlice(val label: String, val value: Long, val color: Color)

/** Same order as the desktop `TOOL_ORDER`; unknown agents sort after the known four. */
private val toolOrder = listOf("codex", "antigravity", "dsh", "claude")

internal fun LazyListScope.usageDashboard(
    report: UsageReport,
    query: UsageQuery,
    onRank: (UsageDimension, String) -> Unit,
    onClearFilters: () -> Unit,
    onViewAll: () -> Unit,
) {
    val totalTokens = report.totals.tokens
    val totalCost = report.totals.cost
    val isEmpty = totalTokens == 0L && totalCost.signum() == 0 &&
        report.days.all { it.metric.tokens == 0L && it.metric.cost.signum() == 0 }
    if (isEmpty) {
        item("empty") {
            val colors = LocalAAColors.current
            val text = stringResource(R.string.usage_empty_short)
            AASurfacePanel(modifier = Modifier.fillMaxWidth(), glow = true) {
                Column(
                    modifier = Modifier.fillMaxWidth().padding(20.dp),
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(14.dp),
                ) {
                    Text(
                        text = text,
                        style = AAText.sectionTitle,
                        color = colors.ink,
                        textAlign = TextAlign.Center,
                    )
                    if (query.filters.isNotEmpty()) {
                        UsageButton(
                            label = stringResource(R.string.usage_reset),
                            onClick = onClearFilters,
                            style = AAButtonStyle.Secondary,
                        )
                    } else {
                        UsageButton(
                            label = stringResource(R.string.usage_view_all),
                            onClick = onViewAll,
                            style = AAButtonStyle.Secondary,
                        )
                    }
                }
            }
        }
        return
    }
    item("kpi") { UsageKpiGrid(report) }
    item("trend") { UsageTrendCard(report, query.period) }
    item("split") { UsageTokenSplitCard(report) }
    item("tools") { UsageToolRankCard(report, query, onRank) }
    item("models") { UsageModelRankCard(report, query, onRank) }
}

/** First load without a cache: a 2×2 KPI grid and two chart cards the size of the real ones. */
@Composable
internal fun UsageSkeleton() {
    Column(verticalArrangement = Arrangement.spacedBy(AASpace.CardGap)) {
        repeat(2) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AASpace.CardGap),
            ) {
                repeat(2) {
                    AASurfaceCard(modifier = Modifier.weight(1f)) {
                        Column(
                            modifier = Modifier.fillMaxWidth().padding(16.dp),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            AASkeleton(modifier = Modifier.width(60.dp).height(11.dp))
                            AASkeleton(modifier = Modifier.width(96.dp).height(24.dp))
                        }
                    }
                }
            }
        }
        repeat(2) {
            UsageCard {
                AASkeleton(modifier = Modifier.width(72.dp).height(12.dp))
                AASkeleton(modifier = Modifier.fillMaxWidth().height(120.dp))
            }
        }
    }
}

@Composable
private fun UsageKpiGrid(report: UsageReport) {
    val metrics = listOf(
        stringResource(R.string.usage_total_tokens) to compactTokens(report.totals.tokens),
        stringResource(R.string.usage_total_cost) to moneyText(report.totals.cost),
        stringResource(R.string.usage_cache_hit) to percentText(report.cacheHit),
        stringResource(R.string.usage_calls) to countText(report.totals["calls"]),
    )
    Column(verticalArrangement = Arrangement.spacedBy(AASpace.CardGap)) {
        metrics.chunked(2).forEach { row ->
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(AASpace.CardGap),
            ) {
                row.forEach { (label, value) ->
                    UsageStatCard(label = label, value = value, modifier = Modifier.weight(1f))
                }
                if (row.size == 1) Spacer(modifier = Modifier.weight(1f))
            }
        }
    }
}

@Composable
private fun UsageStatCard(label: String, value: String, modifier: Modifier = Modifier) {
    val colors = LocalAAColors.current
    AASurfaceCard(modifier = modifier) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                text = label,
                style = AAText.secondary.copy(fontWeight = FontWeight.Medium),
                color = colors.muted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            val valueFontSize = when {
                value.length <= 9 -> 20.sp
                value.length <= 11 -> 17.sp
                value.length <= 14 -> 15.sp
                else -> 13.sp
            }
            Text(
                text = value,
                style = AAText.heroValue.copy(
                    fontSize = valueFontSize,
                    lineHeight = (valueFontSize.value * 1.2f).sp,
                ),
                color = colors.ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

private fun buildDailyTrend(report: UsageReport): TrendPayload {
    val days = report.days.sortedBy { it.date }
    val dates = days.map { it.date.toString() }
    val labels = dates.map { it.takeLast(5) }
    val cells = HashMap<Pair<LocalDate, String>, Pair<Long, BigDecimal>>()
    val toolTotals = LinkedHashMap<String, Pair<Long, BigDecimal>>()
    report.dayTools.forEach { row ->
        val key = row.date to row.tool
        val prev = cells[key]
        cells[key] = (prev?.first ?: 0L) + row.metric.tokens to ((prev?.second ?: BigDecimal.ZERO) + row.metric.cost)
        val total = toolTotals[row.tool]
        toolTotals[row.tool] = (total?.first ?: 0L) + row.metric.tokens to ((total?.second ?: BigDecimal.ZERO) + row.metric.cost)
    }
    val tools = toolTotals
        .filterValues { (tokens, cost) -> tokens > 0L || cost.signum() > 0 }
        .keys
        .sortedWith(
            compareBy<String> { tool ->
                val index = toolOrder.indexOf(tool)
                if (index >= 0) index else Int.MAX_VALUE
            }.thenBy { it },
        )
    val series = tools.map { tool ->
        TrendSeries(
            key = tool,
            tokens = days.map { day -> cells[day.date to tool]?.first ?: 0L },
            cost = days.map { day -> cells[day.date to tool]?.second ?: BigDecimal.ZERO },
        )
    }
    return TrendPayload(
        dates = dates,
        labels = labels,
        series = series,
        totalTokens = days.map { it.metric.tokens },
        totalCost = days.map { it.metric.cost },
        isHourly = false,
        unassignedTokens = 0L,
        unassignedCost = BigDecimal.ZERO,
    )
}

private fun buildHourlyTrend(date: LocalDate, report: UsageReport): TrendPayload {
    val tokens = LongArray(24)
    val costs = Array(24) { BigDecimal.ZERO }
    report.dayHours.filter { it.date == date }.forEach { row ->
        if (row.hour in 0..23) {
            tokens[row.hour] += row.metric.tokens
            costs[row.hour] = costs[row.hour] + row.metric.cost
        }
    }
    var unassignedTokens = 0L
    var unassignedCost = BigDecimal.ZERO
    report.dayOnly.filter { it.date == date }.forEach { row ->
        unassignedTokens += row.metric.tokens
        unassignedCost += row.metric.cost
    }
    return TrendPayload(
        dates = List(24) { date.toString() },
        labels = List(24) { hour -> String.format(Locale.ROOT, "%02d:00", hour) },
        series = emptyList(),
        totalTokens = tokens.toList(),
        totalCost = costs.toList(),
        isHourly = true,
        unassignedTokens = unassignedTokens,
        unassignedCost = unassignedCost,
    )
}

@Composable
private fun UsageTrendCard(report: UsageReport, period: UsagePeriod) {
    val colors = LocalAAColors.current
    val isHourly = period == UsagePeriod.Today && (report.dayHours.isNotEmpty() || report.dayOnly.isNotEmpty())
    val hourDate = report.to
        ?: report.days.lastOrNull()?.date
        ?: report.dayHours.firstOrNull()?.date
        ?: report.dayOnly.firstOrNull()?.date
    val payload = remember(report, period, hourDate) {
        if (isHourly && hourDate != null) buildHourlyTrend(hourDate, report) else buildDailyTrend(report)
    }
    var metric by rememberSaveable { mutableStateOf(TrendMetric.Tokens) }
    var selected by remember(payload) { mutableIntStateOf(-1) }
    val costLabel = stringResource(R.string.usage_mode_cost)
    UsageCard {
        UsageCardHeader(
            title = stringResource(if (isHourly) R.string.usage_today_hours else R.string.usage_trend_title),
            actions = {
                AASegmentedControl(
                    options = listOf("Token", costLabel),
                    selectedIndex = metric.ordinal,
                    onSelect = { index -> metric = if (index == 0) TrendMetric.Tokens else TrendMetric.Cost },
                )
            },
        )
        if (payload.dates.isEmpty()) {
            Text(
                text = stringResource(R.string.usage_trend_empty),
                style = AAText.secondary,
                color = colors.muted,
            )
        } else {
            UsageTrendPlot(
                payload = payload,
                metric = metric,
                selectedIndex = selected,
                onSelect = { selected = it },
            )
            TrendReadout(payload = payload, metric = metric, selectedIndex = selected)
            if (isHourly && metric == TrendMetric.Tokens && payload.unassignedTokens > 0L) {
                Text(
                    text = stringResource(R.string.usage_today_unassigned, compactTokens(payload.unassignedTokens)),
                    style = AAText.caption,
                    color = colors.muted,
                )
            }
        }
    }
}

@Composable
private fun UsageTrendPlot(
    payload: TrendPayload,
    metric: TrendMetric,
    selectedIndex: Int,
    onSelect: (Int) -> Unit,
) {
    val colors = LocalAAColors.current
    val count = payload.dates.size
    val totals = if (metric == TrendMetric.Tokens) {
        payload.totalTokens.map { it.toDouble() }
    } else {
        payload.totalCost.map { it.toDouble() }
    }
    val seriesValues = payload.series.map { series ->
        if (metric == TrendMetric.Tokens) series.tokens.map { it.toDouble() } else series.cost.map { it.toDouble() }
    }
    val rawMax = maxOf(
        totals.maxOrNull() ?: 0.0,
        seriesValues.maxOfOrNull { values -> values.maxOrNull() ?: 0.0 } ?: 0.0,
    )
    val maxValue = if (rawMax > 0.0) rawMax else 0.0
    val axisLabels = if (maxValue > 0.0) {
        List(4) { index ->
            val value = maxValue * (3 - index) / 3.0
            if (metric == TrendMetric.Tokens) compactTokens(value.roundToLong()) else formatCostAxis(value)
        }
    } else {
        List(4) { "" }
    }
    val labelIndices = remember(payload.labels) {
        val size = payload.labels.size
        if (size <= 7) payload.labels.indices.toList()
        else (0 until 6).map { index -> index * (size - 1) / 5 }.distinct()
    }
    val barFill = colors.faint.copy(alpha = 0.32f)
    Row(
        modifier = Modifier.fillMaxWidth().height(200.dp),
        verticalAlignment = Alignment.Top,
    ) {
        Column(
            modifier = Modifier.width(54.dp).fillMaxHeight(),
            verticalArrangement = Arrangement.SpaceBetween,
            horizontalAlignment = Alignment.End,
        ) {
            axisLabels.forEach { label ->
                Text(
                    text = label,
                    style = AAText.caption,
                    color = colors.muted,
                    maxLines = 1,
                    softWrap = false,
                    textAlign = TextAlign.End,
                )
            }
        }
        Spacer(modifier = Modifier.width(4.dp))
        Canvas(
            modifier = Modifier
                .weight(1f)
                .fillMaxHeight()
                .pointerInput(payload, count) {
                    detectTapGestures { offset ->
                        onSelect(trendIndexAt(offset.x, size.width.toFloat(), count))
                    }
                }
                .pointerInput(payload, count) {
                    detectHorizontalDragGestures(
                        onDragStart = { offset ->
                            onSelect(trendIndexAt(offset.x, size.width.toFloat(), count))
                        },
                    ) { change, _ ->
                        onSelect(trendIndexAt(change.position.x, size.width.toFloat(), count))
                    }
                },
        ) {
            val plotTop = 4.dp.toPx()
            val plotBottom = size.height - 1.dp.toPx()
            val plotHeight = plotBottom - plotTop
            val yAt: (Double) -> Float = { value ->
                val fraction = if (maxValue <= 0.0) 0f else (value / maxValue).toFloat().coerceIn(0f, 1f)
                plotBottom - fraction * plotHeight
            }
            for (tick in 0..3) {
                val y = plotBottom - (tick / 3f) * plotHeight
                drawLine(
                    color = colors.border,
                    start = Offset(0f, y),
                    end = Offset(size.width, y),
                    strokeWidth = 1.dp.toPx(),
                )
            }
            val slotWidth = size.width / count.coerceAtLeast(1)
            val barWidth = (slotWidth * 0.56f).coerceAtMost(26.dp.toPx()).coerceAtLeast(1.5f)
            totals.forEachIndexed { index, value ->
                if (value > 0.0) {
                    val centerX = slotWidth * (index + 0.5f)
                    val top = yAt(value)
                    val barHeight = plotBottom - top
                    if (barHeight > 0f) {
                        val radius = minOf(3.dp.toPx(), barWidth / 2f, barHeight / 2f)
                        drawRoundRect(
                            color = barFill,
                            topLeft = Offset(centerX - barWidth / 2f, top),
                            size = Size(barWidth, barHeight),
                            cornerRadius = CornerRadius(radius, radius),
                        )
                    }
                }
            }
            if (payload.series.isNotEmpty()) {
                payload.series.forEachIndexed { index, series ->
                    val color = AAChartPalette.forAgent(series.key, index, colors)
                    drawTrendLine(seriesValues[index], slotWidth, yAt, color, 2.dp.toPx())
                }
            } else {
                drawTrendLine(totals, slotWidth, yAt, colors.muted, 2.dp.toPx())
            }
            if (selectedIndex in 0 until count) {
                val x = slotWidth * (selectedIndex + 0.5f)
                drawLine(
                    color = colors.muted.copy(alpha = 0.6f),
                    start = Offset(x, plotTop),
                    end = Offset(x, plotBottom),
                    strokeWidth = 1.dp.toPx(),
                )
                if (payload.series.isNotEmpty()) {
                    payload.series.forEachIndexed { index, series ->
                        val value = seriesValues[index].getOrElse(selectedIndex) { 0.0 }
                        val point = Offset(x, yAt(value))
                        val color = AAChartPalette.forAgent(series.key, index, colors)
                        drawCircle(colors.surface, radius = 4.dp.toPx(), center = point)
                        drawCircle(color, radius = 4.dp.toPx(), center = point, style = Stroke(width = 1.5.dp.toPx()))
                    }
                } else {
                    val point = Offset(x, yAt(totals.getOrElse(selectedIndex) { 0.0 }))
                    drawCircle(colors.surface, radius = 4.dp.toPx(), center = point)
                    drawCircle(colors.muted, radius = 4.dp.toPx(), center = point, style = Stroke(width = 1.5.dp.toPx()))
                }
            }
        }
    }
    Row(
        modifier = Modifier.fillMaxWidth().padding(start = 58.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
    ) {
        labelIndices.forEach { index ->
            Text(
                text = payload.labels.getOrElse(index) { "" },
                style = AAText.caption,
                color = colors.muted,
                maxLines = 1,
                softWrap = false,
            )
        }
    }
}

private fun DrawScope.drawTrendLine(
    values: List<Double>,
    slotWidth: Float,
    yAt: (Double) -> Float,
    color: Color,
    strokeWidth: Float,
) {
    if (values.isEmpty()) return
    val points = values.mapIndexed { index, value ->
        Offset(slotWidth * (index + 0.5f), yAt(value))
    }
    if (points.size == 1) {
        drawCircle(color, radius = 2.dp.toPx(), center = points.first())
        return
    }
    val path = Path()
    path.moveTo(points.first().x, points.first().y)
    for (index in 0 until points.size - 1) {
        val p0 = points[index]
        val p1 = points[index + 1]
        val previous = points.getOrNull(index - 1) ?: p0
        val next = points.getOrNull(index + 2) ?: p1
        val cp1 = Offset(p0.x + (p1.x - previous.x) / 6f, p0.y + (p1.y - previous.y) / 6f)
        val cp2 = Offset(p1.x - (next.x - p0.x) / 6f, p1.y - (next.y - p0.y) / 6f)
        path.cubicTo(cp1.x, cp1.y, cp2.x, cp2.y, p1.x, p1.y)
    }
    drawPath(
        path = path,
        color = color,
        style = Stroke(width = strokeWidth, cap = StrokeCap.Round, join = StrokeJoin.Round),
    )
}

private fun trendIndexAt(x: Float, width: Float, count: Int): Int {
    if (count <= 1 || width <= 0f) return 0
    return ((x / width) * count).toInt().coerceIn(0, count - 1)
}

private fun formatCostAxis(value: Double): String {
    val n = if (value.isFinite()) value else 0.0
    val abs = kotlin.math.abs(n)
    return when {
        abs >= 1_000_000 -> String.format(Locale.ROOT, "¥%.1fM", n / 1_000_000)
        abs >= 1_000 -> String.format(Locale.ROOT, "¥%.1fk", n / 1_000)
        abs >= 1 -> String.format(Locale.ROOT, "¥%.1f", n)
        else -> String.format(Locale.ROOT, "¥%.2f", n)
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun TrendReadout(payload: TrendPayload, metric: TrendMetric, selectedIndex: Int) {
    val colors = LocalAAColors.current
    val context = LocalContext.current
    Box(modifier = Modifier.fillMaxWidth().height(1.dp).background(colors.border))
    Column(
        modifier = Modifier.fillMaxWidth().heightIn(min = 32.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        if (selectedIndex in payload.dates.indices) {
            Text(
                text = trendTitle(payload, selectedIndex),
                style = AAText.caption.copy(fontWeight = FontWeight.SemiBold),
                color = colors.ink,
                maxLines = 1,
            )
            FlowRow(
                horizontalArrangement = Arrangement.spacedBy(12.dp),
                verticalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                val totalValue = if (metric == TrendMetric.Tokens) {
                    compactTokens(payload.totalTokens.getOrElse(selectedIndex) { 0L })
                } else {
                    moneyText(payload.totalCost.getOrElse(selectedIndex) { BigDecimal.ZERO })
                }
                ReadoutItem(
                    label = stringResource(if (metric == TrendMetric.Tokens) R.string.usage_total_usage else R.string.usage_total_cost),
                    value = totalValue,
                    color = colors.faint.copy(alpha = 0.6f),
                )
                payload.series.forEachIndexed { index, series ->
                    val value = if (metric == TrendMetric.Tokens) {
                        compactTokens(series.tokens.getOrElse(selectedIndex) { 0L })
                    } else {
                        moneyText(series.cost.getOrElse(selectedIndex) { BigDecimal.ZERO })
                    }
                    ReadoutItem(
                        label = toolLabelFor(context, series.key),
                        value = value,
                        color = AAChartPalette.forAgent(series.key, index, colors),
                    )
                }
            }
        }
    }
}

private fun trendTitle(payload: TrendPayload, index: Int): String {
    val date = payload.dates.getOrNull(index).orEmpty()
    return if (payload.isHourly) "$date ${payload.labels.getOrNull(index).orEmpty()}" else date
}

@Composable
private fun ReadoutItem(label: String, value: String, color: Color) {
    val colors = LocalAAColors.current
    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        Box(modifier = Modifier.size(7.dp).clip(CircleShape).background(color))
        Text(text = label, style = AAText.caption, color = colors.muted, maxLines = 1)
        Text(
            text = value,
            style = AAText.numeric.copy(fontWeight = FontWeight.SemiBold),
            color = colors.ink,
            maxLines = 1,
        )
    }
}

@Composable
private fun UsageTokenSplitCard(report: UsageReport) {
    val colors = LocalAAColors.current
    val inputLabel = stringResource(R.string.usage_input)
    val cacheLabel = stringResource(R.string.usage_cache_label_short)
    val outputLabel = stringResource(R.string.usage_output)
    val input = report.totals["inputTokens"] ?: 0L
    val cache = report.totals["cacheReadTokens"] ?: 0L
    val output = report.totals["outputTokens"] ?: 0L
    val slices = listOf(
        SplitSlice(inputLabel, input, colors.splitInput),
        SplitSlice(cacheLabel, cache, colors.splitCache),
        SplitSlice(outputLabel, output, colors.splitOutput),
    ).filter { it.value > 0L }
    val total = slices.sumOf { it.value }
    var selected by remember(input, cache, output) { mutableIntStateOf(-1) }
    UsageCard {
        UsageHeading(stringResource(R.string.usage_token_split))
        if (total == 0L) {
            Text(
                text = stringResource(R.string.usage_token_empty),
                style = AAText.secondary,
                color = colors.muted,
            )
        } else {
            Box(modifier = Modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
                Box(modifier = Modifier.size(112.dp), contentAlignment = Alignment.Center) {
                    Canvas(
                        modifier = Modifier
                            .fillMaxSize()
                            .pointerInput(slices, total) {
                                detectTapGestures { offset ->
                                    val centerX = size.width / 2.0
                                    val centerY = size.height / 2.0
                                    val dx = offset.x.toDouble() - centerX
                                    val dy = offset.y.toDouble() - centerY
                                    val radius = kotlin.math.sqrt(dx * dx + dy * dy)
                                    val outer = minOf(size.width, size.height) / 2.0 - 2.dp.toPx().toDouble()
                                    val inner = outer * (31.0 / 56.0)
                                    if (radius in inner..outer) {
                                        val angle = (Math.toDegrees(kotlin.math.atan2(dy, dx)) + 90.0 + 360.0) % 360.0
                                        var start = 0.0
                                        var hit = -1
                                        slices.forEachIndexed { index, slice ->
                                            val sweep = slice.value.toDouble() / total.toDouble() * 360.0
                                            if (angle >= start && angle < start + sweep) hit = index
                                            start += sweep
                                        }
                                        if (hit >= 0) selected = if (selected == hit) -1 else hit
                                    }
                                }
                            },
                    ) {
                        val outer = minOf(size.width, size.height) / 2f - 2.dp.toPx()
                        val inner = outer * (31f / 56f)
                        val centerRadius = (outer + inner) / 2f
                        val ringWidth = outer - inner
                        val gap = if (slices.size > 1) 3f else 0f
                        var start = -90f
                        slices.forEachIndexed { index, slice ->
                            val sweep = (slice.value.toDouble() / total.toDouble() * 360.0).toFloat()
                            val strokeWidth = ringWidth + if (selected == index) 3.dp.toPx() else 0f
                            drawArc(
                                color = slice.color,
                                startAngle = start + gap / 2f,
                                sweepAngle = (sweep - gap).coerceAtLeast(0f),
                                useCenter = false,
                                topLeft = Offset(size.width / 2f - centerRadius, size.height / 2f - centerRadius),
                                size = Size(centerRadius * 2f, centerRadius * 2f),
                                style = Stroke(width = strokeWidth, cap = StrokeCap.Butt),
                            )
                            start += sweep
                        }
                    }
                    val current = slices.getOrNull(selected)
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        Text(
                            text = compactTokens(current?.value ?: total),
                            style = AAText.numeric.copy(fontWeight = FontWeight.SemiBold),
                            color = colors.ink,
                            maxLines = 1,
                        )
                        if (current != null) {
                            Text(
                                text = current.label,
                                style = AAText.caption,
                                color = colors.muted,
                                maxLines = 1,
                            )
                        }
                    }
                }
            }
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                slices.forEachIndexed { index, slice ->
                    val share = (slice.value.toDouble() / total.toDouble() * 100).roundToInt()
                    val isSelected = selected == index
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 44.dp)
                            .clip(AARadius.Small)
                            .background(if (isSelected) colors.well else Color.Transparent)
                            .noRippleClickable { selected = if (isSelected) -1 else index }
                            .padding(horizontal = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Box(modifier = Modifier.size(8.dp).clip(CircleShape).background(slice.color))
                        Text(
                            text = slice.label,
                            modifier = Modifier.weight(1f),
                            style = AAText.secondary,
                            color = if (isSelected) colors.ink else colors.muted,
                            maxLines = 1,
                        )
                        Text(
                            text = "${compactTokens(slice.value)} · $share%",
                            style = AAText.numeric,
                            color = colors.inkSoft,
                            maxLines = 1,
                        )
                    }
                }
            }
        }
    }
}
