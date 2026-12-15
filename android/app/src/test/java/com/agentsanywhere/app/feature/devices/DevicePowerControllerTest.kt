package com.agentsanywhere.app.feature.devices

import com.agentsanywhere.app.api.RemoteDevicePowerState
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.IOException

class DevicePowerControllerTest {
    @Test
    fun noWriteAfterFailedOrUnsupportedLiveRead() = runBlocking {
        val ops = FakePower()
        val controller = DevicePowerController("a", ops)
        controller.setAvailable(true)
        assertTrue(controller.refresh())
        ops.power = ops.power.copy(supportsDisplayOff = false)
        assertFalse(controller.turnOffDisplay())
        assertFalse(controller.state.canAct)
        assertEquals(0, ops.writes)

        assertTrue(controller.refresh())
        ops.fail = true
        assertFalse(controller.setInhibit(true))
        assertEquals(0, ops.writes)
        assertFalse(controller.state.canAct)
        controller.setAvailable(false)
        assertFalse(controller.turnOffDisplay())
    }

    @Test
    fun duplicateActionAndAvailabilityChangeCannotWriteUsingAnInFlightSample() = runBlocking {
        val ops = FakePower()
        val controller = DevicePowerController("a", ops)
        controller.setAvailable(true)
        assertTrue(controller.refresh())
        val entered = CompletableDeferred<Unit>()
        val release = CompletableDeferred<Unit>()
        ops.beforeRead = { entered.complete(Unit); release.await() }
        val first = async { controller.turnOffDisplay() }
        entered.await()
        assertFalse(controller.turnOffDisplay())
        controller.setAvailable(false)
        controller.setAvailable(true)
        release.complete(Unit)
        assertFalse(first.await())
        assertFalse(controller.state.canAct)
        assertEquals(0, ops.writes)
    }

    @Test
    fun actionUsesLiveCapabilityAndAvoidsRepeatingTargetAlreadySet() = runBlocking {
        val ops = FakePower()
        val controller = DevicePowerController("a", ops)
        controller.setAvailable(true)
        assertTrue(controller.refresh())
        ops.power = ops.power.copy(inhibited = true)
        assertTrue(controller.setInhibit(true))
        assertEquals(0, ops.writes)
        assertTrue(controller.setInhibit(false))
        assertEquals(1, ops.writes)
        assertEquals(3, ops.reads)
        assertFalse(controller.state.state!!.inhibited)
    }

    private class FakePower : DevicePowerOperations {
        var power = RemoteDevicePowerState("a", "linux", true, true, true, false, null, "balanced")
        var reads = 0
        var writes = 0
        var fail = false
        var beforeRead: suspend () -> Unit = {}

        override suspend fun getDevicePower(connectorId: String): Result<RemoteDevicePowerState> {
            reads++
            beforeRead()
            return if (fail) Result.failure(IOException("offline")) else Result.success(power)
        }

        override suspend fun setDeviceSleepInhibit(connectorId: String, active: Boolean): Result<RemoteDevicePowerState> {
            writes++
            power = power.copy(inhibited = active)
            return Result.success(power)
        }

        override suspend fun turnOffDeviceDisplay(connectorId: String): Result<RemoteDevicePowerState> {
            writes++
            return Result.success(power)
        }

        override suspend fun setDevicePowerProfile(connectorId: String, profile: String): Result<RemoteDevicePowerState> {
            writes++
            power = power.copy(profile = profile)
            return Result.success(power)
        }
    }
}
