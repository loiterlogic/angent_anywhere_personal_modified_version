package com.agentsanywhere.app.api

import java.math.BigDecimal
import org.json.JSONArray
import org.json.JSONObject

/** Rolling window a budget applies to: today, 7 days or 30 days. */
internal enum class UsageBudgetPeriod(val wire: String) {
    Day("day"), Week("week"), Month("month"),
}

internal data class UsageBudget(
    val period: UsageBudgetPeriod = UsageBudgetPeriod.Month,
    val limitCny: BigDecimal,
    val thresholds: List<Int> = listOf(80, 100),
    val enabled: Boolean = true,
) {
    val limitText: String get() = limitCny.stripTrailingZeros().toPlainString()
}

/**
 * Budget read as returned by `GET /usage/budget`. [spentCny] and [percent] are
 * computed by the Server from the authoritative usage report, so the client
 * never re-derives them.
 */
internal data class UsageBudgetState(
    val budget: UsageBudget?,
    val spentCny: BigDecimal,
    val percent: Double,
    val periodKey: String?,
    val thresholdReached: Int,
    val notify: Boolean,
    val serverTime: String?,
) {
    val hasBudget: Boolean get() = budget != null
    /** 0f..1f for the budget bar; a spend above the limit stays full. */
    val ratio: Float get() = (percent / 100.0).toFloat().coerceIn(0f, 1f)
    val reachedThreshold: Boolean get() = thresholdReached > 0
}

internal fun JSONObject.parseUsageBudget(): UsageBudget = UsageBudget(
    period = UsageBudgetPeriod.entries.firstOrNull { it.wire == optString("period") } ?: UsageBudgetPeriod.Month,
    limitCny = optString("limitCny", "0").toBigDecimalOrNull() ?: BigDecimal.ZERO,
    thresholds = optJSONArray("thresholds")?.let { array ->
        List(array.length()) { array.optInt(it) }.filter { it > 0 }
    } ?: listOf(80, 100),
    enabled = optBoolean("enabled", true),
)

internal fun JSONObject.parseUsageBudgetState(): UsageBudgetState = UsageBudgetState(
    budget = optJSONObject("budget")?.parseUsageBudget(),
    spentCny = optString("spentCny", "0").toBigDecimalOrNull() ?: BigDecimal.ZERO,
    percent = optNullableDouble("percent") ?: 0.0,
    periodKey = optNullableString("periodKey"),
    thresholdReached = optInt("thresholdReached"),
    notify = optBoolean("notify", false),
    serverTime = optNullableString("serverTime"),
)

internal fun UsageBudget.toJson(): JSONObject = JSONObject()
    .put("period", period.wire)
    .put("limitCny", limitCny.toDouble())
    .put("thresholds", JSONArray(thresholds))
    .put("enabled", enabled)

/** Accepts what the Server accepts: a positive limit up to 1,000,000,000. */
internal fun parseUsageBudgetLimit(text: String): BigDecimal? {
    val value = text.trim().replace("¥", "").replace(" ", "").replace(',', '.').toBigDecimalOrNull() ?: return null
    if (value <= BigDecimal.ZERO || value > BigDecimal("1000000000")) return null
    return value
}

/** 1..10 integer percentages between 1 and 1000; the Server sorts and dedupes them. */
internal fun parseUsageBudgetThresholds(text: String): List<Int>? {
    val values = text.split(',', ' ', '，', '、').map(String::trim).filter(String::isNotEmpty)
    if (values.isEmpty() || values.size > 10) return null
    val parsed = values.map { value -> value.toIntOrNull()?.takeIf { it in 1..1000 } ?: return null }
    return parsed.sorted().distinct()
}
