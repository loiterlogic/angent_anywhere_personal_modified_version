package com.agentary.app.api

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class RemoteRpcResponseTest {
    @Test
    fun acceptedRequiresOuterAndInnerSuccess() {
        val accepted = RemoteRpcResponse(ok = true, errorCode = null, errorMessage = null)
        assertTrue(accepted.accepted)

        val innerRejected = accepted.copy(resultOk = false, resultMessage = "turn ended")
        assertFalse(innerRejected.accepted)
        assertEquals("turn ended", innerRejected.rejectionMessage("fallback"))

        val outerRejected = accepted.copy(ok = false, errorCode = "session_busy", errorMessage = "busy")
        assertFalse(outerRejected.accepted)
        assertEquals("session_busy", outerRejected.rejectionCode)
        assertEquals("busy", outerRejected.rejectionMessage("fallback"))
    }

    @Test
    fun innerRejectionUsesItsOwnCodeAndMessage() {
        val response = RemoteRpcResponse(
            ok = true,
            errorCode = null,
            errorMessage = null,
            resultOk = false,
            resultMessage = "no running turn",
            resultCode = "turn_not_running",
        )
        assertFalse(response.accepted)
        assertEquals("turn_not_running", response.rejectionCode)
        assertEquals("no running turn", response.rejectionMessage("fallback"))
    }

    @Test
    fun queuedDeliveryIsAccepted() {
        val response = RemoteRpcResponse(
            ok = true,
            errorCode = null,
            errorMessage = null,
            delivery = "queued",
            resultOk = null,
        )
        assertTrue(response.accepted)
        assertEquals("queued", response.delivery)
    }
}
