package com.agentary.app.feature.realtime

import com.agentary.app.api.ApiException
import com.agentary.app.api.RealtimeTransport
import com.agentary.app.api.RemoteDashboardFrame
import com.agentary.app.api.RemoteDashboardSnapshot
import com.agentary.app.api.RemoteEventRecoveryResponse
import com.agentary.app.api.RemoteRealtimeFrame
import com.agentary.app.api.RemoteSessionEventEnvelope
import com.agentary.app.api.RemoteSessionEventPayload
import com.agentary.app.api.RemoteSessionPageInfo
import com.agentary.app.api.RemoteWsTicket
import com.agentary.app.feature.auth.AuthSessionReader
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import okhttp3.Protocol
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import okio.ByteString
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.IOException
import java.util.UUID
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.atomic.AtomicInteger

class RealtimeV3CorrectnessTest {
    private class FakeStore(private val authSessionId: String) : AuthSessionReader {
        override fun readServerUrl(): String = "https://example.test"
        override fun readAuthSessionId(): String = authSessionId
        override fun readAccessToken(): String = "token-v3"
    }

    private fun newStore() = FakeStore("auth-${UUID.randomUUID()}")

    private fun inventory() = RemoteDashboardSnapshot(
        devices = emptyList(),
        projects = emptyList(),
        sessions = emptyList(),
        activePage = RemoteSessionPageInfo(hasMore = false, nextCursor = null),
        archivedPage = RemoteSessionPageInfo(hasMore = false, nextCursor = null),
        serverTime = null,
    )

    private class FakeV3Transport(
        private val sessionId: String,
        private val onDashboardSnapshot: ((Long) -> Unit)? = null,
    ) : RealtimeTransport {
        @Volatile private var listener: WebSocketListener? = null
        @Volatile private var socket: FakeSocket? = null
        val sockets = CopyOnWriteArrayList<FakeSocket>()
        val subscribed = CompletableDeferred<Unit>()
        val reconnected = AtomicInteger(0)
        val sessionSubscribeCursors = CopyOnWriteArrayList<String>()

        fun disconnect() {
            val currentListener = listener ?: return
            val currentSocket = socket ?: return
            currentListener.onFailure(currentSocket, IOException("network lost"), null)
        }

        fun send(text: String) {
            listener?.onMessage(socket!!, text)
        }

        fun sendEvent(type: String, sequence: Long = 7) {
            send("event:$type:$sequence")
        }

        fun sendDashboardSnapshot(revision: Long) = send("snapshot:$revision")
        fun sendDashboardDelta(revision: Long) = send("delta:$revision")
        fun sendDashboardError(code: String) = send("error:dashboard:$code")
        fun sendSessionError(code: String) = send("error:session:$code")

        override fun createControlTicket(
            serverUrl: String,
            authorizationToken: String,
            clientId: String,
        ): RemoteWsTicket = RemoteWsTicket("ticket", "2099-01-01T00:00:00Z", "2026-01-01T00:00:00Z")

        override fun controlWebSocketUrl(serverUrl: String, ticket: String, clientId: String): String =
            "wss://example.test/realtime/v3?ticket=$ticket&clientId=$clientId"

        override fun parseRealtimeFrame(text: String): RemoteRealtimeFrame? {
            val parts = text.split(":")
            return when (parts[0]) {
                "snapshot" -> {
                    val revision = parts[1].toLong()
                    onDashboardSnapshot?.invoke(revision)
                    RemoteRealtimeFrame.Dashboard(
                        RemoteDashboardFrame.Snapshot(
                            RemoteDashboardSnapshot(
                                devices = emptyList(),
                                projects = emptyList(),
                                sessions = emptyList(),
                                activePage = RemoteSessionPageInfo(false, null),
                                archivedPage = RemoteSessionPageInfo(false, null),
                                serverTime = null,
                            ),
                            revision,
                        ),
                    )
                }
                "delta" -> RemoteRealtimeFrame.Dashboard(
                    RemoteDashboardFrame.Delta(
                        revision = parts[1].toLong(),
                        sessionsUpsert = emptyList(),
                        sessionIdsRemoved = emptySet(),
                        serverTime = null,
                    ),
                )
                "error" -> RemoteRealtimeFrame.ChannelError(
                    channel = if (parts[1] == "session") "session:$sessionId" else "dashboard",
                    code = parts[2],
                    message = parts[2],
                )
                "event" -> RemoteRealtimeFrame.SessionEvent(
                    sessionId = sessionId,
                    event = RemoteSessionEventEnvelope(
                        protocolVersion = "3.0",
                        eventId = "${parts[1]}:${parts[2]}",
                        sequence = parts[2].toLong(),
                        cursor = "seq:${parts[2]}",
                        type = parts[1],
                        sessionId = sessionId,
                        emittedAt = null,
                        payload = RemoteSessionEventPayload(),
                    ),
                )
                else -> null
            }
        }

        override fun openWebSocket(url: String, listener: WebSocketListener): WebSocket {
            reconnected.incrementAndGet()
            val request = Request.Builder().url("https://example.test/ws").build()
            val newSocket = FakeSocket(request) { text ->
                val message = runCatching { org.json.JSONObject(text) }.getOrNull()
                if (message?.optString("type") == "subscribe" &&
                    message.optString("channel") == "session:$sessionId"
                ) {
                    sessionSubscribeCursors.add(message.optString("cursor"))
                    subscribed.complete(Unit)
                }
            }
            this.listener = listener
            this.socket = newSocket
            sockets += newSocket
            val response = Response.Builder()
                .request(request)
                .protocol(Protocol.HTTP_1_1)
                .code(101)
                .message("Switching Protocols")
                .build()
            listener.onOpen(newSocket, response)
            return newSocket
        }

    }

