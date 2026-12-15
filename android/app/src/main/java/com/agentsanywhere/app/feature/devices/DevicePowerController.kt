package com.agentsanywhere.app.feature.devices

import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.agentsanywhere.app.api.ApiException
import com.agentsanywhere.app.api.RemoteDevicePowerState
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.sync.Mutex

interface DevicePowerOperations {
    /** Retains the current login identity across a live read and its following action. */
    fun bindCurrentPowerSession(): DevicePowerOperations = this
    suspend fun getDevicePower(connectorId: String): Result<RemoteDevicePowerState>
    suspend fun setDeviceSleepInhibit(connectorId: String, active: Boolean): Result<RemoteDevicePowerState>
    suspend fun turnOffDeviceDisplay(connectorId: String): Result<RemoteDevicePowerState>
    suspend fun setDevicePowerProfile(connectorId: String, profile: String): Result<RemoteDevicePowerState>
}

internal data class DevicePowerState(
    val loading: Boolean = false,
    val state: RemoteDevicePowerState? = null,
    val error: String? = null,
    val errorStatus: Int? = null,
) {
    val canAct: Boolean get() = state != null && !loading && error == null
}

/** One device, one operation at a time. Displayed state is never authority for a write. */
internal class DevicePowerController(
    private val connectorId: String,
    private val operations: DevicePowerOperations,
) {
    var state by mutableStateOf(DevicePowerState())
        private set
    private var available = false
    private var generation = 0L
    private val request = Mutex()

    fun setAvailable(value: Boolean) {
        if (available == value) return
        available = value
        generation++
        // Never re-enable controls with a sample from a previous foreground/online visit.
        state = DevicePowerState()
    }

    suspend fun refresh(): Boolean = perform { it }

    suspend fun setInhibit(active: Boolean): Boolean = perform(requireLoaded = true) { fresh ->
        check(fresh.supportsInhibit)
        if (fresh.inhibited == active) fresh
        else operations.setDeviceSleepInhibit(connectorId, active).getOrThrow()
    }

    suspend fun turnOffDisplay(): Boolean = perform(requireLoaded = true) { fresh ->
        check(fresh.supportsDisplayOff)
        operations.turnOffDeviceDisplay(connectorId).getOrThrow()
    }

    suspend fun setProfile(profile: String): Boolean = perform(requireLoaded = true) { fresh ->
        check(fresh.supportsProfile && (fresh.availableProfiles.isEmpty() || profile in fresh.availableProfiles))
        if (fresh.profile == profile) fresh
        else operations.setDevicePowerProfile(connectorId, profile).getOrThrow()
    }

    private suspend fun perform(
        requireLoaded: Boolean = false,
        action: suspend (RemoteDevicePowerState) -> RemoteDevicePowerState,
    ): Boolean {
        if (!available || (requireLoaded && !state.canAct)) return false
        val current = generation
        if (!request.tryLock()) {
            // A newly visible card waits for a superseded operation to drain;
            // repeated actions or same-visit refreshes are never queued.
            if (requireLoaded || state.loading) return false
            request.lock()
        }
        try {
            if (current != generation) return false
            state = state.copy(loading = true, error = null, errorStatus = null)
            val fresh = operations.getDevicePower(connectorId).getOrThrow()
            currentCoroutineContext().ensureActive()
            if (current != generation) return false
            check(fresh.connectorId == connectorId)
            val updated = action(fresh)
            currentCoroutineContext().ensureActive()
            if (current != generation) return false
            check(updated.connectorId == connectorId)
            state = DevicePowerState(state = updated)
            return true
        } catch (error: CancellationException) {
            if (current == generation) state = DevicePowerState()
            throw error
        } catch (error: Exception) {
            if (current == generation) {
                state = state.copy(
                    error = error.message ?: "Could not read or change device power.",
                    errorStatus = (error as? ApiException)?.statusCode,
                )
            }
            return false
        } finally {
            if (current == generation && state.loading) state = state.copy(loading = false)
            request.unlock()
        }
    }
}
