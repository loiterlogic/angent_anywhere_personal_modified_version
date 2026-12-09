package com.agentsanywhere.app.feature.sessions

import com.agentsanywhere.app.model.AgentProject
import com.agentsanywhere.app.model.ProjectSessionCounts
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
        assertTrue(isConnectorStatePath("/home/chen/.agents-anywhere/conn_x/rti_y/acp/f2200d0b"))
        assertTrue(isConnectorStatePath("C:\\Users\\chen\\AppData\\Local\\agents-anywhere\\bin"))
        assertFalse(isConnectorStatePath("/home/chen/AGC"))
        assertFalse(isConnectorStatePath("/mnt/shared/20_Study/project/agentanywhere"))
        // A user folder that merely mentions the name is still a workspace.
        assertFalse(isConnectorStatePath("/home/chen/projects/agents-anywhere-notes"))
    }

    @Test
    fun projectsBackedByStateDirectoriesAreFilteredOut() {
        assertFalse(project("/home/chen/.agents-anywhere/conn_x/rti_y").isUserWorkspace())
        assertTrue(project("/home/chen/AGC").isUserWorkspace())
    }
}
