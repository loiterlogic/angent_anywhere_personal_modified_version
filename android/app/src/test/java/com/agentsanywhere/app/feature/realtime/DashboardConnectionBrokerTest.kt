package com.agentsanywhere.app.feature.realtime

import com.agentsanywhere.app.api.RemoteDashboardFrame
import com.agentsanywhere.app.api.RemoteDashboardSnapshot
import com.agentsanywhere.app.api.RemoteEventRecoveryResponse
import com.agentsanywhere.app.api.RemoteSessionEventEnvelope
import com.agentsanywhere.app.api.RemoteSessionPageInfo
import com.agentsanywhere.app.api.RemoteWsTicket
import com.agentsanywhere.app.api.RealtimeTransport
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
import org.junit.Assert.assertEquals
import org.junit.Test
import java.util.UUID
import java.util.concurrent.atomic.AtomicInteger

class DashboardConnectionBrokerTest {
    @Test
    fun two_controllers_share_one_socket_and_late_subscriber_gets_replay() = runBlocking {
        val snapshot = RemoteDashboardSnapshot(
            devices = emptyList(),
            projects = emptyList(),
            sessions = emptyList(),
            activePage = RemoteSessionPageInfo(hasMore = false, nextCursor = null),
            archivedPage = RemoteSessionPageInfo(hasMore = false, nextCursor = null),
            serverTime = "2026-12-15T00:00:00Z",
        )
        val transport = FakeDashboardTransport(snapshot)
        val clientId = "broker-test-${UUID.randomUUID()}"
        val store = object : AuthSessionReader {
            override fun readAuthSessionId(): String = "auth-session-1"
            override fun readUserId(): String = "user-1"
            override fun readServerUrl(): String = "https://example.test"
            override fun readAccessToken(): String = "token-1"
        }
        val first = DashboardRealtimeController(
            transport, store, clientId, retryDelay = { 60_000L }, firstSnapshotTimeoutMillis = 2_000L,
        )
        val second = DashboardRealtimeController(
            transport, store, clientId, retryDelay = { 60_000L }, firstSnapshotTimeoutMillis = 2_000L,
        )
        val scope1 = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val scope2 = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        val receivedFirst = CompletableDeferred<RemoteDashboardSnapshot>()
        val receivedSecond = CompletableDeferred<RemoteDashboardSnapshot>()
        val job1 = first.start(scope1, onSnapshot = { receivedFirst.complete(it) })
        val firstSnapshot = withTimeout(3_000L) { receivedFirst.await() }
        assertEquals("2026-12-15T00:00:00Z", firstSnapshot.serverTime)
        assertEquals(1, transport.dashboardTickets.get())

        val job2 = second.start(scope2, onSnapshot = { receivedSecond.complete(it) })
        val replayed = withTimeout(3_000L) { receivedSecond.await() }
        assertEquals(firstSnapshot, replayed)
        // The second subscriber joined the already-warm connection.
        assertEquals(1, transport.dashboardTickets.get())

        job1.cancel()
        job2.cancel()
        scope1.cancel()
        scope2.cancel()
    }

    private class FakeDashboardTransport(
        private val snapshot: RemoteDashboardSnapshot,
    ) : RealtimeTransport {
        val dashboardTickets = AtomicInteger(0)

        override fun createDashboardTicket(
            serverUrl: String,
            authorizationToken: String,
            clientId: String,
        ): RemoteWsTicket {
            dashboardTickets.incrementAndGet()
            return RemoteWsTicket("ticket", "2099-01-01T00:00:00Z", "2026-12-15T00:00:00Z")
        }

        override fun createSessionTicket(
            serverUrl: String,
            authorizationToken: String,
            clientId: String,
            sessionId: String,
        ): RemoteWsTicket = throw UnsupportedOperationException()

        override fun dashboardWebSocketUrl(serverUrl: String, ticket: String): String =
            "wss://example.test/dashboard/ws?ticket=$ticket"

        override fun sessionWebSocketUrl(serverUrl: String, sessionId: String, ticket: String): String =
            "wss://example.test/sessions/$sessionId/ws?ticket=$ticket"

        override fun recoverSessionEvents(
            serverUrl: String,
            authorizationToken: String,
            sessionId: String,
            after: String,
        ): RemoteEventRecoveryResponse = throw UnsupportedOperationException()

        override fun parseDashboardMessage(text: String): RemoteDashboardSnapshot = snapshot

        override fun parseDashboardFrame(text: String): RemoteDashboardFrame =
            RemoteDashboardFrame.Snapshot(snapshot, revision = 1L)

        override fun parseSessionMessage(text: String): RemoteSessionEventEnvelope? = null

        override fun openWebSocket(url: String, listener: WebSocketListener): WebSocket {
            val request = Request.Builder().url(url).build()
            val socket = object : WebSocket {
                override fun request(): Request = request
                override fun queueSize(): Long = 0L
                override fun cancel() = Unit
                override fun close(code: Int, reason: String?): Boolean = true
                override fun send(text: String): Boolean = true
                override fun send(bytes: ByteString): Boolean = true
            }
            val response = Response.Builder()
                .request(request)
                .protocol(Protocol.HTTP_1_1)
                .code(101)
                .message("Switching Protocols")
                .build()
            listener.onOpen(socket, response)
            listener.onMessage(socket, "{}")
            return socket
        }
    }
}
