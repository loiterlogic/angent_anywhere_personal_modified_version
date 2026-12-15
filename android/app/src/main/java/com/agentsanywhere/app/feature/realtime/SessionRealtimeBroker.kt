package com.agentsanywhere.app.feature.realtime

import android.util.Log
import com.agentsanywhere.app.api.ApiException
import com.agentsanywhere.app.api.RealtimeTransport
import com.agentsanywhere.app.api.RemoteSessionEventEnvelope
import com.agentsanywhere.app.api.eventCursorSequence
import com.agentsanywhere.app.feature.auth.AuthSessionReader
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

/**
 * Process-wide owner of session WebSocket connections.
 *
 * UI and notification/recovery consumers for the same `(server, auth session,
 * client id, session id)` share one physical `/api/v2/sessions/{id}/ws`
 * connection. The wire protocol (v2) has no multiplexing handshake, so each
 * connection still carries one session; subscribers only fan out locally.
 *
 * A subscriber joining a warm connection receives the latest connection cursor
 * and the buffered events it has not seen, serialized with live fan-out by
 * [Active.deliveryMutex]. If its cursor is older than the retained buffer the
 * broker asks it for a full snapshot instead of silently skipping events.
 * Leaving subscribers are reference counted; the last one closes the socket.
 */
internal object SessionRealtimeBroker {
    private const val TAG = "SessionRealtimeBroker"
    private const val MAX_REPLAY_EVENTS = 256

    private data class Key(
        val serverUrl: String,
        val authSessionId: String,
        val clientId: String,
        val sessionId: String,
    )

    private class Subscriber(
        val owner: Any,
        val scope: CoroutineScope,
        val job: Job,
        val cursor: suspend () -> String,
        val onEvents: suspend (List<RemoteSessionEventEnvelope>) -> Unit,
        val onCursorAdvanced: suspend (String) -> Unit,
        val onSnapshotRequired: suspend (String) -> Unit,
        val onRuntimeRefreshRequired: suspend (connectionGeneration: Long, refreshGeneration: Long) -> Unit,
        val onConnectionChanged: suspend (connected: Boolean, recovering: Boolean, attempt: Int, error: String?) -> Unit,
        val onAccessRevoked: suspend (Throwable) -> Unit,
        val onConnectionGeneration: suspend (Long) -> Unit,
    ) {
        /** True while a late joiner is still being caught up; live fan-out waits in [Active.replay]. */
        var replayPending = false
        /** Snapshot required by a late joiner that could not be fulfilled yet; retried on reconnect. */
        var pendingSnapshotReason: String? = null
    }

    private class Active(
        val key: Key,
        val scope: CoroutineScope,
        val runner: SessionRealtimeRunner,
    ) {
        lateinit var job: Job
        val deliveryMutex = Mutex()
        @Volatile var lastCursor: String? = null
        @Volatile var connected = false
        @Volatile var lastAttempt = 0
        @Volatile var lastError: String? = null
        @Volatile var lastGeneration: Long = 0
        @Volatile var lastRuntimeRefresh: Pair<Long, Long>? = null
        val replay = ArrayDeque<RemoteSessionEventEnvelope>()
        val subscribers = LinkedHashMap<Any, Subscriber>()
    }

    private val lock = Any()
    private val active = LinkedHashMap<Key, Active>()

