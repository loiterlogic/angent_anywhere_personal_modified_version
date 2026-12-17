package com.agentsanywhere.app.ui.screens.home

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.pulltorefresh.PullToRefreshDefaults
import androidx.compose.material3.pulltorefresh.rememberPullToRefreshState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.ApiException
import com.agentsanywhere.app.feature.devices.DeviceAgentPreviews
import com.agentsanywhere.app.feature.devices.DeviceMetricsOperations
import com.agentsanywhere.app.feature.sessions.ProjectDeviceAgentFilter
import com.agentsanywhere.app.feature.sessions.ProjectSessionLoadKey
import com.agentsanywhere.app.feature.sessions.ProjectSessionStatusFilter
import com.agentsanywhere.app.feature.sessions.SessionsState
import com.agentsanywhere.app.feature.sessions.availableProjectName
import com.agentsanywhere.app.feature.sessions.projectHasVisibleSessions
import com.agentsanywhere.app.feature.sessions.projectSessionMatchesStatus
import com.agentsanywhere.app.feature.sessions.sessionListComparator
import com.agentsanywhere.app.model.AgentDevice
import com.agentsanywhere.app.model.AgentProject
import com.agentsanywhere.app.model.AgentSession
import com.agentsanywhere.app.model.SessionStatus
import com.agentsanywhere.app.model.runtimeTypeLabel
import com.agentsanywhere.app.navigation.AppDestination
import com.agentsanywhere.app.ui.designsystem.AAIconButton
import com.agentsanywhere.app.ui.designsystem.AAMotion
import com.agentsanywhere.app.ui.designsystem.AASpace
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AAToastHost
import com.agentsanywhere.app.ui.designsystem.AAUnderlineTabs
import com.agentsanywhere.app.ui.designsystem.AAToastVisuals
import com.agentsanywhere.app.ui.designsystem.AAWordmark
import com.agentsanywhere.app.ui.designsystem.AuthErrorNotice
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.aaPressScale
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import com.agentsanywhere.app.ui.screens.common.AppEmptyState
import com.composables.icons.lucide.Folder
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Monitor
import com.composables.icons.lucide.PanelLeftClose
import com.composables.icons.lucide.Plus
import com.composables.icons.lucide.Search
import com.composables.icons.lucide.UserRound
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

enum class HomeTab { Active, Archived, Devices }


