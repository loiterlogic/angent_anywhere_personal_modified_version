package com.agentsanywhere.app.feature.sessions

import com.agentsanywhere.app.feature.cache.OfflineReadStore
import com.agentsanywhere.app.model.AgentProject
import kotlinx.coroutines.runBlocking
import com.agentsanywhere.app.model.AgentSession
import com.agentsanywhere.app.model.SessionStatus
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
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
