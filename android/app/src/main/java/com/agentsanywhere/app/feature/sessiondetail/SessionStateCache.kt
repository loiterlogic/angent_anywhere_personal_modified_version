package com.agentsanywhere.app.feature.sessiondetail

import com.agentsanywhere.app.feature.cache.HotCacheLimit
import com.agentsanywhere.app.feature.cache.HotCachePressure
import com.agentsanywhere.app.feature.cache.SessionHotCachePolicy
import com.agentsanywhere.app.feature.cache.WeightedHotCache
import com.agentsanywhere.app.feature.cache.hotStringBytes

private const val READING_PAYLOAD_BYTES = 8 * 1024L

/** Data only. Leave room for the child to publish a final reading position during disposal. */
class SessionReadingPosition(
    var firstVisibleItemIndex: Int = 0,
    var firstVisibleItemScrollOffset: Int = 0,
    reading: List<String> = emptyList(),
) {
    var reading: List<String> = emptyList()
        set(value) {
            var bytes = 0L
            var count = 0
            for (part in value) {
                bytes += hotStringBytes(part) + 8L
                if (bytes > READING_PAYLOAD_BYTES) break
                count++
            }
            field = if (count == value.size) value else value.take(count)
        }

    init { this.reading = reading }

    internal val retainedBytes get() = 64 + READING_PAYLOAD_BYTES
}

class SessionVisit internal constructor(
    val scope: String,
    val sessionId: String,
    val token: String,
    cached: SessionDetailState?,
    val readingPosition: SessionReadingPosition,
) {
    @Volatile internal var active = true
    internal val historyWriteGeneration = java.util.concurrent.atomic.AtomicLong()
    var cached: SessionDetailState? = cached
        private set
    var latestState: SessionDetailState? = null

    internal fun consumeCached(): SessionDetailState? = cached.also { cached = null }

    internal fun retire() {
        active = false
        cached = null
        latestState = null
    }
}

/** Account-scoped, detached LRU. Active visits and their streams are not managed by memory trim. */
class SessionStateCache internal constructor(policy: SessionHotCachePolicy) {
    constructor(maxEntries: Int = 5, maxBytes: Long = 16L * 1024 * 1024) : this(
        SessionHotCachePolicy(HotCacheLimit(maxEntries.coerceAtLeast(0), maxBytes.coerceAtLeast(0)),
            SessionHotCachePolicy.forHeapClass(128, false).markdown),
    )

    private data class MarkdownKey(val sessionId: String, val text: String)
    private val historyLimit = policy.history
    private val markdownLimit = policy.markdown
    private val markdownEntries = WeightedHotCache<MarkdownKey, ParsedSessionMarkdown>(markdownLimit)
    private data class Entry(val state: SessionDetailState, val reading: SessionReadingPosition)
    private val entries = WeightedHotCache<String, Entry>(historyLimit)
    private var scope: String? = null
    private val visits = mutableMapOf<String, SessionVisit>()
    private val revoked = mutableSetOf<String>()
    private var offlineSuppressed = false

    @Synchronized
    fun open(scope: String, sessionId: String, token: String): SessionVisit {
        if (this.scope != scope) {
            clear()
            this.scope = scope
        }
        visits[sessionId]?.let { previous ->
            // Replacement can be composed before the previous composition is disposed.
            val state = previous.latestState ?: previous.cached
            if (state != null) close(previous, state) else previous.retire()
        }
        val cached = entries.remove(sessionId)
        return SessionVisit(scope, sessionId, token, cached?.state, cached?.reading ?: SessionReadingPosition())
            .also { visits[sessionId] = it }
    }

    @Synchronized
    fun isCurrent(visit: SessionVisit): Boolean = visits[visit.sessionId] === visit && visit.active && scope == visit.scope

    @Synchronized
    fun isOfflineAllowed(visit: SessionVisit): Boolean = scope == visit.scope && !offlineSuppressed && visit.sessionId !in revoked

