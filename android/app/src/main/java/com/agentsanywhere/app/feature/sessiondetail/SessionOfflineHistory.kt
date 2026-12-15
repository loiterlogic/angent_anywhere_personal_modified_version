package com.agentsanywhere.app.feature.sessiondetail

import com.agentsanywhere.app.model.AgentSession
import com.agentsanywhere.app.model.SessionStatus
import org.json.JSONArray
import org.json.JSONObject

internal const val MAX_OFFLINE_HISTORY_BYTES = 512 * 1024

/** A single committed history page and its matching cursor, never a View/WS state dump. */
internal object SessionOfflineHistory {
    private val inlineMedia = Regex("data:[^\\s,]{0,200};base64,[A-Za-z0-9+/=_-]+", RegexOption.IGNORE_CASE)

    private fun String.withoutInlineMedia(): String = replace(inlineMedia, "[inline media]")

    fun encode(state: SessionDetailState): ByteArray? {
        val session = state.session ?: return null
        val timeline = state.timeline
        if (timeline.eventCursor != "seq:${timeline.nextSeq}") return null
        val items = JSONArray()
        for (item in timeline.orderingItems) {
            items.put(JSONArray(listOf(item.id, item.orderSeq, item.revision, item.updatedSeq)))
        }
        val messages = JSONArray()
        for (message in timeline.messages) {
            if (message.optimistic) continue
            // Whitelist display fields. Do not store attachments, raw JSON, tool input/output,
            // workspace-image URLs, structured commands, or references carrying live authority.
            messages.put(JSONObject()
                .put("id", message.id).put("item", message.sourceItemId)
                .put("author", message.author.name).put("type", message.type)
                .put("kind", message.kind.name).put("status", message.status)
                .put("text", message.text.withoutInlineMedia()).put("title", message.title.withoutInlineMedia())
                .put("created", message.createdAt).put("order", message.orderSeq)
                .put("revision", message.revision).put("updated", message.updatedSeq))
        }
        return JSONObject()
            .put("v", 2).put("id", session.id).put("connector", session.connectorId)
            .put("kind", session.kind).put("parent", session.parentSessionId)
            .put("title", session.title.withoutInlineMedia()).put("runtime", session.runtimeType)
            .put("runtimeId", session.runtimeId).put("runtimeName", session.runtimeName)
            .put("seq", timeline.nextSeq).put("cursor", timeline.eventCursor)
            .put("more", timeline.hasMore).put("items", items).put("messages", messages)
            .toString().encodeToByteArray().takeIf { it.size <= MAX_OFFLINE_HISTORY_BYTES }
    }

    fun decode(bytes: ByteArray, sessionId: String): SessionDetailState? {
        if (bytes.size > MAX_OFFLINE_HISTORY_BYTES) return null
        return runCatching {
            val root = JSONObject(bytes.decodeToString())
            // v1 entries predate subagents: a cached chat must not decide that a subagent is writable.
            require(root.getInt("v") == 2 && root.getString("id") == sessionId)
            val seq = root.getInt("seq")
            val cursor = root.getString("cursor")
            require(seq >= 0 && cursor == "seq:$seq")
            val items = root.getJSONArray("items").let { array ->
                require(array.length() <= 100)
                List(array.length()) { index ->
                    val item = array.getJSONArray(index)
                    TimelineOrderingItem(item.getString(0), item.getInt(1), item.getInt(2), item.getInt(3))
                }
            }
            require(items.all { it.updatedSeq <= seq } && items.map { it.id }.distinct().size == items.size)
            val ordering = items.associateBy { it.id }
            val messages = root.getJSONArray("messages").let { array ->
                List(array.length()) { index ->
                    val item = array.getJSONObject(index)
                    val sourceId = item.getString("item")
                    val order = requireNotNull(ordering[sourceId])
                    require(item.getInt("updated") == order.updatedSeq)
                    TimelineMessage(
                        id = item.getString("id"), sourceItemId = sourceId,
                        author = MessageAuthor.valueOf(item.getString("author")),
                        text = item.getString("text"), title = item.getString("title"),
                        type = item.getString("type"), status = item.getString("status"),
                        kind = TimelineMessageKind.valueOf(item.getString("kind")),
                        orderSeq = order.orderSeq, revision = order.revision, updatedSeq = order.updatedSeq,
                        createdAt = item.getString("created"),
                    )
                }
            }
            val runtime = root.getString("runtime")
            val runtimeName = root.getString("runtimeName")
            SessionDetailState(
                meta = SessionMeta(session = AgentSession(
                    id = sessionId, connectorId = root.getString("connector"), projectId = null,
                    deviceName = "", title = root.getString("title"), summary = "", cwd = null,
                    workspaceLabel = "", runtime = runtime, runtimeLabel = runtimeName,
                    status = SessionStatus.Unknown, statusLabel = "", updatedAtLabel = "", metaLabel = "",
                    pinned = false, archived = false, unread = false, lastReadSeq = 0,
                    connectorOnline = false, live = false, sortKey = "", updatedSeq = 0,
                    runtimeId = root.getString("runtimeId"), runtimeType = runtime, runtimeName = runtimeName,
                    kind = root.getString("kind"), parentSessionId = if (root.isNull("parent")) null else root.getString("parent"),
                )),
                timeline = SessionTimelineState(messages, items, seq, root.getBoolean("more"), cursor),
                realtime = SessionRealtimeState(cursor = cursor),
                initialized = true,
            )
        }.getOrNull()
    }
}
