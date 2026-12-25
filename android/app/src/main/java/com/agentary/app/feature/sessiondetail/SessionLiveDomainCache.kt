package com.agentary.app.feature.sessiondetail

import com.agentary.app.api.RemotePlanningState
import com.agentary.app.api.RemoteRuntimeCapabilities
import com.agentary.app.api.RemoteRuntimeNoticeListResponse
import com.agentary.app.api.RemoteSessionQueueState
import com.agentary.app.api.RemoteSessionResponse
import com.agentary.app.api.RemoteSessionRuntimeStateResponse
import com.agentary.app.api.RemoteSessionUsageResponse

/**
 * Short-lived in-memory reuse of the REST runtime domains read for a session.
 *
 * Every v3 connection activation (reconnect, transient socket drop, quick
 * return to foreground) asks for the same six domains. When nothing in that
 * domain changed through a realtime event or a local observation since the
 * last authoritative read, replaying that read avoids a six-request burst.
 * Authority is still re-observed: entries expire after [ttlMillis], are
 * dropped when a domain's live event or local action arrives, and are scoped
 * to the account/session so an account switch cannot reuse another user's
 * facts.
 */
internal class SessionLiveDomainCache(
    private val ttlMillis: Long = DEFAULT_TTL_MILLIS,
    private val clock: () -> Long = { System.nanoTime() / 1_000_000L },
) {
    private data class Entry(val value: Any, val at: Long)

    private val entries = HashMap<String, Entry>()
    private var scope: String? = null

    @Synchronized
    fun useScope(scope: String) {
        if (this.scope != scope) {
            entries.clear()
            this.scope = scope
        }
    }

    @Synchronized
    fun <T : Any> get(scope: String, sessionId: String, domain: String, type: Class<T>): T? {
        if (this.scope != scope) return null
        val entry = entries[domainKey(scope, sessionId, domain)] ?: return null
        if (clock() - entry.at > ttlMillis) {
            entries.remove(domainKey(scope, sessionId, domain))
            return null
        }
        return if (type.isInstance(entry.value)) type.cast(entry.value) else null
    }

    @Synchronized
    fun put(scope: String, sessionId: String, domain: String, value: Any) {
        if (this.scope != scope) return
        val now = clock()
        entries[domainKey(scope, sessionId, domain)] = Entry(value, now)
        if (entries.size > MAX_ENTRIES) {
            entries.entries.removeAll { now - it.value.at > ttlMillis }
            while (entries.size > MAX_ENTRIES) {
                val oldest = entries.entries.minByOrNull { it.value.at } ?: break
                entries.remove(oldest.key)
            }
        }
    }

    /** Drop one domain after a live event or local observation changed it. */
    @Synchronized
    fun invalidate(scope: String, sessionId: String, domain: String) {
        if (this.scope != scope) return
        entries.remove(domainKey(scope, sessionId, domain))
    }

    @Synchronized
    fun invalidateSession(scope: String, sessionId: String) {
        if (this.scope != scope) return
        entries.keys.removeAll { it.startsWith("$scope\u0000$sessionId\u0000") }
    }

    @Synchronized
    fun clear() {
        entries.clear()
    }

    private fun domainKey(scope: String, sessionId: String, domain: String) =
        "$scope\u0000$sessionId\u0000$domain"

    companion object {
        const val DEFAULT_TTL_MILLIS = 8_000L
        private const val MAX_ENTRIES = 64
    }
}

internal object LiveDomainNames {
    const val META = "meta"
    const val RUNTIME = "runtime"
    const val CAPABILITIES = "capabilities"
    const val NOTICES = "notices"
    const val PLANNING = "planning"
    const val QUEUE = "queue"
    const val USAGE = "usage"
}

/** Typed accessors used by [SessionDetailController] so call sites stay readable. */
internal fun SessionLiveDomainCache.meta(scope: String, sessionId: String): RemoteSessionResponse? =
    get(scope, sessionId, LiveDomainNames.META, RemoteSessionResponse::class.java)

internal fun SessionLiveDomainCache.runtime(scope: String, sessionId: String): RemoteSessionRuntimeStateResponse? =
    get(scope, sessionId, LiveDomainNames.RUNTIME, RemoteSessionRuntimeStateResponse::class.java)

internal fun SessionLiveDomainCache.capabilities(scope: String, sessionId: String): RemoteRuntimeCapabilities? =
    get(scope, sessionId, LiveDomainNames.CAPABILITIES, RemoteRuntimeCapabilities::class.java)

internal fun SessionLiveDomainCache.notices(scope: String, sessionId: String): RemoteRuntimeNoticeListResponse? =
    get(scope, sessionId, LiveDomainNames.NOTICES, RemoteRuntimeNoticeListResponse::class.java)

internal fun SessionLiveDomainCache.planning(scope: String, sessionId: String): RemotePlanningState? =
    get(scope, sessionId, LiveDomainNames.PLANNING, RemotePlanningState::class.java)

internal fun SessionLiveDomainCache.queue(scope: String, sessionId: String): RemoteSessionQueueState? =
    get(scope, sessionId, LiveDomainNames.QUEUE, RemoteSessionQueueState::class.java)

internal fun SessionLiveDomainCache.usage(scope: String, sessionId: String): RemoteSessionUsageResponse? =
    get(scope, sessionId, LiveDomainNames.USAGE, RemoteSessionUsageResponse::class.java)
