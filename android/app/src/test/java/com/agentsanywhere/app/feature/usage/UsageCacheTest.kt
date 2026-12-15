package com.agentsanywhere.app.feature.usage

import com.agentsanywhere.app.api.UsageDimension
import com.agentsanywhere.app.api.UsagePeriod
import com.agentsanywhere.app.api.UsageQuery
import com.agentsanywhere.app.feature.cache.OfflineReadStore
import com.agentsanywhere.app.feature.cache.offlineAccountScope
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.runBlocking
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.time.LocalDate

class UsageCacheTest {
    @Test
    fun reportKeyIsFilesystemSafeAndRepresentsTheWireInputs() {
        val query = UsageQuery(filters = mapOf(UsageDimension.Project to setOf("../a/b", "a,b"), UsageDimension.Model to setOf("m")))
        val reordered = query.copy(filters = mapOf(UsageDimension.Model to setOf("m"), UsageDimension.Project to setOf("a,b", "../a/b")))
        val key = query.cacheKey("Asia/Shanghai")
        assertTrue(key.matches(Regex("[a-f0-9]{64}")))
        assertEquals(key, reordered.cacheKey("Asia/Shanghai"))
        assertNotEquals(key, query.cacheKey("Asia/Tokyo"))
        val project = UsageDimension.Project
        assertNotEquals(
            UsageQuery(filters = mapOf(project to setOf("a,b"))).cacheKey("Asia/Shanghai"),
            UsageQuery(filters = mapOf(project to setOf("a", "b"))).cacheKey("Asia/Shanghai"),
        )
        val custom = query.copy(period = UsagePeriod.Custom, from = LocalDate.of(2026, 1, 1), to = LocalDate.of(2026, 1, 2))
        assertNotEquals(custom.cacheKey("Asia/Shanghai"), custom.copy(to = custom.to!!.plusDays(1)).cacheKey("Asia/Shanghai"))
    }

    @Test
    fun accountIsolationAndInvalidationRejectsOlderWrites() = runBlocking {
        val reports = FakeStore()
        val settings = FakeStore()
        val cache = UsageCache(reports, settings)
        val first = checkNotNull(offlineAccountScope("https://one.test", "same-user"))
        val second = checkNotNull(offlineAccountScope("https://two.test", "same-user"))
        val third = checkNotNull(offlineAccountScope("https://one.test", "other-user"))
        val key = UsageQuery().cacheKey("Asia/Shanghai")
        val body = JSONObject("""{
            "timeZone":"Asia/Shanghai","totals":{"tokens":1,"costCny":"0"},
            "rankings":{"models":[],"tools":[],"projects":[]},
            "options":{"models":[],"tools":[],"projects":[],"channels":[],"groups":[]},
            "days":[],"hours":[],"largestSessions":[],"peak":[]
        }""")
        val old = cache.generation()
        cache.writeReport(first, key, body, old)
        assertEquals(1L, cache.readReport(first, key)?.totals?.tokens)
        assertNull(cache.readReport(second, key))
        assertNull(cache.readReport(third, key))
        cache.writeReport(second, key, body, old)
        settings.write(first, "settings", byteArrayOf(1))

        cache.invalidate(first)
        cache.writeReport(first, key, body, old)
        cache.writeSettings(first, body, old)
        assertNull(cache.readReport(first, key))
        assertNull(settings.read(first, "settings"))
        assertEquals(1L, cache.readReport(second, key)?.totals?.tokens)
        cache.writeReport(first, key, body, cache.generation())
        assertEquals(1L, cache.readReport(first, key)?.totals?.tokens)
    }

    @Test
    fun sameKeySharesARequestAndCancellingOneWaiterDoesNotCancelTheOther() = runBlocking {
        val flights = UsageReadFlights<String, Int>(this)
        val entered = CompletableDeferred<Unit>()
        val allow = CompletableDeferred<Unit>()
        var calls = 0
        val first = async { flights.read("report") { calls++; entered.complete(Unit); allow.await(); 42 } }
        entered.await()
        val second = async(start = CoroutineStart.UNDISPATCHED) { flights.read("report") { error("duplicate") } }
        first.cancelAndJoin()
        assertEquals(7, flights.read("different-zone") { 7 })
        allow.complete(Unit)
        assertEquals(42, second.await())
        assertEquals(1, calls)
        assertEquals(43, flights.read("report") { 43 }) // manual refresh after completion
    }

    private class FakeStore : OfflineReadStore {
        private val entries = mutableMapOf<Pair<String, String>, ByteArray>()
        override suspend fun read(scope: String, key: String): ByteArray? = entries[scope to key]
        override suspend fun write(scope: String, key: String, bytes: ByteArray) { entries[scope to key] = bytes }
        override suspend fun remove(scope: String, key: String) { entries.remove(scope to key) }
        override suspend fun clearScope(scope: String) { entries.keys.removeAll { it.first == scope } }
    }
}
