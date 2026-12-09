package com.agentsanywhere.app.feature.devices

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.agentsanywhere.app.api.ApiException
import com.agentsanywhere.app.api.RemoteDevicePowerState
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/** One power action of a working device; see docs/api/device-power.md. */
interface DevicePowerOperations {
    suspend fun getDevicePower(connectorId: String): Result<RemoteDevicePowerState>
    suspend fun setDeviceSleepInhibit(connectorId: String, active: Boolean): Result<RemoteDevicePowerState>
    suspend fun turnOffDeviceDisplay(connectorId: String): Result<RemoteDevicePowerState>
    suspend fun setDevicePowerProfile(connectorId: String, profile: String): Result<RemoteDevicePowerState>
}

data class DevicePowerState(
    val loading: Boolean = false,
    val state: RemoteDevicePowerState? = null,
    val error: String? = null,
    /** HTTP status behind [error]; the card words 409, 501 and 502 itself. */
    val errorStatus: Int? = null,
)

/**
 * Power control for one device. The Connector is the only one that can do it,
 * so the phone polls while the page is open and stops as soon as it closes:
 * nothing here outlives the page, and there is no push, no WorkManager and no
 * service.
 */
class DevicePowerController(
    private val operations: DevicePowerOperations,
) {
    var state by mutableStateOf(DevicePowerState())
        private set

    /** Reads the current power state once, e.g. when the page is opened. */
    suspend fun refresh(connectorId: String) {
        fetch(connectorId)
    }

    /** Acquires or releases the sleep inhibit; a failed call reports instead. */
    suspend fun setInhibit(connectorId: String, active: Boolean) {
        mutate(connectorId) { operations.setDeviceSleepInhibit(connectorId, active) }
    }

    /** Blanks the display; the panel comes back on any local input. */
    suspend fun turnOffDisplay(connectorId: String) {
        mutate(connectorId) { operations.turnOffDeviceDisplay(connectorId) }
    }

    /** Sets the power profile: performance, balanced or power-saver. */
    suspend fun setProfile(connectorId: String, profile: String) {
        mutate(connectorId) { operations.setDevicePowerProfile(connectorId, profile) }
    }

    private suspend fun fetch(connectorId: String) {
        state = state.copy(loading = true)
        val result = try {
            operations.getDevicePower(connectorId)
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            Result.failure(error)
        }
        state = result.fold(
            onSuccess = { power ->
                state.copy(loading = false, state = power, error = null, errorStatus = null)
            },
            onFailure = { error ->
                state.copy(
                    loading = false,
                    error = error.message ?: "Could not load device power.",
                    errorStatus = (error as? ApiException)?.statusCode,
                )
            },
        )
    }

    private suspend fun mutate(
        connectorId: String,
        action: suspend () -> Result<RemoteDevicePowerState>,
    ) {
        state = state.copy(loading = true)
        val result = try {
            action()
        } catch (error: CancellationException) {
            throw error
        } catch (error: Exception) {
            Result.failure(error)
        }
        state = result.fold(
            onSuccess = { power ->
                state.copy(loading = false, state = power, error = null, errorStatus = null)
            },
            onFailure = { error ->
                state.copy(
                    loading = false,
                    error = error.message ?: "Could not change device power.",
                    errorStatus = (error as? ApiException)?.statusCode,
                )
            },
        )
    }
}