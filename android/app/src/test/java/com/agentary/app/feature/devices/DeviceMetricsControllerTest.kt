package com.agentary.app.feature.devices

import com.agentary.app.api.ApiException
import com.agentary.app.api.RemoteDeviceCpuMetrics
import com.agentary.app.api.RemoteDeviceMetrics
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.yield
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.atomic.AtomicInteger

class DeviceMetricsControllerTest {
    @Test
    fun pollsUntilStopped() = runBlocking {
        val operations = FakeDeviceMetricsOperations()
        val controller = DeviceMetricsController(operations, pollIntervalMillis = 10L)
        val job = launch { controller.start(this, "conn_x") }

        waitUntil { operations.calls.get() >= 3 }
        controller.stop()
        val callsAtStop = operations.calls.get()
        delay(60L)

        assertEquals(callsAtStop, operations.calls.get())
        assertEquals("conn_x", operations.lastConnectorId)
        assertNotNull(controller.state.metrics)
        assertNull(controller.state.error)
        job.cancel()
    }

    @Test
    fun repeatedStartAndManualReadDontDuplicateTheActiveSample() = runBlocking {
        val started = CompletableDeferred<Unit>()
        val complete = CompletableDeferred<Unit>()
        val fake = FakeDeviceMetricsOperations()
        val operations = object : DeviceMetricsOperations {
            override suspend fun getDeviceMetrics(connectorId: String): Result<RemoteDeviceMetrics> {
                val result = fake.getDeviceMetrics(connectorId)
                started.complete(Unit)
                complete.await()
                return result
            }
        }
        val controller = DeviceMetricsController(operations)
        controller.start(this, "conn_x")
        started.await()
        controller.start(this, "conn_x")
        controller.refresh("conn_x")
        yield()
        assertEquals(1, fake.calls.get())
        controller.stop()
        complete.complete(Unit)
        assertNull(controller.state.metrics)
    }

    @Test
    fun reportsStatusOfFailedPoll() = runBlocking {
        val operations = FakeDeviceMetricsOperations(
            failure = ApiException("Connector is offline.", statusCode = 409),
        )
        val controller = DeviceMetricsController(operations)

        controller.refresh("conn_x")

        assertEquals(409, controller.state.errorStatus)
        assertEquals("Connector is offline.", controller.state.error)
        assertNull(controller.state.metrics)
    }

    @Test
    fun aReopenedControllerShowsTheCachedSample() = runBlocking {
        val operations = FakeDeviceMetricsOperations()
        val cache = DeviceDataCache()
        DeviceMetricsController(operations, cache = cache).refresh("conn_x")

        val reopened = DeviceMetricsController(operations, cache = cache, initialConnectorId = "conn_x")

        assertNotNull(reopened.state.metrics)
        assertEquals(operations.lastConnectorId, reopened.state.metrics?.connectorId)
    }

    @Test
    fun failedPollKeepsTheLastSample() = runBlocking {
        val operations = FakeDeviceMetricsOperations()
        val controller = DeviceMetricsController(operations)

        controller.refresh("conn_x")
        val firstSample = controller.state.metrics
        operations.failure = ApiException("bad payload", statusCode = 502)
        controller.refresh("conn_x")

        assertEquals(firstSample, controller.state.metrics)
        assertEquals(502, controller.state.errorStatus)
        assertTrue(controller.state.lastUpdatedAt != null)
    }

    private suspend fun waitUntil(condition: () -> Boolean) {
        repeat(200) {
            if (condition()) return
            delay(5L)
        }
    }

    private class FakeDeviceMetricsOperations(
        @Volatile var failure: ApiException? = null,
    ) : DeviceMetricsOperations {
        val calls = AtomicInteger()
        @Volatile var lastConnectorId: String? = null

        override suspend fun getDeviceMetrics(connectorId: String): Result<RemoteDeviceMetrics> {
            calls.incrementAndGet()
            lastConnectorId = connectorId
            failure?.let { return Result.failure(it) }
            return Result.success(
                RemoteDeviceMetrics(
                    connectorId = connectorId,
                    capturedAt = "2026-12-08T06:57:03.725395Z",
                    cpu = RemoteDeviceCpuMetrics(percent = 12.5, cores = 32),
                    memory = null,
                    battery = null,
                    temperature = null,
                    fans = null,
                    platformSystem = "linux",
                    serverTime = null,
                ),
            )
        }
    }
}
