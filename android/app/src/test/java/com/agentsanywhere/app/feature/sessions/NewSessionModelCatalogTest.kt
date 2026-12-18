package com.agentsanywhere.app.feature.sessions

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class NewSessionModelCatalogTest {
    private fun capabilities(modelUsable: Boolean?): NewSessionRuntimeCapabilities =
        NewSessionRuntimeCapabilities(
            connectorId = "device",
            revision = 1,
            capabilities = listOfNotNull(
                modelUsable?.let { usable ->
                    NewSessionRuntimeCapability(
                        capabilityId = MODEL_CATALOG_CAPABILITY,
                        version = "1",
                        scope = "runtime",
                        runtime = "antigravity-desktop",
                        sessionId = null,
                        supported = usable,
                        available = usable,
                        allowed = usable,
                        unavailableReason = null,
                        parameters = emptyMap(),
                        runtimeId = "rti_x",
                        runtimeType = "antigravity-desktop",
                    )
                },
            ),
            serverTime = null,
        )

    private fun state(usable: Boolean?) = NewSessionRuntimeSelectionState(
        connectorId = "device",
        runtimes = emptyList(),
        selectedRuntimeId = "rti_x",
        requestKey = NewSessionRuntimeRequestKey("device", "rti_x", 1),
    ).applyCapabilities(NewSessionRuntimeRequestKey("device", "rti_x", 1), capabilities(usable))

    @Test
    fun unknownCapabilitiesReportNoDecision() {
        assertNull(NewSessionRuntimeSelectionState().modelCatalogUsable)
    }

    @Test
    fun runtimeWithoutModelCatalogNeverShowsModels() {
        assertEquals(false, state(false).modelCatalogUsable)
    }

    @Test
    fun preparedCatalogIsIgnoredWhenTheCapabilityIsMissing() {
        val prepared = state(false)
        val applied = prepared.applyModelCatalog(
            NewSessionRuntimeRequestKey("device", "rti_x", 1),
            NewSessionModelCatalog(
                runtime = "antigravity-desktop",
                revision = 1,
                models = emptyList(),
                serverTime = null,
                runtimeId = "rti_x",
                runtimeType = "antigravity-desktop",
            ),
        )
        assertNull(applied.modelCatalog.data)
        assertNull(applied.selectedModel)
    }
}
