package com.agentary.app.ui.screens.home

import android.os.SystemClock
import com.agentary.app.feature.sessions.NewSessionModelCatalog
import com.agentary.app.feature.sessions.NewSessionPermissionCatalog
import com.agentary.app.feature.sessions.NewSessionRuntimeCapabilities
import java.util.LinkedHashMap

/**
 * Last-good reads for the new session form, kept above the navigation host so
 * re-entering the form does not restart its loading placeholders.
 *
 * Each domain (capabilities, model catalog, permission catalog) records its own
 * timestamp so refreshing one catalog cannot extend the freshness of the other
 * two. The maps are access-ordered LRUs with a fixed capacity.
 */
class NewSessionDataCache(
    maxEntries: Int = DEFAULT_MAX_ENTRIES,
    private val now: () -> Long = { SystemClock.elapsedRealtime() },
) {
    private data class RuntimeDetails(
        val capabilities: NewSessionRuntimeCapabilities? = null,
        val capabilitiesAt: Long = 0L,
        val modelCatalog: NewSessionModelCatalog? = null,
        val modelCatalogAt: Long = 0L,
        val permissionCatalog: NewSessionPermissionCatalog? = null,
        val permissionCatalogAt: Long = 0L,
    )

    private val maxEntries = maxEntries.coerceAtLeast(1)
    private val homePaths = LinkedHashMap<String, String>(16, 0.75f, true)
    private val details = LinkedHashMap<Pair<String, String>, RuntimeDetails>(16, 0.75f, true)

    @Synchronized
    fun homePath(connectorId: String): String? = homePaths[connectorId]

    @Synchronized
    fun putHomePath(connectorId: String, path: String) {
        homePaths[connectorId] = path
        trimBounded(homePaths)
    }

    @Synchronized
    fun capabilities(connectorId: String, runtimeId: String): NewSessionRuntimeCapabilities? =
        details[connectorId to runtimeId]?.capabilities

    @Synchronized
    fun modelCatalog(connectorId: String, runtimeId: String): NewSessionModelCatalog? =
        details[connectorId to runtimeId]?.modelCatalog

    @Synchronized
    fun permissionCatalog(connectorId: String, runtimeId: String): NewSessionPermissionCatalog? =
        details[connectorId to runtimeId]?.permissionCatalog

    @Synchronized
    fun putCapabilities(connectorId: String, runtimeId: String, value: NewSessionRuntimeCapabilities) =
        update(connectorId, runtimeId) {
            it.copy(capabilities = value, capabilitiesAt = now())
        }

    @Synchronized
    fun putModelCatalog(connectorId: String, runtimeId: String, value: NewSessionModelCatalog) =
        update(connectorId, runtimeId) {
            it.copy(modelCatalog = value, modelCatalogAt = now())
        }

    @Synchronized
    fun putPermissionCatalog(connectorId: String, runtimeId: String, value: NewSessionPermissionCatalog) =
        update(connectorId, runtimeId) {
            it.copy(permissionCatalog = value, permissionCatalogAt = now())
        }

    @Synchronized
    fun isCapabilitiesFresh(connectorId: String, runtimeId: String, maxAgeMillis: Long): Boolean {
        val entry = details[connectorId to runtimeId] ?: return false
        return entry.capabilities != null && isFresh(entry.capabilitiesAt, maxAgeMillis)
    }

    @Synchronized
    fun isModelCatalogFresh(connectorId: String, runtimeId: String, maxAgeMillis: Long): Boolean {
        val entry = details[connectorId to runtimeId] ?: return false
        return entry.modelCatalog != null && isFresh(entry.modelCatalogAt, maxAgeMillis)
    }

    @Synchronized
    fun isPermissionCatalogFresh(connectorId: String, runtimeId: String, maxAgeMillis: Long): Boolean {
        val entry = details[connectorId to runtimeId] ?: return false
        return entry.permissionCatalog != null && isFresh(entry.permissionCatalogAt, maxAgeMillis)
    }

    private fun isFresh(at: Long, maxAgeMillis: Long): Boolean =
        at > 0L && now() - at <= maxAgeMillis

    private fun update(connectorId: String, runtimeId: String, transform: (RuntimeDetails) -> RuntimeDetails) {
        val key = connectorId to runtimeId
        details[key] = transform(details[key] ?: RuntimeDetails())
        trimBounded(details)
    }

    private fun <K, V> trimBounded(map: LinkedHashMap<K, V>) {
        while (map.size > maxEntries) {
            val eldest = map.entries.iterator()
            if (!eldest.hasNext()) break
            eldest.next()
            eldest.remove()
        }
    }

    companion object {
        const val DEFAULT_MAX_ENTRIES = 64
    }
}

internal const val NEW_SESSION_DETAILS_TTL_MILLIS: Long = 5 * 60_000L