    fun subscribe(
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
        onRuntimeRefreshRequired: suspend (connectionGeneration: Long, refreshGeneration: Long) -> Unit,
        onConnectionChanged: suspend (connected: Boolean, recovering: Boolean, attempt: Int, error: String?) -> Unit,
        onAccessRevoked: suspend (Throwable) -> Unit,
        onConnectionGeneration: suspend (Long) -> Unit = {},
    ): Job {
        val serverUrl = sessionStore.readServerUrl()
        val authSessionId = sessionStore.readAuthSessionId().orEmpty()
        if (serverUrl.isBlank() || sessionStore.readAccessToken().isBlank()) {
            return Job().apply { complete() }
        }
        val key = Key(serverUrl, authSessionId, clientId, sessionId)
        val parent = scope.coroutineContext[Job]
        val subscriptionJob = if (parent != null) Job(parent) else Job()
        val subscriber = Subscriber(
            owner = owner,
            scope = scope,
            job = subscriptionJob,
            cursor = cursor,
            onEvents = onEvents,
            onCursorAdvanced = onCursorAdvanced,
            onSnapshotRequired = onSnapshotRequired,
            onRuntimeRefreshRequired = onRuntimeRefreshRequired,
            onConnectionChanged = onConnectionChanged,
            onAccessRevoked = onAccessRevoked,
            onConnectionGeneration = onConnectionGeneration,
        )
        var replay: Active? = null
        val staleConnections = ArrayList<Active>()
        val staleSubscribers = ArrayList<Subscriber>()
        synchronized(lock) {
            active.values.filter {
                it.key.serverUrl != serverUrl || it.key.authSessionId != authSessionId
            }.forEach {
                staleSubscribers += detachActiveLocked(it)
                staleConnections += it
            }
            val existing = active[key]
            if (existing != null && existing.scope.isActive) {
                existing.subscribers.remove(owner)?.job?.cancel()
                subscriber.replayPending = true
                existing.subscribers[owner] = subscriber
                replay = existing
            } else {
                if (existing != null) {
                    staleSubscribers += detachActiveLocked(existing)
                    staleConnections += existing
                }
                val created = Active(
                    key = key,
                    scope = CoroutineScope(SupervisorJob() + Dispatchers.IO),
                    runner = SessionRealtimeRunner(
                        transport = transport,
                        sessionStore = sessionStore,
                        clientId = clientId,
                        sessionId = sessionId,
                        expectedServerUrl = serverUrl,
                        expectedAuthSessionId = authSessionId,
                        retryDelay = retryDelay,
                    ),
                )
                active[key] = created
                created.subscribers[owner] = subscriber
                startActive(created)
            }
        }
        staleConnections.forEach { it.scope.cancel() }
        staleSubscribers.forEach { it.job.cancel() }
        subscriptionJob.invokeOnCompletion { unsubscribe(key, owner, subscriptionJob) }
        replay?.let { connection ->
            connection.scope.launch { replaySubscriber(connection, subscriber) }
        }
        return subscriptionJob
    }

    fun requestImmediateReconnect() {
        val runners = synchronized(lock) { active.values.map { it.runner } }
        runners.forEach { it.requestImmediateReconnect() }
    }

    fun requestImmediateReconnect(
        serverUrl: String,
        authSessionId: String,
        clientId: String,
        sessionId: String,
    ) {
        val runner = synchronized(lock) {
            active[Key(serverUrl, authSessionId, clientId, sessionId)]?.runner
        } ?: return
        runner.requestImmediateReconnect()
    }

    private fun startActive(connection: Active) {
        connection.job = connection.scope.launch {
            try {
                connection.runner.start(
                    scope = this,
                    cursor = { connectionCursor(connection) },
                    onConnectionGeneration = { generation -> publishGeneration(connection, generation) },
                    onEvents = { events -> publishEvents(connection, events) },
                    onCursorAdvanced = { cursor -> publishCursor(connection, cursor) },
                    onSnapshotRequired = { reason -> publishSnapshotRequired(connection, reason) },
                    onRuntimeRefreshRequired = { connectionGeneration, refreshGeneration ->
                        publishRuntimeRefresh(connection, connectionGeneration, refreshGeneration)
                    },
                    onConnectionChanged = { connected, recovering, attempt, error ->
                        publishConnectionChanged(connection, connected, recovering, attempt, error)
                    },
                    onAccessRevoked = { error -> publishAccessRevoked(connection, error) },
                ).join()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } finally {
                connectionEnded(connection)
            }
        }
    }

