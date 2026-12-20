package com.agentary.app.feature.realtime

import android.util.Log
import com.agentary.app.api.ApiException
import com.agentary.app.api.RealtimeTransport
import com.agentary.app.api.RemoteDashboardFrame
import com.agentary.app.api.RemoteDashboardSnapshot
import com.agentary.app.api.RemoteRealtimeFrame
import com.agentary.app.api.RemoteSessionEventEnvelope
import com.agentary.app.feature.auth.AuthSessionReader
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference

/**
 * Process-wide v3 multiplexed realtime owner.
 *
 * One physical `/api/v2/realtime/v3` socket carries the dashboard channel and
 * every subscribed `session:<id>` channel. The foreground UI and the
 * notification service both subscribe through this object, so the process
 * holds at most one control WebSocket per account.
 */
internal object RealtimeV3Broker {
    private const val TAG = "RealtimeV3Broker"

    private data class Key(
        val serverUrl: String,
        val authSessionId: String,
        val clientId: String,
    )

    private class DashboardSub(
        val owner: Any,
        val scope: CoroutineScope,
        val job: Job,
        val onSnapshot: suspend (RemoteDashboardSnapshot) -> Unit,
        val onSnapshotUnavailable: suspend () -> Unit,
        val onAccessDenied: suspend (ApiException) -> Unit,
    )

    private class SessionSub(
        val owner: Any,
        val scope: CoroutineScope,
        val job: Job,
        val cursor: suspend () -> String,
        val onEvents: suspend (List<RemoteSessionEventEnvelope>) -> Unit,
        val onCursorAdvanced: suspend (String) -> Unit,
        val onSnapshotRequired: suspend (String) -> Unit,
        val onRuntimeRefreshRequired: suspend (Long, Long) -> Unit,
        val onConnectionChanged: suspend (Boolean, Boolean, Int, String?) -> Unit,
        val onAccessRevoked: suspend (Throwable) -> Unit,
    ) {
        @Volatile private var activeGeneration = 0L

        fun activate(generation: Long): Boolean = synchronized(this) {
            if (activeGeneration == generation) {
                false
            } else {
                activeGeneration = generation
                true
            }
        }
    }

    private class Active(
        val key: Key,
        val transport: RealtimeTransport,
        val sessionStore: AuthSessionReader,
        val clientId: String,
        val retryDelay: (Int) -> Long,
    ) {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val lock = Any()
        val dashboardSubs = LinkedHashMap<Any, DashboardSub>()
        val sessionSubs = LinkedHashMap<String, LinkedHashMap<Any, SessionSub>>()
        @Volatile var socket: WebSocket? = null
        @Volatile var connected = false
        @Volatile var attempt = 0
        @Volatile var connectionGeneration = 0L
        val runtimeRefreshSequence = AtomicLong(0)
        var job: Job? = null
        var reducer = DashboardFrameReducer()
        @Volatile var lastSnapshot: RemoteDashboardSnapshot? = null
        val retryNow = Channel<Unit>(Channel.CONFLATED)
    }

    private val lock = Any()
    @Volatile private var active: Active? = null

    fun subscribeDashboard(
        owner: Any,
        scope: CoroutineScope,
        transport: RealtimeTransport,
        sessionStore: AuthSessionReader,
        clientId: String,
        retryDelay: (Int) -> Long,
        onSnapshot: suspend (RemoteDashboardSnapshot) -> Unit,
        onSnapshotUnavailable: suspend () -> Unit,
        onAccessDenied: suspend (ApiException) -> Unit,
    ): Job {
        val connection = ensureActive(transport, sessionStore, clientId, retryDelay) ?: return completedJob(scope)
        val parent = scope.coroutineContext[Job]
        val job = if (parent != null) Job(parent) else Job()
        val sub = DashboardSub(owner, scope, job, onSnapshot, onSnapshotUnavailable, onAccessDenied)
        var replay: RemoteDashboardSnapshot? = null
        synchronized(connection.lock) {
            connection.dashboardSubs[owner] = sub
            replay = connection.lastSnapshot
            if (connection.connected) sendSubscribe(connection, "dashboard", null)
        }
        job.invokeOnCompletion { unsubscribeDashboard(connection, owner, job) }
        replay?.let { snapshot ->
            connection.scope.launch {
                runCatching {
                    kotlinx.coroutines.withContext(scope.coroutineContext) { onSnapshot(snapshot) }
                }
            }
        }
        return job
    }

