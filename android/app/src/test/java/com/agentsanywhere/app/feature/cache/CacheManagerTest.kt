package com.agentsanywhere.app.feature.cache

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withContext
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class CacheManagerTest {
    @Test fun clearsEveryRegisteredCacheForTheLeavingScopeOnly() = runBlocking {
        val manager = CacheManager()
        val cleared = mutableListOf<String>()
        manager.register("dashboard") { scope -> cleared += "dashboard:$scope" }
        manager.register("history") { scope -> cleared += "history:$scope" }
        manager.onAccountScope("alice")

        manager.clearAccount("alice")

        assertEquals(
            listOf("dashboard:alice", "history:alice").toSet(),
            cleared.toSet(),
        )
        assertNull(manager.activeScope)
    }

    @Test fun aFailingCacheDoesNotBlockTheRest() = runBlocking {
        val manager = CacheManager()
        val cleared = mutableListOf<String>()
        manager.register("broken") { error("disk gone") }
        manager.register("history") { scope -> cleared += scope }

        manager.clearAccount("bob")

        assertEquals(listOf("bob"), cleared)
    }

    @Test fun reRegisterReplacesAndUnregisterRemoves() = runBlocking {
        val manager = CacheManager()
        val cleared = mutableListOf<String>()
        manager.register("usage") { cleared += "old" }
        manager.register("usage") { scope -> cleared += "new:$scope" }
        assertEquals(listOf("usage"), manager.registeredNames())
        manager.unregister("usage")
        manager.clearAccount("alice")
        assertEquals(emptyList<String>(), cleared)

        manager.register("usage") { scope -> cleared += "new:$scope" }
        manager.clearAccount("alice")
        assertEquals(listOf("new:alice"), cleared)
    }

    @Test fun clearActiveAccountOnlyClearsTheTrackedAccount() = runBlocking {
        val manager = CacheManager()
        val cleared = mutableListOf<String>()
        manager.register("dashboard") { scope -> cleared += scope }
        manager.clearActiveAccount()
        assertEquals(emptyList<String>(), cleared)

        manager.onAccountScope("carol")
        manager.clearActiveAccount()
        assertEquals(listOf("carol"), cleared)
        assertNull(manager.activeScope)
    }
    @Test fun clearAccountRunsOffTheMainThread() = runBlocking {
        val manager = CacheManager()
        val threads = mutableListOf<String>()
        manager.register("disk") { _ -> threads += Thread.currentThread().name }
        val caller = Thread.currentThread().name
        withContext(Dispatchers.Unconfined) { manager.clearAccount("alice") }
        val clearedOn = threads.single()
        assertTrue(clearedOn != caller)
        assertFalse(clearedOn.startsWith("main"))
    }

}
