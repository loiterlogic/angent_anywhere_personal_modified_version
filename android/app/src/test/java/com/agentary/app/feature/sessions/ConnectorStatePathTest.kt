package com.agentary.app.feature.sessions

import com.agentary.app.model.AgentProject
import com.agentary.app.model.ProjectSessionCounts
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ConnectorStatePathTest {
    private fun project(path: String) = AgentProject(
        id = "p",
        userId = "u",
        connectorId = "device",
        name = "name",
        workspacePath = path,
        pinned = false,
        pinnedAt = null,
        activeSessionCount = 0,
        lastActivityAt = null,
        createdAt = "",
        updatedAt = "",
        manuallyCreated = false,
        sidebarSessionCounts = ProjectSessionCounts(active = 0, archived = 0),
    )

    @Test
    fun connectorStateDirectoriesAreNotWorkspaces() {
        assertTrue(isConnectorStatePath("/home/chen/.agentary/conn_x/rti_y/acp/f2200d0b"))
        assertTrue(isConnectorStatePath("C:\\Users\\chen\\AppData\\Local\\agentary\\bin"))
        assertFalse(isConnectorStatePath("/home/chen/AGC"))
        assertFalse(isConnectorStatePath("/mnt/shared/20_Study/project/agentary"))
        // A user folder that merely mentions the name is still a workspace.
        assertFalse(isConnectorStatePath("/home/chen/projects/agentary-notes"))
    }

    @Test
    fun projectsBackedByStateDirectoriesAreFilteredOut() {
        assertFalse(project("/home/chen/.agentary/conn_x/rti_y").isUserWorkspace())
        assertTrue(project("/home/chen/AGC").isUserWorkspace())
    }
}
