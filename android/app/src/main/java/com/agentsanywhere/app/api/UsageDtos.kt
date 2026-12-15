package com.agentsanywhere.app.api

import java.math.BigDecimal
import java.time.LocalDate
import org.json.JSONObject

internal enum class UsagePeriod(val wire: String) {
    Today("today"), Week("7d"), Month("30d"), NinetyDays("90d"), All("all"), Custom("custom"),
}

internal enum class UsageDimension(val parameter: String, val collection: String) {
    Tool("tool", "tools"), Model("model", "models"), Project("project", "projects"),
    Channel("channel", "channels"), Group("group", "groups"),
}

internal data class UsageQuery(
    val period: UsagePeriod = UsagePeriod.Week,
    val from: LocalDate? = null,
    val to: LocalDate? = null,
    val filters: Map<UsageDimension, Set<String>> = emptyMap(),
) {
    fun toggle(dimension: UsageDimension, value: String): UsageQuery {
        val selected = filters[dimension].orEmpty()
        val next = if (value in selected) selected - value else selected + value
        return copy(filters = if (next.isEmpty()) filters - dimension else filters + (dimension to next))
    }
}

internal enum class UsageExportFormat(val wire: String, val mimeType: String, val extension: String) {
    Summary("summary-csv", "text/csv", "csv"), Calls("calls-csv", "text/csv", "csv"),
    Json("json", "application/json", "json"),
}

internal enum class UsageImportFormat(val wire: String) {
    Ledger("dsh-ledger"), Splitrail("splitrail"), Synthetic("synthetic"),
}

internal data class UsageMetric(
    val tokens: Long,
    val cost: BigDecimal,
    val counts: Map<String, Long>,
) {
    operator fun get(key: String): Long? = counts[key]
    val hasData: Boolean get() = counts.isNotEmpty()
}

internal data class UsageDay(val date: LocalDate, val metric: UsageMetric)
internal data class UsageHour(val weekday: Int, val hour: Int, val metric: UsageMetric)
/** One calendar day and hour; only facts that carry hour granularity are listed. */
internal data class UsageDayHour(val date: LocalDate, val hour: Int, val metric: UsageMetric)
internal data class UsageRank(val key: String, val shade: Int?, val metric: UsageMetric)
internal data class UsageOption(val key: String, val deleted: Boolean)
internal data class UsagePeakStatus(val model: String, val period: String, val nextAt: String?, val nextPeriod: String?)
internal data class UsageSessionRank(val tool: String, val sessionId: String, val project: String?, val metric: UsageMetric)

internal data class UsageReport(
    val timeZone: String,
    val from: LocalDate?,
    val to: LocalDate?,
    val totals: UsageMetric,
    val averageCost: BigDecimal?,
    val cacheHit: Double?,
    val days: List<UsageDay>,
    val hours: List<UsageHour>,
    val dayHours: List<UsageDayHour>,
    /** Day-precision usage with no hour, on the same entry shape as [days]. */
    val dayOnly: List<UsageDay>,
    val rankings: Map<UsageDimension, List<UsageRank>>,
    val sessions: List<UsageSessionRank>,
    val options: Map<UsageDimension, List<UsageOption>>,
    val peak: List<UsagePeakStatus>,
)

internal data class UsageSession(
    val display: UsageDisplay,
    val totals: UsageMetric,
    val cacheHit: Double?,
    val turns: Map<String, UsageMetric>,
)

private val countKeys = listOf(
    "inputTokens", "outputTokens", "cacheReadTokens", "cacheWriteTokens", "reasoningTokens",
    "replies", "calls", "toolCalls", "fileReads", "fileEdits", "shellCommands",
)

internal fun JSONObject.parseUsageMetric() = UsageMetric(
    tokens = getLong("tokens"),
    cost = getString("costCny").toBigDecimal(),
    counts = countKeys.mapNotNull { key -> if (isNull(key)) null else key to getLong(key) }.toMap(),
)

internal fun JSONObject.parseUsageReport(): UsageReport {
    val rankings = getJSONObject("rankings")
    val options = getJSONObject("options")
    return UsageReport(
        timeZone = getString("timeZone"),
        from = nullableText("fromDate")?.let(LocalDate::parse),
        to = nullableText("toDate")?.let(LocalDate::parse),
        totals = getJSONObject("totals").parseUsageMetric(),
        averageCost = nullableText("averageCostCny")?.toBigDecimal(),
        cacheHit = nullableRatio("cacheHitRate"),
        days = objects("days") { UsageDay(LocalDate.parse(getString("date")), parseUsageMetric()) },
        hours = objects("hours") { UsageHour(getInt("weekday"), getInt("hour"), parseUsageMetric()) },
        // Servers that predate the hourly facts and the day-only facts omit these.
        dayHours = objectsOrEmpty("dayHours") { UsageDayHour(LocalDate.parse(getString("date")), getInt("hour"), parseUsageMetric()) },
        dayOnly = objectsOrEmpty("dayOnly") { UsageDay(LocalDate.parse(getString("date")), parseUsageMetric()) },
        rankings = listOf(UsageDimension.Model, UsageDimension.Tool, UsageDimension.Project).associateWith { dimension ->
            rankings.objects(dimension.collection) { UsageRank(getString("key"), if (isNull("color")) null else getInt("color"), parseUsageMetric()) }
        },
        sessions = objects("largestSessions") {
            UsageSessionRank(getString("tool"), getString("sessionId"), nullableText("project"), parseUsageMetric())
        },
        options = UsageDimension.entries.associateWith { dimension ->
            options.objects(dimension.collection) { UsageOption(getString("key"), getBoolean("deleted")) }
        },
        peak = objects("peak") {
            UsagePeakStatus(getString("model"), getString("period"), nullableText("nextAt"), nullableText("nextPeriod"))
        },
    )
}

internal fun JSONObject.parseUsageSession() = UsageSession(
    display = getJSONObject("display").parseUsageDisplay(),
    totals = getJSONObject("totals").parseUsageMetric(),
    cacheHit = nullableRatio("cacheHitRate"),
    turns = objects("turns") { getString("turnId") to parseUsageMetric() }.toMap(),
)

internal fun JSONObject.nullableText(key: String): String? = if (isNull(key)) null else getString(key)
private fun JSONObject.nullableRatio(key: String): Double? = if (isNull(key)) null else getDouble(key)
internal inline fun <T> JSONObject.objects(key: String, parse: JSONObject.() -> T): List<T> {
    val array = getJSONArray(key)
    return List(array.length()) { array.getJSONObject(it).parse() }
}

/** Same as [objects], for fields an older Server does not send at all. */
internal inline fun <T> JSONObject.objectsOrEmpty(key: String, parse: JSONObject.() -> T): List<T> {
    val array = optJSONArray(key) ?: return emptyList()
    return List(array.length()) { array.getJSONObject(it).parse() }
}