    fun subscribeSession(
        owner: Any,
        scope: CoroutineScope,
        transport: RealtimeTransport,
        sessionStore: AuthSessionReader,
        clientId: String,
        sessionId: String,
        retryDelay: (Int) -> Long,
        cursor: suspend () -> String,
        onEvents: suspend (List<RemoteSessionEventEnvelope>) -> Unit,
        onCursorAdvanced: suspend (String) -> Unit,
        onSnapshotRequired: suspend (String) -> Unit,
        onRuntimeRefreshRequired: suspend (Long, Long) -> Unit,
        onConnectionChanged: suspend (Boolean, Boolean, Int, String?) -> Unit,
        onAccessRevoked: suspend (Throwable) -> Unit,
    ): Job {
        val connection = ensureActive(transport, sessionStore, clientId, retryDelay) ?: return completedJob(scope)
        val parent = scope.coroutineContext[Job]
        val job = if (parent != null) Job(parent) else Job()
        val sub = SessionSub(
            owner, scope, job, cursor, onEvents, onCursorAdvanced, onSnapshotRequired,
            onRuntimeRefreshRequired, onConnectionChanged, onAccessRevoked,
        )
        synchronized(connection.lock) {
            connection.sessionSubs.getOrPut(sessionId) { LinkedHashMap() }[owner] = sub
            if (connection.connected) sendSessionSubscribe(connection, sessionId)
        }
        job.invokeOnCompletion { unsubscribeSession(connection, sessionId, owner, job) }
        return job
    }

    fun requestImmediateReconnect() {
        val connection = active ?: return
        connection.socket?.cancel()
        connection.retryNow.trySend(Unit)
    }

    private fun completedJob(scope: CoroutineScope): Job {
        val parent = scope.coroutineContext[Job]
        return (if (parent != null) Job(parent) else Job()).apply { complete() }
    }

    private fun ensureActive(
        transport: RealtimeTransport,
        sessionStore: AuthSessionReader,
        clientId: String,
        retryDelay: (Int) -> Long,
    ): Active? {
        val serverUrl = sessionStore.readServerUrl()
        val authSessionId = sessionStore.readAuthSessionId().orEmpty()
        if (serverUrl.isBlank() || authSessionId.isBlank() || sessionStore.readAccessToken().isBlank()) return null
        val key = Key(serverUrl, authSessionId, clientId)
        synchronized(lock) {
            val current = active
            if (current != null && current.key == key) return current
            current?.let { cancelActive(it) }
            val created = Active(key, transport, sessionStore, clientId, retryDelay)
            active = created
            created.job = created.scope.launch { runConnection(created) }
            return created
        }
    }

    private fun cancelActive(connection: Active) {
        if (active === connection) active = null
        connection.socket?.cancel()
        connection.scope.cancel()
    }

