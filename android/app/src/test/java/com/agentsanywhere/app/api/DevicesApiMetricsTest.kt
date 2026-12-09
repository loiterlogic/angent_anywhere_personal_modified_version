package com.agentsanywhere.app.api

import org.json.JSONException
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class DevicesApiMetricsTest {
    @Test
    fun parsesFullMetricsPayload() {
        val metrics = DevicesApi().parseDeviceMetrics(
            JSONObject(
                """{"connectorId":"conn_abc","capturedAt":"2026-12-08T06:57:03.725395Z",
                   "cpu":{"percent":12.5,"cores":32},
                   "memory":{"totalBytes":16419524608,"usedBytes":6521679872,"percent":39.7},
                   "battery":{"percent":88.0,"plugged":false,"secondsRemaining":7200},
                   "temperature":{"celsius":73.0,"cpuCelsius":73.0,"gpuCelsius":47.0},
                   "fans":{"rpm":2700,"perFanRpm":[2500,2700]},
                   "platform":{"system":"linux"},
                   "serverTime":"2026-12-08T06:57:04.001Z"}""",
            ),
            fallbackConnectorId = "fallback",
        )

        assertEquals("conn_abc", metrics.connectorId)
        assertEquals("2026-12-08T06:57:03.725395Z", metrics.capturedAt)
        assertEquals(12.5, metrics.cpu?.percent ?: 0.0, 0.0001)
        assertEquals(32, metrics.cpu?.cores)
        assertEquals(16419524608L, metrics.memory?.totalBytes)
        assertEquals(6521679872L, metrics.memory?.usedBytes)
        assertEquals(39.7, metrics.memory?.percent ?: 0.0, 0.0001)
        assertEquals(88.0, metrics.battery?.percent ?: 0.0, 0.0001)
        assertEquals(false, metrics.battery?.plugged)
        assertEquals(7200, metrics.battery?.secondsRemaining)
        assertEquals(73.0, metrics.temperature?.cpuCelsius ?: 0.0, 0.0001)
        assertEquals(47.0, metrics.temperature?.gpuCelsius ?: 0.0, 0.0001)
        assertEquals(2700, metrics.fans?.rpm)
        assertEquals(listOf(2500, 2700), metrics.fans?.perFanRpm)
        assertEquals("linux", metrics.platformSystem)
        assertEquals("2026-12-08T06:57:04.001Z", metrics.serverTime)
        assertFalse(metrics.isEmpty)
    }

    @Test
    fun nullSectionsStayNullInsteadOfZero() {
        val metrics = DevicesApi().parseDeviceMetrics(
            JSONObject(
                """{"connectorId":"conn_tower","capturedAt":"2026-12-08T06:57:03Z",
                   "cpu":{"percent":12.5,"cores":32},
                   "memory":null,"battery":null,"temperature":null,"fans":null,
                   "platform":{"system":"linux"}}""",
            ),
            fallbackConnectorId = "fallback",
        )

        assertNull(metrics.memory)
        assertNull(metrics.battery)
        assertNull(metrics.temperature)
        assertNull(metrics.fans)
        assertFalse(metrics.isEmpty)
        assertEquals(12.5, metrics.cpu?.percent ?: 0.0, 0.0001)
    }

    @Test
    fun absentSectionsAndFieldsAreNull() {
        val metrics = DevicesApi().parseDeviceMetrics(
            JSONObject(
                """{"cpu":{"percent":null,"cores":8},
                   "battery":{"percent":88.0,"plugged":null,"secondsRemaining":null},
                   "fans":{"rpm":null,"perFanRpm":[]}}""",
            ),
            fallbackConnectorId = "conn_fallback",
        )

        // A response without connectorId keeps the id the caller asked for.
        assertEquals("conn_fallback", metrics.connectorId)
        assertNull(metrics.capturedAt)
        assertNull(metrics.memory)
        assertNull(metrics.temperature)
        assertNull(metrics.cpu?.percent)
        assertEquals(8, metrics.cpu?.cores)
        assertEquals(88.0, metrics.battery?.percent ?: 0.0, 0.0001)
        assertNull(metrics.battery?.plugged)
        assertNull(metrics.battery?.secondsRemaining)
        assertNull(metrics.fans?.rpm)
        assertEquals(emptyList<Int>(), metrics.fans?.perFanRpm)
    }

    @Test
    fun emptyPayloadHasNoSections() {
        val metrics = DevicesApi().parseDeviceMetrics(JSONObject("{}"), fallbackConnectorId = "conn_x")

        assertEquals("conn_x", metrics.connectorId)
        assertTrue(metrics.isEmpty)
        assertNull(metrics.platformSystem)
    }

    @Test
    fun malformedJsonTextIsRejected() {
        val failure = runCatching { JSONObject("""{"cpu":{"percent":""") }.exceptionOrNull()

        assertTrue("Expected a JSONException, got $failure", failure is JSONException)
    }

    @Test
    fun sectionOfTheWrongTypeIsTreatedAsMissing() {
        val metrics = DevicesApi().parseDeviceMetrics(
            JSONObject("""{"cpu":"not-an-object","memory":{"percent":null},"platform":[]}"""),
            fallbackConnectorId = "conn_x",
        )

        // optJSONObject answers null for a value of another type, so the card simply omits the row.
        assertNull(metrics.cpu)
        assertNull(metrics.platformSystem)
        assertNull(metrics.memory?.percent)
        assertNull(metrics.memory?.totalBytes)
    }

    @Test
    fun nonNumericPercentIsNullRatherThanZero() {
        val metrics = DevicesApi().parseDeviceMetrics(
            JSONObject("""{"cpu":{"percent":"12.5"}}"""),
            fallbackConnectorId = "conn_x",
        )

        assertNull(metrics.cpu?.percent)
    }
}