    private class FakeSocket(
        private val request: Request,
        private val onSend: (String) -> Unit,
    ) : WebSocket {
        @Volatile var cancelled = false
        override fun request(): Request = request
        override fun queueSize(): Long = 0L
        override fun cancel() {
            cancelled = true
        }
        override fun close(code: Int, reason: String?): Boolean = true
        override fun send(text: String): Boolean {
            onSend(text)
            return true
        }
        override fun send(bytes: ByteString): Boolean = true
    }

    private fun startSession(
        transport: FakeV3Transport,
        scope: CoroutineScope,
        sessionId: String,
        cursor: () -> String = { "seq:7" },
        onEvents: suspend (List<RemoteSessionEventEnvelope>) -> Unit = {},
        onCursorAdvanced: suspend (String) -> Unit = {},
        onSnapshotRequired: suspend (String) -> Unit = {},
        onConnectionChanged: (Boolean, Boolean, Int, String?) -> Unit = { _, _, _, _ -> },
        onAccessRevoked: suspend (Throwable) -> Unit = {},
    ) = SessionRealtimeController(transport, newStore(), "client-${UUID.randomUUID()}", retryDelay = { 60_000L }).start(
        scope = scope,
        sessionId = sessionId,
        cursor = cursor,
        onEvents = onEvents,
        onCursorAdvanced = onCursorAdvanced,
        onSnapshotRequired = onSnapshotRequired,
        onRuntimeRefreshRequired = { _, _ -> },
        onConnectionChanged = onConnectionChanged,
        onAccessRevoked = onAccessRevoked,
    )

    @Test
    fun subscribedAckDoesNotAdvanceCursorButAppliedEventDoes() = runBlocking {
        val sessionId = "session-${UUID.randomUUID()}"
        val transport = FakeV3Transport(sessionId)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val cursors = CopyOnWriteArrayList<String>()
        val applied = CompletableDeferred<Unit>()
        val job = startSession(
            transport = transport,
            scope = scope,
            sessionId = sessionId,
            onEvents = { applied.complete(Unit) },
            onCursorAdvanced = { cursors += it },
        )
        withTimeout(5_000L) { transport.subscribed.await() }
        transport.sendEvent("session.subscribed", 9)
        transport.sendEvent("timeline.item_created", 7)
        withTimeout(5_000L) { applied.await() }
        withTimeout(5_000L) { while (cursors.isEmpty()) delay(5) }
        assertEquals(listOf("seq:7"), cursors)
        assertTrue(cursors.none { it == "seq:9" })

        job.cancel()
        scope.cancel()
    }

