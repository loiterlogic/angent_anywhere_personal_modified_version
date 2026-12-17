package com.agentsanywhere.app.feature.realtime

import com.agentsanywhere.app.api.ApiException
import com.agentsanywhere.app.api.RealtimeTransport
import com.agentsanywhere.app.api.RemoteDashboardSnapshot
import com.agentsanywhere.app.feature.auth.AuthSessionReader
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.isActive
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import java.util.concurrent.atomic.AtomicReference

/**
 * Handle used by callers that need the dashboard stream.
 *
 * The actual socket and frame reducer live in [DashboardConnectionBroker], so
 * two controllers created for the same account (the activity and the
 * foreground notification service) share one WebSocket instead of opening a
 * second one. Callers keep the original start/requestImmediateReconnect API.
 */
class DashboardRealtimeController(
    private val transport: RealtimeTransport,
    private val sessionStore: AuthSessionReader,
    private val clientId: String,
    private val retryDelay: (Int) -> Long = ::reconnectDelayMillis,
    private val firstSnapshotTimeoutMillis: Long = 2_500L,
) {
    fun requestImmediateReconnect() {
        DashboardConnectionBroker.requestImmediateReconnect()
    }

    fun start(
        scope: CoroutineScope,
        onSnapshot: suspend (RemoteDashboardSnapshot) -> Unit,
        onSnapshotUnavailable: suspend () -> Unit = {},
        onAccessDenied: suspend (ApiException) -> Unit = {},
    ): Job {
        if (transport.supportsRealtimeV3) {
            return RealtimeV3Broker.subscribeDashboard(
                owner = this,
                scope = scope,
                transport = transport,
                sessionStore = sessionStore,
                clientId = clientId,
                retryDelay = retryDelay,
                onSnapshot = onSnapshot,
                onSnapshotUnavailable = onSnapshotUnavailable,
                onAccessDenied = onAccessDenied,
            )
        }
        return DashboardConnectionBroker.subscribe(
            owner = this,
            scope = scope,
            transport = transport,
            sessionStore = sessionStore,
            clientId = clientId,
            retryDelay = retryDelay,
            firstSnapshotTimeoutMillis = firstSnapshotTimeoutMillis,
            onSnapshot = onSnapshot,
            onSnapshotUnavailable = onSnapshotUnavailable,
            onAccessDenied = onAccessDenied,
        )
    }
}