@Composable
fun HomeScreen(
    navigate: (AppDestination) -> Unit,
    state: SessionsState,
    selectedTab: HomeTab,
    isRefreshing: Boolean,
    userId: String,
    serverUrl: String,
    projectSessionsById: Map<String, List<AgentSession>>,
    loadingProjectRequests: Set<ProjectSessionLoadKey>,
    projectSessionErrors: Map<ProjectSessionLoadKey, String>,
    onRefresh: () -> Unit,
    onLoadMore: (HomeTab) -> Unit,
    onTabSelected: (HomeTab) -> Unit,
    profileOpen: Boolean,
    onProfileOpenChange: (Boolean) -> Unit,
    onRenameSession: suspend (String, String) -> Result<AgentSession>,
    onSetSessionPinned: suspend (String, Boolean) -> Result<AgentSession>,
    onSetSessionArchived: suspend (String, Boolean) -> Result<AgentSession>,
    onLoadProjects: suspend () -> Result<List<AgentProject>>,
    onLoadProjectSessions: (String, ProjectSessionStatusFilter) -> Unit,
    onUpdateProject: suspend (String, String?, Boolean?) -> Result<AgentProject>,
    onArchiveProjectSessions: suspend (String) -> Result<List<AgentSession>>,
    onNewSessionInProject: (AgentProject) -> Unit,
    onOpenSession: (AgentSession) -> Unit,
    onOpenDevice: (AgentDevice) -> Unit,
    deviceAgentPreviews: DeviceAgentPreviews,
    onPairDevice: () -> Unit,
    metricsOperations: DeviceMetricsOperations,
    selectedSessionId: String? = null,
    compact: Boolean = false,
    showingStale: Boolean = false,
    readOnly: Boolean = false,
    devicesLoaded: Boolean = true,
    projectsLoaded: Boolean = true,
    onCollapseSidebar: (() -> Unit)? = null,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val snackbarHostState = remember { SnackbarHostState() }
    var actionMenu by remember { mutableStateOf<HomeSessionActionMenu?>(null) }
    var renamingSession by remember { mutableStateOf<AgentSession?>(null) }
    var renameErrorMessage by remember { mutableStateOf<String?>(null) }
    var renameBusy by remember { mutableStateOf(false) }
    var projectActionMenu by remember { mutableStateOf<HomeProjectActionMenu?>(null) }
    val projectPreferences = rememberHomeProjectPreferences(serverUrl, userId)
    val projectSessionStatus = projectPreferences.sessionStatus
    val loadingProjectIds = loadingProjectRequests.filter { it.archived in projectSessionStatus.archiveStates }.mapTo(mutableSetOf()) { it.projectId }
    val projectErrors = projectSessionErrors.filterKeys { it.archived in projectSessionStatus.archiveStates }
        .entries.associate { it.key.projectId to it.value }
    val expandedProjectIds = projectPreferences.expandedIds
    val filterApplied = projectPreferences.selectedDeviceId != null || projectPreferences.selectedAgentRuntime != null
    val projectRefreshTargets = remember(state.projects, expandedProjectIds, filterApplied) {
        state.projects.filter { it.id in expandedProjectIds || filterApplied }.map(AgentProject::id)
    }
    LaunchedEffect(projectRefreshTargets, projectSessionStatus, projectsLoaded, readOnly, isRefreshing) {
        if (projectsLoaded && !readOnly && !isRefreshing) projectRefreshTargets.forEach { onLoadProjectSessions(it, projectSessionStatus) }
    }
    LaunchedEffect(readOnly) {
        if (readOnly) {
            actionMenu = null
            projectActionMenu = null
            renamingSession = null
        }
    }
    var editingProject by remember { mutableStateOf<AgentProject?>(null) }
    var projectEditBusy by remember { mutableStateOf(false) }
    var projectEditError by remember { mutableStateOf<String?>(null) }
    var projectEditName by remember { mutableStateOf("") }
    var projectToArchive by remember { mutableStateOf<AgentProject?>(null) }
    var projectArchiveBusy by remember { mutableStateOf(false) }
    LaunchedEffect(readOnly) {
        if (readOnly) {
            editingProject = null
            projectToArchive = null
        }
    }

    fun showToast(message: String, isError: Boolean = false, undo: (suspend () -> Unit)? = null) {
        scope.launch {
            val result = snackbarHostState.showSnackbar(
                AAToastVisuals(
                    message = message,
                    actionLabel = if (undo != null) context.getString(R.string.home_undo) else null,
                    isError = isError,
                    duration = if (isError) SnackbarDuration.Long else SnackbarDuration.Short,
                ),
            )
            if (result == SnackbarResult.ActionPerformed && undo != null) {
                runCatching { undo() }
            }
        }
    }

    Scaffold(
        modifier = Modifier.fillMaxSize(),
        containerColor = Color.Transparent,
        contentWindowInsets = WindowInsets(0),
    ) { innerPadding ->
        Box(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .background(LocalAAColors.current.canvas),
        ) {
            HomeContent(
                navigate = navigate,
                state = state,
                selectedTab = selectedTab,
                isRefreshing = isRefreshing,
                showingStale = showingStale,
                readOnly = readOnly,
                devicesLoaded = devicesLoaded,
                projectsLoaded = projectsLoaded,
                projectSessionsById = projectSessionsById,
                loadingProjectIds = loadingProjectIds,
                expandedProjectIds = expandedProjectIds,
                projectPreferences = projectPreferences,
                projectSessionStatus = projectSessionStatus,
                onProjectSessionStatusChange = projectPreferences::selectSessionStatus,
                projectErrors = projectErrors,
                onRetryProject = { onLoadProjectSessions(it, projectSessionStatus) },
                onCreateProject = {
                    if (!projectPreferences.projectsExpanded) projectPreferences.toggleSection()
                    navigate(AppDestination.NewProject)
                },
                onRefresh = onRefresh,
                onLoadMore = onLoadMore,
                onTabSelected = onTabSelected,
                onProfile = { onProfileOpenChange(true) },
                onSearch = { navigate(AppDestination.Search) },
                onSessionLongPress = { session, bounds ->
                    actionMenu = HomeSessionActionMenu(
                        session = session,
                        rowBounds = bounds,
                        projectView = true,
                        contextLabel = session.sidebarContextLabel(
                            projectName = state.projects.firstOrNull { it.id == session.projectId }?.name,
                            deviceName = state.devices.firstOrNull { it.id == session.connectorId }?.name,
                        ),
                    )
                },
                onProjectMenu = { projectActionMenu = it },
                onProjectExpandedChange = { project, expanded ->
                    projectPreferences.setProjectExpanded(project.id, expanded)
                    if (expanded) onLoadProjectSessions(project.id, projectSessionStatus)
                },
                onNewSessionInProject = onNewSessionInProject,
                onOpenSession = onOpenSession,
                onOpenDevice = onOpenDevice,
                deviceAgentPreviews = deviceAgentPreviews,
                onPairDevice = onPairDevice,
                metricsOperations = metricsOperations,
                selectedSessionId = selectedSessionId,
                compact = compact,
                onCollapseSidebar = onCollapseSidebar,
            )
            actionMenu?.let { menu ->
                HomeSessionActionOverlay(
                    menu = menu,
                    onDismiss = { actionMenu = null },
                    onRename = {
                        actionMenu = null
                        renameErrorMessage = null
                        renamingSession = menu.session
                    },
                    onTogglePinned = {
                        val session = menu.session
                        actionMenu = null
                        scope.launch {
                            onSetSessionPinned(session.id, !session.pinned)
                                .onSuccess {
                                    showToast(
                                        context.getString(if (it.pinned) R.string.home_session_pinned else R.string.home_session_unpinned),
                                        undo = { onSetSessionPinned(session.id, session.pinned) },
                                    )
                                }
                                .onFailure { showToast(it.message ?: context.getString(R.string.home_pin_update_failed), isError = true) }
                        }
                    },
                    onToggleArchived = {
                        val session = menu.session
                        actionMenu = null
                        scope.launch {
                            onSetSessionArchived(session.id, !session.archived)
                                .onSuccess {
                                    showToast(
                                        context.getString(if (it.archived) R.string.home_session_archived else R.string.home_session_restored),
                                        undo = { onSetSessionArchived(session.id, session.archived) },
                                    )
                                }
                                .onFailure {
                                    showToast(
                                        it.message ?: context.getString(if (session.archived) R.string.home_restore_failed else R.string.home_archive_failed),
                                        isError = true,
                                    )
                                }
                        }
                    },
                )
            }
            projectActionMenu?.let { menu ->
                HomeProjectActionOverlay(
                    menu = menu,
                    onDismiss = { projectActionMenu = null },
                    onEdit = {
                        projectActionMenu = null
                        projectEditError = null
                        projectEditName = menu.project.name
                        editingProject = menu.project
                    },
                    onTogglePinned = {
                        val project = menu.project
                        projectActionMenu = null
                        scope.launch {
                            onUpdateProject(project.id, null, !project.pinned)
                                .onSuccess {
                                    showToast(
                                        context.getString(
                                            if (it.pinned) R.string.home_project_pinned else R.string.home_project_unpinned,
                                        ),
                                    )
                                }
                                .onFailure {
                                    showToast(
                                        it.message ?: context.getString(R.string.home_project_update_failed),
                                        isError = true,
                                    )
                                }
                        }
                    },
                    onArchive = {
                        projectActionMenu = null
                        projectToArchive = menu.project
                    },
                )
            }
            AAToastHost(
                hostState = snackbarHostState,
                modifier = Modifier
                    .align(Alignment.TopCenter)
                    .padding(top = 62.dp, start = 22.dp, end = 22.dp),
            )
        }
    }

    renamingSession?.let { session ->
        HomeRenameSessionDialog(
            session = session,
            errorMessage = renameErrorMessage,
            busy = renameBusy,
            onDismiss = {
                if (!renameBusy) {
                    renamingSession = null
                    renameErrorMessage = null
                }
            },
            onSave = { title ->
                if (!renameBusy) {
                    renameBusy = true
                    renameErrorMessage = null
                    scope.launch {
                        onRenameSession(session.id, title)
                            .onSuccess {
                                renamingSession = null
                                renameErrorMessage = null
                                showToast(context.getString(R.string.home_session_renamed))
                            }
                            .onFailure {
                                renameErrorMessage = it.message ?: context.getString(R.string.home_rename_failed)
                            }
                        renameBusy = false
                    }
                }
            },
        )
    }

    editingProject?.let { project ->
        HomeProjectEditSheet(
            project = project,
            deviceName = state.devices.firstOrNull { it.id == project.connectorId }?.name ?: project.connectorId,
            name = projectEditName,
            onNameChange = { projectEditName = it; projectEditError = null },
            busy = projectEditBusy,
            errorMessage = projectEditError,
            onDismiss = {
                if (!projectEditBusy) {
                    editingProject = null
                    projectEditError = null
                }
            },
            onSave = {
                if (!projectEditBusy) {
                    projectEditBusy = true
                    projectEditError = null
                    val name = availableProjectName(projectEditName, state.projects, project.id)
                    projectEditName = name
                    scope.launch {
                        try {
                            onUpdateProject(project.id, name, null)
                                .onSuccess {
                                    editingProject = null
                                    showToast(context.getString(R.string.home_project_updated))
                                }
                                .onFailure { error ->
                                    if (error is CancellationException) throw error
                                    if (error is ApiException && error.errorCode == "project_name_conflict") {
                                        val latest = onLoadProjects().getOrDefault(state.projects)
                                        projectEditName = availableProjectName(name, latest, project.id, setOf(name))
                                        projectEditError = context.getString(R.string.project_name_adjusted)
                                    } else {
                                        projectEditError = error.message ?: context.getString(R.string.home_project_update_failed)
                                    }
                                }
                        } finally { projectEditBusy = false }
                    }
                }
            },
        )
    }

    projectToArchive?.let { project ->
        HomeArchiveProjectDialog(
            project = project,
            busy = projectArchiveBusy,
            onDismiss = { if (!projectArchiveBusy) projectToArchive = null },
            onConfirm = {
                if (!projectArchiveBusy) {
                    projectArchiveBusy = true
                    scope.launch {
                        onArchiveProjectSessions(project.id)
                            .onSuccess { archived ->
                                projectPreferences.setProjectExpanded(project.id, false)
                                projectToArchive = null
                                showToast(
                                    context.getString(R.string.home_project_archived),
                                    undo = { archived.forEach { onSetSessionArchived(it.id, false) } },
                                )
                            }
                            .onFailure {
                                showToast(
                                    it.message ?: context.getString(R.string.home_project_archive_failed),
                                    isError = true,
                                )
                            }
                        projectArchiveBusy = false
                    }
                }
            },
        )
    }
}


