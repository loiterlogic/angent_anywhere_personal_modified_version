package com.agentsanywhere.app.feature.sessiondetail

import com.agentsanywhere.app.feature.sessions.SessionLabels
import android.content.ComponentCallbacks2
import com.agentsanywhere.app.api.RemoteSessionEventEnvelope
import com.agentsanywhere.app.api.RemoteSessionEventPayload
import com.agentsanywhere.app.api.RemoteTimelineItem
import com.agentsanywhere.app.api.SessionsApi
import com.agentsanywhere.app.feature.cache.HotCacheLimit
import com.agentsanywhere.app.feature.cache.SessionHotCachePolicy
import com.agentsanywhere.app.feature.sessions.toAgentSession
import java.util.Collections
import java.util.IdentityHashMap
import org.commonmark.node.Heading
import org.commonmark.node.Text
import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test

@Suppress("DEPRECATION")
class SessionHotCacheTest {
    @Test
    fun normalHeapAndLowRamDriveBothLimits() {
        val low = SessionHotCachePolicy.forHeapClass(768, lowRam = true)
        val mid = SessionHotCachePolicy.forHeapClass(192, lowRam = false)
        val high = SessionHotCachePolicy.forHeapClass(512, lowRam = false)
        assertEquals(3, low.history.entries)
        assertEquals(64, low.markdown.entries)
        assertTrue(high.history.entries >= mid.history.entries * 4)
        assertTrue(high.history.bytes >= mid.history.bytes * 4)
        assertTrue(high.markdown.entries >= mid.markdown.entries * 4)
        assertTrue(high.markdown.bytes >= mid.markdown.bytes * 4)
        assertEquals(high, SessionHotCachePolicy.forHeapClass(Int.MAX_VALUE, lowRam = false))
    }