    @Synchronized
    fun allowOffline(visit: SessionVisit) {
        if (isCurrent(visit)) revoked.remove(visit.sessionId)
    }

    @Synchronized
    fun close(visit: SessionVisit, state: SessionDetailState) {
        if (!isCurrent(visit)) return
        visit.retire()
        visits.remove(visit.sessionId)
        val session = state.session ?: return
        if (!entries.enabled || !state.initialized || session.id != visit.sessionId || visit.sessionId in revoked) return
        val timeline = state.timeline
        val messages = timeline.messages
        val readOnlyMessages = if (messages.any { row -> row.optimistic || row.attachments.any { it.localPreviewUri != null } }) {
            messages.mapNotNull { row ->
                if (row.optimistic) null
                else if (row.attachments.any { it.localPreviewUri != null }) {
                    row.copy(attachments = row.attachments.map { if (it.localPreviewUri == null) it else it.copy(localPreviewUri = null) })
                } else row
            }
        } else messages
        val saved = SessionDetailState(
            meta = SessionMeta(
                session = session.copy(connectorOnline = false, live = false, optimisticTopUntil = 0),
                offlinePreview = state.meta.offlinePreview,
                serverTime = state.meta.serverTime,
            ),
            timeline = SessionTimelineState(
                messages = readOnlyMessages,
                orderingItems = timeline.orderingItems,
                nextSeq = timeline.nextSeq,
                hasMore = timeline.hasMore,
                eventCursor = timeline.eventCursor,
            ),
            // A history page is not itself proof that all intervening stream events were consumed.
            realtime = SessionRealtimeState(
                cursor = state.realtime.cursor,
                processedEventIds = state.realtime.processedEventIds,
            ),
            initialized = true,
        )
        val size = measureSessionSnapshot(saved, visit.readingPosition.retainedBytes, entries.maxBytes)
        entries.put(visit.sessionId, Entry(saved, visit.readingPosition), size)
    }

    /** No Context, render callbacks, image bytes, permission state or stream owners in this cache. */
    @Synchronized
    internal fun markdown(visit: SessionVisit, text: String): ParsedSessionMarkdown {
        // Huge messages render normally but cannot monopolize parse retention; no hashing them.
        if (!isCurrent(visit) || visit.sessionId in revoked || !markdownEntries.enabled || text.length > 64 * 1024 ||
            hotStringBytes(text) > markdownEntries.maxBytes
        ) return parseSessionMarkdown(text)
        val key = MarkdownKey(visit.sessionId, text)
        markdownEntries[key]?.let { return it }
        val parsed = parseSessionMarkdown(text)
        markdownEntries.put(key, parsed, parsed.retainedBytes(text, markdownEntries.maxBytes))
        return parsed
    }

    @Synchronized
    fun invalidate(visit: SessionVisit) {
        if (!isCurrent(visit)) return
        entries.remove(visit.sessionId)
        markdownEntries.removeWhere { it.sessionId == visit.sessionId }
        visit.retire()
        visits.remove(visit.sessionId)
        if (revoked.size < 128) revoked.add(visit.sessionId)
        else offlineSuppressed = true // Do not re-enable an older revoked disk entry to bound tombstones.
    }

    @Synchronized
    internal fun applyPressure(pressure: HotCachePressure) {
        entries.resize(pressure.limit(historyLimit))
        markdownEntries.resize(pressure.limit(markdownLimit))
    }

    /**
     * Clears retained history, markdown parses and tombstones when the current
     * visit scope belongs to [accountScope]. Returns true if anything was cleared.
     */
    @Synchronized
    fun clearScope(accountScope: String): Boolean {
        val current = scope ?: return false
        val owner = current.substringBefore('\u0000')
        // Unscoped visits have no account identity, so sign-out clears them too.
        if (owner != "unscoped" && owner != accountScope && !current.startsWith("$accountScope\u0000")) return false
        clear()
        return true
    }