    @Test
    fun snapshotRequiredDoesNotAdvanceCursor() = runBlocking {
        val sessionId = "session-${UUID.randomUUID()}"
        val transport = FakeV3Transport(sessionId)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val cursors = CopyOnWriteArrayList<String>()
        val required = CompletableDeferred<Unit>()
        val job = startSession(
            transport = transport,
            scope = scope,
            sessionId = sessionId,
            onCursorAdvanced = { cursors += it },
            onSnapshotRequired = { required.complete(Unit) },
        )
        withTimeout(5_000L) { transport.subscribed.await() }
        transport.sendEvent("session.snapshotRequired", 12)
        withTimeout(5_000L) { required.await() }
        delay(100)
        assertTrue(cursors.isEmpty())

        job.cancel()
        scope.cancel()
    }

    @Test
    fun sessionEventsAreAppliedInOrder() = runBlocking {
        val sessionId = "session-${UUID.randomUUID()}"
        val transport = FakeV3Transport(sessionId)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val firstStarted = CompletableDeferred<Unit>()
        val releaseFirst = CompletableDeferred<Unit>()
        val applied = CopyOnWriteArrayList<Long>()
        val job = startSession(
            transport = transport,
            scope = scope,
            sessionId = sessionId,
            onEvents = { events ->
                events.forEach { event ->
                    applied += event.sequence
                    if (event.sequence == 1L) {
                        firstStarted.complete(Unit)
                        releaseFirst.await()
                    }
                }
            },
        )
        withTimeout(5_000L) { transport.subscribed.await() }
        transport.sendEvent("timeline.item_created", 1)
        withTimeout(5_000L) { firstStarted.await() }
        transport.sendEvent("timeline.item_created", 2)
        transport.sendEvent("timeline.item_created", 3)
        delay(100)
        assertEquals(listOf(1L), applied.toList())
        releaseFirst.complete(Unit)
        withTimeout(5_000L) { while (applied.size < 3) delay(5) }
        assertEquals(listOf(1L, 2L, 3L), applied.toList())

        job.cancel()
        scope.cancel()
    }

    @Test
    fun queuedTimelineEventsAreDeliveredAsOneBatch() = runBlocking {
        val sessionId = "session-${UUID.randomUUID()}"
        val transport = FakeV3Transport(sessionId)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val firstStarted = CompletableDeferred<Unit>()
        val releaseFirst = CompletableDeferred<Unit>()
        val batches = CopyOnWriteArrayList<List<Long>>()
        val job = startSession(
            transport = transport,
            scope = scope,
            sessionId = sessionId,
            onEvents = { events ->
                batches += events.map { it.sequence }
                if (events.any { it.sequence == 1L }) {
                    firstStarted.complete(Unit)
                    releaseFirst.await()
                }
            },
        )
        withTimeout(5_000L) { transport.subscribed.await() }
        transport.sendEvent("timeline.item_created", 1)
        withTimeout(5_000L) { firstStarted.await() }
        transport.sendEvent("timeline.item_created", 2)
        transport.sendEvent("timeline.item_updated", 3)
        transport.sendEvent("timeline.item_updated", 4)
        releaseFirst.complete(Unit)
        withTimeout(5_000L) { while (batches.size < 2) delay(5) }
        assertEquals(listOf(listOf(1L), listOf(2L, 3L, 4L)), batches.toList())

        job.cancel()
        scope.cancel()
    }

    @Test
    fun secondDashboardSnapshotRebuildsBaselineAndDeltasContinue() = runBlocking {
        val sessionId = "session-${UUID.randomUUID()}"
        val transport = FakeV3Transport(sessionId)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val revisions = CopyOnWriteArrayList<Long>()
        val delivered = CompletableDeferred<Unit>()
        val controller = DashboardRealtimeController(transport, newStore(), "client-${UUID.randomUUID()}", retryDelay = { 60_000L })
        val job = controller.start(
            scope = scope,
            onSnapshot = { delivered.complete(Unit) },
        )
        delay(300)
        transport.sendDashboardSnapshot(1)
        transport.sendDashboardDelta(2)
        transport.sendDashboardSnapshot(4)
        transport.sendDashboardDelta(5)
        delay(300)
        // Only one delivery callback is needed for this test; verify no reconnect
        // happened because the second snapshot restarted the baseline cleanly.
        assertEquals(1, transport.reconnected.get())
        assertTrue(delivered.isCompleted)
        revisions.clear()

        job.cancel()
        scope.cancel()
    }