    private suspend fun connectionCursor(connection: Active): String {
        connection.lastCursor?.let { return it }
        val subscribers = synchronized(lock) {
            if (active[connection.key] !== connection) emptyList() else connection.subscribers.values.toList()
        }
        val cursors = subscribers.mapNotNull { subscriber ->
            runCatching { subscriber.cursor() }.getOrNull()
        }
        return cursors.minByOrNull { eventCursorSequence(it) ?: 0L } ?: "seq:0"
    }

    private fun appendReplay(connection: Active, event: RemoteSessionEventEnvelope) {
        connection.replay.addLast(event)
        while (connection.replay.size > MAX_REPLAY_EVENTS) {
            connection.replay.removeFirst()
        }
    }

    private fun advanceHead(connection: Active, cursor: String) {
        val current = connection.lastCursor
        connection.lastCursor = if (current == null) cursor else laterCursor(current, cursor)
    }

    private suspend fun publishGeneration(connection: Active, generation: Long) {
        connection.deliveryMutex.withLock {
            if (isStale(connection)) return
            connection.lastGeneration = generation
            for (subscriber in connection.subscribers.values.toList()) {
                if (subscriber.replayPending) continue
                deliverConnectionGeneration(connection, subscriber, generation)
            }
        }
    }

    private suspend fun publishEvents(connection: Active, events: List<RemoteSessionEventEnvelope>) {
        connection.deliveryMutex.withLock {
            if (isStale(connection)) return
            events.forEach { event ->
                appendReplay(connection, event)
                advanceHead(connection, event.cursor)
            }
            for (subscriber in connection.subscribers.values.toList()) {
                if (subscriber.replayPending) continue
                deliverEvents(connection, subscriber, events)
            }
            scheduleReplays(connection)
        }
    }

    private suspend fun publishCursor(connection: Active, cursor: String) {
        connection.deliveryMutex.withLock {
            if (isStale(connection)) return
            advanceHead(connection, cursor)
            for (subscriber in connection.subscribers.values.toList()) {
                if (subscriber.replayPending) continue
                deliverCursor(connection, subscriber, cursor)
            }
            scheduleReplays(connection)
        }
    }

    private suspend fun publishSnapshotRequired(connection: Active, reason: String) {
        var failure: Throwable? = null
        connection.deliveryMutex.withLock {
            if (isStale(connection)) return
            for (subscriber in connection.subscribers.values.toList()) {
                if (subscriber.replayPending) continue
                try {
                    deliverSnapshotRequired(connection, subscriber, reason)
                } catch (cancelled: CancellationException) {
                    if (!connection.scope.isActive) throw cancelled
                    if (!subscriber.scope.isActive) continue
                    // A subscriber that is no longer on screen cancels its own recovery;
                    // other subscribers still need the snapshot request to propagate.
                } catch (error: Exception) {
                    if (failure == null) failure = error
                }
            }
        }
        failure?.let { throw it }
    }

    private suspend fun publishRuntimeRefresh(
        connection: Active,
        connectionGeneration: Long,
        refreshGeneration: Long,
    ) {
        connection.deliveryMutex.withLock {
            if (isStale(connection)) return
            connection.lastRuntimeRefresh = connectionGeneration to refreshGeneration
            for (subscriber in connection.subscribers.values.toList()) {
                if (subscriber.replayPending) continue
                deliverRuntimeRefresh(connection, subscriber, connectionGeneration, refreshGeneration)
            }
        }
    }

    private suspend fun publishConnectionChanged(
        connection: Active,
        connected: Boolean,
        recovering: Boolean,
        attempt: Int,
        error: String?,
    ) {
        connection.deliveryMutex.withLock {
            if (isStale(connection)) return
            connection.connected = connected
            connection.lastAttempt = attempt
            connection.lastError = error
            for (subscriber in connection.subscribers.values.toList()) {
                if (subscriber.replayPending) continue
                deliverConnectionChanged(connection, subscriber, connected, recovering, attempt, error)
            }
            scheduleReplays(connection)
        }
    }

