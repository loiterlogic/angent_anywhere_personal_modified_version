package com.agentsanywhere.app.ui.screens.usage

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Text
import androidx.compose.material3.TimePicker
import androidx.compose.material3.rememberTimePickerState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.UsagePeak
import com.agentsanywhere.app.api.UsagePriceVersion
import com.agentsanywhere.app.api.UsageRates
import com.agentsanywhere.app.api.UsageSettings
import com.agentsanywhere.app.api.UsageWindow
import com.agentsanywhere.app.ui.designsystem.AABottomSheet
import com.agentsanywhere.app.ui.designsystem.AABottomSheetItem
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AAChip
import com.agentsanywhere.app.ui.designsystem.AARadius
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AATextField
import com.agentsanywhere.app.ui.designsystem.AuthErrorNotice
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import java.math.BigDecimal
import java.time.ZoneId
import java.util.Locale

private typealias SavePrice = (String, UsageRates, UsagePeak?, () -> Unit) -> Unit

@Composable
internal fun UsagePrices(
    settings: UsageSettings,
    onClose: () -> Unit,
    onBack: () -> Unit,
    busy: Boolean,
    error: Boolean,
    onSave: SavePrice,
) {
    var model by rememberSaveable { mutableStateOf<String?>(null) }
    var search by rememberSaveable { mutableStateOf("") }
    val selected = model
    if (selected == null) {
        AABottomSheet(stringResource(R.string.usage_prices), onClose, onBack = onBack) {
            UsageHint(stringResource(R.string.usage_price_hint))
            AATextField(
                value = search,
                onValueChange = { search = it },
                placeholder = stringResource(R.string.usage_find_model),
                modifier = Modifier.padding(vertical = 4.dp),
            )
            val prices = settings.prices.filter { it.model.contains(search, ignoreCase = true) }
            prices.forEach { price ->
                AABottomSheetItem(
                    text = price.model,
                    onClick = { model = price.model },
                    showChevron = true,
                    supportingText = if (price.versions.isEmpty()) {
                        stringResource(R.string.usage_not_priced)
                    } else {
                        stringResource(
                            R.string.usage_price_version,
                            dateTimeText(price.versions.first().effectiveAt, settings.display.timeZone),
                        )
                    },
                )
            }
            if (prices.isEmpty()) UsageHint(stringResource(R.string.usage_empty))
            val draftName = search.trim()
            if (usageKey(draftName) && settings.prices.none { it.model == draftName }) {
                UsageButton(
                    label = stringResource(R.string.usage_price_add),
                    onClick = { model = draftName },
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
    } else {
        val history = settings.prices.firstOrNull { it.model == selected }?.versions.orEmpty()
        key(selected) {
            PriceEditor(selected, history, settings.display.timeZone, onClose, { model = null }, busy, error) { rates, peak ->
                onSave(selected, rates, peak) { model = null }
            }
        }
    }
}

@Composable
private fun PriceEditor(
    model: String,
    history: List<UsagePriceVersion>,
    timeZone: String,
    onClose: () -> Unit,
    onBack: () -> Unit,
    busy: Boolean,
    error: Boolean,
    onSave: (UsageRates, UsagePeak?) -> Unit,
) {
    val previous = history.firstOrNull()
    var base by remember { mutableStateOf(RateDraft(previous?.rates ?: UsageRates())) }
    var peak by remember { mutableStateOf(RateDraft(previous?.peak?.rates ?: UsageRates())) }
    var peakEnabled by rememberSaveable { mutableStateOf(previous?.peak != null) }
    var zone by rememberSaveable { mutableStateOf(previous?.peak?.timeZone ?: timeZone) }
    var windows by remember { mutableStateOf(previous?.peak?.windows?.map(::WindowDraft) ?: listOf(WindowDraft())) }
    var showHistory by rememberSaveable { mutableStateOf(false) }
    var picking by remember { mutableStateOf<Pair<Int, Boolean>?>(null) }
    val rates = base.parse()
    val peakRates = peak.parse()
    val peakWindows = windows.mapNotNull { it.parse() }
    val zoneValid = validUsageZone(zone)
    val windowsValid = windows.all { it.parse() != null }
    val canSave = rates != null &&
        (!peakEnabled || (peakRates != null && zoneValid && windows.isNotEmpty() && peakWindows.size == windows.size))
    AABottomSheet(
        title = model,
        onDismissRequest = onClose,
        dismissEnabled = !busy,
        onBack = onBack,
        bottomBar = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(horizontal = 16.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (error) AuthErrorNotice(stringResource(R.string.usage_save_error))
                AAButton(
                    label = stringResource(R.string.common_save),
                    onClick = {
                        onSave(
                            requireNotNull(rates),
                            if (peakEnabled) UsagePeak(requireNotNull(peakRates), zone.trim(), peakWindows) else null,
                        )
                    },
                    modifier = Modifier.fillMaxWidth(),
                    enabled = canSave,
                    loading = busy,
                )
            }
        },
    ) {
        UsageHeading(stringResource(R.string.usage_offpeak))
        UsageHint(stringResource(R.string.usage_price_unit))
        RateFields(base) { base = it }
        UsageSwitch(stringResource(R.string.usage_enable_peak), peakEnabled, onChange = { peakEnabled = it })
        if (peakEnabled) {
            UsageHeading(stringResource(R.string.usage_peak))
            RateFields(peak) { peak = it }
            AATextField(
                value = zone,
                onValueChange = { zone = it },
                label = stringResource(R.string.usage_zone),
                isError = !zoneValid,
                supportingText = if (!zoneValid) stringResource(R.string.usage_price_zone_invalid) else null,
                mono = true,
            )
            windows.forEachIndexed { index, item ->
                WindowFields(
                    index = index,
                    window = item,
                    invalid = item.parse() == null,
                    onChange = { value -> windows = windows.mapIndexed { i, old -> if (i == index) value else old } },
                    onRemove = if (windows.size > 1) {
                        { windows = windows.filterIndexed { i, _ -> i != index } }
                    } else {
                        null
                    },
                    onPickTime = { isStart -> picking = index to isStart },
                )
            }
            if (!windowsValid) UsageHint(stringResource(R.string.usage_window_invalid), error = true)
            if (windows.size < 24) {
                UsageButton(
                    label = stringResource(R.string.usage_window_add),
                    onClick = { windows = windows + WindowDraft() },
                    modifier = Modifier.fillMaxWidth(),
                )
            }
        }
        if (history.isNotEmpty()) {
            AABottomSheetItem(
                text = stringResource(R.string.usage_price_history),
                onClick = { showHistory = !showHistory },
                supportingText = stringResource(R.string.usage_version_count, history.size),
            )
            if (showHistory) {
                history.forEach { version ->
                    UsageHeading(dateTimeText(version.effectiveAt, timeZone))
                    RateSummary(version.rates, stringResource(R.string.usage_offpeak))
                    version.peak?.let { schedule ->
                        RateSummary(schedule.rates, stringResource(R.string.usage_peak))
                        UsageHint(schedule.timeZone)
                        val names = weekdays()
                        schedule.windows.forEach { window ->
                            UsageHint(
                                stringResource(
                                    R.string.usage_window_summary,
                                    window.weekdays.joinToString(" / ") { names[it] },
                                    minuteLabel(window.startMinute),
                                    minuteLabel(window.endMinute),
                                ),
                            )
                        }
                    }
                }
            }
        }
    }
    picking?.let { (index, isStart) ->
        val window = windows.getOrNull(index)
        if (window != null) {
            UsageTimePickerDialog(
                initial = if (isStart) window.start else window.end,
                onDismiss = { picking = null },
                onConfirm = { value ->
                    windows = windows.mapIndexed { i, old ->
                        if (i == index) if (isStart) old.copy(start = value) else old.copy(end = value) else old
                    }
                    picking = null
                },
            )
        } else {
            picking = null
        }
    }
}

@Composable
private fun RateSummary(rates: UsageRates, period: String) {
    UsageHint(period)
    rateLabels().zip(listOf(rates.input, rates.output, rates.cacheRead, rates.cacheWrite)).forEach { (label, value) ->
        Row(
            modifier = Modifier.fillMaxWidth().heightIn(min = 32.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            UsageHint(label)
            UsageNumber(moneyText(value))
        }
    }
}

@Composable
private fun rateLabels() = listOf(R.string.usage_input, R.string.usage_output, R.string.usage_cache_read, R.string.usage_cache_write)
    .map { stringResource(it) }

private data class RateDraft(val values: List<String>) {
    constructor(rates: UsageRates) : this(listOf(rates.input, rates.output, rates.cacheRead, rates.cacheWrite).map { it.toPlainString() })

    fun invalidAt(index: Int): Boolean {
        val text = values[index].trim().replace(',', '.')
        if (text.isBlank()) return false
        if (!RATE_PATTERN.matches(text)) return true
        return text.toBigDecimalOrNull()?.let { it > BigDecimal(1_000_000) } ?: true
    }

    fun parse(): UsageRates? {
        val rates = values.map { value ->
            if (value.isBlank()) {
                BigDecimal.ZERO
            } else {
                val text = value.trim().replace(',', '.')
                if (!RATE_PATTERN.matches(text)) return null
                text.toBigDecimalOrNull()?.takeIf { it <= BigDecimal(1_000_000) } ?: return null
            }
        }
        return UsageRates(rates[0], rates[1], rates[2], rates[3])
    }

    companion object {
        private val RATE_PATTERN = Regex("(?:[0-9]{1,7}(?:\\.[0-9]{0,6})?|\\.[0-9]{1,6})")
    }
}

/** Four rates in a 2 × 2 grid, each with its own error state. */
@Composable
private fun RateFields(draft: RateDraft, onChange: (RateDraft) -> Unit) {
    val labels = rateLabels()
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        labels.chunked(2).forEachIndexed { rowIndex, rowLabels ->
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                rowLabels.forEachIndexed { columnIndex, label ->
                    val index = rowIndex * 2 + columnIndex
                    AATextField(
                        value = draft.values[index],
                        onValueChange = { value ->
                            onChange(RateDraft(draft.values.mapIndexed { i, old -> if (i == index) value else old }))
                        },
                        label = label,
                        modifier = Modifier.weight(1f),
                        isError = draft.invalidAt(index),
                        supportingText = if (draft.invalidAt(index)) stringResource(R.string.usage_price_rate_invalid) else null,
                        keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
                        mono = true,
                    )
                }
            }
        }
    }
}

private data class WindowDraft(val days: Set<Int> = (0..4).toSet(), val start: String = "09:00", val end: String = "18:00") {
    constructor(window: UsageWindow) : this(window.weekdays.toSet(), minuteLabel(window.startMinute), minuteLabel(window.endMinute))
    fun parse(): UsageWindow? {
        val startMinute = parseMinute(start)?.takeIf { it < 1440 } ?: return null
        val endMinute = parseMinute(end)?.takeIf { it != startMinute } ?: return null
        return days.takeIf { it.isNotEmpty() }?.let { UsageWindow(it.sorted(), startMinute, endMinute) }
    }
}

@Composable
private fun WindowFields(
    index: Int,
    window: WindowDraft,
    invalid: Boolean,
    onChange: (WindowDraft) -> Unit,
    onRemove: (() -> Unit)?,
    onPickTime: (Boolean) -> Unit,
) {
    UsageCard {
        Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(
                text = stringResource(R.string.usage_window, index + 1),
                modifier = Modifier.weight(1f),
                style = AAText.cardTitle,
                color = LocalAAColors.current.ink,
            )
            onRemove?.let {
                UsageButton(label = stringResource(R.string.usage_window_remove), onClick = it, style = AAButtonStyle.Ghost)
            }
        }
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            weekdays().forEachIndexed { day, name ->
                AAChip(
                    label = name,
                    onClick = {
                        val next = if (day in window.days) window.days - day else window.days + day
                        onChange(window.copy(days = next))
                    },
                    selected = day in window.days,
                )
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            TimeField(
                label = stringResource(R.string.usage_start_minute),
                value = window.start,
                invalid = invalid,
                modifier = Modifier.weight(1f),
                onClick = { onPickTime(true) },
            )
            TimeField(
                label = stringResource(R.string.usage_end_minute),
                value = window.end,
                invalid = invalid,
                modifier = Modifier.weight(1f),
                onClick = { onPickTime(false) },
            )
        }
    }
}

