package com.agentary.app.api

import java.math.BigDecimal
import java.time.LocalDate
import org.json.JSONObject

internal enum class UsagePeriod(val wire: String) {
    Today("today"), Week("7d"), Month("30d"), NinetyDays("90d"), All("all"), Custom("custom"),
}

internal enum class UsageDimension(val parameter: String, val collection: String) {
    Tool("tool", "tools"), Model("model", "models"), Project("project", "projects"),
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

internal data class UsageMetric(
    val tokens: Long,
    val cost: BigDecimal,
    val counts: Map<String, Long>,
) {
    operator fun get(key: String): Long? = counts[key]
    val hasData: Boolean get() = counts.isNotEmpty()
}

internal data class UsageDay(val date: LocalDate, val metric: UsageMetric)
/** One calendar day and hour; only facts that carry hour granularity are listed. */
internal data class UsageDayHour(val date: LocalDate, val hour: Int, val metric: UsageMetric)
/** One calendar day and agent: used by the desktop-style multi-agent trend. */
internal data class UsageDayTool(val date: LocalDate, val tool: String, val metric: UsageMetric)
/** Model usage split by agent, so the same model under two agents keeps its color. */
internal data class UsageModelToolRank(val tool: String, val model: String, val metric: UsageMetric)
internal data class UsageRank(val key: String, val shade: Int?, val metric: UsageMetric)
internal data class UsageOption(val key: String, val deleted: Boolean)
internal data class UsagePeakStatus(val model: String, val period: String, val nextAt: String?, val nextPeriod: String?)

internal data class UsageReport(
    val timeZone: String,
    val from: LocalDate?,
    val to: LocalDate?,
    val totals: UsageMetric,
    val averageCost: BigDecimal?,
    val cacheHit: Double?,
    val days: List<UsageDay>,
    val dayHours: List<UsageDayHour>,
    /** Day-precision usage with no hour, on the same entry shape as [days]. */
    val dayOnly: List<UsageDay>,
    val rankings: Map<UsageDimension, List<UsageRank>>,
    val options: Map<UsageDimension, List<UsageOption>>,
    val peak: List<UsagePeakStatus>,
    /** Older Servers omit this field; an empty list falls back to a single total line. */
    val dayTools: List<UsageDayTool> = emptyList(),
    val modelTools: List<UsageModelToolRank> = emptyList(),
    /** Agent → model keys from `options.toolModels`; empty when the Server omits it. */
    val toolModels: Map<String, List<String>> = emptyMap(),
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
        // Servers that predate the hourly facts and the day-only facts omit these.
        dayHours = objectsOrEmpty("dayHours") { UsageDayHour(LocalDate.parse(getString("date")), getInt("hour"), parseUsageMetric()) },
        dayOnly = objectsOrEmpty("dayOnly") { UsageDay(LocalDate.parse(getString("date")), parseUsageMetric()) },
        rankings = listOf(UsageDimension.Model, UsageDimension.Tool, UsageDimension.Project).associateWith { dimension ->
            rankings.objects(dimension.collection) { UsageRank(getString("key"), if (isNull("color")) null else getInt("color"), parseUsageMetric()) }
        },
        options = UsageDimension.entries.associateWith { dimension ->
            options.objects(dimension.collection) { UsageOption(getString("key"), getBoolean("deleted")) }
        },
        peak = objects("peak") {
            UsagePeakStatus(getString("model"), getString("period"), nullableText("nextAt"), nullableText("nextPeriod"))
        },
        dayTools = objectListOrEmpty("dayTools") {
            val date = optString("date").takeIf { it.isNotBlank() }
                ?.let { runCatching { LocalDate.parse(it) }.getOrNull() }
                ?: return@objectListOrEmpty null
            val tool = optString("tool").takeIf { it.isNotBlank() } ?: return@objectListOrEmpty null
            val metric = runCatching { parseUsageMetric() }.getOrNull() ?: return@objectListOrEmpty null
            UsageDayTool(date, tool, metric)
        },
        modelTools = runCatching {
            rankings.objectsOrEmpty("modelTools") {
                UsageModelToolRank(getString("tool"), getString("model"), parseUsageMetric())
            }
        }.getOrDefault(emptyList()),
        toolModels = runCatching { options.parseToolModels() }.getOrDefault(emptyMap()),
    )
}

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

/** Tolerant variant for rows that may be missing optional fields: `null` skips the row. */
private inline fun <T> JSONObject.objectListOrEmpty(key: String, parse: JSONObject.() -> T?): List<T> {
    val array = optJSONArray(key) ?: return emptyList()
    val result = ArrayList<T>(array.length())
    for (index in 0 until array.length()) {
        val row = array.optJSONObject(index) ?: continue
        row.parse()?.let(result::add)
    }
    return result
}

private fun JSONObject.parseToolModels(): Map<String, List<String>> {
    val map = optJSONObject("toolModels") ?: return emptyMap()
    val result = LinkedHashMap<String, List<String>>()
    val tools = map.keys()
    while (tools.hasNext()) {
        val tool = tools.next()
        val models = map.optJSONArray(tool) ?: continue
        val list = ArrayList<String>(models.length())
        for (index in 0 until models.length()) {
            models.optString(index).takeIf { it.isNotBlank() }?.let(list::add)
        }
        result[tool] = list
    }
    return result
}
