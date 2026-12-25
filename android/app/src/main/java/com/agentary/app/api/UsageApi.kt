package com.agentary.app.api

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

    fun savePrice(origin: String, token: String, model: String, rates: UsageRates, peak: UsagePeak?): UsagePriceVersion =
        client.putJson(
            origin, "/usage/price",
            JSONObject().put("model", model).put("rates", rates.toJson()).put("peak", peak?.toJson() ?: JSONObject.NULL),
            token,
        ).parseUsagePriceVersion()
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
