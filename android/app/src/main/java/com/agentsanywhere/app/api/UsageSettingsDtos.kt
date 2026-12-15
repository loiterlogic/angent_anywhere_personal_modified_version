package com.agentsanywhere.app.api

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
internal data class UsageWidget(val key: String, val enabled: Boolean)
internal data class UsageReminders(
    val enabled: Boolean = true,
    val minutesBefore: Int = 10,
    val popup: Boolean = true,
    val notification: Boolean = true,
    val position: String = "top-right",
)

internal data class UsageDisplay(
    val timeZone: String = USAGE_DEFAULT_ZONE,
    val sidebarLayout: String = "standard",
    val widgets: List<UsageWidget> = listOf("today", "models", "peak").map { UsageWidget(it, true) },
    val composer: Boolean = true,
    val turnCost: Boolean = true,
    val reminders: UsageReminders = UsageReminders(),
)

internal data class UsageGroup(val key: String, val deleted: Boolean = false)
internal data class UsageChannel(val key: String, val group: String?, val deleted: Boolean = false)
internal data class UsageSettings(
    val display: UsageDisplay,
    val prices: List<UsageModelPrice>,
    val channels: List<UsageChannel>,
    val groups: List<UsageGroup>,
)

internal data class UsageImportResult(val inserted: Int, val records: Int, val notices: List<String>)

internal fun JSONObject.parseUsageSettings() = UsageSettings(
    getJSONObject("display").parseUsageDisplay(),
    objects("prices") { UsageModelPrice(getString("model"), objects("versions") { parseUsagePriceVersion() }) },
    objects("channels") { parseUsageChannel() },
    objects("groups") { parseUsageGroup() },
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
    val reminders = getJSONObject("reminders")
    return UsageDisplay(
        timeZone = getString("timeZone"),
        sidebarLayout = getString("sidebarLayout"),
        widgets = objects("widgets") { UsageWidget(getString("key"), getBoolean("enabled")) },
        composer = getBoolean("composer"),
        turnCost = getBoolean("turnCost"),
        reminders = UsageReminders(
            reminders.getBoolean("enabled"), reminders.getInt("minutesBefore"), reminders.getBoolean("popup"),
            reminders.getBoolean("notification"), reminders.getString("position"),
        ),
    )
}

internal fun JSONObject.parseUsageChannel() = UsageChannel(getString("key"), nullableText("group"), getBoolean("deleted"))
internal fun JSONObject.parseUsageGroup() = UsageGroup(getString("key"), getBoolean("deleted"))

internal fun JSONObject.parseUsageImport(): UsageImportResult {
    val notices = getJSONArray("notices")
    return UsageImportResult(getInt("inserted"), getInt("records"), List(notices.length(), notices::getString))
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

internal fun UsageDisplay.toJson() = JSONObject()
    .put("timeZone", timeZone)
    .put("sidebarLayout", sidebarLayout)
    .put("widgets", JSONArray(widgets.map { JSONObject().put("key", it.key).put("enabled", it.enabled) }))
    .put("composer", composer)
    .put("turnCost", turnCost)
    .put("reminders", JSONObject().put("enabled", reminders.enabled).put("minutesBefore", reminders.minutesBefore)
        .put("popup", reminders.popup).put("notification", reminders.notification).put("position", reminders.position))
