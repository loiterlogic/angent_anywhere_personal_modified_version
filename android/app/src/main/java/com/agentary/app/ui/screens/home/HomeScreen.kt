package com.agentary.app.ui.screens.home

import androidx.compose.foundation.background
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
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
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.api.ApiException
import com.agentary.app.feature.devices.DeviceAgentPreviews
import com.agentary.app.feature.devices.DeviceDataCache
import com.agentary.app.feature.devices.DeviceMetricsOperations
import com.agentary.app.feature.sessions.ProjectSessionLoadKey
import com.agentary.app.feature.sessions.ProjectSessionStatusFilter
import com.agentary.app.feature.sessions.SessionsState
import com.agentary.app.feature.sessions.availableProjectName
import com.agentary.app.feature.sessions.projectHasVisibleSessions
import com.agentary.app.feature.sessions.projectSessionMatchesStatus
import com.agentary.app.feature.sessions.sessionListComparator
import com.agentary.app.model.AgentDevice
import com.agentary.app.model.AgentProject
import com.agentary.app.model.AgentSession
import com.agentary.app.model.SessionStatus
import com.agentary.app.navigation.AppDestination
import com.agentary.app.ui.designsystem.AAIconButton
import com.agentary.app.ui.designsystem.AAMotion
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.AAToastHost
import com.agentary.app.ui.designsystem.AAToastVisuals
import com.agentary.app.ui.designsystem.AuthErrorNotice
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.aaPressScale
import com.agentary.app.ui.designsystem.noRippleClickable
import com.agentary.app.ui.screens.common.AppEmptyState
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Menu
import com.composables.icons.lucide.Monitor
import com.composables.icons.lucide.Plus
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

