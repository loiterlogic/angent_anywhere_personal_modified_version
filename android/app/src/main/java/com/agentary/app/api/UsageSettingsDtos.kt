package com.agentary.app.api

import java.math.BigDecimal
import org.json.JSONArray
import org.json.JSONObject

internal const val USAGE_DEFAULT_ZONE = "Asia/Shanghai"

internal data class UsageRates(
    val input: BigDecimal = BigDecimal.ZERO,
    val output: BigDecimal = BigDecimal.ZERO,
    val cacheRead: BigDecimal = BigDecimal.ZERO,
    val cacheWrite: BigDecimal = BigDecimal.ZERO,
)

internal data class UsageWindow(val weekdays: List<Int>, val startMinute: Int, val endMinute: Int)
internal data class UsagePeak(val rates: UsageRates, val timeZone: String, val windows: List<UsageWindow>)
internal data class UsagePriceVersion(val id: String, val effectiveAt: String, val rates: UsageRates, val peak: UsagePeak?)
internal data class UsageModelPrice(val model: String, val versions: List<UsagePriceVersion>)
internal data class UsageReminders(
    val enabled: Boolean = true,
    val minutesBefore: Int = 10,
    val popup: Boolean = true,
    val notification: Boolean = true,
    val position: String = "top-right",
)

internal data class UsageDisplay(
    val timeZone: String = USAGE_DEFAULT_ZONE,
    val reminders: UsageReminders = UsageReminders(),
)

internal data class UsageSettings(
    val display: UsageDisplay,
    val prices: List<UsageModelPrice>,
)

internal fun JSONObject.parseUsageSettings() = UsageSettings(
    getJSONObject("display").parseUsageDisplay(),
    objects("prices") { UsageModelPrice(getString("model"), objects("versions") { parseUsagePriceVersion() }) },
)

internal fun JSONObject.parseUsagePriceVersion() = UsagePriceVersion(
    getString("id"), getString("effectiveAt"), getJSONObject("rates").parseRates(),
    optJSONObject("peak")?.parsePeak(),
)

private fun JSONObject.parseRates() = UsageRates(
    getString("input").toBigDecimal(), getString("output").toBigDecimal(),
    getString("cacheRead").toBigDecimal(), getString("cacheWrite").toBigDecimal(),
)

private fun JSONObject.parsePeak() = UsagePeak(
    getJSONObject("rates").parseRates(), getString("timeZone"),
    objects("windows") {
        val weekdays = getJSONArray("weekdays")
        UsageWindow(List(weekdays.length(), weekdays::getInt), getInt("startMinute"), getInt("endMinute"))
    },
)

internal fun JSONObject.parseUsageDisplay(): UsageDisplay {
    val reminders = optJSONObject("reminders")
    return UsageDisplay(
        timeZone = optString("timeZone").takeIf(String::isNotBlank) ?: USAGE_DEFAULT_ZONE,
        reminders = reminders?.let {
            UsageReminders(
                enabled = it.optBoolean("enabled", true),
                minutesBefore = it.optInt("minutesBefore", 10),
                popup = it.optBoolean("popup", true),
                notification = it.optBoolean("notification", true),
                position = it.optString("position", "top-right").takeIf(String::isNotBlank) ?: "top-right",
            )
        } ?: UsageReminders(),
    )
}

internal fun UsageRates.toJson() = JSONObject()
    .put("input", input.toPlainString())
    .put("output", output.toPlainString())
    .put("cacheRead", cacheRead.toPlainString())
    .put("cacheWrite", cacheWrite.toPlainString())

internal fun UsagePeak.toJson() = JSONObject()
    .put("rates", rates.toJson())
    .put("timeZone", timeZone)
    .put("windows", JSONArray(windows.map { window ->
        JSONObject().put("weekdays", JSONArray(window.weekdays)).put("startMinute", window.startMinute)
            .put("endMinute", window.endMinute)
    }))
