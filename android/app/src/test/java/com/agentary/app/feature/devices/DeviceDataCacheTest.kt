package com.agentary.app.feature.devices

import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Test

class DeviceDataCacheTest {
    @Test
    fun mapsAreBoundedWithLruEviction() {
        val cache = DeviceDataCache(maxEntries = 2)
        cache.putMetrics("d1", DeviceMetricsState())
        cache.putMetrics("d2", DeviceMetricsState())
        assertNotNull(cache.metrics("d1"))
        cache.putMetrics("d3", DeviceMetricsState())

        assertNull(cache.metrics("d2"))
        assertNotNull(cache.metrics("d1"))
        assertNotNull(cache.metrics("d3"))

        cache.putSettings("d1", DeviceSettings())
        cache.putSettings("d2", DeviceSettings())
        cache.putSettings("d3", DeviceSettings())
        assertNull(cache.settings("d1"))
        assertNotNull(cache.settings("d2"))
        assertNotNull(cache.settings("d3"))
    }
}