    @Test
    fun backgroundAndCriticalTrimDoNotRetireTheActiveVisitOrPermitImmediateRefill() {
        val cache = SessionStateCache(SessionHotCachePolicy(HotCacheLimit(4, 1024 * 1024), HotCacheLimit(8, 1024 * 1024)))
        val memory = SessionCacheMemoryCallbacks(cache)
        fun store(id: String) = cache.close(cache.open("account", id, "token"), loaded(id))
        store("older"); store("newer")
        val active = cache.open("account", "active", "token")
        val before = cache.markdown(active, "# title")
        memory.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN)
        assertNull(cache.open("account", "older", "token").cached)
        assertNotNull(cache.open("account", "newer", "token").cached)
        assertSame(before, cache.markdown(active, "# title"))
        memory.onTrimMemory(ComponentCallbacks2.TRIM_MEMORY_BACKGROUND)
        assertTrue(cache.isCurrent(active))
        val after = cache.markdown(active, "# title")
        assertNotSame(before, after)
        assertNotSame(after, cache.markdown(active, "# title"))
        cache.close(active, loaded("active"))
        assertNull(cache.open("account", "active", "token").cached)
        memory.onForeground()
        store("fresh")
        assertNotNull(cache.open("account", "fresh", "token").cached)
        memory.onLowMemory()
        assertNull(cache.open("account", "fresh", "token").cached)
    }

    @Test
    fun markdownCannotCrossSessionsAccountsOrRevocation() {
        val cache = SessionStateCache()
        val visit = cache.open("server:alice", "one", "token")
        val otherSession = cache.open("server:alice", "two", "token")
        val text = "# Same text"
        val first = cache.markdown(visit, text)
        assertNotSame(first, cache.markdown(otherSession, text))
        cache.close(visit, loaded("one"))
        val returning = cache.open("server:alice", "one", "new-token")
        assertSame(first, cache.markdown(returning, text))
        cache.invalidate(returning)
        val revoked = cache.open("server:alice", "one", "new-token")
        assertFalse(cache.isOfflineAllowed(revoked))
        val afterRevoke = cache.markdown(revoked, text)
        assertNotSame(first, afterRevoke)
        val switched = cache.open("server:bob", "one", "new-token")
        assertFalse(cache.isCurrent(revoked))
        assertNotSame(afterRevoke, cache.markdown(switched, text))
        assertNull(switched.cached)
    }

    @Test
    fun servingAnUpdatedRowCannotReuseAStaleParseAfterReconnect() {
        val cache = SessionStateCache()
        val visit = cache.open("account", "one", "token")
        val first = reduceRealtimeEvent(testLabels, loaded("one"), reply(1, "# draft", "running"), emptyList())
        assertEquals("# draft", first.messages.single().text)
        val oldParse = parseSessionMarkdown(first.messages.single().text)
        cache.close(visit, first)
        val newVisit = cache.open("account", "one", "token")
        val cached = newVisit.cached!!
        assertEquals("seq:1", cached.realtime.cursor)
        assertSame(cached, reduceRealtimeEvent(testLabels, cached, reply(1, "# draft", "running"), emptyList()))
        val finished = reduceRealtimeEvents(testLabels, cached, listOf(reply(2, "# final", "done")), emptyList())
        assertEquals("seq:2", finished.realtime.cursor)
        assertEquals("# final", finished.messages.single().text)
        val newParse = cache.markdown(newVisit, finished.messages.single().text)
        assertNotSame(oldParse, newParse)
        assertEquals("final", (newParse.blocks.single().firstChild as Text).literal)
        assertSame(newParse, cache.markdown(newVisit, "# final"))
        // Same source id and revision are not an identity for render data.
        assertEquals("edited", (cache.markdown(newVisit, "# edited").blocks.single().firstChild as Text).literal)
    }

    @Test
    fun repeatedMountsParseOncePerSettledMessageWhenTheWorkingSetFits() {
        val replies = List(320) { "# Reply $it\n\n**result**\n\n```kotlin\nval result = $it\n```" }
        val cache = SessionStateCache(SessionHotCachePolicy.forHeapClass(512, lowRam = false))
        // All 320 parsed results fit the high-tier LRU; revisit the same rows four times.
        val distinctResults = Collections.newSetFromMap(IdentityHashMap<ParsedSessionMarkdown, Boolean>())
        repeat(4) {
            val visit = cache.open("account", "long", "token")
            for (reply in replies) {
                val result = cache.markdown(visit, reply)
                assertTrue(result.blocks.first() is Heading)
                distinctResults.add(result)
            }
            cache.close(visit, loaded("long"))
        }
        // Each miss constructs a fresh result. Old per-composition remember: 1,280 parses.
        assertEquals(320, distinctResults.size)
    }

    @Test
    fun heavyweightNestedPayloadIsChargedButLocalPreviewsAndOptimisticRowsAreNotRetained() {
        val cache = SessionStateCache(maxBytes = 24_000)
        val session = loaded("one")
        val real = TimelineMessage("real", author = MessageAuthor.Agent, text = "ok",
            attachments = listOf(TimelineAttachment("asset", "image.png", "image/png", 123, localPreviewUri = "content://local-preview")))
        cache.close(cache.open("account", "one", "token"), session.copy(
            timeline = SessionTimelineState(messages = listOf(real, real.copy(id = "pending", optimistic = true))),
            liveMetaConfirmed = true, liveNoticesConfirmed = true, sending = true,
        ))
        val returning = cache.open("account", "one", "token")
        val cached = returning.cached!!
        assertFalse(cached.liveMetaConfirmed)
        assertFalse(cached.liveNoticesConfirmed)
        assertFalse(cached.session!!.connectorOnline)
        assertFalse(cached.sending)
        assertNull(cached.messages.single().attachments.single().localPreviewUri)
        cache.close(returning, session.copy(timeline = SessionTimelineState(messages = listOf(
            real.copy(fileChanges = listOf(TimelineFileChange("edit", "path", "x".repeat(20_000)))),
        ))))
        assertNull(cache.open("account", "one", "token").cached)
    }

    private fun reply(seq: Int, text: String, status: String) = RemoteSessionEventEnvelope(
        protocolVersion = "1.1", eventId = "event:$seq", sequence = seq.toLong(), cursor = "seq:$seq",
        type = if (seq == 1) "timeline.item_created" else "timeline.item_updated", sessionId = "one", emittedAt = null,
        payload = RemoteSessionEventPayload(item = RemoteTimelineItem(
            id = "reply", sessionId = "one", type = "message", status = status, role = "assistant", text = text,
            content = JSONObject().put("text", text), source = JSONObject(), orderSeq = 1, revision = seq, updatedSeq = seq,
            createdAt = "", updatedAt = null,
        )),
    )

    private fun loaded(id: String) = SessionDetailState(initialized = true, meta = SessionMeta(
        session = SessionsApi().parseSession(JSONObject().put("id", id).put("connectorId", "device")
            .put("runtime", "codex")).toAgentSession(testLabels, emptyMap()).copy(connectorOnline = true),
    ))
}

private val testLabels = SessionLabels { id, _ -> id.toString() }
