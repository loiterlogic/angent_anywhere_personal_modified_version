package com.agentary.app.feature.realtime

import com.agentary.app.api.ApiException
import com.agentary.app.api.RealtimeTransport
import com.agentary.app.api.RemoteDashboardSnapshot
import com.agentary.app.feature.auth.AuthSessionReader
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job

/**
 * Handle used by callers that need the dashboard stream.
 *
 * Every caller shares [RealtimeV3Broker]'s single multiplexed
 * `/api/v2/realtime/v3` connection, so the foreground activity and the
 * notification service never open a second socket for the same account.
 */
class DashboardRealtimeController(
    private val transport: RealtimeTransport,
    private val sessionStore: AuthSessionReader,
    private val clientId: String,
    private val retryDelay: (Int) -> Long = ::reconnectDelayMillis,
    private val firstSnapshotTimeoutMillis: Long = 2_500L,
) {
    fun requestImmediateReconnect() {
        RealtimeV3Broker.requestImmediateReconnect()
    }

    fun start(
        scope: CoroutineScope,
        onSnapshot: suspend (RemoteDashboardSnapshot) -> Unit,
        onSnapshotUnavailable: suspend () -> Unit = {},
        onAccessDenied: suspend (ApiException) -> Unit = {},
    ): Job {
        return RealtimeV3Broker.subscribeDashboard(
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
