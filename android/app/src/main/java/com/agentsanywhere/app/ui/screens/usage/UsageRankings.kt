package com.agentsanywhere.app.ui.screens.usage

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.UsageDay
import com.agentsanywhere.app.api.UsageDimension
import com.agentsanywhere.app.api.UsageHour
import com.agentsanywhere.app.api.UsageMetric
import com.agentsanywhere.app.api.UsagePeriod
import com.agentsanywhere.app.api.UsageQuery
import com.agentsanywhere.app.api.UsageRank
import com.agentsanywhere.app.api.UsageReport
import com.agentsanywhere.app.api.UsageSessionRank
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AAMotion
import com.agentsanywhere.app.ui.designsystem.AARadius
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AAUnderlineTabs
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.aaSpec
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.Check
import com.composables.icons.lucide.ChevronDown
import com.composables.icons.lucide.ChevronUp
import com.composables.icons.lucide.Lucide
import java.math.BigDecimal
import java.time.LocalDate
import java.time.Month
import java.time.format.DateTimeFormatter
import java.time.format.TextStyle
import java.time.temporal.ChronoUnit
import kotlinx.coroutines.launch

/** Model / tool / project ranking with a share bar; tapping a row toggles its filter. */
@Composable
internal fun UsageRankings(report: UsageReport, query: UsageQuery, onRank: (UsageDimension, String) -> Unit) {
    val dimensions = listOf(UsageDimension.Model, UsageDimension.Tool, UsageDimension.Project)
    var dimension by rememberSaveable { mutableStateOf(UsageDimension.Model) }
    var showOther by rememberSaveable(dimension) { mutableStateOf(false) }
    val rankings = report.rankings[dimension].orEmpty()
    val top = rankings.maxOfOrNull { it.metric.cost } ?: BigDecimal.ZERO
    val total = rankings.fold(BigDecimal.ZERO) { sum, rank -> sum + rank.metric.cost }
    val selectedValues = query.filters[dimension].orEmpty()
    UsageCard {
        UsageHeading(stringResource(R.string.usage_rankings))
        AAUnderlineTabs(
            labels = dimensions.map { it.label() },
            selectedIndex = dimensions.indexOf(dimension),
            onSelect = { dimension = dimensions[it] },
        )
        val first = rankings.filter { it.shade != null }
        val other = rankings.filter { it.shade == null }
        (first + if (showOther) other else emptyList()).forEachIndexed { index, rank ->
            RankRow(
                ordinal = index + 1,
                title = dimension.valueLabel(rank.key),
                rank = rank,
                top = top,
                total = total,
                selected = rank.key in selectedValues,
                onClick = { onRank(dimension, rank.key) },
            )
        }
        if (other.isNotEmpty()) {
            UsageButton(
                label = stringResource(R.string.usage_other, other.size, moneyText(other.sumOf { it.metric.cost })),
                onClick = { showOther = !showOther },
                style = AAButtonStyle.Ghost,
                icon = if (showOther) Lucide.ChevronUp else Lucide.ChevronDown,
            )
        }
        if (rankings.isEmpty()) UsageHint(stringResource(R.string.usage_empty))
    }
}

@Composable
private fun RankRow(
    ordinal: Int,
    title: String,
    rank: UsageRank,
    top: BigDecimal,
    total: BigDecimal,
    selected: Boolean,
    onClick: () -> Unit,
) {
    val colors = LocalAAColors.current
    val fraction = if (top.signum() == 0) 0f else (rank.metric.cost.toDouble() / top.toDouble()).toFloat().coerceIn(0f, 1f)
    val share = if (total.signum() == 0) null else rank.metric.cost.toDouble() / total.toDouble()
    val animated by animateFloatAsState(
        targetValue = fraction,
        animationSpec = aaSpec(AAMotion.snappy()),
        label = "rank-share",
    )
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(AARadius.Control)
            .background(if (selected) colors.accentSoft else Color.Transparent)
            .noRippleClickable(onClick = onClick)
            .padding(horizontal = 8.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = ordinal.toString(),
                modifier = Modifier.width(20.dp),
                style = AAText.caption,
                color = colors.faint,
            )
            Text(
                text = title,
                modifier = Modifier.weight(1f),
                style = AAText.body,
                color = colors.ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(text = moneyText(rank.metric.cost), style = AAText.numericLarge, color = colors.ink)
            if (selected) {
                Icon(Lucide.Check, contentDescription = null, tint = colors.ink, modifier = Modifier.size(16.dp))
            } else {
                Spacer(modifier = Modifier.size(16.dp))
            }
        }
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Box(
                modifier = Modifier
                    .weight(1f)
                    .height(3.dp)
                    .clip(CircleShape)
                    .background(colors.subtle),
            ) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth(animated)
                        .height(3.dp)
                        .clip(CircleShape)
                        .background(colors.ink.copy(alpha = 1f - 0.15f * (rank.shade ?: 4))),
                )
            }
            Text(
                text = percentText(share),
                modifier = Modifier.width(44.dp),
                style = AAText.caption,
                color = colors.faint,
                textAlign = TextAlign.End,
                maxLines = 1,
            )
        }
    }
}

