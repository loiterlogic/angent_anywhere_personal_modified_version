package com.agentary.app.feature.sessiondetail

import com.agentary.app.api.SessionsApi
import com.agentary.app.feature.sessions.SessionLabels
import com.agentary.app.feature.sessions.toAgentSession
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SessionRuntimeNoticeRealtimeTest {
    private val labels = SessionLabels { id, _ -> id.toString() }

    private fun opened() = SessionDetailState(
        meta = SessionMeta(
            session = SessionsApi().parseSession(
                JSONObject().put("id", SESSION_ID).put("connectorId", "c")
                    .put("runtime", "codex").put("updatedSeq", 1),
            ).toAgentSession(labels, emptyMap()),
        ),
        initialized = true,
    )

    private fun event(type: String, payload: JSONObject) = JSONObject()
        .put("protocolVersion", "1.0")
        .put("eventId", "notice-event")
        .put("sequence", 0)
        .put("cursor", "seq:0")
        .put("type", type)
        .put("sessionId", SESSION_ID)
        .put("payload", payload)

    private fun notice(status: String, revision: Int) = JSONObject()
        .put("noticeId", "notice-1")
        .put("type", "interaction")
        .put("sessionId", SESSION_ID)
        .put("title", "Approve command")
        .put("status", status)
        .put("severity", "warning")
        .put("responseRequired", true)
        .put("revision", revision)

    @Test
    fun noticeUpdateIsLiveAndDoesNotAdvanceTheDurableCursor() {
        val update = SessionsApi().parseSessionEvent(
            event("runtime.notice.updated", JSONObject().put("notice", notice("open", 1))),
        )
        val state = reduceRealtimeEvents(labels, opened(), listOf(update), emptyList())
        assertEquals("open", state.notices.notices.single().status)
        assertEquals(1, state.notices.notices.single().revision)
        assertEquals("seq:0", state.realtime.cursor)
        assertTrue(state.realtime.processedEventIds.isEmpty())
    }

    @Test
    fun noticeSnapshotReplacesTheProjection() {
        val snapshot = SessionsApi().parseSessionEvent(
            event(
                "runtime.notice.snapshot",
                JSONObject().put("notices", JSONArray().put(notice("resolved", 2))),
            ),
        )
        val state = reduceRealtimeEvents(labels, opened(), listOf(snapshot), emptyList())
        assertEquals("resolved", state.notices.notices.single().status)
        assertEquals("seq:0", state.realtime.cursor)
    }

    private companion object {
        const val SESSION_ID = "session-1"
    }
}
