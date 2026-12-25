package com.agentary.app.api


data class RemoteWsTicket(
    val ticket: String,
    val expiresAt: String,
    val serverTime: String,
)

data class RemoteDashboardSnapshot(
    val devices: List<RemoteDevice>,
    val projects: List<RemoteProject>,
    val sessions: List<RemoteSession>,
    val activePage: RemoteSessionPageInfo,
    val archivedPage: RemoteSessionPageInfo,
    val serverTime: String?,
    /** Every runtime instance the user can see, across devices. */
    val runtimes: List<RemoteDeviceRuntime> = emptyList(),
    /**
     * When [incremental] is true these are the rows upserted/removed by the
     * delta that produced this inventory; consumers can patch their state
     * without rebuilding every session row.
     */
    val changedSessions: List<RemoteSession> = emptyList(),
    val removedSessionIds: Set<String> = emptySet(),
    val incremental: Boolean = false,
)

internal const val DASHBOARD_DELTA_PROTOCOL = "delta-v1"

sealed interface RemoteDashboardFrame {
    data object Keepalive : RemoteDashboardFrame
    data class Snapshot(val inventory: RemoteDashboardSnapshot, val revision: Long) : RemoteDashboardFrame
    data class Delta(
        val revision: Long,
        val sessionsUpsert: List<RemoteSession>,
        val sessionIdsRemoved: Set<String>,
        val serverTime: String?,
    ) : RemoteDashboardFrame
}

data class RemoteSessionPageInfo(
    val hasMore: Boolean,
    val nextCursor: String?,
)

data class RemoteSessionEventEnvelope(
    val protocolVersion: String,
    val eventId: String,
    val sequence: Long,
    val cursor: String,
    val type: String,
    val sessionId: String,
    val emittedAt: String?,
    val payload: RemoteSessionEventPayload,
)

data class RemoteSessionEventPayload(
    val goal: RemoteGoalState? = null,
    val planning: RemotePlanningState? = null,
    val session: RemoteSession? = null,
    val item: RemoteTimelineItem? = null,
    val items: List<RemoteTimelineItem> = emptyList(),
    val state: RemoteSessionRuntimeState? = null,
    val notice: RemoteRuntimeNotice? = null,
    val notices: List<RemoteRuntimeNotice> = emptyList(),
    val capabilitySet: RemoteRuntimeCapabilitySet? = null,
    val catalogType: String? = null,
    val modelCatalog: RemoteRuntimeModelCatalog? = null,
    val permissionCatalog: RemoteRuntimePermissionCatalog? = null,
    val eventCursor: String? = null,
    val queue: RemoteSessionQueueState? = null,
    /** `runtime.usage.updated`: `{sessionId, usage, updatedAt}`. */
    val usage: RemoteSessionUsage? = null,
    val updatedAt: String? = null,
)

data class RemoteEventRecoveryResponse(
    val events: List<RemoteSessionEventEnvelope>,
    val nextCursor: String,
    val snapshotRequired: Boolean,
    val serverTime: String?,
)

internal fun eventCursorSequence(cursor: String?): Long? {
    val value = cursor?.takeIf { it.startsWith("seq:") }?.removePrefix("seq:") ?: return null
    if (value.isBlank() || (value.length > 1 && value.startsWith('0'))) return null
    return value.toLongOrNull()?.takeIf { it >= 0L }
}

/** One frame on the multiplexed v3 control WebSocket. */
sealed interface RemoteRealtimeFrame {
    data object Ready : RemoteRealtimeFrame
    data object Keepalive : RemoteRealtimeFrame
    data class Dashboard(val frame: RemoteDashboardFrame) : RemoteRealtimeFrame
    data class SessionEvent(val sessionId: String, val event: RemoteSessionEventEnvelope) : RemoteRealtimeFrame
    data class ChannelError(val channel: String?, val code: String, val message: String) : RemoteRealtimeFrame
}

internal const val REALTIME_V3_PROTOCOL = "v3"
