package com.agentsanywhere.app.feature.realtime

import com.agentsanywhere.app.api.RealtimeApi
import com.agentsanywhere.app.api.RemoteDashboardFrame
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Test

class DashboardFrameReducerTest {
    private val api = RealtimeApi()

    private fun snapshot(revision: Int? = null) = api.parseDashboardFrame(
        """{"type":"dashboard.snapshot","connectors":[],"projects":[],"runtimes":[],
            "sessions":[],"sessionPages":{"active":{"hasMore":false},"archived":{"hasMore":false}}
            ${if (revision == null) "" else ",\"dashboardProtocol\":\"delta-v1\",\"revision\":$revision"}}""",
    )!!

    private fun delta(revision: Int, upserts: String = "[]", removals: String = "[]") = api.parseDashboardFrame(
        """{"type":"dashboard.delta","dashboardProtocol":"delta-v1","revision":$revision,
            "sessionsUpsert":$upserts,"sessionIdsRemoved":$removals}""",
    )

    @Test fun legacySnapshotCannotAcquireDeltaBaseline() {
        val reducer = DashboardFrameReducer()
        assertEquals(emptyList<Any>(), reducer.apply(snapshot())?.sessions)
        assertThrows(IllegalArgumentException::class.java) {
            reducer.apply(delta(2, removals = """["old"]""")!!)
        }
    }

    @Test fun deltaRequiresContiguousRevisionAndCannotCrossConnections() {
        val reducer = DashboardFrameReducer()
        val valid = delta(2, removals = """["old"]""")!!
        assertThrows(IllegalArgumentException::class.java) { reducer.apply(valid) }
        reducer.apply(snapshot(1))
        assertNull(reducer.apply(RemoteDashboardFrame.Keepalive))
        assertEquals(emptyList<Any>(), reducer.apply(valid)?.sessions)
        assertThrows(IllegalArgumentException::class.java) { reducer.apply(valid) }
        assertThrows(IllegalArgumentException::class.java) { reducer.apply(snapshot(4)) }
        assertEquals(emptyList<Any>(), reducer.apply(snapshot(3))?.sessions)
        assertThrows(IllegalArgumentException::class.java) { DashboardFrameReducer().apply(valid) }
    }

    @Test fun malformedDeltaIsNotAValidNoop() {
        assertNull(delta(2))
        assertNull(delta(2, removals = """["dup","dup"]"""))
        assertNull(delta(2, upserts = """[null]"""))
        assertNull(delta(2, removals = """[true]"""))
        assertNull(delta(-1, removals = """["old"]"""))
    }
}