@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun HomeContent(
    navigate: (AppDestination) -> Unit,
    state: SessionsState,
    selectedTab: HomeTab,
    isRefreshing: Boolean,
    showingStale: Boolean,
    readOnly: Boolean,
    devicesLoaded: Boolean,
    projectsLoaded: Boolean,
    projectSessionsById: Map<String, List<AgentSession>>,
    loadingProjectIds: Set<String>,
    expandedProjectIds: Set<String>,
    projectPreferences: HomeProjectPreferences,
    projectSessionStatus: ProjectSessionStatusFilter,
    onProjectSessionStatusChange: (ProjectSessionStatusFilter) -> Unit,
    projectErrors: Map<String, String>,
    onRetryProject: (String) -> Unit,
    onCreateProject: () -> Unit,
    onRefresh: () -> Unit,
    onLoadMore: (HomeTab) -> Unit,
    onTabSelected: (HomeTab) -> Unit,
    onProfile: () -> Unit,
    onSearch: () -> Unit,
    onSessionLongPress: (AgentSession, Rect) -> Unit,
    onProjectMenu: (HomeProjectActionMenu) -> Unit,
    onProjectExpandedChange: (AgentProject, Boolean) -> Unit,
    onNewSessionInProject: (AgentProject) -> Unit,
    onOpenSession: (AgentSession) -> Unit,
    onOpenDevice: (AgentDevice) -> Unit,
    deviceAgentPreviews: DeviceAgentPreviews,
    onPairDevice: () -> Unit,
    metricsOperations: DeviceMetricsOperations,
    selectedSessionId: String?,
    compact: Boolean,
    onCollapseSidebar: (() -> Unit)?,
) {
    val colors = LocalAAColors.current
    val darkMode = colors.isDark
    val refreshState = rememberPullToRefreshState()
    val indicatorContainer = colors.raisedSurface
    val indicatorColor = colors.muted
    var showInbox by remember { mutableStateOf(false) }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .windowInsetsPadding(WindowInsets.statusBars)
            .padding(
                start = if (compact) 12.dp else 16.dp,
                top = 0.dp,
                end = if (compact) 12.dp else 16.dp,
            ),
        verticalArrangement = Arrangement.spacedBy(0.dp),
    ) {
        HomeHeader(
            onProfile = onProfile,
            onDevices = { navigate(AppDestination.Devices) },
            onSearch = onSearch,
            compact = compact,
            onCollapseSidebar = onCollapseSidebar,
            userInitial = "",
            hasDeviceAlert = !readOnly && state.devices.any { it.online },
        )
        if (showingStale || (readOnly && state.sessions.isNotEmpty())) {
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                Text(
                    text = stringResource(when {
                        state.sessions.isEmpty() && state.projects.isEmpty() -> R.string.dashboard_unavailable
                        !projectsLoaded || !state.hasLoaded -> R.string.dashboard_cached
                        else -> R.string.dashboard_realtime_unavailable
                    }),
                    modifier = Modifier.weight(1f).semantics { liveRegion = LiveRegionMode.Polite },
                    style = AAText.secondary,
                    color = colors.muted,
                )
                TextButton(onClick = onRefresh, enabled = !isRefreshing, modifier = Modifier.heightIn(min = 48.dp)) {
                    Text(stringResource(if (isRefreshing) R.string.dashboard_retrying else R.string.dashboard_retry))
                }
            }
        }
        // DESIGN.md §5.2: pending approvals are the first thing on the screen.
        val approvalSessions = remember(state.sessions) {
            state.sessions.filter { it.status == SessionStatus.WaitingApproval }
        }
        if (!readOnly && state.hasLoaded) {
            HomeNowPanel(
                sessions = state.sessions,
                projects = state.projects,
                onOpenSession = onOpenSession,
                onOpenInbox = { showInbox = true },
                onOpenTasks = { navigate(AppDestination.Tasks) },
            )
        }
        if (!readOnly && approvalSessions.isNotEmpty()) {
            HomeApprovalCard(approvalSessions, onOpenSession)
        }
        // The working machine's health, directly under the header: this is the
        // screen the user actually opens, so it must not need a second tap.
        HomeMetricsStrip(
            devices = if (readOnly) emptyList() else state.devices,
            operations = metricsOperations,
            compact = compact,
            onOpenDevice = onOpenDevice,
        )
        // DESIGN.md §5.2: 活跃 / 已归档 / 全部 as underline tabs above the list.
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = 8.dp, bottom = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            AAUnderlineTabs(
                labels = listOf(
                    stringResource(R.string.home_tab_active),
                    stringResource(R.string.home_tab_archived),
                    stringResource(R.string.home_tab_all),
                ),
                selectedIndex = when (projectSessionStatus) {
                    ProjectSessionStatusFilter.Active -> 0
                    ProjectSessionStatusFilter.Archived -> 1
                    ProjectSessionStatusFilter.All -> 2
                },
                onSelect = { index ->
                    onProjectSessionStatusChange(
                        when (index) {
                            0 -> ProjectSessionStatusFilter.Active
                            1 -> ProjectSessionStatusFilter.Archived
                            else -> ProjectSessionStatusFilter.All
                        },
                    )
                },
            )
        }
        PullToRefreshBox(
            isRefreshing = isRefreshing,
            state = refreshState,
            onRefresh = onRefresh,
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f),
            indicator = {
                PullToRefreshDefaults.Indicator(
                    modifier = Modifier.align(Alignment.TopCenter),
                    isRefreshing = isRefreshing,
                    state = refreshState,
                    containerColor = indicatorContainer,
                    color = indicatorColor,
                )
            },
        ) {
            HomeProjectModeList(
                state = state,
                projectSessionsById = projectSessionsById,
                loadingProjectIds = loadingProjectIds,
                expandedProjectIds = expandedProjectIds,
                projectPreferences = projectPreferences,
                projectSessionStatus = projectSessionStatus,
                onProjectSessionStatusChange = onProjectSessionStatusChange,
                projectErrors = projectErrors,
                onRetryProject = onRetryProject,
                onCreateProject = onCreateProject,
                onProjectExpandedChange = onProjectExpandedChange,
                onProjectMenu = onProjectMenu,
                onNewSessionInProject = onNewSessionInProject,
                onSessionLongPress = onSessionLongPress,
                onOpenSession = onOpenSession,
                onPairDevice = onPairDevice,
                selectedSessionId = selectedSessionId,
                devicesLoaded = devicesLoaded,
                projectsLoaded = projectsLoaded,
                readOnly = readOnly,
                onLoadMoreActive = { onLoadMore(HomeTab.Active) },
            )
        }
    }

    if (!readOnly) Box(
        modifier = Modifier.fillMaxSize(),
        contentAlignment = Alignment.BottomEnd,
    ) {
        FloatingHomeButton(
            onClick = { navigate(AppDestination.NewSession) },
            modifier = Modifier.navigationBarsPadding().padding(end = 18.dp, bottom = 32.dp),
        )
    }

    if (showInbox) {
        HomeInboxSheet(
            sessions = state.sessions,
            projects = state.projects,
            onOpenSession = { session ->
                showInbox = false
                onOpenSession(session)
            },
            onDismiss = { showInbox = false },
        )
    }
}