    @Synchronized
    fun clear() {
        visits.values.forEach(SessionVisit::retire)
        visits.clear()
        entries.clear()
        markdownEntries.clear()
        revoked.clear()
        offlineSuppressed = false
        scope = null
    }
}

/** Approximate ART retained bytes, with deliberately conservative object/list/reference overhead. */
private fun measureSessionSnapshot(state: SessionDetailState, readingBytes: Long, stopAfter: Long): Long {
    val session = checkNotNull(state.session)
    val timeline = state.timeline
    var bytes = 1024L + readingBytes + 8L * timeline.messages.size + 8L * timeline.orderingItems.size +
        hotStringBytes(state.meta.serverTime) + hotStringBytes(timeline.eventCursor) + hotStringBytes(state.realtime.cursor) +
        hotStringBytes(session.id) + hotStringBytes(session.connectorId) + hotStringBytes(session.projectId) +
        hotStringBytes(session.deviceName) + hotStringBytes(session.title) + hotStringBytes(session.summary) +
        hotStringBytes(session.cwd) + hotStringBytes(session.workspaceLabel) + hotStringBytes(session.runtime) +
        hotStringBytes(session.runtimeLabel) + hotStringBytes(session.statusLabel) + hotStringBytes(session.updatedAtLabel) +
        hotStringBytes(session.metaLabel) + hotStringBytes(session.sortKey) + hotStringBytes(session.runtimeId) +
        hotStringBytes(session.runtimeType) + hotStringBytes(session.runtimeName) + hotStringBytes(session.archivedAt) +
        hotStringBytes(session.sortAt)
    for (eventId in state.realtime.processedEventIds) {
        if (bytes > stopAfter) return bytes
        bytes += 64L + hotStringBytes(eventId)
    }
    for (item in timeline.orderingItems) {
        if (bytes > stopAfter) return bytes
        bytes += 48L + hotStringBytes(item.id)
    }
    for (row in timeline.messages) {
        if (bytes > stopAfter) return bytes
        bytes += 352L + hotStringBytes(row.id) + hotStringBytes(row.sourceItemId) + hotStringBytes(row.text) +
            hotStringBytes(row.status) + hotStringBytes(row.type) + hotStringBytes(row.title) +
            hotStringBytes(row.subtitle) + hotStringBytes(row.badge) + hotStringBytes(row.detail) +
            hotStringBytes(row.body) + hotStringBytes(row.contentKind) + hotStringBytes(row.command) +
            hotStringBytes(row.output) + hotStringBytes(row.input) + hotStringBytes(row.toolError) +
            hotStringBytes(row.rawContent) + hotStringBytes(row.clientMessageId) + hotStringBytes(row.contentHash) +
            hotStringBytes(row.sourceRuntime) + hotStringBytes(row.sourceItemType) + hotStringBytes(row.sourceReplacedBy) +
            hotStringBytes(row.errorMessage) + hotStringBytes(row.createdAt) + hotStringBytes(row.sourceRole)
        row.agentCall?.let { bytes += 40L + hotStringBytes(it.description) + hotStringBytes(it.parentItemId) }
        for (part in row.reasoningSegments) {
            if (bytes > stopAfter) return bytes
            bytes += 8L + hotStringBytes(part)
        }
        for (path in row.workspaceImages) {
            if (bytes > stopAfter) return bytes
            bytes += 8L + hotStringBytes(path)
        }
        for (change in row.fileChanges) {
            if (bytes > stopAfter) return bytes
            bytes += 48L + hotStringBytes(change.action) + hotStringBytes(change.path) + hotStringBytes(change.diff)
        }
        for (attachment in row.attachments) {
            if (bytes > stopAfter) return bytes
            bytes += 80L + hotStringBytes(attachment.fileId) + hotStringBytes(attachment.name) +
                hotStringBytes(attachment.mediaType) + hotStringBytes(attachment.sha256) + hotStringBytes(attachment.localPreviewUri)
        }
    }
    return bytes
}