@Composable
private fun TimeField(label: String, value: String, invalid: Boolean, modifier: Modifier = Modifier, onClick: () -> Unit) {
    val colors = LocalAAColors.current
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(
            text = label,
            style = AAText.caption,
            color = if (invalid) colors.signalDanger else colors.faint,
        )
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp)
                .clip(AARadius.Control)
                .background(colors.surface)
                .border(1.dp, if (invalid) colors.signalDanger else colors.border, AARadius.Control)
                .noRippleClickable(onClick = onClick)
                .padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(text = value, style = AAText.code, color = colors.ink)
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun UsageTimePickerDialog(initial: String, onDismiss: () -> Unit, onConfirm: (String) -> Unit) {
    val colors = LocalAAColors.current
    val start = parseMinute(initial) ?: 540
    val state = rememberTimePickerState(
        initialHour = (start / 60).coerceAtMost(23),
        initialMinute = start % 60,
        is24Hour = true,
    )
    Dialog(onDismissRequest = onDismiss, properties = DialogProperties(usePlatformDefaultWidth = false)) {
        Column(
            modifier = Modifier
                .padding(horizontal = 22.dp)
                .widthIn(max = 380.dp)
                .clip(AARadius.Card)
                .background(colors.dialogSurface)
                .border(1.dp, colors.border, AARadius.Card)
                .padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            TimePicker(state = state)
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                AAButton(
                    label = stringResource(R.string.common_cancel),
                    onClick = onDismiss,
                    modifier = Modifier.weight(1f),
                    style = AAButtonStyle.Secondary,
                )
                AAButton(
                    label = stringResource(R.string.common_done),
                    onClick = { onConfirm(String.format(Locale.ROOT, "%02d:%02d", state.hour, state.minute)) },
                    modifier = Modifier.weight(1f),
                )
            }
        }
    }
}

private fun minuteLabel(minute: Int) = String.format(Locale.ROOT, "%02d:%02d", minute / 60, minute % 60)

private fun parseMinute(text: String): Int? {
    if (text == "24:00") return 1440
    if (!Regex("[0-9]{2}:[0-9]{2}").matches(text)) return null
    val hour = text.substring(0, 2).toInt()
    val minute = text.substring(3, 5).toInt()
    return if (hour < 24 && minute < 60) hour * 60 + minute else null
}

internal fun usageKey(value: String): Boolean = value.isNotEmpty() && value.codePointCount(0, value.length) <= 256 &&
    value.none { it <= '\u001f' || it == '\u007f' }

internal fun validUsageZone(value: String): Boolean = value.trim().let { it.length <= 100 && it in ZoneId.getAvailableZoneIds() }
