package com.agentsanywhere.app.feature.devices

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class DeviceMetricsFormatTest {
    @Test
    fun percentDropsTheDecimalWhenWhole() {
        assertEquals("12.5%", DeviceMetricsFormat.percent(12.5))
        assertEquals("12%", DeviceMetricsFormat.percent(12.0))
        assertEquals("39.7%", DeviceMetricsFormat.percent(39.7))
        assertEquals("100%", DeviceMetricsFormat.percent(100.0))
        assertNull(DeviceMetricsFormat.percent(null))
    }

    @Test
    fun bytesAreGigabytesWithOneDecimal() {
        assertEquals("15.3 GB", DeviceMetricsFormat.bytes(16419524608L))
        assertEquals("6.1 GB", DeviceMetricsFormat.bytes(6521679872L))
        assertEquals("0.0 GB", DeviceMetricsFormat.bytes(0L))
        assertNull(DeviceMetricsFormat.bytes(null))
        assertNull(DeviceMetricsFormat.bytes(-1L))
    }

    @Test
    fun memoryUsageNeedsBothHalves() {
        assertEquals("6.1 GB / 15.3 GB", DeviceMetricsFormat.memoryUsage(16419524608L, 6521679872L))
        assertEquals("6.1 GB", DeviceMetricsFormat.memoryUsage(null, 6521679872L))
        assertEquals("15.3 GB", DeviceMetricsFormat.memoryUsage(16419524608L, null))
        assertNull(DeviceMetricsFormat.memoryUsage(null, null))
    }

    @Test
    fun temperatureKeepsWholeDegreesShort() {
        assertEquals("73°C", DeviceMetricsFormat.celsius(73.0))
        assertEquals("47.5°C", DeviceMetricsFormat.celsius(47.5))
        assertNull(DeviceMetricsFormat.celsius(null))
    }

    @Test
    fun fanSpeedIsNeverNegative() {
        assertEquals("2700 RPM", DeviceMetricsFormat.rpm(2700))
        assertNull(DeviceMetricsFormat.rpm(null))
        assertNull(DeviceMetricsFormat.rpm(-1))
    }

    @Test
    fun ageNeverGoesNegative() {
        assertEquals(3L, DeviceMetricsFormat.ageSeconds(1_000L, 4_000L))
        assertEquals(0L, DeviceMetricsFormat.ageSeconds(4_000L, 1_000L))
        assertNull(DeviceMetricsFormat.ageSeconds(null, 4_000L))
    }
}
