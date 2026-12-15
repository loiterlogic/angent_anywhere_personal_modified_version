package com.agentsanywhere.app.feature.usage

import android.content.Context
import com.agentsanywhere.app.api.UsagePeriod
import com.agentsanywhere.app.api.UsageQuery
import com.agentsanywhere.app.api.UsageReport
import com.agentsanywhere.app.api.UsageSettings
import com.agentsanywhere.app.api.parseUsageReport
import com.agentsanywhere.app.api.parseUsageSettings
import com.agentsanywhere.app.feature.cache.OfflineReadCache
import com.agentsanywhere.app.feature.cache.OfflineReadStore
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.security.MessageDigest

/** Last-good reads only. Old `cacheDir/usage` entries lacked origin isolation and aren't reused. */
internal class UsageCache(
    private val reports: OfflineReadStore,
    private val settings: OfflineReadStore,
) {
    constructor(context: Context) : this(
        OfflineReadCache(context, "usage-reports-v1", 16, 2 * MIB, 12L * MIB, TTL_MILLIS),
        OfflineReadCache(context, "usage-settings-v1", 4, MIB, 2L * MIB, TTL_MILLIS),
    )

    private val lock = Mutex()
    // Global generation keeps the invalidation bookkeeping bounded. The disk clear is account-local.
    private var generation = 0L

    suspend fun generation(): Long = lock.withLock { generation }

    suspend fun readReport(scope: String, key: String): UsageReport? =
        read(reports, scope, key, JSONObject::parseUsageReport)

    suspend fun readSettings(scope: String): UsageSettings? =
        read(settings, scope, SETTINGS_KEY, JSONObject::parseUsageSettings)

    suspend fun writeReport(scope: String, key: String, body: JSONObject, startedAt: Long) {
        write(reports, scope, key, body, startedAt)
    }

    suspend fun writeSettings(scope: String, body: JSONObject, startedAt: Long) {
        write(settings, scope, SETTINGS_KEY, body, startedAt)
    }

    /** A write can change any report and settings (e.g. price versions and display timezone). */
    suspend fun invalidate(scope: String) = lock.withLock {
        generation++
        reports.clearScope(scope)
        settings.clearScope(scope)
    }

    private suspend fun <T> read(
        store: OfflineReadStore,
        scope: String,
        key: String,
        parse: (JSONObject) -> T,
    ): T? = withContext(Dispatchers.IO) {
        lock.withLock {
            val bytes = store.read(scope, key) ?: return@withLock null
            runCatching { parse(JSONObject(bytes.decodeToString())) }.getOrElse {
                store.remove(scope, key)
                null
            }
        }
    }

    private suspend fun write(store: OfflineReadStore, scope: String, key: String, body: JSONObject, startedAt: Long) {
        withContext(Dispatchers.IO) {
            lock.withLock {
                if (startedAt == generation) store.write(scope, key, body.toString().encodeToByteArray())
            }
        }
    }

    private companion object {
        const val SETTINGS_KEY = "settings"
        const val MIB = 1024 * 1024
        const val TTL_MILLIS = 24L * 60 * 60 * 1000
    }
}

/** Same inputs as the wire query. Length prefixes distinguish delimiters inside filter values. */
internal fun UsageQuery.cacheKey(timeZone: String): String {
    val input = buildString {
        fun field(value: String) { append(value.length).append(':').append(value) }
        field(period.wire)
        field(timeZone)
        if (period == UsagePeriod.Custom) {
            field(from?.toString().orEmpty())
            field(to?.toString().orEmpty())
        }
        filters.toSortedMap(compareBy { it.parameter }).forEach { (dimension, values) ->
            if (values.isNotEmpty()) {
                field(dimension.parameter)
                field(values.size.toString())
                values.sorted().forEach(::field)
            }
        }
    }
    return MessageDigest.getInstance("SHA-256").digest(input.encodeToByteArray())
        .joinToString("") { "%02x".format(it) }
}
