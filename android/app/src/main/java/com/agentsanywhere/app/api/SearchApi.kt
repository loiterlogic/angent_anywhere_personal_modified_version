package com.agentsanywhere.app.api

import org.json.JSONObject

/** One chat session whose title matches the query. */
internal data class SearchSessionHit(
    val id: String,
    val title: String?,
    val runtime: String,
    val runtimeId: String,
    val status: String,
    val updatedSeq: Long,
    val updatedAt: String?,
    val connectorName: String,
)

/** One timeline message whose payload matches the query. */
internal data class SearchMessageHit(
    val sessionId: String,
    val itemId: String,
    val role: String?,
    val orderSeq: Int,
    val updatedSeq: Long,
    val sessionTitle: String?,
    val runtime: String,
    val snippet: String,
)

/** One task whose title or prompt matches the query. */
internal data class SearchTaskHit(
    val id: String,
    val title: String,
    val snippet: String,
    val state: String,
    val priority: String,
    val updatedAt: String?,
)

internal data class SearchResults(
    val query: String,
    val sessions: List<SearchSessionHit>,
    val messages: List<SearchMessageHit>,
    val tasks: List<SearchTaskHit>,
    val serverTime: String?,
) {
    val isEmpty: Boolean get() = sessions.isEmpty() && messages.isEmpty() && tasks.isEmpty()
}

internal fun JSONObject.parseSearchResults(): SearchResults = SearchResults(
    query = optString("query"),
    sessions = optJSONArray("sessions").toObjectList {
        SearchSessionHit(
            id = optString("id"),
            title = optNullableString("title"),
            runtime = optString("runtime"),
            runtimeId = optString("runtimeId", optString("runtime")),
            status = optString("status"),
            updatedSeq = optNullableLong("updatedSeq") ?: 0L,
            updatedAt = optNullableString("updatedAt"),
            connectorName = optString("connectorName"),
        )
    }.filter { it.id.isNotBlank() },
    messages = optJSONArray("messages").toObjectList {
        SearchMessageHit(
            sessionId = optString("sessionId"),
            itemId = optString("itemId"),
            role = optNullableString("role"),
            orderSeq = optInt("orderSeq"),
            updatedSeq = optNullableLong("updatedSeq") ?: 0L,
            sessionTitle = optNullableString("sessionTitle"),
            runtime = optString("runtime"),
            snippet = optString("snippet"),
        )
    }.filter { it.sessionId.isNotBlank() },
    tasks = optJSONArray("tasks").toObjectList {
        SearchTaskHit(
            id = optString("id"),
            title = optString("title"),
            snippet = optString("snippet"),
            state = optString("state", "open"),
            priority = optString("priority", "normal"),
            updatedAt = optNullableString("updatedAt"),
        )
    }.filter { it.id.isNotBlank() },
    serverTime = optNullableString("serverTime"),
)

internal fun searchPath(query: String, limit: Int = 20, types: String = "sessions,messages,tasks"): String =
    "/search?q=${query.trim().urlEncode()}&limit=$limit&types=${types.urlEncode()}"

internal class SearchApi(private val client: ApiClient) {
    fun search(
        origin: String,
        token: String,
        query: String,
        limit: Int = 20,
        types: String = "sessions,messages,tasks",
    ): SearchResults = client.getJson(origin, searchPath(query, limit, types), token).parseSearchResults()
}