internal class DashboardStreamRunner(
    private val transport: RealtimeTransport,
    private val sessionStore: AuthSessionReader,
    private val clientId: String,
    private val retryDelay: (Int) -> Long = ::reconnectDelayMillis,
    private val firstSnapshotTimeoutMillis: Long = 2_500L,
) {
    private val retryNow = Channel<Unit>(Channel.CONFLATED)
    private val activeSocket = AtomicReference<WebSocket?>()
    private val activeJob = AtomicReference<Job?>()

    fun requestImmediateReconnect() {
        activeSocket.getAndSet(null)?.cancel()
        retryNow.trySend(Unit)
    }

    fun start(
        scope: CoroutineScope,
        onSnapshot: suspend (RemoteDashboardSnapshot) -> Unit,
        onSnapshotUnavailable: suspend () -> Unit = {},
        onAccessDenied: suspend (ApiException) -> Unit = {},
    ): Job {
        val job = scope.launch(Dispatchers.IO, start = CoroutineStart.LAZY) {
            val self = currentCoroutineContext()[Job]
            val owner = sessionStore.readAuthSessionId()
            val serverUrl = sessionStore.readServerUrl()
            fun isCurrent() = isActive && activeJob.get() == self &&
                sessionStore.readAuthSessionId() == owner && sessionStore.readServerUrl() == serverUrl
            var attempt = 0
            while (isCurrent()) {
                val accessToken = sessionStore.readAccessToken()
                if (serverUrl.isBlank() || accessToken.isBlank()) return@launch

                val incoming = Channel<String>(DASHBOARD_INCOMING_CAPACITY)
                val reducer = DashboardFrameReducer()
                var socket: WebSocket? = null
                var receivedSnapshot = false
                val delivery = Job(self)
                val openSignal = CompletableDeferred<Boolean>()
                suspend fun deliver(snapshot: RemoteDashboardSnapshot) {
                    if (!isCurrent() || activeSocket.get() !== socket || !delivery.isActive) return
                    try {
                        withContext(delivery) { onSnapshot(snapshot) }
                        receivedSnapshot = true
                    } catch (cancelled: CancellationException) {
                        if (delivery.isActive || !isCurrent()) throw cancelled
                    }
                }
                try {
                    val ticket = transport.createDashboardTicket(serverUrl, accessToken, clientId)
                    if (!isCurrent()) break
                    socket = transport.openWebSocket(
                        transport.dashboardDeltaWebSocketUrl(serverUrl, ticket.ticket),
                        channelListener(incoming, discardOnEnd = true) {
                            openSignal.complete(true)
                        }.also { listener -> listener.onTerminated = {
                            delivery.cancel()
                            openSignal.complete(false)
                        } },
                    )
                    activeSocket.set(socket)
                    if (!openSignal.await()) throw IllegalStateException("Dashboard WebSocket handshake failed.")
                    fun apply(message: String) = reducer.apply(checkNotNull(transport.parseDashboardFrame(message)))
                    val firstSnapshot = withTimeoutOrNull(firstSnapshotTimeoutMillis) {
                        var parsed: RemoteDashboardSnapshot? = null
                        while (parsed == null) {
                            val message = incoming.receiveCatching().getOrNull() ?: break
                            parsed = apply(message)
                        }
                        parsed
                    }
                    if (!isCurrent()) break
                    if (firstSnapshot != null) {
                        deliver(firstSnapshot)
                    } else {
                        onSnapshotUnavailable()
                    }
                    while (isCurrent() && delivery.isActive && activeSocket.get() === socket) {
                        val message = incoming.receiveCatching().getOrNull() ?: break
                        apply(message)?.let { deliver(it) }
                    }
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (error: Exception) {
                    if (isCurrent() && error is ApiException && error.statusCode in setOf(401, 403)) onAccessDenied(error)
                } finally {
                    delivery.cancel()
                    activeSocket.compareAndSet(socket, null)
                    socket?.cancel()
                    incoming.cancel()
                    if (isCurrent()) onSnapshotUnavailable()
                }
                if (!isCurrent()) break
                attempt = if (receivedSnapshot) 0 else (attempt + 1).coerceAtMost(30)
                if (withTimeoutOrNull(retryDelay(attempt)) { retryNow.receive() } != null) attempt = 0
            }
        }
        activeJob.getAndSet(job)?.cancel()
        job.invokeOnCompletion { activeJob.compareAndSet(job, null) }
        job.start()
        return job
    }
}

internal class ChannelWebSocketListener(
    private val incoming: Channel<String>,
    private val onOpenCallback: () -> Unit = {},
    private val discardOnEnd: Boolean = false,
) : WebSocketListener() {
    var onTerminated: () -> Unit = {}

    override fun onOpen(webSocket: WebSocket, response: Response) {
        onOpenCallback()
    }

    override fun onMessage(webSocket: WebSocket, text: String) {
        if (incoming.trySend(text).isFailure && discardOnEnd) {
            onTerminated()
            incoming.cancel()
            webSocket.cancel()
        }
    }

    override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
        onTerminated()
        if (discardOnEnd) incoming.cancel() else incoming.close()
    }

    override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
        onTerminated()
        if (discardOnEnd) incoming.cancel(CancellationException("Dashboard WebSocket lost", t)) else incoming.close(t)
    }
}

internal fun channelListener(
    incoming: Channel<String>,
    discardOnEnd: Boolean = false,
    onOpen: () -> Unit = {},
): ChannelWebSocketListener = ChannelWebSocketListener(incoming, onOpen, discardOnEnd)
