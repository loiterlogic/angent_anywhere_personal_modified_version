package com.agentary.app.ui.screens.home

import androidx.activity.ComponentActivity
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.test.assertCountEquals
import androidx.compose.ui.test.assertIsDisplayed
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.hasClickAction
import androidx.compose.ui.test.hasScrollAction
import androidx.compose.ui.test.hasText
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollToNode
import androidx.compose.ui.unit.dp
import androidx.test.ext.junit.runners.AndroidJUnit4
import com.agentary.app.R
import com.agentary.app.api.RemoteDeviceMetrics
import com.agentary.app.feature.devices.DeviceAgentPreviews
import com.agentary.app.feature.devices.DeviceMetricsOperations
import com.agentary.app.feature.sessions.SessionsState
import com.agentary.app.model.AgentDevice
import com.agentary.app.model.AgentProject
import com.agentary.app.model.AgentSession
import com.agentary.app.model.SessionStatus
import com.agentary.app.navigation.AppDestination
import com.agentary.app.ui.designsystem.AgentaryTheme
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith

@RunWith(AndroidJUnit4::class)
class HomeSidebarTest {
    @get:Rule
    val compose = createAndroidComposeRule<ComponentActivity>()

    @Test
    fun projectChildPathsPropagateSelectionAndOrphanSessionsAreHidden() {
        val projects = listOf(project("Pinned project", pinned = true), project("Regular project"))
        val visibleSessions = listOf(
            session("Pinned project child", projectId = projects[0].id),
            session("Regular project child", projectId = projects[1].id),
        )
        val orphan = session("Orphan pinned session", pinned = true)
        seedExpandedProjects(projects)
        val opened = mutableListOf<String>()
        compose.setContent {
            var selected by remember { mutableStateOf<String?>(null) }
            home(visibleSessions + orphan, selected, projects, onOpen = {
                opened += it.id
                selected = it.id
            })
        }

        compose.onAllNodes(hasText(orphan.title) and hasClickAction()).assertCountEquals(0)
        visibleSessions.forEach {
            clickSession(it.title)
            sessionNode(it.title).assertIsSelected()
        }
        assertEquals(visibleSessions.map { it.id }, opened)
    }

    @Test
    fun compactHeaderKeepsTheDevicesEntryClickableAt240dp() {
        // The quick-entry cards are gone; Devices now lives in the header, and the
        // system health strip occupies the space they used to take.
        val navigated = mutableListOf<AppDestination>()
        compose.setContent {
            home(listOf(session("Recent entry")), null, navigate = navigated::add)
        }
        compose.onNodeWithContentDescription(compose.activity.getString(R.string.devices_title))
            .assertIsDisplayed().performClick()
        assertEquals(listOf(AppDestination.Devices), navigated)
    }

    @Test
    fun bothActionMenusFitNarrowOffsetParent() {
        val projectMenu = mutableStateOf(false)
        val width = mutableStateOf(240)
        compose.setContent {
            AgentaryTheme {
                Box(Modifier.padding(start = 30.dp, top = 40.dp)) {
                    Box(Modifier.width(width.value.dp).fillMaxHeight().testTag("overlay-parent")) {
                        val density = LocalDensity.current
                        val row = with(density) { Rect(40.dp.toPx(), 90.dp.toPx(), 230.dp.toPx(), 134.dp.toPx()) }
                        if (projectMenu.value) {
                            HomeProjectActionOverlay(
                                menu = HomeProjectActionMenu(project("Project"), row),
                                onDismiss = {}, onEdit = {}, onTogglePinned = {}, onArchive = {}, onDelete = {},
                            )
                        } else {
                            HomeSessionActionOverlay(
                                menu = HomeSessionActionMenu(session("Session"), row, projectView = true),
                                onDismiss = {}, onRename = {}, onTogglePinned = {}, onToggleArchived = {},
                            )
                        }
                    }
                }
            }
        }
        listOf(240, 320).forEach { size ->
            listOf(false, true).forEach { isProject ->
                compose.runOnIdle { width.value = size; projectMenu.value = isProject }
                val label = compose.activity.getString(if (isProject) R.string.home_project_edit else R.string.home_rename)
                val parent = compose.onNodeWithTag("overlay-parent").fetchSemanticsNode()
                val action = compose.onNode(hasText(label) and hasClickAction()).assertIsDisplayed()
                    .fetchSemanticsNode()
                // Native Popup has a separate window, so use common screen coordinates.
                val parentLeft = parent.positionOnScreen.x
                val actionLeft = action.positionOnScreen.x
                assertTrue("menu left must use overlay-local coordinates", actionLeft >= parentLeft)
                assertTrue("menu must fit sidebar width", actionLeft + action.size.width <= parentLeft + parent.size.width)
                compose.onAllNodes(hasText("Session") and hasClickAction()).assertCountEquals(0)
            }
        }
    }

