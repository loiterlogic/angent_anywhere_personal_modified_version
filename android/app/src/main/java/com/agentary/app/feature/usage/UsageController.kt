package com.agentary.app.feature.usage

import com.agentary.app.api.UsageApi
import com.agentary.app.api.UsagePeak
import com.agentary.app.api.UsageQuery
import com.agentary.app.api.UsageRates
import com.agentary.app.api.UsageReport
import com.agentary.app.api.UsageSettings
import com.agentary.app.feature.auth.AuthSessionReader
import com.agentary.app.feature.cache.offlineAccountScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext

internal class UsageController(
    private val api: UsageApi,
    private val auth: AuthSessionReader,
    private val cache: UsageCache?,
    readScope: CoroutineScope,
) {
    // Binding each controller to one login also prevents picker results from crossing accounts.
    private val origin = auth.readServerUrl()
    private val userId = auth.readUserId()
    private val authSessionId = auth.readAuthSessionId()

    private val account = offlineAccountScope(origin, userId)
    private val reportFlights = UsageReadFlights<Pair<String, Long>, Result<UsageReport>>(readScope)
    private val settingsFlights = UsageReadFlights<Long, Result<UsageSettings>>(readScope)
    private val reportRequests = Semaphore(2)

    private val memoryLock = Any()
    private var memoryReports = mutableMapOf<String, UsageReport>()
    private var memorySettings: UsageSettings? = null
    private var memoryGeneration = -1L

    private suspend fun currentGeneration() = cache?.generation() ?: 0L

    /** Last successful read kept in memory so a re-entered screen paints before the network answers. */
    fun rememberedReport(query: UsageQuery, timeZone: String): UsageReport? = synchronized(memoryLock) {
        memoryReports[query.cacheKey(timeZone)]
    }

    fun rememberedSettings(): UsageSettings? = synchronized(memoryLock) { memorySettings }

    private fun remember(generation: Long, reportKey: String? = null, report: UsageReport? = null, settings: UsageSettings? = null) {
        synchronized(memoryLock) {
            if (memoryGeneration != generation) {
                memoryGeneration = generation
                memoryReports = mutableMapOf()
                memorySettings = null
            }
            if (reportKey != null && report != null) memoryReports[reportKey] = report
            if (settings != null) memorySettings = settings
        }
    }

    private fun clearMemory() {
        synchronized(memoryLock) {
            memoryGeneration = -1L
            memoryReports = mutableMapOf()
            memorySettings = null
        }
    }

    suspend fun cachedReport(query: UsageQuery, timeZone: String): UsageReport? =
        account?.takeIf { isCurrent() }?.let { cache?.readReport(it, query.cacheKey(timeZone)) }?.takeIf { isCurrent() }

    suspend fun cachedSettings(): UsageSettings? =
        account?.takeIf { isCurrent() }?.let { cache?.readSettings(it) }?.takeIf { isCurrent() }

    suspend fun report(query: UsageQuery, timeZone: String): Result<UsageReport> {
        val key = query.cacheKey(timeZone)
        while (true) {
            val generation = currentGeneration()
            val result = reportFlights.read(key to generation) {
                reportRequests.withPermit {
                    request { token ->
                        check(generation == currentGeneration())
                        val (report, body) = api.report(origin, token, query, timeZone)
                        check(isCurrent())
                        account?.let { cache?.writeReport(it, key, body, generation) }
                        report
                    }
                }
            }
            if (generation == currentGeneration()) {
                result.getOrNull()?.let { remember(generation, reportKey = key, report = it) }
                return result
            }
        }
    }

    suspend fun settings(): Result<UsageSettings> {
        while (true) {
            val generation = currentGeneration()
            val result = settingsFlights.read(generation) {
                request { token ->
                    val (settings, body) = api.settings(origin, token)
                    check(isCurrent())
                    account?.let { cache?.writeSettings(it, body, generation) }
                    settings
                }
            }
            if (generation == currentGeneration()) {
                result.getOrNull()?.let { remember(generation, settings = it) }
                return result
            }
        }
    }

    suspend fun savePrice(model: String, rates: UsageRates, peak: UsagePeak?) = mutate { token ->
        api.savePrice(origin, token, model, rates, peak)
    }

    private fun isCurrent(): Boolean =
        auth.readServerUrl() == origin && auth.readUserId() == userId && auth.readAuthSessionId() == authSessionId

    private fun token(): String {
        check(isCurrent())
        return auth.readAccessToken().also { check(it.isNotBlank()) }
    }

    private suspend fun <T> mutate(work: (String) -> T): Result<T> = request { token ->
        val value = work(token)
        // Even if the screen left, a successful write changed the server's data.
        withContext(NonCancellable) {
            account?.let { cache?.invalidate(it) }
            clearMemory()
        }
        value
    }

    private suspend fun <T> request(work: suspend (String) -> T): Result<T> = withContext(Dispatchers.IO) {
        try {
            Result.success(work(token()))
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            Result.failure(error)
        }
    }

}
