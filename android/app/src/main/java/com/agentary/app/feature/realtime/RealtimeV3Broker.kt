package com.agentary.app.feature.realtime

import android.util.Log
import com.agentary.app.api.ApiException
import com.agentary.app.api.RealtimeTransport
import com.agentary.app.api.RemoteDashboardFrame
import com.agentary.app.api.RemoteDashboardSnapshot
import com.agentary.app.api.RemoteRealtimeFrame
import com.agentary.app.api.RemoteSessionEventEnvelope
import com.agentary.app.api.eventCursorSequence
import com.agentary.app.feature.auth.AuthSessionReader
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONObject
import java.util.concurrent.atomic.AtomicLong

/**
 * Process-wide v3 multiplexed realtime owner.
 *
 * One physical `/api/v2/realtime/v3` socket carries the dashboard channel and
 * every subscribed `session:<id>` channel. The foreground UI and the
 * notification service both subscribe through this object, so the process
 * holds at most one control WebSocket per account.
 *
 * Frames are delivered through one ordered queue per subscriber: dashboard
 * frames stay ordered with respect to each other, and a session's events stay
 * ordered while different sessions can be applied concurrently. Overflow is
 * never silent; it tears the socket down so the next connection resumes from
 * the last applied cursor.
 */
internal object RealtimeV3Broker {
    private const val TAG = "RealtimeV3Broker"
    private const val INCOMING_CAPACITY = 64
    private const val DASHBOARD_DELIVERY_CAPACITY = 64
    private const val SESSION_DELIVERY_CAPACITY = 1024
    private const val MAX_SESSION_EVENT_BATCH = 256

    private val ACCESS_DENIED_CODES = setOf("unauthorized", "forbidden", "access_denied")

    private fun warn(message: String, error: Throwable? = null) {
        runCatching {
            if (error != null) Log.w(TAG, message, error) else Log.w(TAG, message)
        }
    }

    private data class Key(
        val serverUrl: String,
        val authSessionId: String,
        val clientId: String,
    )

    private class DashboardSub(
        val owner: Any,
        val scope: CoroutineScope,
        val job: Job,
        val firstSnapshotTimeoutMillis: Long,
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
        @Volatile var pendingSnapshotReason: String? = null

        fun activate(generation: Long): Boolean = synchronized(this) {
            if (activeGeneration == generation) {
                false
            } else {
                activeGeneration = generation
                true
            }
        }
    }

    private sealed interface DashboardDelivery {
        data class Snapshot(val snapshot: RemoteDashboardSnapshot) : DashboardDelivery
        data class AccessDenied(val error: ApiException) : DashboardDelivery
    }

    private sealed interface SessionDelivery {
        data class Event(
            val generation: Long,
            val event: RemoteSessionEventEnvelope,
        ) : SessionDelivery

        data class AccessRevoked(val error: Throwable) : SessionDelivery
    }

    private class DashboardConsumer(
        val sub: DashboardSub,
        val channel: Channel<DashboardDelivery>,
        val job: Job,
    )