    private fun sessionNode(title: String) = compose.onNode(hasText(title) and hasClickAction())

    private fun clickSession(title: String) {
        compose.onNode(hasScrollAction()).performScrollToNode(hasText(title) and hasClickAction())
        sessionNode(title).performClick()
    }

    private fun seedExpandedProjects(projects: List<AgentProject>) {
        val key = JSONArray(listOf(SERVER, USER)).toString()
        compose.activity.getSharedPreferences("project_sidebar", 0).edit().clear()
            .putStringSet("$key:ids", projects.map { it.id }.toSet()).commit()
    }

    @Composable
    private fun home(
        sessions: List<AgentSession>,
        selected: String?,
        projects: List<AgentProject> = emptyList(),
        navigate: (AppDestination) -> Unit = {},
        onOpen: (AgentSession) -> Unit = {},
    ) {
        AgentaryTheme {
            Box(Modifier.width(240.dp).fillMaxHeight()) {
                HomeScreen(
                    navigate = navigate,
                    state = SessionsState(sessions = sessions, projects = projects, devices = listOf(AgentDevice("device", "Device", online = true)), hasLoaded = true),
                    isRefreshing = false,
                    userId = USER,
                    serverUrl = SERVER,
                    projectSessionsById = sessions.filter { it.projectId != null }.groupBy { it.projectId!! },
                    loadingProjectRequests = emptySet(), projectSessionErrors = emptyMap(),
                    onRefresh = {},
                    profileOpen = false, onProfileOpenChange = {},
                    onRenameSession = { _, _ -> Result.failure(UnsupportedOperationException()) },
                    onSetSessionPinned = { _, _ -> Result.failure(UnsupportedOperationException()) },
                    onSetSessionArchived = { _, _ -> Result.failure(UnsupportedOperationException()) },
                    onLoadProjects = { Result.success(projects) }, onLoadProjectSessions = { _, _ -> },
                    onUpdateProject = { _, _, _ -> Result.failure(UnsupportedOperationException()) },
                    onDeleteProject = { Result.failure(UnsupportedOperationException()) },
                    onArchiveProjectSessions = { Result.success(emptyList()) },
                    onNewSessionInProject = {}, onOpenSession = onOpen, onOpenDevice = {},
                    deviceAgentPreviews = DeviceAgentPreviews(), onPairDevice = {},
                    metricsOperations = NoopMetricsOperations,
                    selectedSessionId = selected, compact = true, onCollapseSidebar = {},
                )
            }
        }
    }

    private fun session(title: String, pinned: Boolean = false, projectId: String? = null) = AgentSession(
        id = title, connectorId = "device", projectId = projectId, deviceName = "Device", title = title,
        summary = "", cwd = "/workspace", workspaceLabel = "workspace", runtime = "codex", runtimeLabel = "Codex",
        status = SessionStatus.WaitingApproval, statusLabel = "Approval", updatedAtLabel = "now", metaLabel = "",
        pinned = pinned, archived = false, unread = false, lastReadSeq = 0,
        connectorOnline = true, live = false, sortKey = "", updatedSeq = 0,
    )

    private fun project(name: String, pinned: Boolean = false) = AgentProject(
        id = name, userId = USER, connectorId = "device", name = name, workspacePath = "/workspace/$name",
        pinned = pinned, pinnedAt = null, activeSessionCount = 1, lastActivityAt = null, createdAt = "", updatedAt = "",
    )

    private companion object {
        const val USER = "home-sidebar-test"
        const val SERVER = "https://home-sidebar-test.invalid"
    }
}

/** The header strip is not under test here; it must simply never resolve a sample. */
private object NoopMetricsOperations : DeviceMetricsOperations {
    override suspend fun getDeviceMetrics(connectorId: String): Result<RemoteDeviceMetrics> =
        Result.failure(UnsupportedOperationException("metrics are not part of this test"))
}
