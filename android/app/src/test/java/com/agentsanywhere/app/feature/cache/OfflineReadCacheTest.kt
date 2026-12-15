package com.agentsanywhere.app.feature.cache

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertFalse
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import javax.crypto.spec.SecretKeySpec

class OfflineReadCacheTest {
    @get:Rule val temporary = TemporaryFolder()

    @Test fun normalizesOnlyEquivalentServersAndKeepsAccountsSeparate() {
        val scope = offlineAccountScope(" HTTPS://Example.test:443/api/v2/ ", "alice")
        assertEquals(offlineAccountScope("https://example.test", "alice"), scope)
        assertNotEquals(offlineAccountScope("https://other.test", "alice"), scope)
        assertNotEquals(offlineAccountScope("https://example.test", "bob"), scope)
        assertNotEquals(offlineAccountScope("http://example.test", "alice"), scope)
        assertNull(offlineAccountScope("https://user@example.test", "alice"))
        assertNull(offlineAccountScope("https://example.test", ""))
    }

    @Test fun reopensEncryptedEntryAndClearsOnlyTheSelectedScope() = runBlocking {
        val directory = temporary.newFolder()
        val key = "../Asia/Shanghai"
        val content = "this is the message text".toByteArray()
        cache(directory).write("alice", key, content)
        cache(directory).write("bob", key, byteArrayOf(2))
        assertArrayEquals(content, cache(directory).read("alice", key))
        assertNull(cache(directory).read("eve", key))
        val files = directory.walkTopDown().filter { it.isFile }.toList()
        assertEquals(2, files.size)
        assertFalse(files.any { it.readBytes().toString(Charsets.UTF_8).contains("this is the message text") })
        cache(directory).clearScope("alice")
        assertNull(cache(directory).read("alice", key))
        assertArrayEquals(byteArrayOf(2), cache(directory).read("bob", key))
    }

    @Test fun expiresByWriteTimeAndEvictsWhenOverBudget() = runBlocking {
        val directory = temporary.newFolder()
        var now = 100_000L
        val cache = cache(directory, clock = { now }, maxEntries = 2, maxTotalBytes = 64)
        cache.write("alice", "older", byteArrayOf(1, 1, 1, 1))
        now++
        cache.write("alice", "newer", byteArrayOf(2, 2, 2, 2))
        assertArrayEquals(byteArrayOf(1, 1, 1, 1), cache.read("alice", "older"))
        now++
        cache.write("bob", "third", byteArrayOf(3))
        assertNull(cache.read("alice", "older"))
        assertArrayEquals(byteArrayOf(2, 2, 2, 2), cache.read("alice", "newer"))
        now += 1_000L
        assertNull(cache.read("alice", "newer"))
        assertNull(cache.read("bob", "third"))
    }

    @Test fun doesNotUseCorruptTransplantedOrOversizedEntries() = runBlocking {
        val directory = temporary.newFolder()
        val cache = cache(directory)
        cache.write("alice", "first", byteArrayOf(1))
        val first = directory.walkTopDown().single { it.isFile }
        cache.write("alice", "second", byteArrayOf(2))
        val second = directory.walkTopDown().single { it.isFile && it != first }
        second.writeBytes(first.readBytes())
        assertNull(cache.read("alice", "second"))
        first.writeBytes(byteArrayOf(1))
        assertNull(cache.read("alice", "first"))
        cache.write("alice", "large", ByteArray(129))
        assertNull(cache.read("alice", "large"))
    }

    private fun cache(
        directory: File,
        clock: () -> Long = System::currentTimeMillis,
        maxEntries: Int = 4,
        maxTotalBytes: Long = 512,
    ) = OfflineReadCache(directory, "test", maxEntries, 128, maxTotalBytes, 1_000,
        { SecretKeySpec(ByteArray(32) { it.toByte() }, "AES") }, clock)
}
