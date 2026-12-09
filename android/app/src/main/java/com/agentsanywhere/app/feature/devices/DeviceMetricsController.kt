package com.agentsanywhere.app.feature.devices

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.agentsanywhere.app.api.ApiException
import com.agentsanywhere.app.api.RemoteDeviceMetrics
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/** One health sample of a working device; see docs/api/device-metrics.md. */
interface DeviceMetricsOperations {
    suspend fun getDeviceMetrics(connectorId: String): Result<RemoteDeviceMetrics>
}

data class DeviceMetricsState(
    val loading: Boolean = false,
    val metrics: RemoteDeviceMetrics? = null,
    val error: String? = null,
    /** HTTP status behind [error]; the card words 409, 501 and 502 itself. */
    val errorStatus: Int? = null,
    /** Local clock reading of the sample on screen, for the age label. */
    val lastUpdatedAt: Long? = null,
)

/**
 * Health metrics for one device. The Connector samples only on demand, so the
 * device page polls while it is open and stops as soon as it is closed: nothing
 * here outlives the page, and there is no push, no WorkManager and no service.
 */
class DeviceMetricsController(
    private val operations: DeviceMetricsOperations,
    private val pollIntervalMillis: Long = POLL_INTERVAL_MILLIS,
) {
    var state by mutableStateOf(DeviceMetricsState())
        private set

    private var pollJob: Job? = null
    private var polledConnectorId: String? = null

    /** Begins polling for [connectorId]; calling it again restarts the loop. */
    fun start(scope: CoroutineScope, connectorId: String) {
        stop()
        // A different device starts clean; the same one keeps its last sample while refreshing.
        state = if (polledConnectorId == connectorId) {
            state.copy(loading = true, error = null, errorStatus = null)
        } else {
            DeviceMetricsState(loading = true)
        }
        polledConnectorId = connectorId
        pollJob = scope.launch {
            while (isActive) {
                fetch(connectorId)
                delay(pollIntervalMillis)
            }
        }
    }

    fun stop() {
        pollJob?.cancel()
        pollJob = null
    }

    /** Reads one sample now, e.g. when the page is opened again. */
    suspend fun refresh(connectorId: String) {
        fetch(connectorId)
    }

    private suspend fun fetch(connectorId: String) {
        state = state.copy(loading = true)
        val result = try {
            operations.getDeviceMetrics(connectorId)
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            Result.failure(error)
        }
        state = result.fold(
            onSuccess = { metrics ->
                state.copy(
                    loading = false,
                    metrics = metrics,
                    error = null,
                    errorStatus = null,
                    lastUpdatedAt = System.currentTimeMillis(),
                )
            },
            onFailure = { error ->
                // The last sample stays on screen: its age shows that it is stale.
                state.copy(
                    loading = false,
                    error = error.message ?: DEFAULT_ERROR,
                    errorStatus = (error as? ApiException)?.statusCode,
                )
            },
        )
    }

    companion object {
        const val POLL_INTERVAL_MILLIS: Long = 5_000L
        private const val DEFAULT_ERROR = "Could not load device metrics."
    }
}