    private class SessionConsumer(
        val sub: SessionSub,
        val channel: Channel<SessionDelivery>,
        val job: Job,
    )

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
        val dashboardConsumers = HashMap<Any, DashboardConsumer>()
        val sessionConsumers = HashMap<String, HashMap<Any, SessionConsumer>>()
        @Volatile var socket: WebSocket? = null
        @Volatile var incoming: Channel<String>? = null
        @Volatile var connected = false
        @Volatile var attempt = 0
        @Volatile var connectionGeneration = 0L
        @Volatile var snapshotGeneration = -1L
        val runtimeRefreshSequence = AtomicLong(0)
        var job: Job? = null
        @Volatile var started = false
        var snapshotTimeoutJob: Job? = null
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
        firstSnapshotTimeoutMillis: Long = 2_500L,
        onSnapshot: suspend (RemoteDashboardSnapshot) -> Unit,
        onSnapshotUnavailable: suspend () -> Unit,
        onAccessDenied: suspend (ApiException) -> Unit,
    ): Job {
        val connection = ensureActive(transport, sessionStore, clientId, retryDelay) ?: return completedJob(scope)
        val parent = scope.coroutineContext[Job]
        val job = if (parent != null) Job(parent) else Job()
        val sub = DashboardSub(
            owner, scope, job, firstSnapshotTimeoutMillis, onSnapshot, onSnapshotUnavailable, onAccessDenied,
        )
        synchronized(connection.lock) {
            connection.dashboardSubs.put(owner, sub)?.let { previous ->
                if (previous.job !== job) {
                    previous.job.cancel()
                    connection.dashboardConsumers.remove(owner)?.let {
                        it.channel.close()
                        it.job.cancel()
                    }
                }
            }
            if (connection.connected) {
                ensureDashboardConsumerLocked(connection, sub)
                sendSubscribe(connection, "dashboard", null)
            }
            connection.lastSnapshot?.let { snapshot ->
                val consumer = connection.dashboardConsumers[owner]
                // A replay is always a complete inventory: only frames delivered
                // live after the subscriber's baseline may be applied as deltas.
                val replay = snapshot.copy(
                    changedSessions = emptyList(),
                    removedSessionIds = emptySet(),
                    incremental = false,
                )
                if (consumer == null || consumer.channel.trySend(DashboardDelivery.Snapshot(replay)).isFailure) {
                    requestReconnect(connection)
                }
            }
        }
        job.invokeOnCompletion { unsubscribeDashboard(connection, owner, job) }
        startIfNeeded(connection)
        if (connection.connected) maybeScheduleDashboardSnapshotTimeout(connection)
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
            val sessionMap = connection.sessionSubs.getOrPut(sessionId) { LinkedHashMap() }
            sessionMap.put(owner, sub)?.let { previous ->
                if (previous.job !== job) {
                    previous.job.cancel()
                    connection.sessionConsumers[sessionId]?.remove(owner)?.let {
                        it.channel.close()
                        it.job.cancel()
                    }
                }
            }
            if (connection.connected) {
                ensureSessionConsumerLocked(connection, sessionId, sub)
                sendSessionSubscribe(connection, sessionId)
            }
        }
        job.invokeOnCompletion { unsubscribeSession(connection, sessionId, owner, job) }
        startIfNeeded(connection)
        return job
    }

    fun requestImmediateReconnect() {
        val connection = active ?: return
        requestReconnect(connection)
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
            return created
        }
    }

    private fun startIfNeeded(connection: Active) {
        synchronized(lock) {
            if (connection.started || active !== connection) return
            connection.started = true
            connection.job = connection.scope.launch { runConnection(connection) }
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
            val incoming = Channel<String>(INCOMING_CAPACITY)
            connection.incoming = incoming
            val openSignal = CompletableDeferred<Boolean>()
            var socket: WebSocket? = null
            try {
                val ticket = connection.transport.createControlTicket(serverUrl, token, connection.clientId)
                val listener = object : WebSocketListener() {
                    override fun onOpen(webSocket: WebSocket, response: Response) {
                        openSignal.complete(true)
                    }

                    override fun onMessage(webSocket: WebSocket, text: String) {
                        if (incoming.trySend(text).isFailure) {
                            warn("v3 control frame buffer overflow; reconnecting")
                            requestReconnect(connection)
                        }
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
                connection.snapshotGeneration = -1L
                connection.lastSnapshot = null
                ensureConsumers(connection)
                resubscribe(connection)
                maybeScheduleDashboardSnapshotTimeout(connection)
                for (text in incoming) {
                    handleFrame(connection, text)
                }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                lastError = error.message
                if (error is ApiException && error.statusCode in setOf(401, 403)) {
                    notifyAccessFailure(connection, error)
                }
            } finally {
                connection.connected = false
                connection.socket = null
                if (connection.incoming === incoming) connection.incoming = null
                connection.snapshotGeneration = -1L
                connection.lastSnapshot = null
                connection.snapshotTimeoutJob?.cancel()
                connection.snapshotTimeoutJob = null
                cancelConsumers(connection)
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

    private fun requestReconnect(connection: Active) {
        connection.socket?.cancel()
        connection.incoming?.close()
        connection.retryNow.trySend(Unit)
    }

    private fun ensureConsumers(connection: Active) {
        synchronized(connection.lock) {
            connection.dashboardSubs.values.forEach { sub ->
                ensureDashboardConsumerLocked(connection, sub)
            }
            connection.sessionSubs.forEach { (sessionId, subs) ->
                subs.values.forEach { sub ->
                    ensureSessionConsumerLocked(connection, sessionId, sub)
                }
            }
        }
    }

    private fun ensureDashboardConsumerLocked(connection: Active, sub: DashboardSub): DashboardConsumer {
        connection.dashboardConsumers[sub.owner]?.let { return it }
        val channel = Channel<DashboardDelivery>(DASHBOARD_DELIVERY_CAPACITY)
        val job = connection.scope.launch(start = CoroutineStart.LAZY) {
            for (delivery in channel) {
                if (!sub.job.isActive) break
                try {
                    kotlinx.coroutines.withContext(sub.scope.coroutineContext) {
                        when (delivery) {
                            is DashboardDelivery.Snapshot -> sub.onSnapshot(delivery.snapshot)
                            is DashboardDelivery.AccessDenied -> {
                                sub.onAccessDenied(delivery.error)
                                sub.job.cancel()
                            }
                        }
                    }
                    if (!sub.job.isActive) break
                } catch (cancelled: CancellationException) {
                    if (!sub.job.isActive || !connection.scope.isActive) break
                    // The callback declined this frame; keep the ordered queue alive.
                } catch (error: Throwable) {
                    warn("v3 dashboard delivery failed; reconnecting", error)
                    requestReconnect(connection)
                    break
                }
            }
        }
        val consumer = DashboardConsumer(sub, channel, job)
        connection.dashboardConsumers[sub.owner] = consumer
        job.start()
        return consumer
    }

    private fun ensureSessionConsumerLocked(
        connection: Active,
        sessionId: String,
        sub: SessionSub,
    ): SessionConsumer {
        val consumers = connection.sessionConsumers.getOrPut(sessionId) { HashMap() }
        consumers[sub.owner]?.let { return it }
        val channel = Channel<SessionDelivery>(SESSION_DELIVERY_CAPACITY)
        val job = connection.scope.launch(start = CoroutineStart.LAZY) {
            val pending = java.util.concurrent.atomic.AtomicReference<SessionDelivery?>(null)
            while (sub.job.isActive) {
                val delivery = pending.getAndSet(null)
                    ?: channel.receiveCatching().getOrNull()
                    ?: break
                try {
                    kotlinx.coroutines.withContext(sub.scope.coroutineContext) {
                        when (delivery) {
                            is SessionDelivery.Event -> {
                                if (sub.activate(delivery.generation)) {
                                    // A failed snapshot request is retained across reconnects even
                                    // when live events move the cursor in between; otherwise the
                                    // gap that required the snapshot would be skipped.
                                    sub.pendingSnapshotReason?.let { reason ->
                                        sub.onSnapshotRequired(reason)
                                        sub.pendingSnapshotReason = null
                                    }
                                    sub.onConnectionChanged(true, false, 0, null)
                                    refreshRuntime(connection, sub, delivery.generation)
                                }
                                // Hand queued timeline pushes to the reducer together: the
                                // reducer already merges one batch into one state update.
                                val events = ArrayList<RemoteSessionEventEnvelope>(MAX_SESSION_EVENT_BATCH)
                                events += delivery.event
                                while (events.size < MAX_SESSION_EVENT_BATCH) {
                                    val next = channel.tryReceive().getOrNull() ?: break
                                    if (next is SessionDelivery.Event && next.generation == delivery.generation) {
                                        events += next.event
                                    } else {
                                        pending.set(next)
                                        break
                                    }
                                }
                                handleSessionEvents(connection, sub, events)
                            }
                            is SessionDelivery.AccessRevoked -> {
                                sub.onAccessRevoked(delivery.error)
                                sub.job.cancel()
                            }
                        }
                    }
                } catch (cancelled: CancellationException) {
                    if (!sub.job.isActive || !connection.scope.isActive) break
                    // The subscriber declined this frame (for example, its
                    // visit ended). Do not advance its cursor past it; the
                    // next subscription resumes from the last applied cursor.
                } catch (error: Throwable) {
                    warn("v3 session delivery failed; reconnecting", error)
                    requestReconnect(connection)
                    break
                }
            }
        }
        val consumer = SessionConsumer(sub, channel, job)
        consumers[sub.owner] = consumer
        job.start()
        return consumer
    }

    private suspend fun handleSessionEvents(
        connection: Active,
        subscriber: SessionSub,
        events: List<RemoteSessionEventEnvelope>,
    ) {
        var index = 0
        while (index < events.size) {
            val event = events[index]
            if (!isBatchableSessionEvent(event.type)) {
                handleSessionEvent(connection, subscriber, event)
                index += 1
                continue
            }
            var end = index + 1
            while (end < events.size && isBatchableSessionEvent(events[end].type)) end += 1
            val batch = if (index == 0 && end == events.size) events else events.subList(index, end)
            subscriber.onEvents(batch)
            subscriber.onCursorAdvanced(batch.last().cursor)
            connection.attempt = 0
            index = end
        }
    }

    private fun isBatchableSessionEvent(type: String): Boolean =
        type != "session.subscribed" &&
            type != "session.snapshotRequired" &&
            type != "session.refetch_required" &&
            type != "runtime.refetch_required"

    private suspend fun requestSessionSnapshot(subscriber: SessionSub, reason: String) {
        subscriber.pendingSnapshotReason = reason
        subscriber.onSnapshotRequired(reason)
        subscriber.pendingSnapshotReason = null
    }

    private suspend fun handleSessionEvent(
        connection: Active,
        subscriber: SessionSub,
        event: RemoteSessionEventEnvelope,
    ) {
        when (event.type) {
            "session.subscribed" -> {
                // The server head is an acknowledgement, not an applied history cursor.
                connection.attempt = 0
            }
            "session.snapshotRequired" -> requestSessionSnapshot(subscriber, "events.snapshotRequired")
            "session.refetch_required" -> requestSessionSnapshot(subscriber, "session.refetch_required")
            "runtime.refetch_required" -> refreshRuntime(connection, subscriber, connection.connectionGeneration)
            else -> {
                subscriber.onEvents(listOf(event))
                subscriber.onCursorAdvanced(event.cursor)
                connection.attempt = 0
            }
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
        val subscribers = synchronized(connection.lock) {
            connection.sessionSubs[sessionId]?.values?.toList()
        } ?: return
        connection.scope.launch {
            // Every subscriber shares the channel replay, so resume from the
            // oldest cursor; the others de-duplicate already-applied events.
            val cursors = subscribers.mapNotNull { subscriber ->
                runCatching { subscriber.cursor() }.getOrNull()
            }
            val cursor = cursors.minByOrNull { eventCursorSequence(it) ?: 0L } ?: "seq:0"
            val stillSubscribed = synchronized(connection.lock) {
                connection.sessionSubs[sessionId]?.values?.any { it.job.isActive } == true
            }
            if (stillSubscribed) sendSubscribe(connection, "session:$sessionId", cursor)
        }
    }

    private suspend fun handleFrame(connection: Active, text: String) {
        val frame = connection.transport.parseRealtimeFrame(text)
        if (frame == null) {
            warn("v3 frame could not be parsed; reconnecting")
            requestReconnect(connection)
            return
        }
        when (frame) {
            RemoteRealtimeFrame.Keepalive -> Unit
            RemoteRealtimeFrame.Ready -> Unit
            is RemoteRealtimeFrame.Dashboard -> handleDashboardFrame(connection, frame.frame)
            is RemoteRealtimeFrame.SessionEvent -> handleSessionFrame(connection, frame)
            is RemoteRealtimeFrame.ChannelError -> handleChannelError(connection, frame)
        }
    }

    private suspend fun handleDashboardFrame(connection: Active, frame: RemoteDashboardFrame) {
        val snapshot = try {
            if (frame is RemoteDashboardFrame.Snapshot) {
                connection.reducer = DashboardFrameReducer()
            }
            connection.reducer.apply(frame) ?: error("dashboard reducer returned no snapshot")
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Throwable) {
            warn("v3 dashboard frame rejected; reconnecting", error)
            requestReconnect(connection)
            return
        }
        connection.lastSnapshot = snapshot
        connection.snapshotGeneration = connection.connectionGeneration
        connection.attempt = 0
        connection.snapshotTimeoutJob?.cancel()
        connection.snapshotTimeoutJob = null
        var overflow = false
        synchronized(connection.lock) {
            // lastSnapshot replay may have already delivered this frame; skip
            // exact duplicates queued for a just-subscribed dashboard.
            connection.dashboardSubs.values.forEach { subscriber ->
                val consumer = connection.dashboardConsumers[subscriber.owner] ?: return@forEach
                if (consumer.channel.trySend(DashboardDelivery.Snapshot(snapshot)).isFailure) {
                    overflow = true
                }
            }
        }
        if (overflow) {
            warn("v3 dashboard subscriber buffer overflow; reconnecting")
            requestReconnect(connection)
        }
    }

    private fun handleSessionFrame(connection: Active, frame: RemoteRealtimeFrame.SessionEvent) {
        val sessionId = frame.sessionId
        val generation = connection.connectionGeneration
        var overflow = false
        synchronized(connection.lock) {
            val subscribers = connection.sessionSubs[sessionId]?.values ?: return
            val consumers = connection.sessionConsumers[sessionId] ?: return
            subscribers.forEach { subscriber ->
                val consumer = consumers[subscriber.owner] ?: return@forEach
                if (consumer.channel.trySend(SessionDelivery.Event(generation, frame.event)).isFailure) {
                    overflow = true
                }
            }
        }
        if (overflow) {
            warn("v3 session subscriber buffer overflow; reconnecting")
            requestReconnect(connection)
        }
    }

    private suspend fun handleChannelError(connection: Active, frame: RemoteRealtimeFrame.ChannelError) {
        val channel = frame.channel.orEmpty()
        when {
            channel == "dashboard" || channel.isEmpty() -> {
                if (frame.code in ACCESS_DENIED_CODES) {
                    val error = ApiException(frame.message, statusCode = 403, errorCode = frame.code)
                    val subscribers = synchronized(connection.lock) {
                        connection.dashboardSubs.values.toList()
                    }
                    subscribers.forEach { subscriber ->
                        synchronized(connection.lock) {
                            connection.dashboardConsumers[subscriber.owner]
                                ?.channel?.trySend(DashboardDelivery.AccessDenied(error))
                        }
                    }
                } else {
                    requestReconnect(connection)
                }
            }
            channel.startsWith("session:") -> {
                val sessionId = channel.removePrefix("session:")
                if (frame.code == "session_not_found") {
                    val error = ApiException(frame.message, statusCode = 404, errorCode = frame.code)
                    synchronized(connection.lock) {
                        connection.sessionSubs[sessionId]?.values?.forEach { subscriber ->
                            connection.sessionConsumers[sessionId]?.get(subscriber.owner)
                                ?.channel?.trySend(SessionDelivery.AccessRevoked(error))
                        }
                    }
                } else {
                    requestReconnect(connection)
                }
            }
            else -> requestReconnect(connection)
        }
    }

    private fun maybeScheduleDashboardSnapshotTimeout(connection: Active) {
        val job: Job
        val timeoutMillis: Long
        synchronized(connection.lock) {
            if (!connection.connected || connection.dashboardSubs.isEmpty()) return
            val generation = connection.connectionGeneration
            if (connection.snapshotGeneration == generation) return
            timeoutMillis = connection.dashboardSubs.values.minOf { it.firstSnapshotTimeoutMillis }
            if (timeoutMillis <= 0L) return
            connection.snapshotTimeoutJob?.cancel()
            job = connection.scope.launch(start = CoroutineStart.LAZY) {
                delay(timeoutMillis)
                val stillPending = synchronized(connection.lock) {
                    connection.connected &&
                        connection.connectionGeneration == generation &&
                        connection.snapshotGeneration != generation
                }
                if (stillPending) {
                    // Check and trigger the reconnect under the connection lock so
                    // a snapshot arriving at the same moment wins.
                    val timedOut = synchronized(connection.lock) {
                        connection.connected &&
                            connection.connectionGeneration == generation &&
                            connection.snapshotGeneration != generation
                    }
                    if (timedOut) {
                        notifyUnavailable(connection)
                        requestReconnect(connection)
                    }
                }
            }
            connection.snapshotTimeoutJob = job
        }
        job.start()
    }

    private fun cancelConsumers(connection: Active) {
        val dashboard: List<DashboardConsumer>
        val sessions: List<SessionConsumer>
        synchronized(connection.lock) {
            dashboard = connection.dashboardConsumers.values.toList()
            sessions = connection.sessionConsumers.values.flatMap { it.values }
            connection.dashboardConsumers.clear()
            connection.sessionConsumers.clear()
        }
        dashboard.forEach {
            it.channel.close()
            it.job.cancel()
        }
        sessions.forEach {
            it.channel.close()
            it.job.cancel()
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

    private suspend fun notifyAccessFailure(connection: Active, error: ApiException) {
        val dashboards = synchronized(connection.lock) {
            connection.dashboardSubs.values.toList()
        }
        dashboards.forEach { subscriber ->
            runCatching {
                kotlinx.coroutines.withContext(subscriber.scope.coroutineContext) {
                    subscriber.onAccessDenied(error)
                }
            }
            subscriber.job.cancel()
        }
        val sessions = synchronized(connection.lock) {
            connection.sessionSubs.values.flatMap { it.values }
        }
        sessions.forEach { subscriber ->
            runCatching {
                kotlinx.coroutines.withContext(subscriber.scope.coroutineContext) {
                    subscriber.onAccessRevoked(error)
                }
            }
            subscriber.job.cancel()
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
            connection.dashboardConsumers.remove(owner)?.let {
                it.channel.close()
                it.job.cancel()
            }
            if (connection.dashboardSubs.isEmpty()) {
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
            connection.sessionConsumers[sessionId]?.remove(owner)?.let {
                it.channel.close()
                it.job.cancel()
            }
            if (map.isEmpty()) {
                connection.sessionSubs.remove(sessionId)
                connection.sessionConsumers.remove(sessionId)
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
