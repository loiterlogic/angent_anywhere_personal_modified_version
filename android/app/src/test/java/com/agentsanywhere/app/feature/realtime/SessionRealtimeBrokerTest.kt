package com.agentsanywhere.app.feature.realtime

import com.agentsanywhere.app.api.ApiException
import com.agentsanywhere.app.api.RealtimeTransport
import com.agentsanywhere.app.api.RemoteDashboardSnapshot
import com.agentsanywhere.app.api.RemoteEventRecoveryResponse
import com.agentsanywhere.app.api.RemoteSessionEventEnvelope
import com.agentsanywhere.app.api.RemoteSessionEventPayload
import com.agentsanywhere.app.api.RemoteWsTicket
import com.agentsanywhere.app.feature.auth.AuthSessionReader
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Test
import java.util.UUID
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

class SessionRealtimeBrokerTest {
    @Test
    fun sameSessionSubscribersShareOneSocketAndLateJoinerReplaysMissedEvents() = runBlocking {
        val store = FakeStore()
        val transport = FakeTransport()
        val sessionId = "session-${UUID.randomUUID()}"
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val firstEvents = CopyOnWriteArrayList<RemoteSessionEventEnvelope>()
        val firstReady = CompletableDeferred<Unit>()
        val first = SessionRealtimeController(transport, store, "client-1", retryDelay = { 60_000L })
        val job1 = first.start(
            scope = scope,
            sessionId = sessionId,
            cursor = { "seq:0" },
            onEvents = { events ->
                firstEvents.addAll(events)
                if (events.any { it.sequence == 1L }) firstReady.complete(Unit)
            },
            onCursorAdvanced = {}, onSnapshotRequired = {}, onRuntimeRefreshRequired = { _, _ -> },
            onConnectionChanged = { _, _, _, _ -> },
        )
        withTimeout(5_000L) {
            transport.awaitSocket(sessionId)
            transport.serverSend(sessionId, event(sessionId, sequence = 1L, type = "timeline.item_created"))
            firstReady.await()
        }
        assertEquals(1, transport.sessionTickets.get())

        val secondEvents = CopyOnWriteArrayList<RemoteSessionEventEnvelope>()
        val secondReady = CompletableDeferred<Unit>()
        val second = SessionRealtimeController(transport, store, "client-1", retryDelay = { 60_000L })
        val job2 = second.start(
            scope = scope,
            sessionId = sessionId,
            cursor = { "seq:0" },
            onEvents = { events ->
                secondEvents.addAll(events)
                if (events.any { it.sequence == 1L }) secondReady.complete(Unit)
            },
            onCursorAdvanced = {}, onSnapshotRequired = {}, onRuntimeRefreshRequired = { _, _ -> },
            onConnectionChanged = { _, _, _, _ -> },
        )
        withTimeout(5_000L) {
            secondReady.await()
            assertEquals(1, transport.sessionTickets.get())
        }
        transport.serverSend(sessionId, event(sessionId, sequence = 2L, type = "timeline.item_updated"))
        withTimeout(5_000L) {
            while (firstEvents.size < 2 || secondEvents.size < 2) kotlinx.coroutines.delay(5L)
        }
        assertEquals(listOf(1L, 2L), firstEvents.map { it.sequence })
        assertEquals(1, transport.sessionTickets.get())

        job1.cancel()
        job2.cancel()
        scope.cancel()
    }

    @Test
    fun lastSubscriberLeavingClosesTheSocketAndOthersKeepUsingItBeforeThat() = runBlocking {
        val store = FakeStore()
        val transport = FakeTransport()
        val sessionId = "session-${UUID.randomUUID()}"
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val job1 = SessionRealtimeController(transport, store, "client-1", retryDelay = { 60_000L }).start(
            scope, sessionId, cursor = { "seq:0" }, onEvents = {}, onCursorAdvanced = {},
            onSnapshotRequired = {}, onRuntimeRefreshRequired = { _, _ -> },
            onConnectionChanged = { _, _, _, _ -> },
        )
        val job2 = SessionRealtimeController(transport, store, "client-1", retryDelay = { 60_000L }).start(
            scope, sessionId, cursor = { "seq:0" }, onEvents = {}, onCursorAdvanced = {},
            onSnapshotRequired = {}, onRuntimeRefreshRequired = { _, _ -> },
            onConnectionChanged = { _, _, _, _ -> },
        )
        withTimeout(5_000L) { transport.awaitSocket(sessionId) }
        val socket = transport.openSockets.getValue(sessionId)
        job1.cancel()
        kotlinx.coroutines.delay(100L)
        assertEquals(0, socket.cancelled.get())
        assertEquals(1, transport.sessionTickets.get())
        job2.cancel()
        withTimeout(5_000L) { while (socket.cancelled.get() == 0) kotlinx.coroutines.delay(5L) }
        assertEquals(1, socket.cancelled.get())
        scope.cancel()
    }

