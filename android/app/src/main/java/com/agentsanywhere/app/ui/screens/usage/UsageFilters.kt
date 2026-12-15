package com.agentsanywhere.app.ui.screens.usage

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.UsageDimension
import com.agentsanywhere.app.api.UsageDisplay
import com.agentsanywhere.app.api.UsageOption
import com.agentsanywhere.app.api.UsagePeriod
import com.agentsanywhere.app.api.UsageQuery
import com.agentsanywhere.app.ui.designsystem.AABottomSheet
import com.agentsanywhere.app.ui.designsystem.AABottomSheetItem
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AAIconButton
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AATextField
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.ChevronLeft
import com.composables.icons.lucide.ChevronRight
import com.composables.icons.lucide.Lucide
import java.time.LocalDate
import java.time.YearMonth
import java.time.ZoneId

/** Custom range on a month grid: 7 × 44dp cells, no typing. */
@Composable
internal fun UsageDates(
    query: UsageQuery,
    display: UsageDisplay,
    onClose: () -> Unit,
    onApply: (UsageQuery) -> Unit,
) {
    val colors = LocalAAColors.current
    val today = remember(display.timeZone) {
        runCatching { LocalDate.now(ZoneId.of(display.timeZone)) }.getOrElse { LocalDate.now() }
    }
    var start by rememberSaveable { mutableStateOf(query.from ?: today.minusDays(6)) }
    var end by rememberSaveable { mutableStateOf(query.to ?: today) }
    var pickingEnd by rememberSaveable { mutableStateOf(false) }
    var month by rememberSaveable { mutableStateOf(YearMonth.from(start)) }
    val names = weekdays()
    val firstDayOffset = remember(month) { month.atDay(1).dayOfWeek.value - 1 }
    val daysInMonth = month.lengthOfMonth()
    AABottomSheet(
        title = stringResource(R.string.usage_date),
        onDismissRequest = onClose,
        bottomBar = {
            AAButton(
                label = stringResource(R.string.usage_apply),
                onClick = { onApply(query.copy(period = UsagePeriod.Custom, from = start, to = end)) },
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(horizontal = 16.dp, vertical = 12.dp),
                enabled = !end.isBefore(start),
            )
        },
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().padding(vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            AAIconButton(
                icon = Lucide.ChevronLeft,
                contentDescription = stringResource(R.string.usage_calendar_previous),
                onClick = { month = month.minusMonths(1) },
            )
            Text(
                text = stringResource(R.string.usage_calendar_month, month.year, month.monthValue),
                modifier = Modifier.weight(1f),
                style = AAText.cardTitle,
                color = colors.ink,
                textAlign = TextAlign.Center,
            )
            AAIconButton(
                icon = Lucide.ChevronRight,
                contentDescription = stringResource(R.string.usage_calendar_next),
                onClick = { month = month.plusMonths(1) },
                enabled = month < YearMonth.from(today),
            )
        }
        Row(modifier = Modifier.fillMaxWidth()) {
            names.forEach { name ->
                Box(
                    modifier = Modifier.weight(1f).heightIn(min = 32.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(text = name, style = AAText.caption, color = colors.faint)
                }
            }
        }
        val rows = (firstDayOffset + daysInMonth + 6) / 7
        repeat(rows) { row ->
            Row(modifier = Modifier.fillMaxWidth()) {
                repeat(7) { column ->
                    val dayNumber = row * 7 + column - firstDayOffset + 1
                    if (dayNumber !in 1..daysInMonth) {
                        Box(modifier = Modifier.weight(1f).height(44.dp))
                    } else {
                        val date = month.atDay(dayNumber)
                        val edge = date == start || date == end
                        val inRange = !date.isBefore(start) && !date.isAfter(end)
                        val enabled = !date.isAfter(today)
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .height(44.dp)
                                .padding(2.dp)
                                .clip(CircleShape)
                                .background(
                                    when {
                                        edge -> colors.ink
                                        inRange -> colors.accentSoft
                                        else -> Color.Transparent
                                    },
                                )
                                .noRippleClickable(enabled = enabled) {
                                    when {
                                        !pickingEnd -> {
                                            start = date
                                            end = date
                                            pickingEnd = true
                                        }
                                        date.isBefore(start) -> {
                                            start = date
                                            end = date
                                        }
                                        else -> {
                                            end = date
                                            pickingEnd = false
                                        }
                                    }
                                },
                            contentAlignment = Alignment.Center,
                        ) {
                            Text(
                                text = dayNumber.toString(),
                                style = AAText.numeric,
                                color = when {
                                    edge -> colors.onPrimaryAction
                                    !enabled -> colors.faint.copy(alpha = 0.5f)
                                    else -> colors.ink
                                },
                            )
                        }
                    }
                }
            }
        }
        UsageHint(
            text = stringResource(if (pickingEnd) R.string.usage_calendar_pick_end else R.string.usage_calendar_pick_start),
            modifier = Modifier.padding(top = 8.dp),
        )
    }
}

