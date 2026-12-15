package com.agentsanywhere.app.feature.sessions

import com.agentsanywhere.app.feature.cache.OfflineReadStore
import com.agentsanywhere.app.model.AgentProject
import com.agentsanywhere.app.model.AgentSession
import com.agentsanywhere.app.model.SessionStatus
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

internal data class DashboardPreview(val sessions: List<AgentSession>, val projects: List<AgentProject>)

/** Only the active sidebar's display data; no credentials, workspace paths, devices, status, or permissions. */
internal class DashboardPreviewStore(private val store: OfflineReadStore) {
    private val lock = Mutex()

    suspend fun read(scope: String): DashboardPreview? = lock.withLock {
        val bytes = store.read(scope, KEY) ?: return@withLock null
        val decoded = withContext(Dispatchers.Default) { runCatching { decodeDashboardPreview(bytes) }.getOrNull() }
        if (decoded == null) store.remove(scope, KEY)
        decoded
    }

    suspend fun write(scope: String, state: SessionsState, stillCurrent: () -> Boolean) = lock.withLock {
        if (!stillCurrent()) return@withLock
        val bytes = withContext(Dispatchers.Default) { encodeDashboardPreview(state) }
        if (stillCurrent()) store.write(scope, KEY, bytes)
    }

    suspend fun clearScope(scope: String) = lock.withLock { store.clearScope(scope) }

    // v2: v1 rows predate subagents and cannot be told apart from chats.
    private companion object { const val KEY = "active-v2" }
}

private const val SESSION_LIMIT = 100
private const val PROJECT_LIMIT = 160
private const val FIELD_LIMIT = 256

private fun String.isCacheId() = isNotBlank() && length <= FIELD_LIMIT

internal fun encodeDashboardPreview(state: SessionsState): ByteArray {
    val active = state.sessions.asSequence().filter { item ->
        !item.archived && !item.isSubagent && item.id.isCacheId() && item.connectorId.isCacheId() &&
            (item.projectId == null || item.projectId.isCacheId())
    }.take(SESSION_LIMIT).toList()
    val projectIds = active.mapNotNull(AgentSession::projectId).toSet()
    val eligible = state.projects.filter { it.id.isCacheId() && it.connectorId.isCacheId() }
    val projects = (eligible.filter { it.id in projectIds } + eligible.filterNot { it.id in projectIds })
        .take(PROJECT_LIMIT)
    return JSONObject().apply {
        put("sessions", JSONArray(active.map { item -> JSONObject().apply {
            put("id", item.id.take(FIELD_LIMIT))
            put("project", item.projectId?.take(FIELD_LIMIT))
            put("connector", item.connectorId.take(FIELD_LIMIT))
            put("title", item.title.take(FIELD_LIMIT))
            put("runtime", item.runtimeType.take(FIELD_LIMIT))
            put("runtimeName", item.runtimeName.take(FIELD_LIMIT))
            put("pinned", item.pinned)
            put("sort", item.sortKey.take(FIELD_LIMIT))
        } }))
        put("projects", JSONArray(projects.map { item -> JSONObject().apply {
            put("id", item.id.take(FIELD_LIMIT))
            put("connector", item.connectorId.take(FIELD_LIMIT))
            put("name", item.name.take(FIELD_LIMIT))
            put("pinned", item.pinned)
            put("activity", item.lastActivityAt?.take(FIELD_LIMIT))
            put("created", item.createdAt.take(FIELD_LIMIT))
            put("manual", item.manuallyCreated)
        } }))
    }.toString().toByteArray(Charsets.UTF_8)
}

internal fun decodeDashboardPreview(bytes: ByteArray): DashboardPreview {
    val root = JSONObject(bytes.toString(Charsets.UTF_8))
    fun JSONObject.rows(key: String, limit: Int): List<JSONObject> {
        val list = getJSONArray(key)
        require(list.length() <= limit)
        return List(list.length(), list::getJSONObject)
    }
    fun JSONObject.cachedId(key: String): String = getString(key).also { require(it.isNotBlank() && it.length <= FIELD_LIMIT) }
    val sessions = root.rows("sessions", SESSION_LIMIT).map { item ->
        val runtime = item.getString("runtime")
        val runtimeName = item.getString("runtimeName")
        AgentSession(
            id = item.cachedId("id"), connectorId = item.cachedId("connector"),
            projectId = if (item.isNull("project")) null else item.cachedId("project"),
            deviceName = "", title = item.getString("title"), summary = "", cwd = null,
            workspaceLabel = "", runtime = runtime, runtimeLabel = runtimeName,
            status = SessionStatus.Unknown, statusLabel = "", updatedAtLabel = "", metaLabel = "",
            pinned = item.getBoolean("pinned"), archived = false, unread = false, lastReadSeq = 0,
            connectorOnline = false, live = false, sortKey = item.getString("sort"),
            updatedSeq = 0, runtimeType = runtime, runtimeName = runtimeName,
        )
    }.distinctBy(AgentSession::id)
    val visibleCounts = sessions.filterNot(AgentSession::pinned).groupingBy(AgentSession::projectId).eachCount()
    val projects = root.rows("projects", PROJECT_LIMIT).map { item ->
        val id = item.cachedId("id")
        AgentProject(
            id = id, userId = "", connectorId = item.cachedId("connector"), name = item.getString("name"),
            workspacePath = "", pinned = item.getBoolean("pinned"), pinnedAt = null,
            activeSessionCount = visibleCounts[id] ?: 0,
            lastActivityAt = if (item.isNull("activity")) null else item.getString("activity"),
            createdAt = item.getString("created"), updatedAt = "", manuallyCreated = item.getBoolean("manual"),
        )
    }.distinctBy(AgentProject::id)
    return DashboardPreview(sessions, projects)
}