    @Test
    fun accountSwitchIsolatesNewSessionConnections() = runBlocking {
        val store = FakeStore()
        val transport = FakeTransport()
        val sessionId = "session-${UUID.randomUUID()}"
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val job1 = SessionRealtimeController(transport, store, "client-1", retryDelay = { 60_000L }).start(
            scope, sessionId, cursor = { "seq:0" }, onEvents = {}, onCursorAdvanced = {},
            onSnapshotRequired = {}, onRuntimeRefreshRequired = { _, _ -> },
            onConnectionChanged = { _, _, _, _ -> },
        )
        withTimeout(5_000L) { transport.awaitSocket(sessionId) }
        val firstSocket = transport.openSockets.getValue(sessionId)
        store.userId = "bob"
        store.authSessionId = "auth-2"
        val job2 = SessionRealtimeController(transport, store, "client-1", retryDelay = { 60_000L }).start(
            scope, sessionId, cursor = { "seq:0" }, onEvents = {}, onCursorAdvanced = {},
            onSnapshotRequired = {}, onRuntimeRefreshRequired = { _, _ -> },
            onConnectionChanged = { _, _, _, _ -> },
        )
        withTimeout(5_000L) {
            while (transport.sessionTickets.get() < 2) kotlinx.coroutines.delay(5L)
            while (firstSocket.cancelled.get() == 0) kotlinx.coroutines.delay(5L)
        }
        assertEquals(2, transport.sessionTickets.get())
        job1.cancel()
        job2.cancel()
        scope.cancel()
    }

    @Test
    fun lateJoinerOlderThanReplayBufferRequestsSnapshotAndAuthSwitchIsolates() = runBlocking {
        val store = FakeStore()
        val transport = FakeTransport()
        val sessionId = "session-${UUID.randomUUID()}"
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val firstEvents = CopyOnWriteArrayList<RemoteSessionEventEnvelope>()
        val first = SessionRealtimeController(transport, store, "client-1", retryDelay = { 60_000L })
        val job1 = first.start(
            scope = scope,
            sessionId = sessionId,
            cursor = { "seq:0" },
            onEvents = { events -> firstEvents.addAll(events) },
            onCursorAdvanced = {}, onSnapshotRequired = {}, onRuntimeRefreshRequired = { _, _ -> },
            onConnectionChanged = { _, _, _, _ -> },
        )
        withTimeout(5_000L) {
            transport.awaitSocket(sessionId)
            transport.serverSend(
                sessionId,
                event(sessionId, sequence = 7L, type = "session.subscribed"),
            )
            while (firstEvents.none { it.type == "session.subscribed" }) kotlinx.coroutines.delay(5L)
        }

        val secondSnapshot = CompletableDeferred<String>()
        val secondEvents = CopyOnWriteArrayList<RemoteSessionEventEnvelope>()
        val arrived = CompletableDeferred<Unit>()
        val second = SessionRealtimeController(transport, store, "client-1", retryDelay = { 60_000L })
        val job2 = second.start(
            scope = scope,
            sessionId = sessionId,
            cursor = { "seq:0" },
            onEvents = { events ->
                secondEvents.addAll(events)
                if (events.any { it.sequence == 7L }) arrived.complete(Unit)
            },
            onCursorAdvanced = {},
            onSnapshotRequired = { reason ->
                secondSnapshot.complete(reason)
                // Do not let replay continue past the required snapshot.
                throw kotlinx.coroutines.CancellationException("screen reloading snapshot")
            },
            onRuntimeRefreshRequired = { _, _ -> },
            onConnectionChanged = { _, _, _, _ -> },
        )
        withTimeout(5_000L) {
            assertEquals("events.replayGap", secondSnapshot.await())
            // The first subscriber keeps its single socket and stream.
            assertEquals(1, transport.sessionTickets.get())
        }
        job1.cancel()
        job2.cancel()

        // Same server/client/session under another auth session builds a fresh connection.
        val oldSocket = transport.openSockets.getValue(sessionId)
        store.authSessionId = "auth-2"
        val third = SessionRealtimeController(transport, store, "client-1", retryDelay = { 60_000L })
        val job3 = third.start(
            scope = scope,
            sessionId = sessionId,
            cursor = { "seq:0" },
            onEvents = {}, onCursorAdvanced = {}, onSnapshotRequired = {},
            onRuntimeRefreshRequired = { _, _ -> }, onConnectionChanged = { _, _, _, _ -> },
        )
        withTimeout(5_000L) {
            while (transport.sessionTickets.get() < 2) kotlinx.coroutines.delay(5L)
            while (oldSocket.cancelled.get() == 0) kotlinx.coroutines.delay(5L)
        }
        job3.cancel()
        scope.cancel()
    }

