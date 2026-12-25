package com.agentary.app.feature.sessions

import com.agentary.app.feature.cache.OfflineReadStore
import com.agentary.app.feature.devices.deviceDetailState
import com.agentary.app.api.RemoteDashboardSnapshot
import com.agentary.app.api.RemoteSession
import com.agentary.app.api.RemoteSessionPageInfo
import com.agentary.app.model.AgentDevice
import com.agentary.app.model.AgentProject
import kotlinx.coroutines.runBlocking
import com.agentary.app.model.AgentSession
import com.agentary.app.model.SessionStatus
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class DashboardReadStateTest {
    @Test fun socketInvalidatesAllOlderHttpAndDiskReads() {
        val fence = DashboardReadFence()
        val older = fence.stamp()
        fence.snapshotAccepted()
        assertFalse(fence.acceptsSessions(older))
        assertFalse(fence.acceptsProjects(older))
        assertFalse(fence.acceptsDevices(older))
        assertFalse(fence.acceptsHydration(older))
        assertTrue(fence.acceptsProjectSessions(fence.stamp()))
    }

    @Test fun localMutationAndPermissionLossInvalidateRelevantReads() {
        val fence = DashboardReadFence()
        val beforeSessionEdit = fence.stamp()
        fence.sessionsChanged()
        assertFalse(fence.acceptsSessions(beforeSessionEdit))
        assertFalse(fence.acceptsProjectSessions(beforeSessionEdit))
        assertTrue(fence.acceptsProjects(beforeSessionEdit))
        assertTrue(fence.acceptsDevices(beforeSessionEdit))
        val beforePermissionLoss = fence.stamp()
        fence.accessLost()
        assertFalse(fence.acceptsProjects(beforePermissionLoss))
        assertFalse(fence.acceptsHydration(beforePermissionLoss))
        assertFalse(fence.acceptsDevices(beforePermissionLoss))
    }

    @Test fun activePageIsUsefulBeforeArchiveProjectsOrDevices() {
        val archived = row("archive", archived = true)
        val project = project()
        val loaded = SessionsState(isLoading = true, archivedSessions = listOf(archived), projects = listOf(project))
            .withActiveDashboardPage(DashboardFetchPage(listOf(row("fresh"), row("pin", pinned = true)), true, "first"))
        assertTrue(loaded.hasLoaded)
        assertFalse(loaded.isLoading)
        assertTrue(loaded.devices.isEmpty())
        assertEquals(listOf("pin", "fresh"), loaded.sessions.map(AgentSession::id))
        assertEquals(listOf(archived), loaded.archivedSessions)
        assertEquals(listOf(project), loaded.projects)
        assertEquals("first", loaded.activeNextCursor)
    }

    @Test fun firstPageRefreshKeepsAppendedPagesAndCursor() {
        val state = SessionsState().withActiveDashboardPage(DashboardFetchPage(listOf(row("first")), true, "first"))
            .withAppendedSessionPage(SessionPageAppend(listOf(row("tail")), false, true, "tail"))
        val refreshed = state.withActiveDashboardPage(DashboardFetchPage(listOf(row("replacement")), true, "first"))
        assertEquals(setOf("replacement", "tail"), refreshed.sessions.map(AgentSession::id).toSet())
        assertEquals("tail", refreshed.activeNextCursor)
    }

    @Test fun fullSnapshotRemovesPreviouslyPagedRowsAndRefreshesActionableFlags() {
        val current = SessionsState(sessions = listOf(row("keep").copy(updatedSeq = 4), row("deleted")))
        val updated = current.replacedByDashboardSnapshot(SessionsState(sessions = listOf(row("keep").copy(connectorOnline = false))))
        assertEquals(listOf("keep"), updated.sessions.map(AgentSession::id))
        val kept = updated.sessions.single()
        assertEquals(4, kept.updatedSeq)
        assertFalse(kept.connectorOnline)
    }

    @Test fun lateSessionResponseCannotResurrectRowRemovedByFullSnapshot() {
        val row = row("deleted")
        val original = SessionsState(sessions = listOf(row))
        val request = original.beginSessionRequest(listOf(row.id))
        val afterSnapshot = request.state.replacedByDashboardSnapshot(SessionsState())
        assertTrue(afterSnapshot.withPatchedSession(row).sessions.isEmpty())
        assertTrue(afterSnapshot.withPatchedSession(row, request.generation).sessions.isEmpty())
        assertEquals(listOf(row), afterSnapshot.replacedByDashboardSnapshot(SessionsState(sessions = listOf(row))).sessions)
    }

    @Test fun observedArchivedFlagWinsOverStaleActiveSession() {
        val stale = row("s1").copy(updatedSeq = 5)
        val archivedIncoming = row("s1", archived = true).copy(
            updatedSeq = 5,
            archivedAt = "2026-12-02T00:00:00Z",
        )
        val updated = SessionsState(sessions = listOf(stale)).withPatchedSession(archivedIncoming)
        assertTrue(updated.sessions.isEmpty())
        assertEquals(listOf("s1"), updated.archivedSessions.map(AgentSession::id))
        assertTrue(updated.archivedSessions.single().archived)
    }

    @Test fun archivedPageMovesStaleActiveRowOutOfActiveList() {
        val state = SessionsState(sessions = listOf(row("s1")))
        val updated = state.withAppendedSessionPage(
            SessionPageAppend(listOf(row("s1", archived = true)), archived = true, hasMore = false, nextCursor = null),
        )
        assertTrue(updated.sessions.isEmpty())
        assertEquals(listOf("s1"), updated.archivedSessions.map(AgentSession::id))
    }

    @Test fun activePageNeverKeepsArchivedRowsInActiveList() {
        val state = SessionsState(
            sessions = listOf(row("s1")),
            archivedSessions = listOf(row("old", archived = true)),
        )
        val updated = state.withActiveDashboardPage(
            DashboardFetchPage(listOf(row("s1"), row("bad", archived = true)), false, null),
        )
        assertEquals(listOf("s1"), updated.sessions.map(AgentSession::id))
        assertEquals(setOf("old", "bad"), updated.archivedSessions.map(AgentSession::id).toSet())
    }

    @Test fun fullSnapshotArchivedFlagWinsOverNewerLocalSequence() {
        val current = SessionsState(sessions = listOf(row("s1").copy(updatedSeq = 9)))
        val loaded = SessionsState(
            archivedSessions = listOf(row("s1", archived = true).copy(updatedSeq = 1)),
        )
        val updated = current.replacedByDashboardSnapshot(loaded)
        assertTrue(updated.sessions.isEmpty())
        assertEquals(listOf("s1"), updated.archivedSessions.map(AgentSession::id))
    }

    @Test fun deviceActiveSessionsExcludeArchivedRows() {
        val state = SessionsState(
            devices = listOf(AgentDevice(id = "device", name = "machine", online = true)),
            sessions = listOf(row("active"), row("stale").copy(archived = true)),
            archivedSessions = listOf(row("archived", archived = true)),
        )
        val detail = state.deviceDetailState("device")
        assertEquals(listOf("active"), detail.activeSessions.map(AgentSession::id))
        assertEquals(listOf("archived"), detail.archivedSessions.map(AgentSession::id))
    }

    @Test fun previewStoreUsesAccountScopeAndDoesNotWriteAfterScopeExpires() {
        runBlocking {
            val values = mutableMapOf<Pair<String, String>, ByteArray>()
            val store = DashboardPreviewStore(object : OfflineReadStore {
                override suspend fun read(scope: String, key: String) = values[scope to key]
                override suspend fun write(scope: String, key: String, bytes: ByteArray) { values[scope to key] = bytes }
                override suspend fun remove(scope: String, key: String) { values.remove(scope to key) }
                override suspend fun clearScope(scope: String) { values.keys.removeAll { it.first == scope } }
            })
            val state = SessionsState(sessions = listOf(row("cached")))
            store.write("a", state) { true }
            assertEquals("cached", store.read("a")?.sessions?.single()?.id)
            assertEquals(null, store.read("b"))
            var guardChecks = 0
            store.write("b", state) { ++guardChecks == 1 }
            assertEquals(null, store.read("b"))
            store.clearScope("a")
            assertEquals(null, store.read("a"))
        }
    }

    @Test fun storedProjectionIsBoundedAndHasNoActionableOrPrivateFields() {
        val data = SessionsState(
            sessions = (0..105).map { row("s$it") },
            archivedSessions = listOf(row("private-archive", archived = true)),
            projects = listOf(project()),
            activeHasMore = true, activeNextCursor = "private-cursor",
        )
        val bytes = encodeDashboardPreview(data)
        listOf("private-archive", "private-cursor", "private-path", "private-summary", "private-user", "online").forEach {
            assertFalse(it, bytes.toString(Charsets.UTF_8).contains(it))
        }
        val decoded = decodeDashboardPreview(bytes)
        assertEquals(100, decoded.sessions.size)
        assertEquals("p", decoded.projects.single().id)
        decoded.sessions.forEach {
            assertEquals(SessionStatus.Unknown, it.status)
            assertFalse(it.connectorOnline || it.live || it.unread)
            assertEquals(null, it.cwd)
        }
    }

    @Test fun dashboardDeltaPatchesOnlyTouchedRowsAndKeepsPageState() {
        val untouched = row("untouched")
        val current = SessionsState(
            sessions = listOf(row("changed").copy(updatedSeq = 1), untouched),
            archivedSessions = listOf(row("old", archived = true)),
            activeHasMore = true,
            activeNextCursor = "tail-cursor",
        )
        val snapshot = deltaSnapshot(
            changed = listOf(remote("changed", updatedSeq = 3, title = "New title")),
            removed = setOf("old"),
        )
        val next = current.applyingDashboardSnapshotDelta(snapshot, testLabels)
        assertEquals(setOf("changed", "untouched"), next.sessions.map(AgentSession::id).toSet())
        assertEquals("New title", next.sessions.first { it.id == "changed" }.title)
        assertSame(untouched, next.sessions.first { it.id == "untouched" })
        assertTrue(next.archivedSessions.isEmpty())
        assertEquals("tail-cursor", next.activeNextCursor)
        assertTrue(next.activeHasMore)
        assertTrue("old" in next.removedSessionIds)
    }

    @Test fun dashboardDeltaDoesNotRegressNewerLocalMetadataAndMovesArchivedRows() {
        val stale = remote("s", updatedSeq = 2, title = "stale")
        val current = SessionsState(sessions = listOf(row("s").copy(updatedSeq = 9, title = "newer")))
        val kept = current.applyingDashboardSnapshotDelta(deltaSnapshot(listOf(stale)), testLabels)
        assertEquals("newer", kept.sessions.single().title)
        assertEquals(9, kept.sessions.single().updatedSeq)

        val moved = current.applyingDashboardSnapshotDelta(
            deltaSnapshot(listOf(remote("s", updatedSeq = 10, archived = true))),
            testLabels,
        )
        assertTrue(moved.sessions.isEmpty())
        assertEquals(listOf("s"), moved.archivedSessions.map(AgentSession::id))
    }

    @Test fun preparedDashboardDeltaMatchesDirectApplication() {
        val current = SessionsState(
            sessions = listOf(row("changed").copy(updatedSeq = 1), row("untouched")),
            archivedSessions = listOf(row("old", archived = true)),
            activeHasMore = true,
            activeNextCursor = "tail-cursor",
        )
        val snapshot = deltaSnapshot(
            changed = listOf(remote("changed", updatedSeq = 3, title = "New title")),
            removed = setOf("old"),
        )
        val direct = current.applyingDashboardSnapshotDelta(snapshot, testLabels)
        val prepared = current.applyingPreparedDashboardDelta(
            prepareDashboardSnapshotDelta(current.devices, snapshot, testLabels),
        )
        assertEquals(direct.sessions.map(AgentSession::id), prepared.sessions.map(AgentSession::id))
        assertEquals(direct.archivedSessions, prepared.archivedSessions)
        assertEquals(direct.removedSessionIds, prepared.removedSessionIds)
        assertEquals(direct.activeNextCursor, prepared.activeNextCursor)
        assertEquals(direct.activeHasMore, prepared.activeHasMore)
    }

    @Test fun preparedDeltaWithSeveralRowsKeepsTheListOrder() {
        val current = SessionsState(sessions = listOf(row("b"), row("d")))
        val snapshot = deltaSnapshot(
            changed = listOf(
                remote("c", updatedSeq = 4, title = "C"),
                remote("a", updatedSeq = 4, title = "A"),
            ),
        )
        val direct = current.applyingDashboardSnapshotDelta(snapshot, testLabels)
        val prepared = current.applyingPreparedDashboardDelta(
            prepareDashboardSnapshotDelta(current.devices, snapshot, testLabels),
        )
        assertEquals(direct.sessions.map(AgentSession::id), prepared.sessions.map(AgentSession::id))
    }

    @Test fun applyGateKeepsOnlyTheNewestConversion() {
        val gate = DashboardSnapshotApplyGate()
        val first = gate.next()
        val second = gate.next()
        assertFalse(gate.isLatest(first))
        assertTrue(gate.isLatest(second))
    }

    private val testLabels = SessionLabels { id, _ -> id.toString() }

    private fun remote(
        id: String,
        updatedSeq: Int = 2,
        archived: Boolean = false,
        title: String = "Remote $id",
    ) = RemoteSession(
        id = id, connectorId = "device", projectId = "p", connectorStatus = "online",
        runtime = "dsh", externalSessionId = null, title = title, cwd = null, status = "idle",
        pinned = false, pinnedAt = null, archived = archived, archivedAt = null, unread = false,
        lastReadSeq = 0, lastSyncedAt = null, sourceObservedAt = null, lastActivityAt = null,
        lastItemAt = null, lastItemOrderSeq = null, sortAt = "2026-12-01T00:00:00Z",
        updatedSeq = updatedSeq,
    )

    private fun deltaSnapshot(
        changed: List<RemoteSession>,
        removed: Set<String> = emptySet(),
    ) = RemoteDashboardSnapshot(
        devices = emptyList(),
        projects = emptyList(),
        sessions = changed,
        activePage = RemoteSessionPageInfo(false, null),
        archivedPage = RemoteSessionPageInfo(false, null),
        serverTime = null,
        changedSessions = changed,
        removedSessionIds = removed,
        incremental = true,
    )

    private fun row(id: String, pinned: Boolean = false, archived: Boolean = false) = AgentSession(
        id = id, connectorId = "device", projectId = "p", deviceName = "machine", title = "Title $id",
        summary = "private-summary", cwd = "/private-path", workspaceLabel = "workspace", runtime = "dsh",
        runtimeLabel = "DSH", status = SessionStatus.WaitingApproval, statusLabel = "approval",
        updatedAtLabel = "now", metaLabel = "meta", pinned = pinned, archived = archived, unread = true,
        lastReadSeq = 0, connectorOnline = true, live = true, sortKey = "2026-12-01T00:00:00Z",
        updatedSeq = 1,
    )

    private fun project() = AgentProject("p", "private-user", "device", "Project", "/private-path", false, null, 1, null, "", "")
}
