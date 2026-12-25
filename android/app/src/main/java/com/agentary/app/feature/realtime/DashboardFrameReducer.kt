package com.agentary.app.feature.realtime

import com.agentary.app.api.RemoteDashboardFrame
import com.agentary.app.api.RemoteDashboardSnapshot
import com.agentary.app.api.RemoteSession

/** A single socket's authoritative inventory. Never reuse this across reconnects. */
internal class DashboardFrameReducer {
    private var snapshot: RemoteDashboardSnapshot? = null
    private var revision: Long? = null
    /** Kept across deltas so a single upsert does not rebuild the whole index. */
    private val sessionsById = LinkedHashMap<String, RemoteSession>()

    fun apply(frame: RemoteDashboardFrame): RemoteDashboardSnapshot? {
        val previous = snapshot
        val previousRevision = revision
        val next = when (frame) {
            RemoteDashboardFrame.Keepalive -> return null
            is RemoteDashboardFrame.Snapshot -> {
                // A full snapshot is authoritative and may restart at any
                // revision; deltas must remain contiguous with its revision.
                revision = frame.revision
                sessionsById.clear()
                frame.inventory.sessions.forEach { sessionsById[it.id] = it }
                frame.inventory.copy(
                    changedSessions = emptyList(),
                    removedSessionIds = emptySet(),
                    incremental = false,
                )
            }
            is RemoteDashboardFrame.Delta -> {
                require(previous != null && previousRevision != null && previousRevision < Long.MAX_VALUE)
                require(frame.revision == previousRevision + 1)
                frame.sessionIdsRemoved.forEach(sessionsById::remove)
                frame.sessionsUpsert.forEach { sessionsById[it.id] = it }
                revision = frame.revision
                previous.copy(
                    sessions = sessionsById.values.toList(),
                    serverTime = frame.serverTime,
                    changedSessions = frame.sessionsUpsert,
                    removedSessionIds = frame.sessionIdsRemoved,
                    incremental = true,
                )
            }
        }
        snapshot = next
        return next
    }
}