private enum class HeatView { Week, Month, Calendar }

/** One cell; `inRange` is false for the blanks that pad a partial week in the calendar view. */
private data class HeatCell(val tokens: Long, val cost: BigDecimal, val hasData: Boolean, val inRange: Boolean = true)

private class HeatGrid(
    val view: HeatView,
    val columns: Int,
    val rows: Int,
    val rowLabels: List<String>,
    val columnLabels: List<String>,
    val cells: List<HeatCell>,
    /** Parallel to [cells]; null where a cell is not one calendar day. */
    val dates: List<LocalDate?>,
) {
    val maximum: Long = cells.maxOfOrNull { it.tokens } ?: 0L
    fun at(row: Int, column: Int): HeatCell = cells[row * columns + column]
}

/** 7 rows of three-hour bands, as the contract fixes them for the 30-day view. */
private val HEAT_BANDS = listOf(0 to 6, 6 to 9, 9 to 12, 12 to 15, 15 to 18, 18 to 21, 21 to 24)

private fun UsageMetric?.toHeatCell() = HeatCell(
    tokens = this?.tokens ?: 0L,
    cost = this?.cost ?: BigDecimal.ZERO,
    hasData = this?.hasData == true || (this?.tokens ?: 0L) > 0L,
)

/** The view the period selects; null when the report has nothing to draw in it. */
internal fun UsageReport.hasHeatmap(period: UsagePeriod): Boolean = when (period) {
    UsagePeriod.Today -> false
    UsagePeriod.Week -> hours.isNotEmpty()
    UsagePeriod.Month -> dayHours.isNotEmpty() || dayOnly.isNotEmpty()
    UsagePeriod.NinetyDays, UsagePeriod.All, UsagePeriod.Custom -> days.isNotEmpty()
}

private fun heatGrid(
    report: UsageReport,
    period: UsagePeriod,
    names: List<String>,
    bandLabel: (Int, Int) -> String,
    allDayLabel: String,
    monthLabel: (LocalDate) -> String,
): HeatGrid? = when (period) {
    UsagePeriod.Today -> null
    UsagePeriod.Week -> weekHeatGrid(report.hours, names)
    UsagePeriod.Month -> monthHeatGrid(report, bandLabel, allDayLabel)
    UsagePeriod.NinetyDays, UsagePeriod.All, UsagePeriod.Custom -> calendarHeatGrid(report, names, monthLabel)
}

private fun weekHeatGrid(hours: List<UsageHour>, names: List<String>): HeatGrid? {
    if (hours.isEmpty()) return null
    val byHour = hours.associateBy { it.weekday to it.hour }
    return HeatGrid(
        view = HeatView.Week,
        columns = 24,
        rows = 7,
        rowLabels = names.map { it.take(1) },
        columnLabels = List(24) { if (it % 3 == 0) it.toString() else "" },
        cells = List(7 * 24) { index -> byHour[index / 24 to index % 24]?.metric.toHeatCell() },
        dates = List(7 * 24) { null },
    )
}

/**
 * One column per calendar day, seven rows of time bands summed from `dayHours`,
 * plus an eighth row for `dayOnly`: day-precision history that has no hour.
 */
