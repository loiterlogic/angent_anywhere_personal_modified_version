package com.agentsanywhere.app.feature.cache

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.util.concurrent.CopyOnWriteArrayList

/**
 * Single registry for account-scoped read caches.
 *
 * Every cache keeps its own storage and TTL, but account switches, sign-out
 * and access revocation clear them through one place so no cache can be
 * forgotten (Phase 5 gap: dashboard, session history, usage and in-memory
 * session state were each cleared by different call sites).
 */
class CacheManager {
    fun interface SuspendClearer {
        suspend fun clearScope(scope: String)
    }

    private class NamedClearer(
        val name: String,
        val clearer: SuspendClearer,
    )

    private val clearers = CopyOnWriteArrayList<NamedClearer>()

    @Volatile
    var activeScope: String? = null
        private set

    fun register(name: String, clearer: SuspendClearer) {
        clearers.removeAll { it.name == name }
        clearers.add(NamedClearer(name, clearer))
    }

    fun unregister(name: String) {
        clearers.removeAll { it.name == name }
    }

    /** Called whenever the signed-in account changes or the session is restored. */
    fun onAccountScope(scope: String?) {
        activeScope = scope
    }

    /** Clear every registered cache for one account scope. */
    suspend fun clearAccount(scope: String) {
        for (entry in clearers) {
            try {
                entry.clearer.clearScope(scope)
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                // A broken cache must not stop the others or account sign-out.
            }
        }
        if (activeScope == scope) activeScope = null
    }

    suspend fun clearActiveAccount() {
        val scope = activeScope ?: return
        clearAccount(scope)
    }

    suspend fun clearAccountOffMain(scope: String) {
        withContext(Dispatchers.IO) { clearAccount(scope) }
    }

    fun registeredNames(): List<String> = clearers.map { it.name }
}
