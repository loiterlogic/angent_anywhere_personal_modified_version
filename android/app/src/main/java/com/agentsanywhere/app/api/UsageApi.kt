package com.agentsanywhere.app.api

import java.io.File
import java.io.IOException
import java.net.URLEncoder
import org.json.JSONObject

internal class UsageApi(private val client: ApiClient) {
    /** The raw body is returned too, so the caller can keep a cache without a second request. */
    fun report(origin: String, token: String, query: UsageQuery, timeZone: String): Pair<UsageReport, JSONObject> {
        val body = client.getJson(origin, query.path("/usage/report", "timeZone" to timeZone), token)
        return body.parseUsageReport() to body
    }

    fun settings(origin: String, token: String): Pair<UsageSettings, JSONObject> {
        val body = client.getJson(origin, "/usage/settings", token)
        return body.parseUsageSettings() to body
    }

    fun budget(origin: String, token: String): UsageBudgetState =
        client.getJson(origin, "/usage/budget", token).parseUsageBudgetState()

    fun saveBudget(origin: String, token: String, budget: UsageBudget): UsageBudgetState =
        client.putJson(origin, "/usage/budget", budget.toJson(), token).parseUsageBudgetState()

    fun session(origin: String, token: String, tool: String, id: String): UsageSession =
        client.getJson(origin, "/usage/session".withQuery(listOf("tool" to tool, "sessionId" to id)), token)
            .parseUsageSession()

    fun savePrice(origin: String, token: String, model: String, rates: UsageRates, peak: UsagePeak?): UsagePriceVersion =
        client.putJson(
            origin, "/usage/price",
            JSONObject().put("model", model).put("rates", rates.toJson()).put("peak", peak?.toJson() ?: JSONObject.NULL),
            token,
        ).parseUsagePriceVersion()

    fun saveDisplay(origin: String, token: String, display: UsageDisplay): UsageDisplay =
        client.putJson(origin, "/usage/display", display.toJson(), token).parseUsageDisplay()

    fun saveChannel(origin: String, token: String, channel: UsageChannel): UsageChannel =
        client.putJson(
            origin, "/usage/channel", JSONObject().put("key", channel.key)
                .put("group", channel.group ?: JSONObject.NULL).put("deleted", channel.deleted), token,
        ).parseUsageChannel()

    fun saveGroup(origin: String, token: String, group: UsageGroup): UsageGroup =
        client.putJson(
            origin, "/usage/group", JSONObject().put("key", group.key).put("deleted", group.deleted), token,
        ).parseUsageGroup()

    fun import(origin: String, token: String, format: UsageImportFormat, timeZone: String, file: File): UsageImportResult =
        client.postJsonFile(origin, "/usage/import/${format.wire}".withQuery(listOf("timeZone" to timeZone)), file, token)
            .parseUsageImport()

    fun export(origin: String, token: String, query: UsageQuery, timeZone: String, format: UsageExportFormat, destination: File) {
        val url = apiUrl(origin, query.path("/usage/export", "timeZone" to timeZone, "format" to format.wire))
        client.downloadStream(origin, url, token, acceptedContentType = format.mimeType) { input ->
            destination.outputStream().use { output -> input.copyTo(output) }
        }
        if (destination.length() == 0L) throw IOException("Empty usage export")
    }
}

private fun UsageQuery.path(path: String, vararg extra: Pair<String, String>): String = path.withQuery(buildList {
    add("period" to period.wire)
    if (period == UsagePeriod.Custom) {
        add("fromDate" to requireNotNull(from).toString())
        add("toDate" to requireNotNull(to).toString())
    }
    filters.forEach { (dimension, values) -> values.forEach { add(dimension.parameter to it) } }
    addAll(extra)
})

private fun String.withQuery(query: List<Pair<String, String>>): String = "$this?" + query.joinToString("&") { (key, value) ->
    "$key=${URLEncoder.encode(value, Charsets.UTF_8.name())}"
}