    private class FakeStore : AuthSessionReader {
        var serverUrl = "https://example.test"
        var authSessionId = "auth-1"
        var userId = "user-1"

        override fun readAuthSessionId(): String = authSessionId
        override fun readUserId(): String = userId
        override fun readServerUrl(): String = serverUrl
        override fun readAccessToken(): String = "token-1"
    }

    private class FakeSocket(private val request: Request) : WebSocket {
        val cancelled = AtomicInteger(0)
        override fun request(): Request = request
        override fun queueSize(): Long = 0L
        override fun cancel() { cancelled.incrementAndGet() }
        override fun close(code: Int, reason: String?): Boolean = true
        override fun send(text: String): Boolean = true
        override fun send(bytes: ByteString): Boolean = true
    }

    private class FakeTransport : RealtimeTransport {
        private val lock = Any()
        private val listeners = mutableMapOf<String, WebSocketListener>()
        val sessionTickets = AtomicInteger(0)
        val openSockets = mutableMapOf<String, FakeSocket>()

        fun awaitSocket(sessionId: String) {
            val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(5)
            while (System.nanoTime() < deadline) {
                synchronized(lock) {
                    if (sessionId in listeners) return
                }
                Thread.sleep(5L)
            }
            error("socket for $sessionId was not opened")
        }

        fun serverSend(sessionId: String, text: String) {
            val listener: WebSocketListener
            val socket: FakeSocket
            synchronized(lock) {
                listener = listeners.getValue(sessionId)
                socket = openSockets.getValue(sessionId)
            }
            listener.onMessage(socket, text)
        }

        override fun createDashboardTicket(serverUrl: String, authorizationToken: String, clientId: String): RemoteWsTicket =
            throw UnsupportedOperationException()

        override fun createSessionTicket(
            serverUrl: String, authorizationToken: String, clientId: String, sessionId: String,
        ): RemoteWsTicket {
            sessionTickets.incrementAndGet()
            return RemoteWsTicket("ticket", "2099-01-01T00:00:00Z", "2026-12-15T00:00:00Z")
        }

        override fun dashboardWebSocketUrl(serverUrl: String, ticket: String): String =
            "wss://example.test/dashboard/ws?ticket=$ticket"

        override fun sessionWebSocketUrl(serverUrl: String, sessionId: String, ticket: String): String =
            "wss://example.test/sessions/$sessionId/ws?ticket=$ticket"

        override fun recoverSessionEvents(
            serverUrl: String, authorizationToken: String, sessionId: String, after: String,
        ): RemoteEventRecoveryResponse = RemoteEventRecoveryResponse(emptyList(), after, snapshotRequired = false, serverTime = null)

        override fun parseDashboardMessage(text: String): RemoteDashboardSnapshot? = null
        override fun parseSessionMessage(text: String): RemoteSessionEventEnvelope? =
            JSONObject(text).let { json ->
                RemoteSessionEventEnvelope(
                    protocolVersion = json.optString("protocolVersion", "1.1"),
                    eventId = json.getString("eventId"),
                    sequence = json.getLong("sequence"),
                    cursor = json.getString("cursor"),
                    type = json.getString("type"),
                    sessionId = json.getString("sessionId"),
                    emittedAt = null,
                    payload = RemoteSessionEventPayload(),
                )
            }

        override fun openWebSocket(url: String, listener: WebSocketListener): WebSocket {
            val sessionId = Regex("/sessions/([^/]+)/ws").find(url)?.groupValues?.get(1)
                ?: error("unexpected url: $url")
            val request = Request.Builder().url("https://example.test/ws").build()
            val socket = FakeSocket(request)
            synchronized(lock) {
                listeners[sessionId] = listener
                openSockets[sessionId] = socket
            }
            val response = Response.Builder()
                .request(request)
                .protocol(Protocol.HTTP_1_1)
                .code(101)
                .message("Switching Protocols")
                .build()
            listener.onOpen(socket, response)
            return socket
        }
    }

    private fun event(sessionId: String, sequence: Long, type: String) = JSONObject()
        .put("protocolVersion", "1.1")
        .put("eventId", "$type:$sequence")
        .put("sequence", sequence)
        .put("cursor", "seq:$sequence")
        .put("type", type)
        .put("sessionId", sessionId)
        .toString()
}