@Composable
private fun HomeProjectModeList(
    state: SessionsState,
    projectSessionsById: Map<String, List<AgentSession>>,
    loadingProjectIds: Set<String>,
    expandedProjectIds: Set<String>,
    projectPreferences: HomeProjectPreferences,
    projectSessionStatus: ProjectSessionStatusFilter,
    onProjectSessionStatusChange: (ProjectSessionStatusFilter) -> Unit,
    projectErrors: Map<String, String>,
    onRetryProject: (String) -> Unit,
    onCreateProject: () -> Unit,
    onProjectExpandedChange: (AgentProject, Boolean) -> Unit,
    onProjectMenu: (HomeProjectActionMenu) -> Unit,
    onNewSessionInProject: (AgentProject) -> Unit,
    onSessionLongPress: (AgentSession, Rect) -> Unit,
    onOpenSession: (AgentSession) -> Unit,
    onPairDevice: () -> Unit,
    selectedSessionId: String?,
    devicesLoaded: Boolean,
    projectsLoaded: Boolean,
    readOnly: Boolean,
    onLoadMoreActive: () -> Unit,
) {
    when {
        state.isLoading && !state.hasLoaded && state.sessions.isEmpty() && state.projects.isEmpty() -> HomeLoadingState()
        state.errorMessage != null && !state.hasLoaded -> AuthErrorNotice(
            message = state.errorMessage,
            modifier = Modifier.padding(top = 10.dp),
        )
        devicesLoaded && !readOnly && state.devices.isEmpty() && state.sessions.isEmpty() && state.projects.isEmpty() -> AppEmptyState(
            message = stringResource(R.string.home_pair_device_first),
            buttonLabel = stringResource(R.string.home_pair_new_device),
            buttonIcon = Lucide.Monitor,
            onButtonClick = onPairDevice,
            contentOffsetY = (-32).dp,
        )
        else -> {
            val allSessions = remember(projectSessionsById, state.sessions, state.archivedSessions) {
                (projectSessionsById.values.flatten() + state.sessions + state.archivedSessions)
                    .associateBy { it.id }.values.toList()
            }
            val deviceAgentFilter = ProjectDeviceAgentFilter(
                connectorId = projectPreferences.selectedDeviceId,
                runtime = projectPreferences.selectedAgentRuntime,
            )
            val visibleSessions = remember(allSessions, projectSessionStatus, deviceAgentFilter) {
                allSessions.filter {
                    it.projectId != null && projectSessionMatchesStatus(it, projectSessionStatus) && deviceAgentFilter.matches(it)
                }
                    .groupBy { it.projectId.orEmpty() }
                    .mapValues { (_, sessions) -> sessions.sortedWith(sessionListComparator()) }
            }
            val displayedProjects = state.projects.filter { projectHasVisibleSessions(it, allSessions, projectSessionStatus, deviceAgentFilter) }
            val displayedIds = displayedProjects.mapTo(mutableSetOf(), AgentProject::id)
            val ungroupedSessions = allSessions.filter {
                projectSessionMatchesStatus(it, projectSessionStatus) && deviceAgentFilter.matches(it) &&
                    it.projectId !in displayedIds && (!projectsLoaded || it.projectId == null)
            }.sortedWith(sessionListComparator())
            HomeProjectList(
                projects = displayedProjects,
                ungroupedSessions = ungroupedSessions,
                canManage = !readOnly,
                showLoadMore = !readOnly && state.activeHasMore && projectSessionStatus != ProjectSessionStatusFilter.Archived,
                loadingMore = state.isLoadingMoreActive,
                onLoadMore = onLoadMoreActive,
                devices = state.devices,
                agentRuntimes = remember(allSessions) {
                    allSessions.map(AgentSession::runtime).filter(String::isNotBlank).distinct().sortedBy(String::runtimeTypeLabel)
                },
                deviceAgentFilter = deviceAgentFilter,
                hasProjectsInOtherStatuses = state.projects.any { projectHasVisibleSessions(it, allSessions, ProjectSessionStatusFilter.All) },
                allSessions = allSessions,
                projectPreferences = projectPreferences,
                projectSessionStatus = projectSessionStatus,
                onProjectSessionStatusChange = onProjectSessionStatusChange,
                projectErrors = projectErrors,
                onRetryProject = onRetryProject,
                onCreateProject = onCreateProject,
                pinnedSessions = allSessions.filter { it.pinned && !it.archived && deviceAgentFilter.matches(it) }
                    .sortedWith(sessionListComparator()),
                sessionsByProject = visibleSessions,
                loadingProjectIds = loadingProjectIds,
                expandedProjectIds = expandedProjectIds,
                onProjectExpandedChange = onProjectExpandedChange,
                onProjectMenu = onProjectMenu,
                onNewSession = onNewSessionInProject,
                onSessionLongPress = onSessionLongPress,
                onOpenSession = onOpenSession,
                selectedSessionId = selectedSessionId,
            )
        }
    }
}