    private suspend fun runConnection(connection: Active) {
        var lastError: String? = null
        while (connection.scope.isActive) {
            val token = connection.sessionStore.readAccessToken()
            val serverUrl = connection.sessionStore.readServerUrl()
            if (serverUrl.isBlank() || token.isBlank() ||
                connection.sessionStore.readAuthSessionId().orEmpty() != connection.key.authSessionId ||
                serverUrl != connection.key.serverUrl
            ) {
                connection.scope.cancel()
                return
            }
            val incoming = Channel<String>(64)
            val openSignal = CompletableDeferred<Boolean>()
            var socket: WebSocket? = null
            try {
                val ticket = connection.transport.createControlTicket(serverUrl, token, connection.clientId)
                val listener = object : WebSocketListener() {
                    override fun onOpen(webSocket: WebSocket, response: Response) {
                        openSignal.complete(true)
                    }

                    override fun onMessage(webSocket: WebSocket, text: String) {
                        incoming.trySend(text)
                    }

                    override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                        lastError = t.message
                        openSignal.complete(false)
                        incoming.close()
                    }

                    override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                        openSignal.complete(false)
                        incoming.close()
                    }
                }
                socket = connection.transport.openWebSocket(
                    connection.transport.controlWebSocketUrl(serverUrl, ticket.ticket, connection.clientId),
                    listener,
                )
                connection.socket = socket
                if (!openSignal.await()) error("v3 control WebSocket handshake failed")
                connection.connected = true
                connection.connectionGeneration += 1
                connection.attempt = 0
                resubscribe(connection)
                for (text in incoming) {
                    handleFrame(connection, text)
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                lastError = error.message
            } finally {
                connection.connected = false
                connection.socket = null
                socket?.cancel()
                incoming.cancel()
                notifyUnavailable(connection)
                notifyDisconnected(connection, lastError)
            }
            if (!connection.scope.isActive) break
            val retry = connection.retryDelay(connection.attempt.coerceAtMost(30))
            connection.attempt = (connection.attempt + 1).coerceAtMost(30)
            withTimeoutOrNull(retry) { connection.retryNow.receive() }
        }
    }

    private fun resubscribe(connection: Active) {
        synchronized(connection.lock) {
            if (connection.dashboardSubs.isNotEmpty()) sendSubscribe(connection, "dashboard", null)
            connection.sessionSubs.keys.toList().forEach { sessionId ->
                sendSessionSubscribe(connection, sessionId)
            }
        }
    }

    private fun sendSubscribe(connection: Active, channel: String, cursor: String?) {
        val socket = connection.socket ?: return
        val message = JSONObject()
            .put("type", "subscribe")
            .put("channel", channel)
            .put("clientId", connection.clientId)
        if (cursor != null) message.put("cursor", cursor)
        socket.send(message.toString())
    }

    private fun sendSessionSubscribe(connection: Active, sessionId: String) {
        val subscriber = synchronized(connection.lock) {
            connection.sessionSubs[sessionId]?.values?.firstOrNull()
        } ?: return
        connection.scope.launch {
            val cursor = runCatching { subscriber.cursor() }.getOrDefault("seq:0")
            sendSubscribe(connection, "session:$sessionId", cursor)
        }
    }

    private suspend fun handleFrame(connection: Active, text: String) {
        when (val frame = connection.transport.parseRealtimeFrame(text)) {
            null, RemoteRealtimeFrame.Keepalive -> Unit
            RemoteRealtimeFrame.Ready -> Unit
            is RemoteRealtimeFrame.Dashboard -> {
                val dashboardFrame = frame.frame
                if (dashboardFrame is RemoteDashboardFrame.Snapshot) {
                    connection.reducer = DashboardFrameReducer()
                }
                val snapshot = runCatching { connection.reducer.apply(dashboardFrame) }.getOrNull() ?: return
                connection.lastSnapshot = snapshot
                val subscribers = synchronized(connection.lock) { connection.dashboardSubs.values.toList() }
                subscribers.forEach { subscriber ->
                    connection.scope.launch {
                        runCatching {
                            kotlinx.coroutines.withContext(subscriber.scope.coroutineContext) {
                                subscriber.onSnapshot(snapshot)
                            }
                        }
                    }
                }
            }
            is RemoteRealtimeFrame.SessionEvent -> {
                val sessionId = frame.sessionId
                val subscribers = synchronized(connection.lock) {
                    connection.sessionSubs[sessionId]?.values?.toList().orEmpty()
                }
                if (subscribers.isEmpty()) return
                val event = frame.event
                val generation = connection.connectionGeneration
                subscribers.forEach { subscriber ->
                    connection.scope.launch {
                        runCatching {
                            kotlinx.coroutines.withContext(subscriber.scope.coroutineContext) {
                                if (subscriber.activate(generation)) {
                                    subscriber.onConnectionChanged(true, false, 0, null)
                                    refreshRuntime(connection, subscriber, generation)
                                }
                                when (event.type) {
                                    "session.subscribed" -> subscriber.onCursorAdvanced(event.cursor)
                                    "session.snapshotRequired" -> subscriber.onSnapshotRequired("events.snapshotRequired")
                                    "session.refetch_required" -> subscriber.onSnapshotRequired("session.refetch_required")
                                    "runtime.refetch_required" -> refreshRuntime(connection, subscriber, generation)
                                    else -> {
                                        subscriber.onEvents(listOf(event))
                                        subscriber.onCursorAdvanced(event.cursor)
                                    }
                                }
                            }
                        }
                    }
                }
            }
            is RemoteRealtimeFrame.ChannelError -> {
                val channel = frame.channel.orEmpty()
                if (channel.startsWith("session:")) {
                    val sessionId = channel.removePrefix("session:")
                    val subscribers = synchronized(connection.lock) {
                        connection.sessionSubs[sessionId]?.values?.toList().orEmpty()
                    }
                    subscribers.forEach { subscriber ->
                        connection.scope.launch {
                            runCatching {
                                kotlinx.coroutines.withContext(subscriber.scope.coroutineContext) {
                                    subscriber.onAccessRevoked(
                                        ApiException(frame.message, statusCode = 404, errorCode = frame.code),
                                    )
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    private suspend fun notifySessionConnection(
        subscriber: SessionSub,
        connected: Boolean,
        recovering: Boolean,
        attempt: Int,
        error: String?,
    ) {
        runCatching {
            kotlinx.coroutines.withContext(subscriber.scope.coroutineContext) {
                subscriber.onConnectionChanged(connected, recovering, attempt, error)
            }
        }
    }

    private suspend fun refreshRuntime(connection: Active, subscriber: SessionSub, connectionGeneration: Long) {
        val refreshGeneration = connection.runtimeRefreshSequence.incrementAndGet()
        subscriber.onRuntimeRefreshRequired(connectionGeneration, refreshGeneration)
    }

    private suspend fun notifyUnavailable(connection: Active) {
        val subscribers = synchronized(connection.lock) { connection.dashboardSubs.values.toList() }
        subscribers.forEach { subscriber ->
            runCatching {
                kotlinx.coroutines.withContext(subscriber.scope.coroutineContext) {
                    subscriber.onSnapshotUnavailable()
                }
            }
        }
    }

    private suspend fun notifyDisconnected(connection: Active, error: String?) {
        val subscribers = synchronized(connection.lock) {
            connection.sessionSubs.values.flatMap { it.values }
        }
        subscribers.forEach { subscriber ->
            notifySessionConnection(subscriber, false, false, connection.attempt, error)
        }
    }

    private fun unsubscribeDashboard(connection: Active, owner: Any, job: Job) {
        synchronized(connection.lock) {
            val subscriber = connection.dashboardSubs[owner] ?: return
            if (subscriber.job !== job) return
            connection.dashboardSubs.remove(owner)
            if (connection.dashboardSubs.isEmpty() && connection.sessionSubs.isEmpty()) {
                connection.socket?.send(JSONObject().put("type", "unsubscribe").put("channel", "dashboard").toString())
            }
        }
        maybeClose(connection)
    }

    private fun unsubscribeSession(connection: Active, sessionId: String, owner: Any, job: Job) {
        synchronized(connection.lock) {
            val map = connection.sessionSubs[sessionId] ?: return
            val subscriber = map[owner] ?: return
            if (subscriber.job !== job) return
            map.remove(owner)
            if (map.isEmpty()) {
                connection.sessionSubs.remove(sessionId)
                connection.socket?.send(
                    JSONObject().put("type", "unsubscribe").put("channel", "session:$sessionId").toString(),
                )
            }
        }
        maybeClose(connection)
    }

    private fun maybeClose(connection: Active) {
        synchronized(lock) {
            val empty = synchronized(connection.lock) {
                connection.dashboardSubs.isEmpty() && connection.sessionSubs.isEmpty()
            }
            if (empty && active === connection) {
                active = null
                connection.scope.cancel()
            }
        }
    }
}