@Composable
fun HomeScreen(
    navigate: (AppDestination) -> Unit,
    state: SessionsState,
    isRefreshing: Boolean,
    userId: String,
    serverUrl: String,
    projectSessionsById: Map<String, List<AgentSession>>,
    loadingProjectRequests: Set<ProjectSessionLoadKey>,
    projectSessionErrors: Map<ProjectSessionLoadKey, String>,
    onRefresh: () -> Unit,
    profileOpen: Boolean,
    onProfileOpenChange: (Boolean) -> Unit,
    onRenameSession: suspend (String, String) -> Result<AgentSession>,
    onSetSessionPinned: suspend (String, Boolean) -> Result<AgentSession>,
    onSetSessionArchived: suspend (String, Boolean) -> Result<AgentSession>,
    onLoadProjects: suspend () -> Result<List<AgentProject>>,
    onLoadProjectSessions: (String, ProjectSessionStatusFilter) -> Unit,
    onUpdateProject: suspend (String, String?, Boolean?) -> Result<AgentProject>,
    onDeleteProject: suspend (String) -> Result<Unit>,
    onArchiveProjectSessions: suspend (String) -> Result<List<AgentSession>>,
    onNewSessionInProject: (AgentProject) -> Unit,
    onOpenSession: (AgentSession) -> Unit,
    onOpenDevice: (AgentDevice) -> Unit,
    deviceAgentPreviews: DeviceAgentPreviews,
    onPairDevice: () -> Unit = {},
    metricsOperations: DeviceMetricsOperations,
    deviceDataCache: DeviceDataCache? = null,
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
    val projectSessionStatus = ProjectSessionStatusFilter.Active
    val loadingProjectIds = loadingProjectRequests.filter { it.archived in projectSessionStatus.archiveStates }.mapTo(mutableSetOf()) { it.projectId }
    val projectErrors = projectSessionErrors.filterKeys { it.archived in projectSessionStatus.archiveStates }
        .entries.associate { it.key.projectId to it.value }
    val expandedProjectIds = projectPreferences.expandedIds
    val projectRefreshTargets = remember(state.projects) {
        state.projects.map(AgentProject::id)
    }
    LaunchedEffect(projectRefreshTargets, projectsLoaded, readOnly, isRefreshing) {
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
    var projectToDelete by remember { mutableStateOf<AgentProject?>(null) }
    var projectDeleteBusy by remember { mutableStateOf(false) }
    LaunchedEffect(readOnly) {
        if (readOnly) {
            editingProject = null
            projectToArchive = null
            projectToDelete = null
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
                isRefreshing = isRefreshing,
                showingStale = showingStale,
                readOnly = readOnly,
                devicesLoaded = devicesLoaded,
                projectsLoaded = projectsLoaded,
                projectSessionsById = projectSessionsById,
                loadingProjectIds = loadingProjectIds,
                expandedProjectIds = expandedProjectIds,
                projectPreferences = projectPreferences,
                projectErrors = projectErrors,
                onRetryProject = { onLoadProjectSessions(it, projectSessionStatus) },
                onCreateProject = {
                    if (!projectPreferences.projectsExpanded) projectPreferences.toggleSection()
                    navigate(AppDestination.NewProject)
                },
                onRefresh = onRefresh,
                onProfile = { onProfileOpenChange(true) },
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
                deviceDataCache = deviceDataCache,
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
                    onDelete = {
                        projectActionMenu = null
                        projectToDelete = menu.project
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

    projectToDelete?.let { project ->
        HomeDeleteProjectDialog(
            project = project,
            busy = projectDeleteBusy,
            onDismiss = { if (!projectDeleteBusy) projectToDelete = null },
            onConfirm = {
                if (!projectDeleteBusy) {
                    projectDeleteBusy = true
                    scope.launch {
                        onDeleteProject(project.id)
                            .onSuccess {
                                projectPreferences.setProjectExpanded(project.id, false)
                                projectToDelete = null
                                showToast(context.getString(R.string.home_project_deleted))
                            }
                            .onFailure {
                                showToast(
                                    it.message ?: context.getString(R.string.home_project_delete_failed),
                                    isError = true,
                                )
                            }
                        projectDeleteBusy = false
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
    isRefreshing: Boolean,
    showingStale: Boolean,
    readOnly: Boolean,
    devicesLoaded: Boolean,
    projectsLoaded: Boolean,
    projectSessionsById: Map<String, List<AgentSession>>,
    loadingProjectIds: Set<String>,
    expandedProjectIds: Set<String>,
    projectPreferences: HomeProjectPreferences,
    projectErrors: Map<String, String>,
    onRetryProject: (String) -> Unit,
    onCreateProject: () -> Unit,
    onRefresh: () -> Unit,
    onProfile: () -> Unit,
    onSessionLongPress: (AgentSession, Rect) -> Unit,
    onProjectMenu: (HomeProjectActionMenu) -> Unit,
    onProjectExpandedChange: (AgentProject, Boolean) -> Unit,
    onNewSessionInProject: (AgentProject) -> Unit,
    onOpenSession: (AgentSession) -> Unit,
    onOpenDevice: (AgentDevice) -> Unit,
    deviceAgentPreviews: DeviceAgentPreviews,
    onPairDevice: () -> Unit,
    metricsOperations: DeviceMetricsOperations,
    deviceDataCache: DeviceDataCache?,
    selectedSessionId: String?,
    compact: Boolean,
    onCollapseSidebar: (() -> Unit)?,
) {
    val colors = LocalAAColors.current
    val refreshState = rememberPullToRefreshState()
    val indicatorContainer = colors.raisedSurface
    val indicatorColor = colors.muted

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
            state.sessions.filter { it.status == SessionStatus.WaitingApproval && !it.archived }
        }
        if (!readOnly && state.hasLoaded && approvalSessions.isNotEmpty()) {
            HomeApprovalCard(
                sessions = approvalSessions,
                onOpen = onOpenSession,
                modifier = Modifier.padding(top = 8.dp),
            )
        }
        // The working machine's health, directly under the header: this is the
        // screen the user actually opens, so it must not need a second tap.
        HomeMetricsStrip(
            devices = if (readOnly) emptyList() else state.devices,
            operations = metricsOperations,
            compact = compact,
            onOpenDevice = onOpenDevice,
            modifier = Modifier.padding(top = 8.dp),
            cache = deviceDataCache,
        )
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
}


@Composable
private fun HomeProjectModeList(
    state: SessionsState,
    projectSessionsById: Map<String, List<AgentSession>>,
    loadingProjectIds: Set<String>,
    expandedProjectIds: Set<String>,
    projectPreferences: HomeProjectPreferences,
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
) {
    val projectSessionStatus = ProjectSessionStatusFilter.Active
    when {
        state.isLoading && !state.hasLoaded && state.sessions.isEmpty() && state.projects.isEmpty() -> HomeLoadingState()
        state.errorMessage != null && !state.hasLoaded -> AuthErrorNotice(
            message = state.errorMessage,
            modifier = Modifier.padding(top = 10.dp),
        )
        devicesLoaded && !readOnly && state.devices.isEmpty() && state.sessions.isEmpty() && state.projects.isEmpty() -> AppEmptyState(
            message = stringResource(R.string.home_project_no_sessions),
            buttonLabel = stringResource(R.string.home_pair_new_device),
            buttonIcon = Lucide.Monitor,
            onButtonClick = onPairDevice,
            contentOffsetY = (-32).dp,
        )
        else -> {
            val allSessions = remember(projectSessionsById, state.sessions) {
                (projectSessionsById.values.flatten() + state.sessions)
                    .filterNot { it.archived }
                    .associateBy { it.id }.values.toList()
            }
            val visibleSessions = remember(allSessions, projectSessionStatus) {
                allSessions.filter {
                    it.projectId != null && projectSessionMatchesStatus(it, projectSessionStatus)
                }
                    .groupBy { it.projectId.orEmpty() }
                    .mapValues { (_, sessions) -> sessions.sortedWith(sessionListComparator()) }
            }
            val displayedProjects = state.projects.filter { project ->
                projectHasVisibleSessions(project, allSessions, projectSessionStatus)
            }
            HomeProjectList(
                projects = displayedProjects,
                canManage = !readOnly,
                allSessions = allSessions,
                projectPreferences = projectPreferences,
                projectErrors = projectErrors,
                onRetryProject = onRetryProject,
                onCreateProject = onCreateProject,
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
    compact: Boolean,
    onCollapseSidebar: (() -> Unit)?,
    userInitial: String = "",
    hasDeviceAlert: Boolean = false,
) {
    val colors = LocalAAColors.current

    // DESIGN.md §1.6: PageHeader-style top bar — menu on the left, serif page
    // title, device entry on the right. The brand lives in the sidebar drawer.
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 54.dp)
            .padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        AAIconButton(
            icon = Lucide.Menu,
            contentDescription = stringResource(R.string.nav_open),
            onClick = onProfile,
            tint = colors.ink,
        )
        Text(
            text = stringResource(R.string.home_sessions_title),
            modifier = Modifier
                .weight(1f)
                .padding(start = 6.dp),
            style = AAText.pageTitle,
            color = colors.ink,
            maxLines = 1,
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

    // Terracotta pill FAB with icon + label, not a bare circle.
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
            style = AAText.body.copy(fontWeight = FontWeight.SemiBold),
            color = colors.onPrimaryAction,
            maxLines = 1,
        )
    }
}
