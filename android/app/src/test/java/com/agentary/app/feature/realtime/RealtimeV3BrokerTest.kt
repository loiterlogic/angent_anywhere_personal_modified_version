package com.agentary.app.feature.realtime

import com.agentary.app.api.RealtimeTransport
import com.agentary.app.api.RemoteDashboardSnapshot
import com.agentary.app.api.RemoteEventRecoveryResponse
import com.agentary.app.api.RemoteRealtimeFrame
import com.agentary.app.api.RemoteWsTicket
import com.agentary.app.api.SessionsApi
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
import org.json.JSONObject
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.UUID
import java.util.concurrent.CopyOnWriteArrayList

class RealtimeV3BrokerTest {
    @Test
    fun v3SubscriptionMarksConnectionReadyAndRefreshesRuntime() = runBlocking {
        val store = FakeStore()
        val sessionId = "session-${UUID.randomUUID()}"
        val transport = FakeV3Transport(sessionId)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val connected = CompletableDeferred<Unit>()
        val refreshes = CopyOnWriteArrayList<Pair<Long, Long>>()
        val controller = SessionRealtimeController(transport, store, "client-v3", retryDelay = { 60_000L })
        val job = controller.start(
            scope = scope,
            sessionId = sessionId,
            cursor = { "seq:7" },
            onEvents = {},
            onCursorAdvanced = {},
            onSnapshotRequired = {},
            onRuntimeRefreshRequired = { connection, refresh -> refreshes.add(connection to refresh) },
            onConnectionChanged = { connectedNow, _, _, _ -> if (connectedNow) connected.complete(Unit) },
        )
        withTimeout(5_000L) { transport.awaitSubscribe() }
        transport.serverSendEvent("session.subscribed")
        withTimeout(5_000L) { connected.await() }
        withTimeout(5_000L) { while (refreshes.isEmpty()) delay(5L) }

        transport.serverSendEvent("runtime.refetch_required")
        withTimeout(5_000L) { while (refreshes.size < 2) delay(5L) }
        assertTrue(refreshes[1].second > refreshes[0].second)

        job.cancel()
        scope.cancel()
    }

    @Test
    fun v3RecoveredEventWithoutSubscribedAckStillMarksConnectionReady() = runBlocking {
        val store = FakeStore()
        val sessionId = "session-${UUID.randomUUID()}"
        val transport = FakeV3Transport(sessionId)
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val connected = CompletableDeferred<Unit>()
        val refreshed = CompletableDeferred<Unit>()
        val controller = SessionRealtimeController(transport, store, "client-v3", retryDelay = { 60_000L })
        val job = controller.start(
            scope = scope,
            sessionId = sessionId,
            cursor = { "seq:7" },
            onEvents = {},
            onCursorAdvanced = {},
            onSnapshotRequired = {},
            onRuntimeRefreshRequired = { _, _ -> refreshed.complete(Unit) },
            onConnectionChanged = { connectedNow, _, _, _ -> if (connectedNow) connected.complete(Unit) },
        )
        withTimeout(5_000L) { transport.awaitSubscribe() }
        transport.serverSendEvent("session.meta.updated")
        withTimeout(5_000L) { connected.await() }
        withTimeout(5_000L) { refreshed.await() }

        job.cancel()
        scope.cancel()
    }

    private class FakeStore : AuthSessionReader {
        override fun readServerUrl(): String = "https://example.test"
        override fun readAuthSessionId(): String = "auth-v3"
        override fun readAccessToken(): String = "token-v3"
    }

    private class FakeV3Transport(private val sessionId: String) : RealtimeTransport {
        private val subscribed = CompletableDeferred<Unit>()
        @Volatile private var listener: WebSocketListener? = null
        @Volatile private var socket: FakeSocket? = null

        suspend fun awaitSubscribe() {
            subscribed.await()
        }

        fun serverSendEvent(type: String) {
            val payload = JSONObject()
                .put("protocolVersion", "3.0")
                .put("eventId", "$type:7")
                .put("sequence", 7)
                .put("cursor", "seq:7")
                .put("type", type)
                .put("sessionId", sessionId)
                .put("emittedAt", "2026-01-01T00:00:00Z")
                .put("payload", JSONObject())
            val frame = JSONObject()
                .put("type", "event")
                .put("channel", "session:$sessionId")
                .put("payload", payload)
            listener?.onMessage(socket!!, frame.toString())
        }

        override val supportsRealtimeV3: Boolean = true

        override fun createControlTicket(
            serverUrl: String,
            authorizationToken: String,
            clientId: String,
        ): RemoteWsTicket = RemoteWsTicket("ticket", "2099-01-01T00:00:00Z", "2026-01-01T00:00:00Z")

        override fun controlWebSocketUrl(serverUrl: String, ticket: String, clientId: String): String =
            "wss://example.test/realtime/v3?ticket=$ticket&clientId=$clientId"

        override fun parseRealtimeFrame(text: String): RemoteRealtimeFrame? {
            val message = runCatching { JSONObject(text) }.getOrNull() ?: return null
            return when (message.optString("type")) {
                "realtime.ready" -> RemoteRealtimeFrame.Ready
                "event" -> {
                    val channel = message.optString("channel")
                    val payload = message.optJSONObject("payload") ?: return null
                    RemoteRealtimeFrame.SessionEvent(
                        channel.removePrefix("session:"),
                        SessionsApi().parseSessionEvent(payload),
                    )
                }
                else -> null
            }
        }

        override fun openWebSocket(url: String, listener: WebSocketListener): WebSocket {
            val request = Request.Builder().url("https://example.test/ws").build()
            val socket = FakeSocket(request) { text ->
                val message = runCatching { JSONObject(text) }.getOrNull()
                if (message?.optString("type") == "subscribe" &&
                    message.optString("channel") == "session:$sessionId"
                ) {
                    subscribed.complete(Unit)
                }
            }
            this.listener = listener
            this.socket = socket
            val response = Response.Builder()
                .request(request)
                .protocol(Protocol.HTTP_1_1)
                .code(101)
                .message("Switching Protocols")
                .build()
            listener.onOpen(socket, response)
            return socket
        }

        override fun createDashboardTicket(
            serverUrl: String,
            authorizationToken: String,
            clientId: String,
        ): RemoteWsTicket = throw UnsupportedOperationException()

        override fun createSessionTicket(
            serverUrl: String,
            authorizationToken: String,
            clientId: String,
            sessionId: String,
        ): RemoteWsTicket = throw UnsupportedOperationException()

        override fun dashboardWebSocketUrl(serverUrl: String, ticket: String): String =
            throw UnsupportedOperationException()

        override fun sessionWebSocketUrl(serverUrl: String, sessionId: String, ticket: String): String =
            throw UnsupportedOperationException()

        override fun recoverSessionEvents(
            serverUrl: String,
            authorizationToken: String,
            sessionId: String,
            after: String,
        ): RemoteEventRecoveryResponse = throw UnsupportedOperationException()

        override fun parseDashboardMessage(text: String): RemoteDashboardSnapshot? = null
        override fun parseSessionMessage(text: String) = null
    }

    private class FakeSocket(
        private val request: Request,
        private val onSend: (String) -> Unit,
    ) : WebSocket {
        override fun request(): Request = request
        override fun queueSize(): Long = 0L
        override fun cancel() = Unit
        override fun close(code: Int, reason: String?): Boolean = true
        override fun send(text: String): Boolean {
            onSend(text)
            return true
        }
        override fun send(bytes: ByteString): Boolean = true
    }
}