private fun monthHeatGrid(report: UsageReport, bandLabel: (Int, Int) -> String, allDayLabel: String): HeatGrid? {
    if (report.dayHours.isEmpty() && report.dayOnly.isEmpty()) return null
    val byDate = report.dayHours.groupBy { it.date }
    val allDay = report.dayOnly.associateBy { it.date }
    val dates = report.from?.let { from ->
        report.to?.let { to -> generateSequence(from) { it.plusDays(1) }.takeWhile { !it.isAfter(to) }.toList() }
    }?.takeIf { it.isNotEmpty() && it.size <= MAX_MONTH_COLUMNS } ?: (byDate.keys + allDay.keys).sorted()
    if (dates.isEmpty()) return null
    val rows = HEAT_BANDS.size + if (allDay.isNotEmpty()) 1 else 0
    return HeatGrid(
        view = HeatView.Month,
        columns = dates.size,
        rows = rows,
        rowLabels = HEAT_BANDS.map { (start, end) -> bandLabel(start, end) } +
            if (allDay.isNotEmpty()) listOf(allDayLabel) else emptyList(),
        columnLabels = dates.mapIndexed { index, date -> if (index % 5 == 0) shortDate(date) else "" },
        cells = List(rows * dates.size) { index ->
            val row = index / dates.size
            val column = index % dates.size
            if (row == HEAT_BANDS.size) {
                allDay[dates[column]]?.metric.toHeatCell()
            } else {
                val (start, end) = HEAT_BANDS[row]
                val hours = byDate[dates[column]].orEmpty().filter { it.hour in start until end }
                HeatCell(
                    tokens = hours.sumOf { it.metric.tokens },
                    cost = hours.fold(BigDecimal.ZERO) { sum, item -> sum + item.metric.cost },
                    hasData = hours.isNotEmpty(),
                )
            }
        },
        dates = List(rows * dates.size) { index -> dates[index % dates.size] },
    )
}

/**
 * The card subtitle follows the scroll: a wide grid only labels every fifth
 * column, so the visible range tells the reader where they are.
 */
@Composable
private fun HeatmapSubtitle(
    grid: HeatGrid,
    subtitle: String,
    stepPx: Float,
    viewportPx: Float,
    scroll: () -> Int,
    canScroll: () -> Boolean,
) {
    val locale = LocalConfiguration.current.locales[0]
    val offset = scroll()
    val first = if (stepPx > 0f) (offset / stepPx).toInt() else 0
    val last = if (stepPx > 0f) kotlin.math.ceil((offset + viewportPx) / stepPx - 0.001f).toInt() - 1 else 0
    fun columnDate(column: Int): LocalDate? =
        (0 until grid.rows).firstNotNullOfOrNull { row -> grid.dates[row * grid.columns + column] }
    val from = columnDate(first.coerceIn(0, grid.columns - 1))
    val to = columnDate(last.coerceIn(first.coerceAtLeast(0), grid.columns - 1))
    val range = if (canScroll() && grid.view != HeatView.Week && from != null && to != null) {
        stringResource(
            R.string.usage_heatmap_sub_range,
            from.format(DateTimeFormatter.ofPattern("MMM d", locale)),
            to.format(DateTimeFormatter.ofPattern("MMM d", locale)),
            stringResource(if (grid.view == HeatView.Month) R.string.usage_heatmap_col_day else R.string.usage_heatmap_col_week),
        )
    } else {
        null
    }
    UsageHint(range ?: subtitle)
}

/** One cell per day, rows Monday…Sunday, one column per ISO week. */
private fun calendarHeatGrid(report: UsageReport, names: List<String>, monthLabel: (LocalDate) -> String): HeatGrid? {
    if (report.days.isEmpty()) return null
    val byDate = report.days.associateBy { it.date }
    val from = report.from ?: byDate.keys.minOrNull() ?: return null
    val to = report.to ?: byDate.keys.maxOrNull() ?: return null
    if (to.isBefore(from)) return null
    val firstMonday = from.minusDays((from.dayOfWeek.value - 1).toLong())
    val lastMonday = to.minusDays((to.dayOfWeek.value - 1).toLong())
    val weeks = (ChronoUnit.DAYS.between(firstMonday, lastMonday) / 7 + 1).toInt()
    val labels = MutableList(weeks) { "" }
    val cells = ArrayList<HeatCell>(7 * weeks)
    val dates = ArrayList<LocalDate?>(7 * weeks)
    var labelledMonth: Month? = null
    for (week in 0 until weeks) {
        var labelled = false
        for (row in 0..6) {
            val date = firstMonday.plusDays(week * 7L + row)
            if (date.isBefore(from) || date.isAfter(to)) {
                cells += HeatCell(0L, BigDecimal.ZERO, false, inRange = false)
                dates += null
                continue
            }
            if (!labelled && date.month != labelledMonth) {
                labels[week] = monthLabel(date)
                labelledMonth = date.month
                labelled = true
            }
            cells += byDate[date]?.metric.toHeatCell()
            dates += date
        }
    }
    return HeatGrid(HeatView.Calendar, weeks, 7, names.map { it.take(1) }, labels, cells, dates)
}

