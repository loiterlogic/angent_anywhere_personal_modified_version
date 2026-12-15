package com.agentsanywhere.app.feature.realtime

import android.util.Log
import com.agentsanywhere.app.api.ApiException
import com.agentsanywhere.app.api.RealtimeTransport
import com.agentsanywhere.app.api.RemoteDashboardSnapshot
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
 * Process-wide owner of the dashboard WebSocket.
 *
 * The foreground UI and [com.agentsanywhere.app.feature.notifications.SessionMonitorService]
 * both need the same authoritative dashboard stream. Letting each create a
 * [DashboardRealtimeController] opens two sockets for the same account. This
 * broker keeps one connection per `(server, auth session, client id)` and fans
 * each fully reduced snapshot out to every subscriber in order.
 *
 * A subscriber that joins while a connection is already warm receives the last
 * materialized snapshot once, serialized with subsequent deltas by
 * [Active.deliveryMutex]. This preserves the reducer's revision ordering and
 * avoids requiring a reconnect just because the app came back to foreground.
 */
internal object DashboardConnectionBroker {
    private const val TAG = "DashboardConnectionBroker"

    private data class Key(
        val serverUrl: String,
        val authSessionId: String,
        val clientId: String,
    )

    private class Subscriber(
        val owner: Any,
        val scope: CoroutineScope,
        val job: Job,
        val onSnapshot: suspend (RemoteDashboardSnapshot) -> Unit,
        val onSnapshotUnavailable: suspend () -> Unit,
        val onAccessDenied: suspend (ApiException) -> Unit,
    ) {
        var receivedSnapshot = false
    }

    private class Active(
        val key: Key,
        val scope: CoroutineScope,
        val runner: DashboardStreamRunner,
    ) {
        lateinit var job: Job
        @Volatile
        var lastSnapshot: RemoteDashboardSnapshot? = null
        val deliveryMutex = Mutex()
        val subscribers = LinkedHashMap<Any, Subscriber>()
    }

    private val lock = Any()
    @Volatile
    private var active: Active? = null

    fun subscribe(
        owner: Any,
        scope: CoroutineScope,
        transport: RealtimeTransport,
        sessionStore: AuthSessionReader,
        clientId: String,
        retryDelay: (Int) -> Long,
        firstSnapshotTimeoutMillis: Long,
        onSnapshot: suspend (RemoteDashboardSnapshot) -> Unit,
        onSnapshotUnavailable: suspend () -> Unit,
        onAccessDenied: suspend (ApiException) -> Unit,
    ): Job {
        val authSessionId = sessionStore.readAuthSessionId()
        val serverUrl = sessionStore.readServerUrl()
        if (authSessionId == null || serverUrl.isBlank() || sessionStore.readAccessToken().isBlank()) {
            return Job().apply { complete() }
        }
        val key = Key(serverUrl, authSessionId, clientId)
        val parent = scope.coroutineContext[Job]
        val subscriptionJob = if (parent != null) Job(parent) else Job()
        val subscriber = Subscriber(
            owner = owner,
            scope = scope,
            job = subscriptionJob,
            onSnapshot = onSnapshot,
            onSnapshotUnavailable = onSnapshotUnavailable,
            onAccessDenied = onAccessDenied,
        )
        var replay: Pair<Active, RemoteDashboardSnapshot>? = null
        synchronized(lock) {
            val current = active
            if (current != null && current.key != key) {
                cancelActiveLocked()
            } else if (current != null) {
                current.subscribers.remove(owner)?.job?.cancel()
            }
            if (active == null) {
                val created = Active(
                    key = key,
                    scope = CoroutineScope(SupervisorJob() + Dispatchers.IO),
                    runner = DashboardStreamRunner(
                        transport = transport,
                        sessionStore = sessionStore,
                        clientId = clientId,
                        retryDelay = retryDelay,
                        firstSnapshotTimeoutMillis = firstSnapshotTimeoutMillis,
                    ),
                )
                active = created
                startActive(created)
            }
            val currentActive = checkNotNull(active)
            currentActive.subscribers[owner] = subscriber
            currentActive.lastSnapshot?.let { replay = currentActive to it }
        }
        subscriptionJob.invokeOnCompletion { unsubscribe(owner, subscriptionJob) }
        replay?.let { (connection, snapshot) ->
            connection.scope.launch {
                connection.deliveryMutex.withLock {
                    if (active !== connection || connection.subscribers[owner] !== subscriber || subscriber.receivedSnapshot) {
                        return@withLock
                    }
                    deliverSnapshot(subscriber, snapshot)
                }
            }
        }
        return subscriptionJob
    }

