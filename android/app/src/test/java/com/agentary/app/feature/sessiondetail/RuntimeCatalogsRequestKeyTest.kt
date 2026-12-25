package com.agentary.app.feature.sessiondetail

import com.agentary.app.api.RemoteRuntimeModel
import com.agentary.app.api.RemoteRuntimeModelCatalog
import com.agentary.app.api.RemoteRuntimePermissionCatalog
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class RuntimeCatalogsRequestKeyTest {
    @Test
    fun concurrentModelAndPermissionLoadsKeepTheirOwnRequestKeys() {
        val catalogs = RuntimeCatalogs().beginModel("sess").beginPermission("sess")
        val modelKey = catalogs.modelRequestKey!!
        val permissionKey = catalogs.permissionRequestKey!!
        assertTrue(catalogs.modelLoading)
        assertTrue(catalogs.permissionLoading)

        val modelCatalog = RemoteRuntimeModelCatalog(
            runtime = "claude",
            revision = 1,
            models = listOf(RemoteRuntimeModel(id = "claude-opus-5-6", selectionId = "claude-opus-5-6", displayName = "商汤小浣熊 · DeepSeek-V4.1", description = null, default = true, reasoningItems = emptyList(), metadata = mapOf("enabled" to true))),
        )
        val appliedModel = catalogs.applyModel(modelKey, modelCatalog)
        assertFalse(appliedModel.modelLoading)
        assertEquals(1, appliedModel.model?.models?.size)
        // Slow permission response must still apply after the model was applied.
        val applied = appliedModel.applyPermission(permissionKey, RemoteRuntimePermissionCatalog(runtime = "claude", revision = 1, permissions = emptyList()))
        assertFalse(applied.permissionLoading)
        assertNull(applied.permissionErrorMessage)
        assertTrue(applied.model?.models?.isNotEmpty() == true)
    }
}