/** Dimension list, then the options of one dimension with a search field and check rows. */
@Composable
internal fun UsageFilters(
    options: Map<UsageDimension, List<UsageOption>>,
    query: UsageQuery,
    onClose: () -> Unit,
    onApply: (UsageQuery) -> Unit,
) {
    var draft by remember(query) { mutableStateOf(query) }
    var dimension by rememberSaveable { mutableStateOf<UsageDimension?>(null) }
    var showDeleted by rememberSaveable(dimension) { mutableStateOf(false) }
    var search by rememberSaveable(dimension) { mutableStateOf("") }
    val current = dimension
    AABottomSheet(
        title = current?.label() ?: stringResource(R.string.usage_filters),
        onDismissRequest = onClose,
        onBack = if (current != null) ({ dimension = null }) else null,
        bottomBar = if (current == null) ({
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(horizontal = 16.dp, vertical = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                UsageButton(
                    label = stringResource(R.string.usage_reset),
                    onClick = { draft = draft.copy(filters = emptyMap()) },
                    modifier = Modifier.weight(1f),
                )
                UsageButton(
                    label = stringResource(R.string.usage_apply),
                    onClick = { onApply(draft) },
                    modifier = Modifier.weight(1f),
                    style = AAButtonStyle.Primary,
                )
            }
        }) else {
            null
        },
    ) {
        if (current == null) {
            UsageDimension.entries.forEach { item ->
                AABottomSheetItem(
                    text = item.label(),
                    onClick = { dimension = item },
                    showChevron = true,
                    supportingText = draft.filters[item]?.size?.let { stringResource(R.string.usage_selected, it) },
                )
            }
        } else {
            val selected = draft.filters[current].orEmpty()
            val available = (options[current].orEmpty() + selected.map { UsageOption(it, false) }).distinctBy { it.key }
            if (available.size > 8) {
                AATextField(
                    value = search,
                    onValueChange = { search = it },
                    placeholder = stringResource(R.string.usage_find_option),
                    modifier = Modifier.padding(vertical = 4.dp),
                )
            }
            val visible = available.filter { it.key.contains(search, ignoreCase = true) }
            visible.filterNot { it.deleted }.forEach { option ->
                UsageToggle(current.valueLabel(option.key), option.key in selected, onChange = {
                    draft = draft.toggle(current, option.key)
                })
            }
            val deleted = visible.filter { it.deleted }
            if (deleted.isNotEmpty()) {
                AABottomSheetItem(
                    text = stringResource(R.string.usage_deleted),
                    onClick = { showDeleted = !showDeleted },
                    supportingText = stringResource(if (showDeleted) R.string.usage_hide else R.string.usage_show),
                )
                if (showDeleted) {
                    deleted.forEach { option ->
                        UsageToggle(current.valueLabel(option.key), option.key in selected, onChange = {
                            draft = draft.toggle(current, option.key)
                        })
                    }
                }
            }
            if (visible.isEmpty()) UsageHint(stringResource(R.string.usage_empty))
            UsageButton(
                label = stringResource(R.string.common_done),
                onClick = { dimension = null },
                modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
            )
        }
    }
}