    private suspend fun publishAccessRevoked(connection: Active, error: Throwable) {
        connection.deliveryMutex.withLock {
            if (isStale(connection)) return
            for (subscriber in connection.subscribers.values.toList()) {
                deliverAccessRevoked(connection, subscriber, error)
            }
        }
    }

    /** Starts (or retries) catch-up for late subscribers; no-op until the socket has a cursor. */
    private fun scheduleReplays(connection: Active) {
        if (connection.lastCursor == null) return
        for (subscriber in connection.subscribers.values.toList()) {
            if (subscriber.replayPending) {
                connection.scope.launch { replaySubscriber(connection, subscriber) }
            }
        }
    }

    private suspend fun replaySubscriber(connection: Active, subscriber: Subscriber) {
        if (!subscriber.replayPending) return
        val requestedCursor = runCatching { subscriber.cursor() }.getOrNull()
        var dropConnection = false
        connection.deliveryMutex.withLock {
            if (!subscriber.replayPending || isStale(connection) ||
                connection.subscribers[subscriber.owner] !== subscriber
            ) return@withLock
            val head = connection.lastCursor ?: return@withLock
            val subscriberSequence = eventCursorSequence(requestedCursor) ?: 0L
            val headSequence = eventCursorSequence(head) ?: 0L
            val buffered = connection.replay.toList()
            val earliestSequence = buffered.firstOrNull()?.let { eventCursorSequence(it.cursor) ?: it.sequence }
            val missedEvents = subscriberSequence < headSequence
            val hasGap = when {
                !missedEvents -> false
                buffered.isEmpty() -> true
                earliestSequence == null -> true
                else -> earliestSequence > subscriberSequence + 1
            }
            if (hasGap && subscriber.pendingSnapshotReason == null) {
                subscriber.pendingSnapshotReason = "events.replayGap"
            }
            try {
                deliverConnectionGeneration(connection, subscriber, connection.lastGeneration)
                val pendingReason = subscriber.pendingSnapshotReason
                if (pendingReason != null) {
                    try {
                        deliverSnapshotRequired(connection, subscriber, pendingReason)
                        subscriber.pendingSnapshotReason = null
                    } catch (cancelled: CancellationException) {
                        if (!subscriber.scope.isActive) return@withLock
                        if (!connection.scope.isActive) throw cancelled
                        // The screen is catching up; live delivery waits in [replayPending].
                        return@withLock
                    } catch (_: Exception) {
                        // Retain the requirement; drop the socket so the runner reconnects and retries.
                        dropConnection = true
                        return@withLock
                    }
                }
                deliverConnectionChanged(connection, subscriber, true, recovering = true, attempt = 0, error = null)
                val after = buffered.filter {
                    (eventCursorSequence(it.cursor) ?: it.sequence) > subscriberSequence
                }
                if (after.isNotEmpty()) deliverEvents(connection, subscriber, after)
                deliverCursor(connection, subscriber, head)
                connection.lastRuntimeRefresh?.let { (generation, refresh) ->
                    deliverRuntimeRefresh(connection, subscriber, generation, refresh)
                }
                if (connection.connected) {
                    deliverConnectionChanged(connection, subscriber, true, recovering = false, attempt = 0, error = null)
                } else {
                    deliverConnectionChanged(
                        connection, subscriber, false, recovering = false,
                        attempt = connection.lastAttempt, error = connection.lastError,
                    )
                }
                subscriber.replayPending = false
            } catch (cancelled: CancellationException) {
                if (!connection.scope.isActive) throw cancelled
            } catch (error: Exception) {
                Log.w(TAG, "Session replay delivery failed", error)
                subscriber.replayPending = false
            }
        }
        if (dropConnection) connection.runner.dropConnection()
    }

