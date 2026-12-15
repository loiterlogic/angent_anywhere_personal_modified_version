package com.agentsanywhere.app.feature.realtime

import com.agentsanywhere.app.api.RemoteDashboardFrame
import com.agentsanywhere.app.api.RemoteDashboardSnapshot

/** A single socket's authoritative inventory. Never reuse this across reconnects. */
internal class DashboardFrameReducer {
    private var snapshot: RemoteDashboardSnapshot? = null
    private var revision: Long? = null

    fun apply(frame: RemoteDashboardFrame): RemoteDashboardSnapshot? {
        val previous = snapshot
        val previousRevision = revision
        val next = when (frame) {
            RemoteDashboardFrame.Keepalive -> return null
            is RemoteDashboardFrame.Snapshot -> {
                when {
                    previous == null -> require(frame.revision == null || frame.revision == 1L)
                    previousRevision == null -> require(frame.revision == null)
                    else -> require(previousRevision < Long.MAX_VALUE && frame.revision == previousRevision + 1)
                }
                revision = frame.revision
                frame.inventory
            }
            is RemoteDashboardFrame.Delta -> {
                require(previous != null && previousRevision != null && previousRevision < Long.MAX_VALUE)
                require(frame.revision == previousRevision + 1)
                val sessions = previous.sessions.associateByTo(LinkedHashMap()) { it.id }
                frame.sessionIdsRemoved.forEach(sessions::remove)
                frame.sessionsUpsert.forEach { sessions[it.id] = it }
                revision = frame.revision
                previous.copy(sessions = sessions.values.toList(), serverTime = frame.serverTime)
            }
        }
        snapshot = next
        return next
    }
}

internal const val DASHBOARD_INCOMING_CAPACITY = 16
