package com.agentary.app.app

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.Text
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Surface
import androidx.compose.runtime.LaunchedEffect
import com.agentary.app.R
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.rememberSaveableStateHolder
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import com.agentary.app.feature.auth.WebLoginViewModel
import com.agentary.app.feature.devices.DeviceAgentOperations
import com.agentary.app.feature.devices.DeviceAppsOperations
import com.agentary.app.feature.devices.DeviceDataCache
import com.agentary.app.feature.devices.DeviceMetricsOperations
import com.agentary.app.feature.devices.DevicePowerOperations
import com.agentary.app.feature.devices.observingDeviceChanges
import com.agentary.app.feature.devices.DeviceRuntime
import com.agentary.app.feature.devices.DeviceRuntimeList
import com.agentary.app.feature.devices.DeviceSettingsOperations
import com.agentary.app.feature.files.FilesController
import com.agentary.app.feature.realtime.SessionRealtimeController
import com.agentary.app.feature.sessiondetail.SessionDetailController
import com.agentary.app.feature.sessions.NewSessionCreateDraft
import com.agentary.app.feature.sessions.NewSessionCreateOutcome
import com.agentary.app.feature.sessions.NewSessionDirectory
import com.agentary.app.feature.sessions.NewSessionDraft
import com.agentary.app.feature.sessions.ProjectSessionLoadKey
import com.agentary.app.feature.sessions.ProjectSessionStatusFilter
import com.agentary.app.feature.sessions.NewSessionModelCatalog
import com.agentary.app.feature.sessions.NewSessionPermissionCatalog
import com.agentary.app.feature.sessions.NewSessionRuntimeCapabilities
import com.agentary.app.feature.sessions.SessionBatchUpdate
import com.agentary.app.feature.sessions.SessionsState
import com.agentary.app.model.AgentDevice
import com.agentary.app.model.AgentProject
import com.agentary.app.model.AgentSession
import com.agentary.app.navigation.AppDestination
import com.agentary.app.ui.designsystem.AAMotion
import com.agentary.app.ui.designsystem.AAToastHost
import com.agentary.app.ui.designsystem.AAToastVisuals
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.rememberReducedMotion
import com.agentary.app.api.ApiClient
import com.agentary.app.feature.auth.AuthSessionReader
import com.agentary.app.ui.screens.auth.LoginMethodsScreen
import com.agentary.app.ui.screens.auth.WebLoginHostScreen
import com.agentary.app.ui.screens.devices.DeviceDetailScreen
import com.agentary.app.ui.screens.devices.DevicesScreen
import com.agentary.app.ui.screens.devices.rememberDeviceAgentPreviews
import com.agentary.app.ui.screens.home.ArchivedSessionsScreen
import com.agentary.app.ui.screens.home.ArchivedSessionsStore
import com.agentary.app.ui.screens.home.HomeScreen
import com.agentary.app.ui.screens.home.NewSessionDataCache
import com.agentary.app.ui.screens.home.NewSessionRuntimeInventory
import com.agentary.app.ui.screens.home.NewSessionScreen
import com.agentary.app.ui.screens.home.ProjectsScreen
import com.agentary.app.ui.screens.profile.ProfileSettingsDrawer
import com.agentary.app.ui.screens.sessiondetail.SessionComposerDraftStore
import com.agentary.app.ui.screens.sessiondetail.SessionDetailScreen
import kotlinx.coroutines.launch