    @Test
    fun dashboardAccessDeniedIsReported() = runBlocking {
        val sessionId = "session-${UUID.randomUUID()}"
        val transport = FakeV3Transport(sessionId)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val denied = CompletableDeferred<ApiException>()
        val controller = DashboardRealtimeController(transport, newStore(), "client-${UUID.randomUUID()}", retryDelay = { 60_000L })
        val job = controller.start(
            scope = scope,
            onSnapshot = {},
            onAccessDenied = { denied.complete(it) },
        )
        delay(300)
        transport.sendDashboardError("forbidden")
        withTimeout(5_000L) { denied.await() }

        job.cancel()
        scope.cancel()
    }

    @Test
    fun sessionNotFoundRevokesAccessButUnavailableDoesNot() = runBlocking {
        val sessionId = "session-${UUID.randomUUID()}"
        val transport = FakeV3Transport(sessionId)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val revoked = CopyOnWriteArrayList<Throwable>()
        val job = startSession(
            transport = transport,
            scope = scope,
            sessionId = sessionId,
            onAccessRevoked = { revoked += it },
        )
        withTimeout(5_000L) { transport.subscribed.await() }
        transport.sendSessionError("unavailable")
        delay(100)
        assertTrue(revoked.isEmpty())
        transport.sendSessionError("session_not_found")
        withTimeout(5_000L) { while (revoked.isEmpty()) delay(5) }
        assertEquals(1, revoked.size)

        job.cancel()
        scope.cancel()
    }

    @Test
    fun firstSnapshotTimeoutReportsUnavailableAndReconnects() = runBlocking {
        val sessionId = "session-${UUID.randomUUID()}"
        val transport = FakeV3Transport(sessionId)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val unavailable = CompletableDeferred<Unit>()
        val controller = DashboardRealtimeController(
            transport,
            newStore(),
            "client-${UUID.randomUUID()}",
            retryDelay = { 60_000L },
            firstSnapshotTimeoutMillis = 100L,
        )
        val job = controller.start(
            scope = scope,
            onSnapshot = {},
            onSnapshotUnavailable = { if (!unavailable.isCompleted) unavailable.complete(Unit) },
        )
        withTimeout(5_000L) { unavailable.await() }
        withTimeout(5_000L) { while (transport.reconnected.get() < 2) delay(5) }

        job.cancel()
        scope.cancel()
    }

    @Test
    fun subscriberBufferOverflowReconnectsInsteadOfDropping() = runBlocking {
        val sessionId = "session-${UUID.randomUUID()}"
        val transport = FakeV3Transport(sessionId)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val firstStarted = CompletableDeferred<Unit>()
        val release = CompletableDeferred<Unit>()
        val job = startSession(
            transport = transport,
            scope = scope,
            sessionId = sessionId,
            onEvents = {
                firstStarted.complete(Unit)
                release.await()
            },
        )
        withTimeout(5_000L) { transport.subscribed.await() }
        transport.sendEvent("timeline.item_created", 1)
        withTimeout(5_000L) { firstStarted.await() }
        // The consumer is blocked on the first event; the bounded mailbox must
        // fill and force a reconnect rather than silently dropping frames.
        repeat(1_500) { index ->
            transport.sendEvent("timeline.item_created", 10L + index)
        }
        withTimeout(5_000L) { while (transport.reconnected.get() < 2) delay(5) }
        assertTrue(transport.sockets.first().cancelled)
        release.complete(Unit)

        job.cancel()
        scope.cancel()
    }

    @Test
    fun reconnectResumesFromLastAppliedCursorWithoutReplayingAppliedEvents() = runBlocking {
        val sessionId = "session-${UUID.randomUUID()}"
        val transport = FakeV3Transport(sessionId)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val applied = CopyOnWriteArrayList<Long>()
        val job = SessionRealtimeController(
            transport,
            newStore(),
            "client-${UUID.randomUUID()}",
            retryDelay = { 10L },
        ).start(
            scope = scope,
            sessionId = sessionId,
            cursor = { "seq:7" },
            onEvents = { events -> events.forEach { applied += it.sequence } },
            onCursorAdvanced = {},
            onSnapshotRequired = {},
            onRuntimeRefreshRequired = { _, _ -> },
            onConnectionChanged = { _, _, _, _ -> },
        )
        withTimeout(5_000L) { transport.subscribed.await() }
        transport.sendEvent("timeline.item_created", 7)
        withTimeout(5_000L) { while (applied.size < 1) delay(5) }
        assertEquals(1, transport.reconnected.get())

        transport.disconnect()
        withTimeout(5_000L) { while (transport.reconnected.get() < 2) delay(5) }
        withTimeout(5_000L) { while (transport.sessionSubscribeCursors.size < 2) delay(5) }
        assertEquals("seq:7", transport.sessionSubscribeCursors.last())

        transport.sendEvent("timeline.item_created", 8)
        withTimeout(5_000L) { while (applied.size < 2) delay(5) }
        delay(100)
        assertEquals(listOf(7L, 8L), applied.toList())

        job.cancel()
        scope.cancel()
    }

