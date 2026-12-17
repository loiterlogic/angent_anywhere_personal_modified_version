package com.agentsanywhere.app.feature.realtime

import com.agentsanywhere.app.api.RealtimeTransport
import com.agentsanywhere.app.api.RemoteSessionEventEnvelope
import com.agentsanywhere.app.feature.auth.AuthSessionReader
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import java.util.concurrent.atomic.AtomicLong
import java.util.concurrent.atomic.AtomicReference

/**
 * Handle used by callers that need a session realtime stream.
 *
 * The socket and connection loop live in [SessionRealtimeBroker], so multiple
 * callers for the same session/account share one WebSocket. The original
 * start/callback API and generation checks are kept; connection and refresh
 * generations are assigned by the shared loop and forwarded to this handle.
 */
class SessionRealtimeController(
    private val transport: RealtimeTransport,
    private val sessionStore: AuthSessionReader,
    private val clientId: String,
    private val retryDelay: (Int) -> Long = ::reconnectDelayMillis,
) {
    private data class Binding(
        val serverUrl: String,
        val authSessionId: String,
        val sessionId: String,
    )

    private val activeJob = AtomicReference<Job?>()
    private val binding = AtomicReference<Binding?>()
    private val connectionGeneration = AtomicLong(0)
    private val runtimeRefreshGeneration = AtomicLong(0)

    fun isCurrentConnection(generation: Long): Boolean =
        activeJob.get()?.isActive == true && connectionGeneration.get() == generation

    fun isCurrentRuntimeRefresh(connectionGeneration: Long, refreshGeneration: Long): Boolean =
        isCurrentConnection(connectionGeneration) && runtimeRefreshGeneration.get() == refreshGeneration

    fun requestImmediateReconnect() {
        binding.get()?.let {
            SessionRealtimeBroker.requestImmediateReconnect(it.serverUrl, it.authSessionId, clientId, it.sessionId)
        }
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
        val currentBinding = Binding(
            serverUrl = sessionStore.readServerUrl(),
            authSessionId = sessionStore.readAuthSessionId().orEmpty(),
            sessionId = sessionId,
        )
        binding.set(currentBinding)
        val job = if (transport.supportsRealtimeV3) {
            RealtimeV3Broker.subscribeSession(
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
        } else {
            SessionRealtimeBroker.subscribe(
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
                    if (!connected) {
                        connectionGeneration.set(0)
                        runtimeRefreshGeneration.set(0)
                    }
                    onConnectionChanged(connected, recovering, attempt, error)
                },
                onAccessRevoked = onAccessRevoked,
                onConnectionGeneration = { generation -> connectionGeneration.set(generation) },
            )
        }
        activeJob.set(job)
        job.invokeOnCompletion {
            activeJob.compareAndSet(job, null)
            binding.compareAndSet(currentBinding, null)
        }
        return job
    }
}
