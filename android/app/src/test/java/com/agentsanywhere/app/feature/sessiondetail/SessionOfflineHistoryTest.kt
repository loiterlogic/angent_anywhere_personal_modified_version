package com.agentsanywhere.app.feature.sessiondetail

import com.agentsanywhere.app.feature.sessions.SessionLabels
import com.agentsanywhere.app.api.ApiException
import com.agentsanywhere.app.api.SessionsApi
import com.agentsanywhere.app.feature.auth.AuthSessionReader
import com.agentsanywhere.app.feature.cache.OfflineReadStore
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.junit.Assert.*
import org.junit.Test
import java.util.concurrent.TimeUnit

class SessionOfflineHistoryTest {
    private class Store : OfflineReadStore {
        @Volatile var bytes: ByteArray? = null
        val wrote = CompletableDeferred<Unit>()
        val removed = CompletableDeferred<Unit>()
        var pendingRead: CompletableDeferred<Unit>? = null
        val startedReading = CompletableDeferred<Unit>()
        override suspend fun read(scope: String, key: String): ByteArray? {
            startedReading.complete(Unit)
            pendingRead?.await()
            return bytes
        }
        override suspend fun write(scope: String, key: String, bytes: ByteArray) {
            this.bytes = bytes
            wrote.complete(Unit)
        }
        override suspend fun remove(scope: String, key: String) {
            bytes = null
            removed.complete(Unit)
        }
        override suspend fun clearScope(scope: String) { bytes = null }
    }

    @Test fun cacheMissThenLegacySnapshotRoundTripsReadOnlyHistory() = withController { server, controller, store ->
        val visit = controller.openVisit("a")
        assertNull(controller.readOfflineHistory(visit))
        server.enqueue(snapshot()) // No mode marker: this is an older server.
        val loaded = controller.loadInitialSnapshot("a", emptyList()).getOrThrow()
        assertEquals("history", server.takeRequest(1, TimeUnit.SECONDS)!!.requestUrl!!.queryParameter("mode"))
        assertEquals(1, server.requestCount) // No planning/catalog request on the first-paint path.
        val dirty = loaded.copy(liveMetaConfirmed = true, liveNoticesConfirmed = true, sending = true,
            timeline = loaded.timeline.copy(messages = loaded.messages + TimelineMessage(
                "local", author = MessageAuthor.User, text = "draft", optimistic = true)))
        controller.rememberOfflineHistory(visit, dirty)
        withTimeout(3000) { store.wrote.await() }
        val cached = controller.readOfflineHistory(visit)!!
        assertEquals("seq:12", cached.realtime.cursor)
        assertEquals(cached.realtime.cursor, cached.timeline.eventCursor)
        assertEquals(listOf("synchronized"), cached.messages.map { it.text })
        assertFalse(cached.liveMetaConfirmed)
        assertFalse(cached.liveNoticesConfirmed)
        assertFalse(cached.session!!.connectorOnline)
        assertNull(cached.planning)
        assertFalse(cached.sending)
        assertFalse(store.bytes!!.decodeToString().contains("must-not-cache"))
    }

    @Test fun deniedOrDeletedHistoryEvictsAndCannotBeRestoredByLateWrite() {
        for (code in listOf(403, 404)) withController { server, controller, store ->
            val visit = controller.openVisit("a")
            server.enqueue(snapshot())
            val old = controller.loadInitialSnapshot("a", emptyList()).getOrThrow()
            controller.rememberOfflineHistory(visit, old)
            withTimeout(3000) { store.wrote.await() }
            server.enqueue(MockResponse().setResponseCode(code).setBody("""{"detail":"session not found"}"""))
            val error = controller.loadInitialSnapshot("a", emptyList()).exceptionOrNull() as ApiException
            assertEquals(code, error.statusCode)
            controller.invalidateVisit(visit)
            controller.rememberOfflineHistory(visit, old)
            withTimeout(3000) { store.removed.await() }
            assertFalse(controller.isCurrentVisit(visit))
            assertNull(controller.readOfflineHistory(controller.openVisit("a")))
            assertNull(store.bytes)
        }
    }

    @Test fun diskReadCompletedAfterInvalidationDoesNotReturnHistory() = withController { server, controller, store ->
        val visit = controller.openVisit("a")
        server.enqueue(snapshot())
        val old = controller.loadInitialSnapshot("a", emptyList()).getOrThrow()
        controller.rememberOfflineHistory(visit, old)
        withTimeout(3000) { store.wrote.await() }
        store.pendingRead = CompletableDeferred()
        val reading = async { controller.readOfflineHistory(visit) }
        withTimeout(3000) { store.startedReading.await() }
        controller.invalidateVisit(visit)
        store.pendingRead!!.complete(Unit)
        assertNull(withTimeout(3000) { reading.await() })
        withTimeout(3000) { store.removed.await() }
    }

    private fun withController(block: suspend kotlinx.coroutines.CoroutineScope.(MockWebServer, SessionDetailController, Store) -> Unit) = runBlocking {
        MockWebServer().use { server ->
            server.start()
            val store = Store()
            val controller = SessionDetailController(testLabels, SessionsApi(), object : AuthSessionReader {
                override fun readServerUrl() = "http://127.0.0.1:${server.port}"
                override fun readAccessToken() = "token"
                override fun readUserId() = "owner"
            }, store)
            try { block(server, controller, store) } finally { controller.dispose() }
        }
    }

    private fun snapshot() = MockResponse().setHeader("Content-Type", "application/json").setBody("""{
      "session":{"id":"a","connectorId":"connector","runtime":"codex","connectorStatus":"online"},
      "timeline":{"items":[{"id":"server-item","sessionId":"a","type":"message","role":"assistant","status":"done",
        "content":{"text":"synchronized","attachments":[{"fileId":"must-not-cache","bytes":"must-not-cache"}]},
        "orderSeq":1,"updatedSeq":12}],"nextSeq":12,"hasMore":false},
      "notices":[{"id":"must-not-cache"}],"eventCursor":"seq:12"}
    """.trimIndent())
}

private val testLabels = SessionLabels { id, _ -> id.toString() }
