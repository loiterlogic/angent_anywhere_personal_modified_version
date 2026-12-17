package com.agentsanywhere.app.feature.usage

import android.content.Context
import android.net.Uri
import com.agentsanywhere.app.api.UsageApi
import com.agentsanywhere.app.api.UsageBudget
import com.agentsanywhere.app.api.UsageBudgetState
import com.agentsanywhere.app.api.UsageChannel
import com.agentsanywhere.app.api.UsageDisplay
import com.agentsanywhere.app.api.UsageExportFormat
import com.agentsanywhere.app.api.UsageGroup
import com.agentsanywhere.app.api.UsageImportFormat
import com.agentsanywhere.app.api.UsagePeak
import com.agentsanywhere.app.api.UsageQuery
import com.agentsanywhere.app.api.UsageRates
import com.agentsanywhere.app.api.UsageReport
import com.agentsanywhere.app.api.UsageSettings
import com.agentsanywhere.app.feature.auth.AuthSessionReader
import com.agentsanywhere.app.feature.cache.offlineAccountScope
import java.io.File
import java.io.IOException
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import kotlinx.coroutines.withContext

internal const val USAGE_IMPORT_LIMIT = 32L * 1024 * 1024
internal class UsageFileTooLarge : IOException()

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

    private suspend fun currentGeneration() = cache?.generation() ?: 0L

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
            if (generation == currentGeneration()) return result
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
            if (generation == currentGeneration()) return result
        }
    }

    suspend fun budget(): Result<UsageBudgetState> = request { token -> api.budget(origin, token) }
    suspend fun saveBudget(budget: UsageBudget): Result<UsageBudgetState> = mutate { token ->
        api.saveBudget(origin, token, budget)
    }

    suspend fun session(tool: String, id: String) = request { token -> api.session(origin, token, tool, id) }
    suspend fun savePrice(model: String, rates: UsageRates, peak: UsagePeak?) = mutate { token ->
        api.savePrice(origin, token, model, rates, peak)
    }
    suspend fun saveDisplay(display: UsageDisplay) = mutate { token -> api.saveDisplay(origin, token, display) }
    suspend fun saveChannel(channel: UsageChannel) = mutate { token -> api.saveChannel(origin, token, channel) }
    suspend fun saveGroup(group: UsageGroup) = mutate { token -> api.saveGroup(origin, token, group) }

    suspend fun import(context: Context, uri: Uri, format: UsageImportFormat, timeZone: String) = mutate {
        val resolver = context.contentResolver
        withTemporaryFile(context) { file ->
            val source = resolver.openInputStream(uri) ?: throw IOException("Document could not be opened")
            source.use { input ->
                file.outputStream().use { output ->
                    val buffer = ByteArray(32 * 1024)
                    var size = 0L
                    while (true) {
                        val count = input.read(buffer)
                        if (count == -1) break
                        size += count
                        if (size > USAGE_IMPORT_LIMIT) throw UsageFileTooLarge()
                        output.write(buffer, 0, count)
                    }
                }
            }
            api.import(origin, token(), format, timeZone, file)
        }
    }

    suspend fun export(context: Context, uri: Uri, query: UsageQuery, timeZone: String, format: UsageExportFormat) = request { token ->
        withTemporaryFile(context) { file ->
            api.export(origin, token, query, timeZone, format, file)
            token()
            val output = context.contentResolver.openOutputStream(uri, "wt") ?: throw IOException("Document could not be opened")
            output.use { stream -> file.inputStream().use { it.copyTo(stream) } }
        }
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
        withContext(NonCancellable) { account?.let { cache?.invalidate(it) } }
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

    private inline fun <T> withTemporaryFile(context: Context, block: (File) -> T): T {
        val temp = File.createTempFile("usage-", ".tmp", context.cacheDir)
        return try { block(temp) } finally { temp.delete() }
    }
}
