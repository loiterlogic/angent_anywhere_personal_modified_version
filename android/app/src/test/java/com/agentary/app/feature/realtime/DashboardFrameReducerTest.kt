package com.agentary.app.feature.realtime

import com.agentary.app.api.RealtimeApi
import com.agentary.app.api.RemoteDashboardFrame
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class DashboardFrameReducerTest {
    private val api = RealtimeApi()

    private fun snapshotOrNull(revision: Int? = null) = api.parseDashboardFrame(
        """{"type":"dashboard.snapshot","connectors":[],"projects":[],"runtimes":[],
            "sessions":[],"sessionPages":{"active":{"hasMore":false},"archived":{"hasMore":false}}
            ${if (revision == null) "" else ",\"dashboardProtocol\":\"delta-v1\",\"revision\":$revision"}}""",
    )

    private fun snapshot(revision: Int) = snapshotOrNull(revision)!!

    private fun delta(revision: Int, upserts: String = "[]", removals: String = "[]") = api.parseDashboardFrame(
        """{"type":"dashboard.delta","dashboardProtocol":"delta-v1","revision":$revision,
            "sessionsUpsert":$upserts,"sessionIdsRemoved":$removals}""",
    )

    @Test fun snapshotWithoutDeltaRevisionIsRejected() {
        assertNull(snapshotOrNull())
    }

    @Test fun deltaRequiresContiguousRevisionAndCannotCrossConnections() {
        val reducer = DashboardFrameReducer()
        val valid = delta(2, removals = """["old"]""")!!
        assertThrows(IllegalArgumentException::class.java) { reducer.apply(valid) }
        reducer.apply(snapshot(1))
        assertNull(reducer.apply(RemoteDashboardFrame.Keepalive))
        assertEquals(emptyList<Any>(), reducer.apply(valid)?.sessions)
        assertThrows(IllegalArgumentException::class.java) { reducer.apply(valid) }
        // A later full snapshot is authoritative and restarts the baseline at
        // its own revision instead of leaving the reducer permanently broken.
        assertEquals(emptyList<Any>(), reducer.apply(snapshot(4)!!)?.sessions)
        assertEquals(emptyList<Any>(), reducer.apply(delta(5, removals = """["old"]""")!!)?.sessions)
        assertThrows(IllegalArgumentException::class.java) { DashboardFrameReducer().apply(valid) }
    }

    @Test fun emptyDeltaAdvancesRevision() {
        val reducer = DashboardFrameReducer()
        val baseline = reducer.apply(snapshot(1))!!
        assertFalse(baseline.incremental)
        val next = reducer.apply(delta(2)!!)!!
        assertEquals(emptyList<Any>(), next.sessions)
        assertTrue(next.incremental)
        assertTrue(next.changedSessions.isEmpty())
        assertTrue(next.removedSessionIds.isEmpty())
        val full = reducer.apply(snapshot(4)!!)!!
        assertFalse(full.incremental)
        assertEquals(emptyList<Any>(), reducer.apply(delta(5)!!)?.sessions)
    }

    @Test fun malformedDeltaIsNotAValidNoop() {
        assertNotNull(delta(2))
        assertNull(delta(2, removals = """["dup","dup"]"""))
        assertNull(delta(2, upserts = """[null]"""))
        assertNull(delta(2, removals = """[true]"""))
        assertNull(delta(-1, removals = """["old"]"""))
    }
}