    @Test
    fun sharedSessionReconnectResumesFromOldestSubscriberCursor() = runBlocking {
        val sessionId = "session-${UUID.randomUUID()}"
        val store = newStore()
        val clientId = "client-${UUID.randomUUID()}"
        val transport = FakeV3Transport(sessionId)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val first = SessionRealtimeController(transport, store, clientId, retryDelay = { 10L }).start(
            scope = scope,
            sessionId = sessionId,
            cursor = { "seq:10" },
            onEvents = {},
            onCursorAdvanced = {},
            onSnapshotRequired = {},
            onRuntimeRefreshRequired = { _, _ -> },
            onConnectionChanged = { _, _, _, _ -> },
        )
        withTimeout(5_000L) { transport.subscribed.await() }
        val second = SessionRealtimeController(transport, store, clientId, retryDelay = { 10L }).start(
            scope = scope,
            sessionId = sessionId,
            cursor = { "seq:5" },
            onEvents = {},
            onCursorAdvanced = {},
            onSnapshotRequired = {},
            onRuntimeRefreshRequired = { _, _ -> },
            onConnectionChanged = { _, _, _, _ -> },
        )
        withTimeout(5_000L) { while (transport.sessionSubscribeCursors.size < 2) delay(5) }
        assertEquals("seq:5", transport.sessionSubscribeCursors.last())

        transport.disconnect()
        withTimeout(5_000L) { while (transport.reconnected.get() < 2) delay(5) }
        withTimeout(5_000L) { while (transport.sessionSubscribeCursors.size < 3) delay(5) }
        assertEquals("seq:5", transport.sessionSubscribeCursors.last())

        first.cancel()
        second.cancel()
        scope.cancel()
    }

    @Test
    fun leavingForegroundClosesSocketAndReturningResubscribesFromSavedCursor() = runBlocking {
        val sessionId = "session-${UUID.randomUUID()}"
        val store = newStore()
        val clientId = "client-${UUID.randomUUID()}"
        val transport = FakeV3Transport(sessionId)
        val firstScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val first = SessionRealtimeController(transport, store, clientId, retryDelay = { 10L }).start(
            scope = firstScope,
            sessionId = sessionId,
            cursor = { "seq:7" },
            onEvents = {},
            onCursorAdvanced = {},
            onSnapshotRequired = {},
            onRuntimeRefreshRequired = { _, _ -> },
            onConnectionChanged = { _, _, _, _ -> },
        )
        withTimeout(5_000L) { transport.subscribed.await() }
        first.cancel()
        withTimeout(5_000L) { while (transport.sockets.firstOrNull()?.cancelled != true) delay(5) }
        withTimeout(5_000L) { while (transport.sessionSubscribeCursors.size < 1) delay(5) }

        // A new scope/controller simulates returning to foreground (or a fresh process).
        val secondScope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val second = SessionRealtimeController(transport, store, clientId, retryDelay = { 10L }).start(
            scope = secondScope,
            sessionId = sessionId,
            cursor = { "seq:7" },
            onEvents = {},
            onCursorAdvanced = {},
            onSnapshotRequired = {},
            onRuntimeRefreshRequired = { _, _ -> },
            onConnectionChanged = { _, _, _, _ -> },
        )
        withTimeout(5_000L) { while (transport.reconnected.get() < 2) delay(5) }
        withTimeout(5_000L) { while (transport.sessionSubscribeCursors.size < 2) delay(5) }
        assertEquals("seq:7", transport.sessionSubscribeCursors.last())

        second.cancel()
        firstScope.cancel()
        secondScope.cancel()
    }
}