@Composable
private fun HomeHeader(
    onProfile: () -> Unit,
    onDevices: () -> Unit,
    onSearch: () -> Unit,
    compact: Boolean,
    onCollapseSidebar: (() -> Unit)?,
    userInitial: String = "",
    hasDeviceAlert: Boolean = false,
) {
    val colors = LocalAAColors.current

    if (compact) {
        Column(modifier = Modifier.fillMaxWidth()) {
            Text(
                text = stringResource(R.string.home_app_title),
                style = AAText.pageTitle,
                color = colors.ink,
                modifier = Modifier.padding(horizontal = AASpace.Header),
                maxLines = 1,
            )
            Row(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween,
            ) {
                AAIconButton(
                    icon = Lucide.UserRound,
                    contentDescription = stringResource(R.string.profile_settings),
                    onClick = onProfile,
                    tint = colors.inkSoft,
                )
                AAIconButton(
                    icon = Lucide.Search,
                    contentDescription = stringResource(R.string.search_title),
                    onClick = onSearch,
                    tint = colors.inkSoft,
                )
                AAIconButton(
                    icon = Lucide.Monitor,
                    contentDescription = stringResource(R.string.devices_title),
                    onClick = onDevices,
                    tint = colors.inkSoft,
                )
                if (onCollapseSidebar != null) {
                    AAIconButton(
                        icon = Lucide.PanelLeftClose,
                        contentDescription = stringResource(R.string.workspace_collapse_sidebar),
                        onClick = onCollapseSidebar,
                        tint = colors.inkSoft,
                    )
                }
            }
        }
        return
    }

    // DESIGN.md §5.2: calm editorial top bar, 54dp tall, 16dp horizontal inset,
    // title centred, profile avatar left, device entry right with a live dot.
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 54.dp)
            .padding(horizontal = AASpace.Header),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .size(44.dp)
                .clip(CircleShape)
                .noRippleClickable(onClick = onProfile),
            contentAlignment = Alignment.Center,
        ) {
            Box(
                modifier = Modifier
                    .size(28.dp)
                    .clip(CircleShape)
                    .background(colors.subtle)
                    .border(1.dp, colors.border, CircleShape),
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = userInitial.ifBlank { "AA" },
                    style = AAText.label,
                    color = colors.ink,
                )
            }
        }

        Text(
            text = "Agents Anywhere",
            modifier = Modifier.weight(1f),
            style = AAText.pageTitle,
            color = colors.ink,
            textAlign = TextAlign.Center,
            maxLines = 1,
        )

        AAIconButton(
            icon = Lucide.Search,
            contentDescription = stringResource(R.string.search_title),
            onClick = onSearch,
            tint = colors.inkSoft,
        )

        Box(modifier = Modifier.size(44.dp)) {
            AAIconButton(
                icon = Lucide.Monitor,
                contentDescription = stringResource(R.string.devices_title),
                onClick = onDevices,
                tint = colors.inkSoft,
            )
            if (hasDeviceAlert) {
                Box(
                    modifier = Modifier
                        .align(Alignment.TopEnd)
                        .padding(top = 10.dp, end = 10.dp)
                        .size(6.dp)
                        .clip(CircleShape)
                        .background(colors.signalLive),
                )
            }
        }
    }
}





@Composable
private fun FloatingHomeButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalAAColors.current
    val haptic = LocalHapticFeedback.current
    val interactionSource = remember { MutableInteractionSource() }

    // DESIGN.md §5.2: monochrome pill FAB with icon + label, not a bare circle.
    Row(
        modifier = modifier
            .height(48.dp)
            .aaPressScale(interactionSource, AAMotion.PressIcon)
            .shadow(
                elevation = if (colors.isDark) 0.dp else 8.dp,
                shape = RoundedCornerShape(999.dp),
                ambientColor = colors.appShadow,
                spotColor = colors.appShadow,
            )
            .clip(RoundedCornerShape(999.dp))
            .background(colors.primaryAction)
            .noRippleClickable(interactionSource = interactionSource) {
                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                onClick()
            }
            .padding(horizontal = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Icon(
            imageVector = Lucide.Plus,
            contentDescription = null,
            tint = colors.onPrimaryAction,
            modifier = Modifier.size(16.dp),
        )
        Text(
            text = stringResource(R.string.home_new_session),
            style = AAText.cardTitle,
            color = colors.onPrimaryAction,
            maxLines = 1,
        )
    }
}
