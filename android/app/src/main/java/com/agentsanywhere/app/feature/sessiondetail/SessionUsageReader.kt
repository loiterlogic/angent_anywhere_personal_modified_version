package com.agentsanywhere.app.feature.sessiondetail

import com.agentsanywhere.app.api.UsageMetric
import com.agentsanywhere.app.api.UsageSession
import java.math.BigDecimal
import java.util.concurrent.ConcurrentHashMap

/**
 * The usage API keys a session by its native DSH id; the platform session keeps
 * that id in `externalSessionId`. The read is shared by the composer strip and
 * the turn cost, and it is only refreshed when a turn settles, so an open
 * session costs one request per completed turn.
 */
internal class SessionUsageReader {
    private val entries = ConcurrentHashMap<String, Entry>()

    fun read(sessionId: String, externalSessionId: String?): UsageSession? =
        externalSessionId?.takeIf(String::isNotBlank)?.let { entries[sessionId]?.session }

    fun isStale(sessionId: String): Boolean = entries[sessionId]?.let { !it.fresh } ?: true

    fun store(sessionId: String, session: UsageSession) {
        entries[sessionId] = Entry(session, fresh = true)
    }

    fun consume(sessionId: String) {
        entries[sessionId]?.let { entries[sessionId] = it.copy(fresh = false) }
    }

    fun clear(sessionId: String) {
        entries.remove(sessionId)
    }

    private data class Entry(val session: UsageSession, val fresh: Boolean)
}

internal val UsageMetric.inputTokens: Long? get() = this["inputTokens"]
internal val UsageMetric.outputTokens: Long? get() = this["outputTokens"]
internal val UsageMetric.cacheReadTokens: Long? get() = this["cacheReadTokens"]
internal val UsageMetric.cacheWriteTokens: Long? get() = this["cacheWriteTokens"]
internal val UsageMetric.calls: Long? get() = this["calls"]
internal val UsageMetric.cacheTokens: Long get() = (cacheReadTokens ?: 0L) + (cacheWriteTokens ?: 0L)

/** Splitrail counts combined cache in the read field; the hit rate excludes it. */
internal fun UsageSession.cacheHitRate(): Double? {
    val input = totals.inputTokens ?: return null
    val read = totals.cacheReadTokens ?: return null
    val denominator = input + read
    return if (denominator <= 0L) null else read.toDouble() / denominator
}

internal fun UsageSession.turnMetric(turnId: String?): UsageMetric? =
    turnId?.let { turns[it] } ?: turns.values.lastOrNull()

internal fun BigDecimal.isZeroCost(): Boolean = signum() == 0