private const val MAX_MONTH_COLUMNS = 62

/** Where a finger currently rests on the grid; plain data, so tracking never recomposes. */
private class FingerPosition {
    var value: Offset? = null
}

private const val MAX_HEAT_SCROLL = 100_000

/**
 * Heatmap for the selected period: weekday × hour (7d), day × time band (30d) or a
 * day calendar (90d / all / custom). The grid scrolls sideways on its own; the row
 * labels stay put. A tap or a drag selects the cell under the finger, and the 44dp
 * readout steps to the next cell that has data.
 */
@Composable
internal fun UsageHeatmap(report: UsageReport, period: UsagePeriod) {
    val colors = LocalAAColors.current
    val density = LocalDensity.current
    val context = LocalContext.current
    val configuration = LocalConfiguration.current
    val scope = rememberCoroutineScope()
    val names = weekdays()
    val monthLabel: (LocalDate) -> String = remember(configuration) {
        { date -> date.month.getDisplayName(TextStyle.SHORT, configuration.locales[0]) }
    }
    val bandLabel: (Int, Int) -> String = remember(context) {
        { start, end -> context.getString(R.string.usage_heatmap_band, start, end) }
    }
    val allDayLabel = stringResource(R.string.usage_heatmap_all_day)
    val grid = remember(report, period, names, monthLabel, bandLabel, allDayLabel) {
        heatGrid(report, period, names, bandLabel, allDayLabel, monthLabel)
    } ?: return
    var selection by rememberSaveable(grid.view, grid.columns, grid.rows) { mutableIntStateOf(-1) }
    val scrollState = rememberScrollState()
    val finger = remember { FingerPosition() }
    val labelWidth = if (grid.view == HeatView.Month) 36.dp else 16.dp
    val gap = 2.dp
    val cellHeight = 14.dp
    val labelHeight = 14.dp
    val cellShape = RoundedCornerShape(2.dp)
    val selectedRow = selection / grid.columns
    val selectedColumn = selection % grid.columns
    val selectedCell = selection.takeIf { it in grid.cells.indices }?.let(grid.cells::get)?.takeIf { it.inRange }
    val selectedDate = selection.takeIf { it in grid.dates.indices }?.let(grid.dates::get)
    val maximum = grid.maximum
    val subtitle = stringResource(
        when (period) {
            UsagePeriod.Week -> R.string.usage_heatmap_sub_week
            UsagePeriod.Month -> R.string.usage_heatmap_sub_month
            UsagePeriod.NinetyDays -> R.string.usage_heatmap_sub_quarter
            UsagePeriod.All -> R.string.usage_heatmap_sub_all
            else -> R.string.usage_heatmap_sub_custom
        },
    )
    // The newest column is the rightmost one; open on it instead of on the oldest data.
    LaunchedEffect(grid.view, grid.columns, scrollState.maxValue) {
        val max = scrollState.maxValue
        if (grid.view != HeatView.Week && max in 1..MAX_HEAT_SCROLL) scrollState.scrollTo(max)
    }
    UsageCard {
        BoxWithConstraints(modifier = Modifier.fillMaxWidth()) {
            // Never squeezed below the readable minimum: a narrow screen scrolls instead.
            val cellWidth = ((maxWidth - labelWidth - gap - gap * (grid.columns - 1)) / grid.columns)
                .coerceIn(14.dp, if (grid.view == HeatView.Week) 24.dp else 18.dp)
            val stepPx = with(density) { (cellWidth + gap).toPx() }
            val rowStepPx = with(density) { (cellHeight + gap).toPx() }
            val headerPx = with(density) { (labelHeight + gap).toPx() }
            val viewportPx = with(density) { (maxWidth - labelWidth - gap).toPx() }

            // x is relative to the grid's viewport, y to the top of its column labels.
            fun cellAt(x: Float, y: Float): Int {
                val column = ((x + scrollState.value) / stepPx).toInt()
                val row = ((y - headerPx) / rowStepPx).toInt()
                return if (row in 0 until grid.rows && column in 0 until grid.columns) row * grid.columns + column else -1
            }

            // While the grid moves under a held finger, the cell below that finger is the selected one.
            LaunchedEffect(grid, scrollState) {
                snapshotFlow { scrollState.value }.collect {
                    val position = finger.value ?: return@collect
                    cellAt(position.x, position.y).takeIf { index -> index >= 0 }?.let { selection = it }
                }
            }
            fun stepReadout() {
                val next = nextCell(grid, selection)
                selection = next
                if (next < 0) return
                val left = (next % grid.columns) * stepPx
                val right = left + stepPx
                val current = scrollState.value
                val target = when {
                    left < current -> left
                    right > current + viewportPx -> right - viewportPx
                    else -> current
                }
                if (target != current) scope.launch { scrollState.animateScrollTo(target.toInt()) }
            }
            Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
                UsageHeading(stringResource(R.string.usage_heatmap))
                HeatmapSubtitle(grid, subtitle, stepPx, viewportPx, scroll = { scrollState.value }, canScroll = { scrollState.maxValue > 0 })
                if (grid.view == HeatView.Month) UsageHint(stringResource(R.string.usage_heatmap_month_hint))
                Row(modifier = Modifier.fillMaxWidth()) {
                    Column(verticalArrangement = Arrangement.spacedBy(gap)) {
                        Spacer(modifier = Modifier.height(labelHeight))
                        grid.rowLabels.forEach { label ->
                            Box(
                                modifier = Modifier.width(labelWidth).height(cellHeight),
                                contentAlignment = Alignment.CenterStart,
                            ) {
                                Text(
                                    text = label,
                                    style = AAText.caption,
                                    color = colors.faint,
                                    maxLines = 1,
                                    softWrap = false,
                                )
                            }
                        }
                    }
                    Spacer(modifier = Modifier.width(gap))
                    Box(
                        modifier = Modifier
                            .weight(1f)
                            .pointerInput(grid) {
                                awaitPointerEventScope {
                                    while (true) {
                                        val change = awaitPointerEvent(PointerEventPass.Initial)
                                            .changes.firstOrNull { it.pressed }
                                        finger.value = change?.position
                                        // A held finger that does not scroll the grid picks cells directly.
                                        if (change != null && !scrollState.isScrollInProgress) {
                                            cellAt(change.position.x, change.position.y)
                                                .takeIf { index -> index >= 0 }
                                                ?.let { selection = it }
                                        }
                                    }
                                }
                            }
                            .horizontalScroll(scrollState),
                    ) {
                        Column(verticalArrangement = Arrangement.spacedBy(gap)) {
                            Row(horizontalArrangement = Arrangement.spacedBy(gap)) {
                                grid.columnLabels.forEach { label ->
                                    Box(
                                        modifier = Modifier.width(cellWidth).height(labelHeight),
                                        contentAlignment = Alignment.CenterStart,
                                    ) {
                                        if (label.isNotEmpty()) {
                                            Text(
                                                text = label,
                                                style = AAText.caption,
                                                color = colors.faint,
                                                maxLines = 1,
                                                softWrap = false,
                                                overflow = TextOverflow.Visible,
                                            )
                                        }
                                    }
                                }
                            }
                            Column(verticalArrangement = Arrangement.spacedBy(gap)) {
                                repeat(grid.rows) { row ->
                                    Row(horizontalArrangement = Arrangement.spacedBy(gap)) {
                                        repeat(grid.columns) { column ->
                                            val cell = grid.at(row, column)
                                            val fraction = if (maximum == 0L) 0f else kotlin.math.sqrt(cell.tokens.toDouble() / maximum).toFloat()
                                            Box(
                                                modifier = Modifier
                                                    .size(cellWidth, cellHeight)
                                                    .clip(cellShape)
                                                    .background(
                                                        when {
                                                            !cell.inRange -> Color.Transparent
                                                            cell.tokens == 0L -> colors.subtle
                                                            else -> colors.ink.copy(alpha = 0.22f + 0.78f * fraction)
                                                        },
                                                    )
                                                    .then(
                                                        if (selection == row * grid.columns + column) Modifier.border(1.5.dp, colors.ink, cellShape)
                                                        else Modifier,
                                                    ),
                                            )
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                // 44dp readout: the accessible, thumb-sized way to step through the small cells.
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .heightIn(min = 44.dp)
                        .clip(AARadius.Control)
                        .noRippleClickable { stepReadout() }
                        .padding(horizontal = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = selectedCell?.let { cell ->
                            when (grid.view) {
                                HeatView.Week -> stringResource(
                                    R.string.usage_heatmap_readout,
                                    names[selectedRow],
                                    selectedColumn,
                                    compactTokens(cell.tokens),
                                    moneyText(cell.cost),
                                )
                                HeatView.Month -> stringResource(
                                    R.string.usage_heatmap_readout_day,
                                    selectedDate.toString(),
                                    names[(selectedDate ?: LocalDate.of(2000, 1, 1)).dayOfWeek.value - 1],
                                    grid.rowLabels[selectedRow],
                                    compactTokens(cell.tokens),
                                    moneyText(cell.cost),
                                )
                                HeatView.Calendar -> stringResource(
                                    R.string.usage_heatmap_readout_date,
                                    selectedDate.toString(),
                                    names[selectedRow],
                                    compactTokens(cell.tokens),
                                    moneyText(cell.cost),
                                )
                            }
                        } ?: stringResource(R.string.usage_heatmap_pick),
                        style = AAText.numeric,
                        color = if (selectedCell != null) colors.ink else colors.muted,
                        maxLines = 2,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(4.dp, Alignment.End),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(text = stringResource(R.string.usage_heatmap_less), style = AAText.caption, color = colors.faint)
                    listOf(0f, 0.25f, 0.5f, 0.75f, 1f).forEach { level ->
                        Box(
                            modifier = Modifier
                                .size(8.dp)
                                .clip(cellShape)
                                .background(if (level == 0f) colors.subtle else colors.ink.copy(alpha = 0.22f + 0.78f * level)),
                        )
                    }
                    Text(text = stringResource(R.string.usage_heatmap_more), style = AAText.caption, color = colors.faint)
                }
            }
        }
    }
}

private fun nextCell(grid: HeatGrid, selection: Int): Int {
    // Day columns read top to bottom, so the 30-day view steps through one day before the next.
    val order = if (grid.view == HeatView.Month) {
        (0 until grid.columns).flatMap { column -> (0 until grid.rows).map { row -> row * grid.columns + column } }
    } else {
        grid.cells.indices.toList()
    }
    val cells = order.filter { grid.cells[it].hasData }
    if (cells.isEmpty()) return -1
    return cells[(cells.indexOf(selection) + 1) % cells.size]
}

@Composable
internal fun UsageDays(days: List<UsageDay>) {
    val colors = LocalAAColors.current
    var visibleCount by rememberSaveable { mutableIntStateOf(7) }
    UsageCard {
        UsageHeading(stringResource(R.string.usage_daily))
        days.asReversed().forEachIndexed { index, day ->
            AnimatedVisibility(
                visible = index < visibleCount,
                enter = expandVertically(animationSpec = aaSpec(AAMotion.accordion())) +
                    fadeIn(animationSpec = aaSpec(AAMotion.fade())),
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Column(
                        modifier = Modifier.weight(1f),
                        verticalArrangement = Arrangement.spacedBy(2.dp),
                    ) {
                        Text(text = day.date.toString(), style = AAText.body, color = colors.ink)
                        Text(
                            text = stringResource(
                                R.string.usage_bill_detail,
                                compactTokens(day.metric.tokens),
                                countText(day.metric["calls"]),
                            ),
                            style = AAText.caption,
                            color = colors.muted,
                        )
                    }
                    Text(text = moneyText(day.metric.cost), style = AAText.numericLarge, color = colors.ink)
                }
            }
        }
        if (visibleCount < days.size) {
            UsageButton(
                label = stringResource(R.string.usage_more),
                onClick = { visibleCount += 14 },
                style = AAButtonStyle.Ghost,
            )
        }
    }
}

@Composable
internal fun UsageLargestSessions(sessions: List<UsageSessionRank>) {
    val colors = LocalAAColors.current
    UsageCard {
        UsageHeading(stringResource(R.string.usage_largest_sessions))
        sessions.forEach { session ->
            Row(
                modifier = Modifier.fillMaxWidth().heightIn(min = 52.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Column(
                    modifier = Modifier.weight(1f),
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    Text(
                        text = session.project ?: stringResource(R.string.usage_no_project),
                        style = AAText.body,
                        color = colors.ink,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = UsageDimension.Tool.valueLabel(session.tool) + " · " + session.sessionId.takeLast(8),
                        style = AAText.code,
                        color = colors.faint,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Text(text = moneyText(session.metric.cost), style = AAText.numericLarge, color = colors.ink)
            }
        }
    }
}