@Composable
internal fun AgentaryNavHost(
    currentDestination: AppDestination,
    sessionsState: SessionsState,
    dashboardPreview: com.agentary.app.feature.sessions.DashboardPreview?,
    dashboardActiveLoaded: Boolean,
    dashboardProjectsLoaded: Boolean,
    dashboardDevicesLoaded: Boolean,
    dashboardShowingStale: Boolean,
    dashboardReadOnly: Boolean,
    isRefreshingSessions: Boolean,
    selectedSessionId: String?,
    preparedSessionDraft: NewSessionDraft?,
    selectedDeviceId: String?,
    deviceDetailReturnDestination: AppDestination,
    userId: String,
    role: String,
    serverUrl: String,
    appearanceMode: String,
    projectSessionsById: Map<String, List<AgentSession>>,
    loadingProjectRequests: Set<ProjectSessionLoadKey>,
    projectSessionErrors: Map<ProjectSessionLoadKey, String>,
    initialNewSessionProjectId: String?,
    sessionDetailController: SessionDetailController,
    sessionRealtimeController: SessionRealtimeController,
    filesController: FilesController,
    webLoginViewModel: WebLoginViewModel,
    navigate: (AppDestination) -> Unit,
    onRefreshSessions: () -> Unit,
    onLoadMoreSessions: (Boolean) -> Unit,
    onOpenSession: (AgentSession) -> Unit,
    onOpenSessionId: (String) -> Unit,
    onOpenDevice: (AgentDevice) -> Unit,
    onAppearanceModeChange: (String) -> Unit,
    notificationsEnabled: Boolean = true,
    onNotificationsEnabledChange: (Boolean) -> Unit = {},
    onLoadAccount: suspend () -> Result<com.agentary.app.api.AuthMeResponse>,
    onChangePassword: suspend (String) -> Result<Unit>,
    onSignOut: () -> Unit,
    onRenameDevice: suspend (String, String) -> Result<AgentDevice>,
    onDeleteDevice: suspend (String) -> Result<Unit>,
    onListDeviceRuntimes: suspend (String) -> Result<DeviceRuntimeList>,
    deviceAgents: DeviceAgentOperations,
    deviceSettings: DeviceSettingsOperations,
    deviceApps: DeviceAppsOperations? = null,
    deviceMetrics: DeviceMetricsOperations,
    devicePower: DevicePowerOperations,
    onBulkSetSessionsArchived: suspend (List<String>, Boolean) -> Result<SessionBatchUpdate>,
    onRenameSession: suspend (String, String) -> Result<AgentSession>,
    onSetSessionPinned: suspend (String, Boolean) -> Result<AgentSession>,
    onSetSessionArchived: suspend (String, Boolean) -> Result<AgentSession>,
    onLoadProjectSessions: (String, ProjectSessionStatusFilter) -> Unit,
    onLoadProjects: suspend () -> Result<List<AgentProject>>,
    onLoadArchivedPage: suspend (String?, String?) -> Result<com.agentary.app.feature.sessions.SessionPageAppend>,
    onRestoreProject: suspend (String) -> Result<List<AgentSession>>,
    onUpdateProject: suspend (String, String?, Boolean?) -> Result<AgentProject>,
    onDeleteProject: suspend (String) -> Result<Unit>,
    onArchiveProjectSessions: suspend (String) -> Result<List<AgentSession>>,
    onCreateProject: suspend (String, String, String) -> Result<AgentProject>,
    onNewSessionInProject: (AgentProject) -> Unit,
    onCreateSession: suspend (NewSessionCreateDraft) -> NewSessionCreateOutcome,
    onPrepareSession: (NewSessionDraft) -> Unit,
    onPreparedSessionCreated: (AgentSession) -> Unit,
    onListDirectory: suspend (String, String, String) -> Result<NewSessionDirectory>,
    onListNewSessionRuntimes: suspend (String) -> Result<DeviceRuntimeList>,
    onLoadNewSessionRuntimeCapabilities: suspend (String, String) -> Result<NewSessionRuntimeCapabilities>,
    onLoadNewSessionModelCatalog: suspend (String, String) -> Result<NewSessionModelCatalog>,
    onLoadNewSessionPermissionCatalog: suspend (String, String) -> Result<NewSessionPermissionCatalog>,
    onSessionChanged: (AgentSession) -> Unit,
    usageController: com.agentary.app.feature.usage.UsageController? = null,
    apiClient: ApiClient,
    sessionStore: AuthSessionReader,
    appVisible: Boolean = true,
    dashboardInventory: Map<String, List<DeviceRuntime>>? = null,
    deviceDataCache: DeviceDataCache? = null,
) {
    val context = LocalContext.current
    val colors = LocalAAColors.current
    var profileOpen by rememberSaveable(serverUrl, userId) { mutableStateOf(false) }
    var usageReturnDestination by rememberSaveable(serverUrl, userId) { mutableStateOf(AppDestination.Sessions.name) }
    var deviceAgentRefreshKeys by remember(serverUrl, userId) { mutableStateOf(emptyMap<String, Long>()) }
    val deviceAgentPreviews = rememberDeviceAgentPreviews(
        devices = sessionsState.devices,
        isRefreshing = isRefreshingSessions,
        refreshKey = 0L,
        onListDeviceRuntimes = onListDeviceRuntimes,
        dashboardInventory = dashboardInventory,
        enabled = appVisible && currentDestination == AppDestination.Devices,
        refreshDeviceKeys = deviceAgentRefreshKeys,
    )
    // Agent counts on the device list follow every Agent change made in this app.
    val agentOperations = remember(deviceAgents, serverUrl, userId) {
        deviceAgents.observingDeviceChanges { id ->
            deviceAgentRefreshKeys = deviceAgentRefreshKeys + (id to ((deviceAgentRefreshKeys[id] ?: 0L) + 1L))
        }
    }
    val sessionComposerDraftStore = remember(context, userId, serverUrl) {
        SessionComposerDraftStore(context.applicationContext, userId, serverUrl)
    }

    key(serverUrl, userId) {
        val workspaceStateHolder = rememberSaveableStateHolder()
        val usageStateHolder = rememberSaveableStateHolder()
        val archivedSessionsStore = remember { ArchivedSessionsStore() }
        val newSessionRuntimeInventory = remember { NewSessionRuntimeInventory() }
        val newSessionDataCache = remember { NewSessionDataCache() }
        var sidebarCollapsed by rememberSaveable { mutableStateOf(false) }
        val profileNotices = remember { SnackbarHostState() }
        val profileScope = rememberCoroutineScope()
        val animationDestination = when (currentDestination) {
            AppDestination.SessionDetail -> AppDestination.Sessions
            else -> currentDestination
        }
        Surface(
            modifier = Modifier.fillMaxSize(),
            color = colors.canvas,
        ) {
            Box(Modifier.fillMaxSize()) {
                val reducedMotion = rememberReducedMotion()
                AnimatedContent(
                    targetState = animationDestination,
                    transitionSpec = {
                        val forward = targetState.ordinal > initialState.ordinal
                        val enterOffset: (Int) -> Int = { width -> if (forward) width / 5 else -width / 5 }
                        val exitOffset: (Int) -> Int = { width -> if (forward) -width / 5 else width / 5 }
                        val slide = if (reducedMotion) snap() else AAMotion.navigation(IntOffset.VisibilityThreshold)
                        val fadeInSpec = if (reducedMotion) snap() else AAMotion.fade<Float>()
                        val fadeOutSpec = if (reducedMotion) snap() else tween<Float>(durationMillis = 160)

                        slideInHorizontally(
                            animationSpec = slide,
                            initialOffsetX = enterOffset,
                        ) + fadeIn(
                            animationSpec = fadeInSpec,
                        ) togetherWith slideOutHorizontally(
                            animationSpec = slide,
                            targetOffsetX = exitOffset,
                        ) + fadeOut(
                            animationSpec = fadeOutSpec,
                        )
                    },
                    label = "App destination transition",
                ) { destination ->
                    when (destination) {
                        AppDestination.LoginMethods -> LoginMethodsScreen(navigate)
                        AppDestination.ServerSetup -> WebLoginHostScreen(webLoginViewModel, navigate)
                        AppDestination.Sessions, AppDestination.SessionDetail -> SessionWorkspace(
                            showDetail = currentDestination == AppDestination.SessionDetail,
                            detailKey = (selectedSessionId ?: preparedSessionDraft?.localSessionId)?.let { "session:$it" },
                            stateHolder = workspaceStateHolder,
                            sidebarCollapsed = sidebarCollapsed,
                            onSidebarCollapsedChange = { sidebarCollapsed = it },
                            home = { compact, onCollapse ->
                                HomeScreen(
                                    navigate = navigate,
                                     state = sessionsState.copy(
                                        sessions = if (dashboardActiveLoaded) sessionsState.sessions else dashboardPreview?.sessions.orEmpty(),
                                        projects = if (dashboardProjectsLoaded) sessionsState.projects else dashboardPreview?.projects.orEmpty(),
                                    ),
                                    showingStale = dashboardShowingStale,
                                    readOnly = dashboardReadOnly,
                                    devicesLoaded = dashboardDevicesLoaded,
                                    projectsLoaded = dashboardProjectsLoaded,
                                    onLoadProjects = onLoadProjects,
                                    isRefreshing = isRefreshingSessions,
                                    userId = userId,
                                    serverUrl = serverUrl,
                                    projectSessionsById = projectSessionsById,
                                    loadingProjectRequests = loadingProjectRequests,
                                    projectSessionErrors = projectSessionErrors,
                                    onRefresh = onRefreshSessions,
                                    profileOpen = profileOpen,
                                    onProfileOpenChange = { profileOpen = it },
                                    onRenameSession = onRenameSession,
                                    onSetSessionPinned = onSetSessionPinned,
                                    onSetSessionArchived = onSetSessionArchived,
                                    onLoadProjectSessions = onLoadProjectSessions,
                                    onUpdateProject = onUpdateProject,
                                    onDeleteProject = onDeleteProject,
                                    onArchiveProjectSessions = onArchiveProjectSessions,
                                    onNewSessionInProject = onNewSessionInProject,
                                    onOpenSession = onOpenSession,
                                    onOpenDevice = onOpenDevice,
                                    deviceAgentPreviews = deviceAgentPreviews,
                                    metricsOperations = deviceMetrics,
                                    deviceDataCache = deviceDataCache,
                                    selectedSessionId = selectedSessionId.takeIf { currentDestination == AppDestination.SessionDetail },
                                    compact = compact,
                                    onCollapseSidebar = onCollapse,
                                )
                            },
                            detail = { wide ->
                                SessionDetailScreen(
                                    navigate = navigate,
                                    wideLayout = wide,
                                    sessionId = selectedSessionId,
                                    initialSession = preparedSessionDraft?.previewSession()
                                        ?: sessionsState.sessions.asSequence()
                                            .plus(sessionsState.archivedSessions.asSequence())
                                            .plus(projectSessionsById.values.asSequence().flatten())
                                            .firstOrNull { it.id == selectedSessionId },
                                    preparedSession = preparedSessionDraft,
                                    onCreatePreparedSession = onCreateSession,
                                    onPreparedSessionCreated = onPreparedSessionCreated,
                                    onLoadPreparedModelCatalog = onLoadNewSessionModelCatalog,
                                    onLoadPreparedPermissionCatalog = onLoadNewSessionPermissionCatalog,
                                    devices = sessionsState.devices,
                                    controller = sessionDetailController,
                                    realtimeController = sessionRealtimeController,
                                    filesController = filesController,
                                    composerDraftStore = sessionComposerDraftStore,
                                    backHandlingEnabled = !profileOpen,
                                    onSessionChanged = onSessionChanged,
                                    onOpenSessionId = onOpenSessionId,
                                )
                            },
                        )
                        AppDestination.Projects -> ProjectsScreen(
                            state = sessionsState,
                            isRefreshing = isRefreshingSessions,
                            onRefresh = onRefreshSessions,
                            onOpenNavigation = { profileOpen = true },
                            onCreateProject = { navigate(AppDestination.NewProject) },
                            onNewSessionInProject = onNewSessionInProject,
                            onUpdateProject = onUpdateProject,
                            onDeleteProject = onDeleteProject,
                            onArchiveProjectSessions = onArchiveProjectSessions,
                        )
                        AppDestination.NewSession, AppDestination.NewProject -> androidx.compose.runtime.key(serverUrl, userId, destination) { NewSessionScreen(
                            navigate = navigate,
                            sessionsState = sessionsState,
                            projectSessionsById = projectSessionsById,
                            serverUrl = serverUrl,
                            userId = userId,
                            onListDirectory = onListDirectory,
                            onListRuntimes = onListNewSessionRuntimes,
                            onLoadRuntimeCapabilities = onLoadNewSessionRuntimeCapabilities,
                            onLoadModelCatalog = onLoadNewSessionModelCatalog,
                            onLoadPermissionCatalog = onLoadNewSessionPermissionCatalog,
                            onPrepareSession = onPrepareSession,
                            onRefreshDevices = onRefreshSessions,
                            devicesRefreshing = isRefreshingSessions,
                            initialProjectId = initialNewSessionProjectId.takeIf { destination == AppDestination.NewSession },
                            projectOnly = destination == AppDestination.NewProject,
                            onLoadProjects = onLoadProjects,
                            onCreateProject = onCreateProject,
                            runtimeInventory = newSessionRuntimeInventory,
                            dataCache = newSessionDataCache,
                        ) }
                        AppDestination.DeviceDetail -> DeviceDetailScreen(
                            navigate = navigate,
                            state = sessionsState,
                            selectedDeviceId = selectedDeviceId,
                            backDestination = deviceDetailReturnDestination,
                            onRenameDevice = onRenameDevice,
                            onDeleteDevice = onDeleteDevice,
                            agentOperations = agentOperations,
                            deviceSettings = deviceSettings,
                            appsOperations = deviceApps,
                            metricsOperations = deviceMetrics,
                            powerOperations = devicePower,
                            appVisible = appVisible,
                            dashboardRuntimes = selectedDeviceId?.let { dashboardInventory?.get(it) },
                            deviceDataCache = deviceDataCache,
                        )
                        AppDestination.Devices -> DevicesScreen(
                            state = sessionsState,
                            isRefreshing = isRefreshingSessions,
                            onRefresh = onRefreshSessions,
                            onOpenDevice = onOpenDevice,
                            onBack = { navigate(AppDestination.Sessions) },
                            onOpenNavigation = { profileOpen = true },
                            agentPreviews = deviceAgentPreviews,
                        )
                        AppDestination.Gateway -> {
                            com.agentary.app.ui.screens.gateway.GatewayScreen(
                                apiClient = apiClient,
                                auth = sessionStore,
                                onBack = { navigate(AppDestination.Usage) },
                            )
                        }
                        AppDestination.Usage -> {
                            val closeUsage = {
                                navigate(AppDestination.valueOf(usageReturnDestination))
                            }
                            if (usageController != null) {
                                usageStateHolder.SaveableStateProvider("usage") {
                                    com.agentary.app.ui.screens.usage.UsageScreen(
                                        controller = usageController,
                                        onBack = closeUsage,
                                        onOpenNavigation = { profileOpen = true },
                                    )
                                }
                            }
                        }
                        AppDestination.ArchivedSessions -> androidx.compose.runtime.key(serverUrl, userId) {
                            ArchivedSessionsScreen(
                                projects = sessionsState.projects,
                                onLoadPage = onLoadArchivedPage,
                                onRestoreSession = { onSetSessionArchived(it, false) },
                                onRestoreProject = onRestoreProject,
                                onBack = { navigate(AppDestination.Sessions) },
                                store = archivedSessionsStore,
                            )
                        }
                    }
                }
                ProfileSettingsDrawer(
                    open = profileOpen,
                    currentDestination = currentDestination,
                    onNavigate = { destination ->
                        if (destination != currentDestination) {
                            if (destination == AppDestination.Usage) {
                                usageReturnDestination = currentDestination.name
                            }
                            navigate(destination)
                        }
                    },
                    userId = userId,
                    role = role,
                    serverUrl = serverUrl,
                    appearanceMode = appearanceMode,
                    onAppearanceModeChange = onAppearanceModeChange,
                    notificationsEnabled = notificationsEnabled,
                    onNotificationsEnabledChange = onNotificationsEnabledChange,
                    onLoadAccount = onLoadAccount,
                    onChangePassword = onChangePassword,
                    canOpenUsage = usageController != null,
                    onOpenArchivedSessions = {
                        profileOpen = false
                        navigate(AppDestination.ArchivedSessions)
                    },
                    onSignOut = onSignOut,
                    onClose = { profileOpen = false },
                    onNotice = { message, isError ->
                        profileScope.launch {
                            profileNotices.showSnackbar(
                                AAToastVisuals(
                                    message = message,
                                    isError = isError,
                                    duration = if (isError) SnackbarDuration.Long else SnackbarDuration.Short,
                                ),
                            )
                        }
                    },
                )
                AAToastHost(
                    hostState = profileNotices,
                    modifier = Modifier.align(Alignment.TopCenter)
                        .padding(top = 86.dp, start = 22.dp, end = 22.dp),
                )
            }
        }
    }
}

