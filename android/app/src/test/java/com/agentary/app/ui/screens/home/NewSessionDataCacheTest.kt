package com.agentary.app.ui.screens.home

import com.agentary.app.feature.sessions.NewSessionModelCatalog
import com.agentary.app.feature.sessions.NewSessionPermissionCatalog
import com.agentary.app.feature.sessions.NewSessionRuntimeCapabilities
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class NewSessionDataCacheTest {
    private val capabilities = NewSessionRuntimeCapabilities(
        connectorId = "connector",
        revision = 1,
        capabilities = emptyList(),
        serverTime = null,
    )
    private val modelCatalog = NewSessionModelCatalog(
        runtime = "codex",
        revision = 1,
        models = emptyList(),
        serverTime = null,
    )
    private val permissionCatalog = NewSessionPermissionCatalog(
        runtime = "codex",
        revision = 1,
        permissions = emptyList(),
        serverTime = null,
    )

    @Test
    fun eachDomainKeepsItsOwnFreshnessTimestamp() {
        var now = 1_000L
        val cache = NewSessionDataCache(now = { now })
        cache.putCapabilities("connector", "codex", capabilities)
        cache.putPermissionCatalog("connector", "codex", permissionCatalog)

        now = 5_000L
        cache.putModelCatalog("connector", "codex", modelCatalog)

        // The later model catalog write does not extend capabilities or permissions.
        assertFalse(cache.isCapabilitiesFresh("connector", "codex", 2_000L))
        assertFalse(cache.isPermissionCatalogFresh("connector", "codex", 2_000L))
        assertTrue(cache.isModelCatalogFresh("connector", "codex", 2_000L))
    }

    @Test
    fun entriesAreBoundedWithLruEviction() {
        val cache = NewSessionDataCache(maxEntries = 2, now = { 1_000L })
        cache.putCapabilities("connector", "r1", capabilities)
        cache.putCapabilities("connector", "r2", capabilities)
        assertNotNull(cache.capabilities("connector", "r1"))
        cache.putCapabilities("connector", "r3", capabilities)

        assertNull(cache.capabilities("connector", "r2"))
        assertNotNull(cache.capabilities("connector", "r1"))
        assertNotNull(cache.capabilities("connector", "r3"))
    }

    @Test
    fun homePathsAreBoundedToo() {
        val cache = NewSessionDataCache(maxEntries = 2, now = { 1_000L })
        cache.putHomePath("a", "/a")
        cache.putHomePath("b", "/b")
        assertNotNull(cache.homePath("a"))
        cache.putHomePath("c", "/c")
        assertNull(cache.homePath("b"))
        assertNotNull(cache.homePath("a"))
        assertNotNull(cache.homePath("c"))
    }
}
