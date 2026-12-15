package com.agentsanywhere.app.ui.screens.usage

import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import java.math.BigDecimal
import java.math.RoundingMode
import java.text.NumberFormat
import java.time.LocalDate
import java.time.OffsetDateTime
import java.time.ZoneId
import java.time.format.DateTimeFormatter

/**
 * One set of number and date formats for every usage surface (usage-ui-design.md
 * §7.3). The session strip and the dashboard must never disagree about a value.
 */
internal fun moneyText(value: BigDecimal?): String {
    if (value == null) return "—"
    val sign = if (value.signum() < 0) "-" else ""
    val amount = value.abs()
    return when {
        amount.signum() == 0 -> "${sign}¥0.00"
        amount >= BigDecimal("100") -> sign + "¥" + NumberFormat.getNumberInstance().apply {
            minimumFractionDigits = 2
            maximumFractionDigits = 2
        }.format(amount)
        amount >= BigDecimal.ONE -> sign + "¥" + amount.setScale(2, RoundingMode.HALF_UP).toPlainString()
        amount >= BigDecimal("0.0001") -> sign + "¥" + amount.setScale(4, RoundingMode.HALF_UP).stripTrailingZeros().toPlainString()
        else -> "<¥0.0001"
    }
}

/** Below 10,000 the exact grouped count; above that K / M / B with up to two decimals. */
internal fun compactTokens(value: Long?): String {
    val count = value ?: return "—"
    return when {
        count >= 1_000_000_000L -> formatUnit(count, 1_000_000_000.0) + "B"
        count >= 1_000_000L -> formatUnit(count, 1_000_000.0) + "M"
        count >= 10_000L -> formatUnit(count, 1_000.0) + "K"
        else -> NumberFormat.getIntegerInstance().format(count)
    }
}

private fun formatUnit(value: Long, unit: Double): String =
    BigDecimal(value / unit).setScale(2, RoundingMode.HALF_UP).stripTrailingZeros().toPlainString()

internal fun countText(value: Long?): String =
    value?.let { NumberFormat.getIntegerInstance().format(it) } ?: "—"

internal fun percentText(value: Double?): String =
    value?.let { NumberFormat.getPercentInstance().apply { maximumFractionDigits = 1 }.format(it) } ?: "—"

/** "14:00" in the report's time zone. */
internal fun clockText(instant: String, zone: String): String = runCatching {
    OffsetDateTime.parse(instant).atZoneSameInstant(ZoneId.of(zone)).format(DateTimeFormatter.ofPattern("HH:mm"))
}.getOrDefault(instant)

internal fun dateTimeText(instant: String, zone: String): String = runCatching {
    OffsetDateTime.parse(instant).atZoneSameInstant(ZoneId.of(zone)).format(DateTimeFormatter.ofPattern("yyyy-MM-dd HH:mm"))
}.getOrDefault(instant)

/** Chart axis label: "12/10". */
internal fun shortDate(date: LocalDate): String = "${date.monthValue}/${date.dayOfMonth}"

internal fun Modifier.internalLiveRegion(): Modifier =
    semantics { liveRegion = LiveRegionMode.Polite }
