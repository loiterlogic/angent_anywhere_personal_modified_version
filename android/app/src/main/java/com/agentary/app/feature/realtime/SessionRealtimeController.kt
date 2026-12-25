package com.agentary.app.feature.realtime

import com.agentary.app.api.RealtimeTransport
import com.agentary.app.api.RemoteSessionEventEnvelope
import com.agentary.app.feature.auth.AuthSessionReader
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference

/**
 * Handle used by callers that need a session realtime stream.
 *
 * The socket and connection loop live in [RealtimeV3Broker], so multiple
 * callers for the same account share one multiplexed `/api/v2/realtime/v3`
 * connection. The original start/callback API and generation checks are kept;
 * connection and refresh generations are assigned by the shared loop and
 * forwarded to this handle.
 */
class SessionRealtimeController(
    private val transport: RealtimeTransport,
    private val sessionStore: AuthSessionReader,
    private val clientId: String,
    private val retryDelay: (Int) -> Long = ::reconnectDelayMillis,
) {
    private val activeJob = AtomicReference<Job?>()
    private val connectionGeneration = AtomicLong(0)
    private val runtimeRefreshGeneration = AtomicLong(0)

    fun isCurrentConnection(generation: Long): Boolean =
        activeJob.get()?.isActive == true && connectionGeneration.get() == generation

    fun isCurrentRuntimeRefresh(connectionGeneration: Long, refreshGeneration: Long): Boolean =
        isCurrentConnection(connectionGeneration) && runtimeRefreshGeneration.get() == refreshGeneration

    fun requestImmediateReconnect() {
        RealtimeV3Broker.requestImmediateReconnect()
    }

    fun start(
        scope: CoroutineScope,
        sessionId: String,
        cursor: suspend () -> String,
        onEvents: suspend (List<RemoteSessionEventEnvelope>) -> Unit,
        onCursorAdvanced: suspend (String) -> Unit,
        onSnapshotRequired: suspend (reason: String) -> Unit,
        onRuntimeRefreshRequired: suspend (connectionGeneration: Long, refreshGeneration: Long) -> Unit,
        onConnectionChanged: (connected: Boolean, recovering: Boolean, attempt: Int, error: String?) -> Unit,
        onAccessRevoked: suspend (Throwable) -> Unit = {},
    ): Job {
        activeJob.getAndSet(null)?.cancel()
        val job = RealtimeV3Broker.subscribeSession(
            owner = this,
            scope = scope,
            transport = transport,
            sessionStore = sessionStore,
            clientId = clientId,
            sessionId = sessionId,
            retryDelay = retryDelay,
            cursor = cursor,
            onEvents = onEvents,
            onCursorAdvanced = onCursorAdvanced,
            onSnapshotRequired = onSnapshotRequired,
            onRuntimeRefreshRequired = { connection, refresh ->
                connectionGeneration.set(connection)
                runtimeRefreshGeneration.set(refresh)
                onRuntimeRefreshRequired(connection, refresh)
            },
            onConnectionChanged = { connected, recovering, attempt, error ->
                if (connected) {
                    connectionGeneration.set(1)
                } else {
                    connectionGeneration.set(0)
                    runtimeRefreshGeneration.set(0)
                }
                onConnectionChanged(connected, recovering, attempt, error)
            },
            onAccessRevoked = onAccessRevoked,
        )
        activeJob.set(job)
        job.invokeOnCompletion {
            activeJob.compareAndSet(job, null)
        }
        return job
    }
}