    private fun isStale(connection: Active): Boolean = synchronized(lock) {
        active[connection.key] !== connection
    }

    private suspend fun deliverEvents(
        connection: Active,
        subscriber: Subscriber,
        events: List<RemoteSessionEventEnvelope>,
    ) {
        deliver(connection, subscriber) { subscriber.onEvents(events) }
    }

    private suspend fun deliverCursor(connection: Active, subscriber: Subscriber, cursor: String) {
        deliver(connection, subscriber) { subscriber.onCursorAdvanced(cursor) }
    }

    private suspend fun deliverSnapshotRequired(connection: Active, subscriber: Subscriber, reason: String) {
        // Snapshot failures must reach the single socket loop so it reconnects
        // (the required snapshot is retained until it succeeds).
        withContext(subscriber.scope.coroutineContext) {
            subscriber.onSnapshotRequired(reason)
        }
    }

    private suspend fun deliverConnectionGeneration(
        connection: Active,
        subscriber: Subscriber,
        generation: Long,
    ) {
        deliver(connection, subscriber) { subscriber.onConnectionGeneration(generation) }
    }

    private suspend fun deliverRuntimeRefresh(
        connection: Active,
        subscriber: Subscriber,
        connectionGeneration: Long,
        refreshGeneration: Long,
    ) {
        deliver(connection, subscriber) {
            subscriber.onRuntimeRefreshRequired(connectionGeneration, refreshGeneration)
        }
    }

    private suspend fun deliverConnectionChanged(
        connection: Active,
        subscriber: Subscriber,
        connected: Boolean,
        recovering: Boolean,
        attempt: Int,
        error: String?,
    ) {
        deliver(connection, subscriber) {
            subscriber.onConnectionChanged(connected, recovering, attempt, error)
        }
    }

    private suspend fun deliverAccessRevoked(connection: Active, subscriber: Subscriber, error: Throwable) {
        deliver(connection, subscriber) { subscriber.onAccessRevoked(error) }
    }

    private suspend fun deliver(
        connection: Active,
        subscriber: Subscriber,
        callback: suspend () -> Unit,
    ) {
        if (!subscriber.scope.isActive) return
        try {
            withContext(subscriber.scope.coroutineContext) { callback() }
        } catch (cancelled: CancellationException) {
            if (!connection.scope.isActive) throw cancelled
            // One subscriber's cancellation (for example navigating away while a
            // callback suspends) must not tear down the shared connection.
        } catch (error: Exception) {
            Log.w(TAG, "Session subscriber delivery failed", error)
        }
    }

    private fun unsubscribe(key: Key, owner: Any, job: Job) {
        var lastConnection: Active? = null
        synchronized(lock) {
            val connection = active[key] ?: return
            val subscriber = connection.subscribers[owner] ?: return
            if (subscriber.job !== job) return
            connection.subscribers.remove(owner)
            if (connection.subscribers.isEmpty()) {
                detachActiveLocked(connection)
                lastConnection = connection
            }
        }
        lastConnection?.scope?.cancel()
    }

    private fun connectionEnded(connection: Active) {
        val subscribers = synchronized(lock) {
            if (active[connection.key] !== connection) return
            detachActiveLocked(connection)
        }
        connection.scope.cancel()
        subscribers.forEach { it.job.cancel() }
    }

    /** Removes the connection from [active] and returns its subscribers for caller-side cancellation. */
    private fun detachActiveLocked(connection: Active): List<Subscriber> {
        if (active[connection.key] === connection) active.remove(connection.key)
        val subscribers = connection.subscribers.values.toList()
        connection.subscribers.clear()
        return subscribers
    }

    private fun laterCursor(current: String, incoming: String): String {
        val currentSequence = eventCursorSequence(current) ?: 0L
        val incomingSequence = eventCursorSequence(incoming) ?: return current
        return if (incomingSequence >= currentSequence) incoming else current
    }
}
