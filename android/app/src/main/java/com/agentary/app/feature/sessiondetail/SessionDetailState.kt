package com.agentary.app.feature.sessiondetail

import com.agentary.app.model.AgentSession

data class SessionDetailState(
    val planning: com.agentary.app.api.RemotePlanningState? = null,
    /** The server-owned message queue; replaced whole, newest revision wins. */
    val queue: com.agentary.app.api.RemoteSessionQueueState? = null,
    val meta: SessionMeta = SessionMeta(),
    val timeline: SessionTimelineState = SessionTimelineState(),
    val runtime: SessionRuntimeState = SessionRuntimeState(),
    val capabilities: EffectiveCapabilities = EffectiveCapabilities(),
    val runtimeCapabilities: RuntimeCapabilities = RuntimeCapabilities(),
    val notices: RuntimeNotices = RuntimeNotices(),
    /** Latest live context usage (`GET /runtime/usage` + `runtime.usage.updated`). */
    val usage: SessionUsageSnapshot? = null,
    val catalogs: RuntimeCatalogs = RuntimeCatalogs(),
    val commands: RuntimeCommands = RuntimeCommands(),
    val realtime: SessionRealtimeState = SessionRealtimeState(),
    val initialized: Boolean = false,
    /** Action authority is re-observed for each foreground visit, never hydrated from history. */
    val liveMetaConfirmed: Boolean = false,
    val liveNoticesConfirmed: Boolean = false,
    val actionError: String? = null,
    val sending: Boolean = false,
    val interrupting: Boolean = false,
    val selectionUpdating: Boolean = false,
    val commandExecuting: Boolean = false,
    val respondingNoticeIds: Set<String> = emptySet(),
) {
    val session: AgentSession?
        get() = meta.session

    val messages: List<TimelineMessage>
        get() = timeline.messages

    val nextSeq: Int
        get() = timeline.nextSeq

    val hasMore: Boolean
        get() = timeline.hasMore

    fun withSession(session: AgentSession?): SessionDetailState = copy(meta = meta.copy(session = session))

    internal fun withoutLiveAuthority() = copy(
        liveMetaConfirmed = false,
        liveNoticesConfirmed = false,
        runtime = SessionRuntimeState(),
        capabilities = EffectiveCapabilities(),
        runtimeCapabilities = RuntimeCapabilities(),
        notices = RuntimeNotices(),
        usage = null,
        planning = null,
        queue = null,
    )

    /**
     * A transient realtime socket disconnect only changes transport status.
     * Live HTTP-observed facts stay authoritative: actions use HTTP and the
     * session may still be online while the socket is reconnecting.
     */
    internal fun applyRealtimeConnection(
        connected: Boolean,
        recovering: Boolean,
        attempt: Int,
        error: String?,
    ) = copy(
        realtime = realtime.copy(
            connected = connected,
            recovering = recovering,
            reconnectAttempt = attempt,
            lastErrorMessage = error,
        ),
    )
}

data class SessionRealtimeState(
    val connected: Boolean = false,
    val recovering: Boolean = false,
    val reconnectAttempt: Int = 0,
    val cursor: String = "seq:0",
    val processedEventIds: Set<String> = emptySet(),
    val lastErrorMessage: String? = null,
) {
    fun rememberEvent(eventId: String, cursor: String): SessionRealtimeState {
        val remembered = (processedEventIds + eventId).let { ids ->
            if (ids.size <= MAX_PROCESSED_EVENTS) ids else ids.drop(ids.size - RETAINED_PROCESSED_EVENTS).toSet()
        }
        return copy(cursor = laterEventCursor(this.cursor, cursor), processedEventIds = remembered)
    }

    /** Batch form of [rememberEvent]: one set copy for a whole queued push. */
    fun rememberEvents(eventIds: List<String>, cursor: String): SessionRealtimeState {
        if (eventIds.isEmpty()) return copy(cursor = laterEventCursor(this.cursor, cursor))
        val remembered = LinkedHashSet<String>(processedEventIds.size + eventIds.size)
        remembered.addAll(processedEventIds)
        remembered.addAll(eventIds)
        val bounded = if (remembered.size <= MAX_PROCESSED_EVENTS) {
            remembered
        } else {
            remembered.toList().takeLast(RETAINED_PROCESSED_EVENTS).toSet()
        }
        return copy(cursor = laterEventCursor(this.cursor, cursor), processedEventIds = bounded)
    }

    private companion object {
        const val MAX_PROCESSED_EVENTS = 1_000
        const val RETAINED_PROCESSED_EVENTS = 500
    }
}

internal fun laterEventCursor(current: String, incoming: String): String {
    val currentSequence = current.removePrefix("seq:").toLongOrNull() ?: 0L
    val incomingSequence = incoming.removePrefix("seq:").toLongOrNull() ?: return current
    return if (incomingSequence >= currentSequence) incoming else current
}

data class SessionMeta(
    val session: AgentSession? = null,
    val offlinePreview: Boolean = false,
    val serverTime: String? = null,
    val isLoading: Boolean = false,
    val errorMessage: String? = null,
)

internal fun SessionDetailState.beginSnapshotLoad(clearErrors: Boolean): SessionDetailState = copy(
    meta = meta.copy(
        isLoading = true,
        errorMessage = if (clearErrors) null else meta.errorMessage,
    ),
    timeline = timeline.copy(
        isLoading = true,
        loadingOlder = false,
        historyGeneration = timeline.historyGeneration + 1,
        errorMessage = if (clearErrors) null else timeline.errorMessage,
    ),
    runtime = runtime.copy(
        isLoading = true,
        errorMessage = if (clearErrors) null else runtime.errorMessage,
    ),
    capabilities = capabilities.copy(
        isLoading = true,
        errorMessage = if (clearErrors) null else capabilities.errorMessage,
    ),
    notices = notices.copy(
        isLoading = true,
        errorMessage = if (clearErrors) null else notices.errorMessage,
    ),
)

internal fun SessionDetailState.completeSnapshotLoad(): SessionDetailState = copy(
    meta = meta.copy(isLoading = false, errorMessage = null),
    timeline = timeline.copy(isLoading = false, loadingOlder = false, errorMessage = null),
    runtime = runtime.copy(isLoading = false, errorMessage = null),
    capabilities = capabilities.copy(isLoading = false, errorMessage = null),
    notices = notices.copy(isLoading = false, errorMessage = null),
)

internal fun SessionDetailState.failSnapshotLoad(message: String?): SessionDetailState = copy(
    meta = meta.copy(isLoading = false, errorMessage = meta.errorMessage ?: message),
    timeline = timeline.copy(
        isLoading = false,
        loadingOlder = false,
        errorMessage = timeline.errorMessage ?: message,
    ),
    runtime = runtime.copy(isLoading = false, errorMessage = runtime.errorMessage ?: message),
    capabilities = capabilities.copy(isLoading = false, errorMessage = capabilities.errorMessage ?: message),
    notices = notices.copy(isLoading = false, errorMessage = notices.errorMessage ?: message),
)