    fun requestImmediateReconnect() {
        val runner = synchronized(lock) { active?.runner } ?: return
        runner.requestImmediateReconnect()
    }

    private fun startActive(connection: Active) {
        connection.job = connection.scope.launch {
            try {
                connection.runner.start(
                    scope = this,
                    onSnapshot = { snapshot -> publish(connection, snapshot) },
                    onSnapshotUnavailable = { publishUnavailable(connection) },
                    onAccessDenied = { error -> publishAccessDenied(connection, error) },
                ).join()
            } catch (cancelled: CancellationException) {
                throw cancelled
            } finally {
                connectionEnded(connection)
            }
        }
    }

    private suspend fun publish(connection: Active, snapshot: RemoteDashboardSnapshot) {
        connection.deliveryMutex.withLock {
            if (active !== connection) return
            connection.lastSnapshot = snapshot
            for (subscriber in connection.subscribers.values.toList()) {
                if (!subscriber.scope.isActive) continue
                deliverSnapshot(subscriber, snapshot)
            }
        }
    }

    private suspend fun deliverSnapshot(subscriber: Subscriber, snapshot: RemoteDashboardSnapshot) {
        try {
            withContext(subscriber.scope.coroutineContext) {
                subscriber.onSnapshot(snapshot)
            }
            subscriber.receivedSnapshot = true
        } catch (cancelled: CancellationException) {
            if (!subscriber.scope.isActive) return
            throw cancelled
        } catch (error: Exception) {
            Log.w(TAG, "Dashboard snapshot delivery failed", error)
        }
    }

    private suspend fun publishUnavailable(connection: Active) {
        connection.deliveryMutex.withLock {
            if (active !== connection) return
            connection.lastSnapshot = null
            for (subscriber in connection.subscribers.values.toList()) {
                subscriber.receivedSnapshot = false
                deliverUnavailable(subscriber)
            }
        }
    }

    private suspend fun deliverUnavailable(subscriber: Subscriber) {
        try {
            withContext(subscriber.scope.coroutineContext) {
                subscriber.onSnapshotUnavailable()
            }
        } catch (cancelled: CancellationException) {
            if (!subscriber.scope.isActive) return
            throw cancelled
        } catch (error: Exception) {
            Log.w(TAG, "Dashboard unavailable delivery failed", error)
        }
    }

    private suspend fun publishAccessDenied(connection: Active, error: ApiException) {
        connection.deliveryMutex.withLock {
            if (active !== connection) return
            for (subscriber in connection.subscribers.values.toList()) {
                try {
                    withContext(subscriber.scope.coroutineContext) {
                        subscriber.onAccessDenied(error)
                    }
                } catch (cancelled: CancellationException) {
                    if (!subscriber.scope.isActive) continue
                    throw cancelled
                } catch (callbackError: Exception) {
                    Log.w(TAG, "Dashboard access denied delivery failed", callbackError)
                }
            }
        }
    }

    private fun unsubscribe(owner: Any, job: Job) {
        synchronized(lock) {
            val current = active ?: return
            val subscriber = current.subscribers[owner] ?: return
            if (subscriber.job !== job) return
            current.subscribers.remove(owner)
            if (current.subscribers.isEmpty()) cancelActiveLocked()
        }
    }

    private fun connectionEnded(connection: Active) {
        val subscribers = synchronized(lock) {
            if (active !== connection) return
            active = null
            val current = connection.subscribers.values.toList()
            connection.subscribers.clear()
            current
        }
        connection.scope.cancel()
        subscribers.forEach { it.job.cancel() }
    }

    private fun cancelActiveLocked() {
        val current = active ?: return
        active = null
        current.scope.cancel()
        current.subscribers.values.toList().forEach { it.job.cancel() }
        current.subscribers.clear()
    }
}
