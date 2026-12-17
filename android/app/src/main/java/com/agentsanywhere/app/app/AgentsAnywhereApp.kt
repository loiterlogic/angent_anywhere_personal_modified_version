package com.agentsanywhere.app.app

import com.agentsanywhere.app.feature.sessions.SessionLabels
import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Network
import android.net.Uri
import android.widget.Toast
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.core.snap
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.heightIn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.saveable.listSaver
import androidx.compose.runtime.setValue
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.IntOffset
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.compose.LocalLifecycleOwner
import com.agentsanywhere.app.R
import com.agentsanywhere.app.ui.designsystem.AAMotion
import com.agentsanywhere.app.ui.designsystem.AARadius
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.AAText
import androidx.compose.ui.unit.dp
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.Modifier
import androidx.compose.ui.Alignment
import androidx.compose.material3.TextButton
import androidx.compose.material3.Text
import androidx.compose.material3.Surface
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Arrangement
import com.agentsanywhere.app.api.ApiClient
import com.agentsanywhere.app.api.ApiException
import com.agentsanywhere.app.api.AnnouncementsApi
import com.agentsanywhere.app.api.AuthApi
import com.agentsanywhere.app.api.DevicesApi
import com.agentsanywhere.app.api.FilesApi
import com.agentsanywhere.app.api.RealtimeApi
import com.agentsanywhere.app.api.SearchApi
import com.agentsanywhere.app.api.SessionsApi
import com.agentsanywhere.app.api.TasksApi
import com.agentsanywhere.app.config.AppConfig
import com.agentsanywhere.app.feature.auth.AuthController
import com.agentsanywhere.app.feature.auth.AuthSessionStore
import com.agentsanywhere.app.feature.auth.MobileAuthSessionRefresher
import com.agentsanywhere.app.feature.auth.WebLoginState
import com.agentsanywhere.app.feature.auth.WebLoginViewModel
import com.agentsanywhere.app.feature.cache.OfflineReadCache
import com.agentsanywhere.app.feature.cache.offlineAccountScope
import com.agentsanywhere.app.feature.devices.DevicesController
import com.agentsanywhere.app.feature.devices.DevicePairingMonitor
import com.agentsanywhere.app.feature.devices.DeviceRuntime
import com.agentsanywhere.app.feature.devices.deviceRuntimeInventory
import com.agentsanywhere.app.feature.files.FilesController
import com.agentsanywhere.app.feature.realtime.DashboardRealtimeController
import com.agentsanywhere.app.feature.notifications.SessionMonitorService
import com.agentsanywhere.app.feature.notifications.SessionNotificationPreferences
import com.agentsanywhere.app.feature.notifications.SessionNotifier
import com.agentsanywhere.app.feature.outbox.OutboxDispatcher
import com.agentsanywhere.app.feature.outbox.OutboxStore
import com.agentsanywhere.app.feature.outbox.SessionsOutboxTransport
import com.agentsanywhere.app.feature.realtime.RealtimeClientIdStore
import com.agentsanywhere.app.feature.realtime.SessionRealtimeController
import com.agentsanywhere.app.feature.sessions.SessionsController
import com.agentsanywhere.app.feature.search.SearchController
import com.agentsanywhere.app.feature.tasks.TasksController
import com.agentsanywhere.app.feature.sessions.SessionsState
import com.agentsanywhere.app.feature.sessions.NewSessionCreateOutcome
import com.agentsanywhere.app.feature.sessions.NewSessionDraft
import com.agentsanywhere.app.feature.sessions.NewSessionPreferenceStore
import com.agentsanywhere.app.feature.sessions.DashboardPreview
import com.agentsanywhere.app.feature.sessions.DashboardPreviewStore
import com.agentsanywhere.app.feature.sessions.DashboardReadFence
import com.agentsanywhere.app.feature.sessions.withActiveDashboardPage
import com.agentsanywhere.app.feature.sessions.withDashboardDevices
import com.agentsanywhere.app.feature.sessions.withDashboardProjects
import com.agentsanywhere.app.feature.sessions.ProjectSessionLoadKey
import com.agentsanywhere.app.feature.sessions.ProjectSessionStatusFilter
import com.agentsanywhere.app.feature.sessions.beginSessionRequest
import com.agentsanywhere.app.feature.sessions.replacedByDashboardSnapshot
import com.agentsanywhere.app.feature.sessions.withDeletedDevice
import com.agentsanywhere.app.feature.sessions.withPatchedDevice
import com.agentsanywhere.app.feature.sessions.withPatchedProject
import com.agentsanywhere.app.feature.sessions.withPatchedSession
import com.agentsanywhere.app.feature.sessions.withPatchedSessions
import com.agentsanywhere.app.feature.sessions.withMissingSessionsRemoved
import com.agentsanywhere.app.feature.sessions.withAppendedSessionPage
import com.agentsanywhere.app.feature.sessions.withSessionPageLoading
import com.agentsanywhere.app.feature.sessiondetail.SessionDetailController
import com.agentsanywhere.app.model.MobileLoginQrPayload
import com.agentsanywhere.app.model.AgentSession
import com.agentsanywhere.app.model.AgentProject
import com.agentsanywhere.app.navigation.AppDestination
import com.agentsanywhere.app.ui.designsystem.AgentsAnywhereTheme
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import com.agentsanywhere.app.ui.designsystem.rememberReducedMotion
import com.agentsanywhere.app.ui.screens.home.HomeTab
import com.agentsanywhere.app.ui.screens.announcements.AnnouncementGate
import com.agentsanywhere.app.ui.screens.announcements.AnnouncementPage
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Job
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Semaphore
import kotlinx.coroutines.sync.withPermit
import android.os.SystemClock
import java.util.concurrent.atomic.AtomicBoolean

@Composable
fun AgentsAnywhereApp(
    appearanceMode: String = "system",
    onAppearanceModeChange: (String) -> Unit = {},
    oauthCallbackUri: Uri? = null,
    onOAuthCallbackConsumed: () -> Unit = {},
    /** Session id from a tapped notification, if the app was opened that way. */
    pendingNotificationSessionId: String? = null,
    onNotificationSessionConsumed: () -> Unit = {},
    webLoginViewModel: WebLoginViewModel,
) {
    val context = LocalContext.current
    val sessionStore = remember(context) { AuthSessionStore(context) }
    var destinationName by rememberSaveable {
        mutableStateOf(
            if (sessionStore.hasAuthSession()) {
                AppDestination.Sessions.name
            } else {
                AppDestination.LoginMethods.name
            },
        )
    }
    var pendingMobileLoginQr by remember { mutableStateOf<MobileLoginQrPayload?>(null) }
    var selectedSessionId by rememberSaveable { mutableStateOf<String?>(null) }
    var initialNewSessionProjectId by rememberSaveable { mutableStateOf<String?>(null) }
    var preparedSessionDraft by rememberSaveable(stateSaver = NewSessionDraftSaver) {
        mutableStateOf<NewSessionDraft?>(null)
    }
    var selectedDeviceId by rememberSaveable { mutableStateOf<String?>(null) }
    var deviceDetailReturnDestinationName by rememberSaveable { mutableStateOf(AppDestination.Devices.name) }
    var deviceSetupReturnDestinationName by rememberSaveable { mutableStateOf(AppDestination.Devices.name) }
    var selectedHomeTabName by rememberSaveable { mutableStateOf(HomeTab.Active.name) }
    val unauthorizedTokens = remember { Channel<String>(capacity = Channel.UNLIMITED) }
    val sessionRefresher = remember(sessionStore) { MobileAuthSessionRefresher(sessionStore) }
    val apiClient = remember(unauthorizedTokens, sessionRefresher) {
        ApiClient(
            onUnauthorized = { accessToken -> unauthorizedTokens.trySend(accessToken) },
            refreshAccessToken = sessionRefresher::refreshAccessToken,
        )
    }
    val outboxStore = remember(context.applicationContext) { OutboxStore(context.applicationContext) }
    val outboxDispatcher = remember(outboxStore, apiClient, sessionStore) {
        OutboxDispatcher(outboxStore, SessionsOutboxTransport(SessionsApi(apiClient)), sessionStore)
    }
    val dashboardPreviewStore = remember(context) {
        DashboardPreviewStore(OfflineReadCache(context, "dashboard", 4, 384 * 1024, 768 * 1024L, 7 * 24 * 60 * 60 * 1000L))
    }
    val sessionHistoryCache = remember(context) {
        OfflineReadCache(context, "session-history-v1", 16, 512 * 1024, 4L * 1024 * 1024, 7L * 24 * 60 * 60 * 1000)
    }
    val usageCache = remember(context) { com.agentsanywhere.app.feature.usage.UsageCache(context.applicationContext) }
    val cacheManager = remember { com.agentsanywhere.app.feature.cache.CacheManager() }
    remember(dashboardPreviewStore, sessionHistoryCache, usageCache, outboxStore, cacheManager) {
        cacheManager.register("dashboard") { scope -> dashboardPreviewStore.clearScope(scope) }
        cacheManager.register("session-history") { scope -> sessionHistoryCache.clearScope(scope) }
        cacheManager.register("usage") { scope -> usageCache.invalidate(scope) }
        cacheManager.register("outbox") { scope -> outboxStore.clearScope(scope) }
        cacheManager
    }
    val usageReadScope = rememberCoroutineScope()
    val realtimeApi = remember(apiClient) { RealtimeApi(client = apiClient) }
    val announcementsApi = remember(apiClient) { AnnouncementsApi(apiClient) }
    val realtimeClientId = remember(context) { RealtimeClientIdStore(context).readOrCreate() }
    val notificationPreferences = remember(context) { SessionNotificationPreferences(context) }
    val sessionNotifier = remember(context) { SessionNotifier(context) }
    var notificationsEnabled by remember(notificationPreferences) {
        mutableStateOf(notificationPreferences.isEnabled())
    }
    val authController = remember(context, sessionStore, apiClient) {
        AuthController(
            api = AuthApi(apiClient),
            sessionStore = sessionStore,
        )
    }
    val sessionsController = remember(context, sessionStore, apiClient) {
        SessionsController(
            labels = SessionLabels.of(context),
            sessionsApi = SessionsApi(apiClient),
            workflowApi = com.agentsanywhere.app.api.RuntimeWorkflowApi(apiClient),
            workflowReferences = com.agentsanywhere.app.feature.sessions.RuntimeWorkflowReferenceStore(context),
            devicesApi = DevicesApi(apiClient),
            filesApi = FilesApi(apiClient),
            sessionStore = sessionStore,
        )
    }
    val tasksController = remember(context, sessionStore, apiClient, sessionsController) {
        TasksController(
            api = TasksApi(apiClient),
            store = sessionStore,
            sessionsController = sessionsController,
        )
    }
    val searchController = remember(apiClient, sessionStore) {
        SearchController(SearchApi(apiClient), sessionStore)
    }
    val devicesController = remember(context, sessionStore, apiClient) {
        DevicesController(
            devicesApi = DevicesApi(apiClient),
            sessionStore = sessionStore,
        )
    }
    val sessionDetailController = remember(context, sessionStore, apiClient, sessionStore.readAuthSessionId(), outboxStore) {
        SessionDetailController(
            labels = SessionLabels.of(context),
            sessionsApi = SessionsApi(apiClient),
            sessionStore = sessionStore,
            offlineCache = sessionHistoryCache,
            sessionCache = com.agentsanywhere.app.feature.sessiondetail.createAndroidSessionCache(context.applicationContext),
            outboxStore = outboxStore,
        )
    }
    val sessionCacheLifecycle = LocalLifecycleOwner.current.lifecycle
    DisposableEffect(context.applicationContext, sessionCacheLifecycle, sessionDetailController) {
        val application = context.applicationContext
        val memory = com.agentsanywhere.app.feature.sessiondetail.SessionCacheMemoryCallbacks(sessionDetailController.sessionCache)
        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_START) memory.onForeground()
        }
        application.registerComponentCallbacks(memory)
        sessionCacheLifecycle.addObserver(observer)
        onDispose {
            sessionCacheLifecycle.removeObserver(observer)
            application.unregisterComponentCallbacks(memory)
        }
    }
    remember(sessionDetailController, cacheManager) {
        cacheManager.register("session-state") { scope -> sessionDetailController.clearAccountCache(scope) }
    }
    DisposableEffect(sessionDetailController) {
        onDispose { sessionDetailController.dispose() }
    }
    val filesController = remember(context, sessionStore, apiClient) {
        FilesController(
            filesApi = FilesApi(apiClient),
            sessionStore = sessionStore,
        )
    }
    val dashboardRealtimeController = remember(realtimeApi, sessionStore, realtimeClientId) {
        DashboardRealtimeController(realtimeApi, sessionStore, realtimeClientId)
    }
    val sessionRealtimeController = remember(realtimeApi, sessionStore, realtimeClientId) {
        SessionRealtimeController(realtimeApi, sessionStore, realtimeClientId)
    }
    val currentDestination = AppDestination.valueOf(destinationName)
    val authSessionId = sessionStore.readAuthSessionId()
    val hasAuthSession = authSessionId != null
    val accountCacheScope = if (hasAuthSession) offlineAccountScope(sessionStore.readServerUrl(), sessionStore.readUserId()) else null
    fun dashboardAccountIsCurrent(): Boolean = authSessionId != null && sessionStore.readAuthSessionId() == authSessionId
    val usageController = remember(apiClient, sessionStore.readServerUrl(), sessionStore.readUserId(), sessionStore.readAuthSessionId()) {
        if (hasAuthSession) com.agentsanywhere.app.feature.usage.UsageController(
            com.agentsanywhere.app.api.UsageApi(apiClient),
            sessionStore,
            usageCache,
            usageReadScope,
        ) else null
    }
    // One reminder loop for the whole app: the Server decides when the next
    // peak switch is, and each switch is announced at most once.
    val appContext = LocalContext.current.applicationContext
    var usageReminder by remember { mutableStateOf<Pair<String, String>?>(null) }
    LaunchedEffect(usageController, hasAuthSession) {
        val controller = usageController
        if (!hasAuthSession || controller == null) return@LaunchedEffect
        val notifier = com.agentsanywhere.app.feature.usage.UsageReminderNotifier(appContext)
        notifier.ensureChannel()
        var announced = ""
        while (true) {
            val settings = controller.settings().getOrNull()
            val reminders = settings?.display?.reminders
            if (reminders?.enabled == true) {
                val report = controller.report(com.agentsanywhere.app.api.UsageQuery(period = com.agentsanywhere.app.api.UsagePeriod.Today), settings.display.timeZone).getOrNull()
                val next = report?.peak?.firstOrNull { it.nextAt != null }
                val at = next?.nextAt?.let { runCatching { java.time.OffsetDateTime.parse(it) }.getOrNull() }
                if (next != null && at != null) {
                    val label = com.agentsanywhere.app.feature.usage.peakPeriodLabel(appContext, next.nextPeriod)
                    val wait = java.time.Duration.between(java.time.Instant.now(), at.toInstant())
                        .toMillis() - reminders.minutesBefore * 60_000L
                    if (wait <= 0) {
                        val key = next.model + "@" + next.nextAt
                        if (key != announced) {
                            announced = key
                            val rawAt = next.nextAt.orEmpty()
                            val clock = runCatching {
                                java.time.OffsetDateTime.parse(rawAt)
                                    .atZoneSameInstant(java.time.ZoneId.of(settings.display.timeZone))
                                    .format(java.time.format.DateTimeFormatter.ofPattern("HH:mm"))
                            }.getOrDefault(rawAt)
                            val text = appContext.getString(R.string.usage_peak_reminder, label, clock)
                            if (reminders.popup) usageReminder = text to reminders.position
                            if (reminders.notification) notifier.post(text)
                        }
                    } else {
                        kotlinx.coroutines.delay(wait.coerceAtMost(15 * 60_000L))
                        continue
                    }
                }
            }
            kotlinx.coroutines.delay(10 * 60_000L)
        }
    }
    LaunchedEffect(hasAuthSession, sessionStore.readServerUrl(), sessionStore.readUserId()) { if (hasAuthSession) sessionsController.workflows.restore() else sessionsController.workflows.clear() }
    val announcementsServerUrl = sessionStore.readServerUrl()
    val announcementsAllowed = hasAuthSession && announcementsServerUrl.isNotBlank() && currentDestination !in setOf(
        AppDestination.LoginMethods, AppDestination.ServerSetup, AppDestination.QrLogin, AppDestination.QrWaiting,
    )
    var sessionsState by remember(sessionsController, authSessionId) {
        mutableStateOf(
            if (hasAuthSession) {
                SessionsState(isLoading = true)
            } else {
                SessionsState()
            },
        )
    }
    val nextOrderExpiry = sessionsState.sessions.map { it.optimisticTopUntil }.filter { it > 0L }.minOrNull()
    LaunchedEffect(nextOrderExpiry) {
        if (nextOrderExpiry != null) {
            kotlinx.coroutines.delay((nextOrderExpiry - System.currentTimeMillis()).coerceAtLeast(1L))
            val now = System.currentTimeMillis()
            sessionsState = sessionsState.copy(sessions = sessionsState.sessions.map {
                if (it.optimisticTopUntil <= now) it.copy(optimisticTopUntil = 0L) else it
            }.sortedWith(com.agentsanywhere.app.feature.sessions.sessionListComparator(now)))
        }
    }
    var isRefreshingSessions by remember(authSessionId) { mutableStateOf(false) }
    var dashboardPreview by remember(authSessionId) { mutableStateOf<DashboardPreview?>(null) }
    var dashboardStale by remember(authSessionId) { mutableStateOf(false) }
    var dashboardHttpActiveFresh by remember(authSessionId) { mutableStateOf(false) }
    var dashboardActiveLoaded by remember(authSessionId) { mutableStateOf(false) }
    var dashboardProjectsLoaded by remember(authSessionId) { mutableStateOf(false) }
    var dashboardDevicesLoaded by remember(authSessionId) { mutableStateOf(false) }
    var dashboardAccessDenied by remember(authSessionId) { mutableStateOf(false) }
    var dashboardSocketHasSnapshot by remember(authSessionId) { mutableStateOf(false) }
    var dashboardDeviceInventory by remember(authSessionId) { mutableStateOf<Map<String, List<DeviceRuntime>>?>(null) }
    val dashboardStartAt = remember(authSessionId) { SystemClock.elapsedRealtime() }
    val dashboardFirstActiveLogged = remember(authSessionId) { AtomicBoolean(false) }
    val dashboardFence = remember(authSessionId) { DashboardReadFence() }
    var projectSessionsById by remember(authSessionId) { mutableStateOf<Map<String, List<AgentSession>>>(emptyMap()) }
    var loadingProjectRequests by remember(authSessionId) { mutableStateOf<Set<ProjectSessionLoadKey>>(emptySet()) }
    var projectSessionErrors by remember(authSessionId) { mutableStateOf<Map<ProjectSessionLoadKey, String>>(emptyMap()) }
    var projectSessionsLoadedAt by remember(authSessionId) { mutableStateOf<Map<ProjectSessionLoadKey, Long>>(emptyMap()) }
    val projectLoadSlots = remember(authSessionId) { Semaphore(3) }
    var projectsRequest by remember(authSessionId) { mutableStateOf<Deferred<Result<List<AgentProject>>>?>(null) }
    var projectLastSuccessAt by remember(authSessionId) { mutableStateOf<Long?>(null) }
    var dashboardRefreshJob by remember(authSessionId) { mutableStateOf<Job?>(null) }
    val scope = rememberCoroutineScope()
    var previousCacheScope by remember { mutableStateOf(accountCacheScope) }
    suspend fun clearAccountReadCaches(oldScope: String) {
        cacheManager.clearAccount(oldScope)
    }
    LaunchedEffect(accountCacheScope) {
        val previous = previousCacheScope
        previousCacheScope = accountCacheScope
        cacheManager.onAccountScope(accountCacheScope)
        if (previous != null && previous != accountCacheScope) clearAccountReadCaches(previous)
    }
    LaunchedEffect(hasAuthSession, authSessionId, accountCacheScope) {
        if (hasAuthSession && accountCacheScope != null) {
            kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.IO) {
                outboxDispatcher.flushCurrentAccount()
            }
        }
    }
    fun reportFirstActive(source: String) {
        if (com.agentsanywhere.app.BuildConfig.DEBUG && dashboardFirstActiveLogged.compareAndSet(false, true)) {
            android.util.Log.d("DashboardStartup", "first active data: $source in ${SystemClock.elapsedRealtime() - dashboardStartAt} ms")
        }
    }
    fun invalidateProjectReads(projectId: String? = null) {
        projectSessionsLoadedAt = projectSessionsLoadedAt.filterKeys { projectId != null && it.projectId != projectId }
    }
    fun applySessionChange(change: (SessionsState) -> SessionsState) {
        if (!dashboardAccountIsCurrent() || dashboardAccessDenied) return
        val old = sessionsState
        val updated = change(old)
        if (old == updated) return
        dashboardFence.sessionsChanged()
        val nextById = (updated.sessions + updated.archivedSessions).associateBy(AgentSession::id)
        val changed = (old.sessions + old.archivedSessions).filter { nextById[it.id] != it }.mapTo(mutableSetOf(), AgentSession::id)
        if (changed.isNotEmpty()) projectSessionsById = projectSessionsById.mapValues { (projectId, entries) ->
            entries.mapNotNull { entry -> if (entry.id !in changed) entry else nextById[entry.id]?.takeIf { it.projectId == projectId } }
        }
        sessionsState = updated
    }
    val lifecycleOwner = LocalLifecycleOwner.current
    var appVisible by remember(lifecycleOwner) {
        mutableStateOf(lifecycleOwner.lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED))
    }
    DisposableEffect(lifecycleOwner) {
        val observer = LifecycleEventObserver { _, event ->
            when (event) {
                Lifecycle.Event.ON_START -> appVisible = true
                Lifecycle.Event.ON_STOP -> appVisible = false
                else -> Unit
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        appVisible = lifecycleOwner.lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)
        onDispose { lifecycleOwner.lifecycle.removeObserver(observer) }
    }
    DisposableEffect(context, dashboardRealtimeController, sessionRealtimeController) {
        val connectivity = context.getSystemService(ConnectivityManager::class.java)
        val networkWasLost = AtomicBoolean(false)
        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                if (networkWasLost.getAndSet(false)) {
                    dashboardRealtimeController.requestImmediateReconnect()
                    sessionRealtimeController.requestImmediateReconnect()
                }
                scope.launch(kotlinx.coroutines.Dispatchers.IO) { outboxDispatcher.flushCurrentAccount() }
            }

            override fun onLost(network: Network) {
                networkWasLost.set(true)
            }
        }
        connectivity.registerDefaultNetworkCallback(callback)
        onDispose { connectivity.unregisterNetworkCallback(callback) }
    }
    fun clearSessionAndReturnToLogin(expectedToken: String? = null) {
        val leavingScope = offlineAccountScope(sessionStore.readServerUrl(), sessionStore.readUserId())
        val didClearSession = if (expectedToken == null) {
            authController.signOut()
            true
        } else {
            sessionStore.clearAuthSessionIfTokenMatches(expectedToken)
        }
        if (!didClearSession) return
        previousCacheScope = null
        if (leavingScope != null) {
            scope.launch(start = CoroutineStart.UNDISPATCHED) { clearAccountReadCaches(leavingScope) }
        }
        dashboardFence.accessLost()
        dashboardPreview = null
        dashboardRefreshJob?.cancel()
        projectsRequest?.cancel()

        sessionsState = SessionsState()
        isRefreshingSessions = false
        projectSessionsById = emptyMap()
        loadingProjectRequests = emptySet()
        projectSessionErrors = emptyMap()
        projectSessionsLoadedAt = emptyMap()
        selectedSessionId = null
        initialNewSessionProjectId = null
        preparedSessionDraft = null
        selectedDeviceId = null
        pendingMobileLoginQr = null
        webLoginViewModel.resetForSignedOutEntry()
        destinationName = AppDestination.LoginMethods.name
    }

    LaunchedEffect(unauthorizedTokens) {
        for (accessToken in unauthorizedTokens) {
            clearSessionAndReturnToLogin(expectedToken = accessToken)
        }
    }

    DisposableEffect(lifecycleOwner, hasAuthSession, authController, context) {
        if (!hasAuthSession) {
            return@DisposableEffect onDispose {}
        }

        var validationJob: Job? = null
        fun validateSessionIfOnline() {
            if (!context.hasUsableNetwork() || validationJob?.isActive == true) return
            validationJob = scope.launch {
                authController.me()
            }
        }

        val observer = LifecycleEventObserver { _, event ->
            if (event == Lifecycle.Event.ON_START) {
                validateSessionIfOnline()
            }
        }
        lifecycleOwner.lifecycle.addObserver(observer)
        if (lifecycleOwner.lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)) {
            validateSessionIfOnline()
        }

        onDispose {
            lifecycleOwner.lifecycle.removeObserver(observer)
            validationJob?.cancel()
        }
    }

    fun rejectDashboardAccess(error: Throwable): Boolean {
        if ((error as? ApiException)?.statusCode != 403) return false
        if (!dashboardAccountIsCurrent()) return true
        dashboardFence.accessLost()
        dashboardAccessDenied = true
        dashboardPreview = null
        dashboardActiveLoaded = false
        dashboardHttpActiveFresh = false
        dashboardProjectsLoaded = false
        dashboardDevicesLoaded = false
        dashboardSocketHasSnapshot = false
        projectSessionsById = emptyMap()
        projectSessionsLoadedAt = emptyMap()
        projectLastSuccessAt = null
        sessionsState = SessionsState()
        dashboardStale = true
        accountCacheScope?.let { oldScope -> scope.launch(start = CoroutineStart.UNDISPATCHED) { dashboardPreviewStore.clearScope(oldScope) } }
        return true
    }

    suspend fun reloadProjects(force: Boolean = false): Result<List<AgentProject>> {
        fun expired(): Result<List<AgentProject>> = Result.failure(IllegalStateException("Sign in again to load projects."))
        if (!dashboardAccountIsCurrent()) return expired()
        projectsRequest?.takeUnless { it.isCompleted }?.let { return it.await() }
        if (!force && projectLastSuccessAt?.let { SystemClock.elapsedRealtime() - it < 30_000L } == true) {
            return Result.success(sessionsState.projects)
        }
        val stamp = dashboardFence.stamp()
        val request = scope.async(start = CoroutineStart.LAZY) {
            val result = sessionsController.loadProjects()
            if (!dashboardAccountIsCurrent()) return@async expired()
            if (!dashboardFence.acceptsProjects(stamp)) {
                return@async if (dashboardProjectsLoaded) Result.success(sessionsState.projects) else expired()
            }
            result.onSuccess { projects ->
                sessionsState = sessionsState.withDashboardProjects(projects)
                dashboardProjectsLoaded = true
                projectLastSuccessAt = SystemClock.elapsedRealtime()
                val ids = projects.mapTo(mutableSetOf(), AgentProject::id)
                projectSessionsById = projectSessionsById.filterKeys { it in ids }
            }.onFailure { error -> if (!rejectDashboardAccess(error)) dashboardStale = true }
        }
        projectsRequest = request
        return request.await()
    }

    fun refreshSessions(showRefreshIndicator: Boolean = false, forceProjects: Boolean = false) {
        if (!dashboardAccountIsCurrent()) return
        if (showRefreshIndicator) isRefreshingSessions = true
        if (dashboardRefreshJob?.isActive == true) return
        dashboardRefreshJob = scope.launch {
            val stamp = dashboardFence.stamp()
            try {
                coroutineScope {
                    // A complete WS inventory is authoritative; a 100-row HTTP page cannot replace it.
                    if (!dashboardSocketHasSnapshot || sessionsState.activeHasMore) launch {
                        sessionsController.loadDashboardActivePage(sessionsState.devices).onSuccess { page ->
                            if (!dashboardAccountIsCurrent() || !dashboardFence.acceptsSessions(stamp)) return@onSuccess
                            dashboardFence.sessionsChanged()
                            val oldActive = sessionsState.activeFirstPageIds
                            val byId = page.sessions.associateBy(AgentSession::id)
                            projectSessionsById = projectSessionsById.mapValues { (projectId, entries) ->
                                entries.mapNotNull { entry ->
                                    val incoming = byId[entry.id]
                                    if (incoming != null) incoming.takeIf { it.projectId == projectId }
                                    else entry.takeIf { it.archived || (page.hasMore && it.id !in oldActive) }
                                }
                            }
                            sessionsState = sessionsState.withActiveDashboardPage(page)
                            dashboardActiveLoaded = true
                            dashboardHttpActiveFresh = true
                            dashboardAccessDenied = false
                            reportFirstActive("http")
                        }.onFailure { error ->
                            if (!dashboardAccountIsCurrent() || !dashboardFence.acceptsSessions(stamp)) return@onFailure
                            if (!rejectDashboardAccess(error)) {
                                dashboardStale = true
                                dashboardHttpActiveFresh = false
                                sessionsState = sessionsState.copy(isLoading = false)
                            }
                        }
                    }
                    launch { reloadProjects(forceProjects) }
                    launch {
                        sessionsController.loadDashboardDevices().onSuccess { devices ->
                            if (!dashboardAccountIsCurrent() || !dashboardFence.acceptsDevices(stamp)) return@onSuccess
                            sessionsState = sessionsState.withDashboardDevices(devices)
                            dashboardDevicesLoaded = true
                        }.onFailure { error ->
                            if (dashboardAccountIsCurrent() && dashboardFence.acceptsDevices(stamp)) rejectDashboardAccess(error)
                        }
                    }
                }
            } finally {
                if (dashboardAccountIsCurrent()) {
                    isRefreshingSessions = false
                    dashboardRefreshJob = null
                }
            }
        }
    }

    fun loadMoreSessions(archived: Boolean) {
        val hasMore = if (archived) sessionsState.archivedHasMore else sessionsState.activeHasMore
        val cursor = if (archived) sessionsState.archivedNextCursor else sessionsState.activeNextCursor
        val loading = if (archived) sessionsState.isLoadingMoreArchived else sessionsState.isLoadingMoreActive
        if (!dashboardAccountIsCurrent() || dashboardAccessDenied || !hasMore || cursor == null || loading) return
        val stamp = dashboardFence.stamp()
        sessionsState = sessionsState.withSessionPageLoading(archived, true)
        scope.launch {
            sessionsController.loadMoreSessions(
                archived = archived,
                cursor = cursor,
                devices = sessionsState.devices,
            ).onSuccess { page ->
                if (!dashboardAccountIsCurrent()) return@onSuccess
                val currentCursor = if (archived) sessionsState.archivedNextCursor else sessionsState.activeNextCursor
                if (dashboardFence.acceptsSessions(stamp) && cursor == currentCursor) {
                    sessionsState = sessionsState.withAppendedSessionPage(page)
                } else if (cursor == currentCursor) {
                    sessionsState = sessionsState.withSessionPageLoading(archived, false)
                }
            }.onFailure { error ->
                if (!dashboardAccountIsCurrent()) return@onFailure
                if (!dashboardFence.acceptsSessions(stamp) || !rejectDashboardAccess(error)) {
                    sessionsState = sessionsState.withSessionPageLoading(archived, false)
                }
            }
        }
    }

    fun loadProjectSessions(projectId: String, status: ProjectSessionStatusFilter = ProjectSessionStatusFilter.Active) {
        if (projectId.isBlank() || !dashboardAccountIsCurrent() || dashboardAccessDenied) return
        status.archiveStates.forEach { archived ->
            val key = ProjectSessionLoadKey(projectId, archived)
            if (key in loadingProjectRequests) return@forEach
            val loadedAt = projectSessionsLoadedAt[key]
            if (loadedAt != null && SystemClock.elapsedRealtime() - loadedAt < 30_000L) return@forEach
            loadingProjectRequests = loadingProjectRequests + key
            projectSessionErrors = projectSessionErrors - key
            scope.launch {
                try {
                    projectLoadSlots.withPermit {
                        if (!dashboardAccountIsCurrent() || sessionsState.projects.none { it.id == projectId }) return@withPermit
                        val stamp = dashboardFence.stamp()
                        sessionsController.loadProjectSessions(projectId, sessionsState.devices, archived)
                            .onSuccess { sessions ->
                                if (dashboardAccountIsCurrent() && dashboardFence.acceptsProjectSessions(stamp) && sessionsState.projects.any { it.id == projectId }) {
                                    val retained = projectSessionsById[projectId].orEmpty().filter { it.archived != archived }
                                    projectSessionsById = projectSessionsById + (projectId to (retained + sessions).associateBy { it.id }.values.toList())
                                    projectSessionsLoadedAt = projectSessionsLoadedAt + (key to SystemClock.elapsedRealtime())
                                }
                            }.onFailure { error ->
                                if (error is kotlinx.coroutines.CancellationException) throw error
                                if (dashboardAccountIsCurrent() && dashboardFence.acceptsProjectSessions(stamp) && !rejectDashboardAccess(error)) {
                                    projectSessionErrors = projectSessionErrors + (key to (error.message ?: "Could not load project sessions."))
                                }
                            }
                    }
                } finally {
                    if (dashboardAccountIsCurrent()) {
                        loadingProjectRequests = loadingProjectRequests - key
                    }
                }
            }
        }
    }

    val navigate: (AppDestination) -> Unit = { destination ->
        if (destination == AppDestination.QrLogin) {
            pendingMobileLoginQr = null
        }
        if (destination == AppDestination.LoginMethods) {
            webLoginViewModel.returnToHostChoice()
        }
        if (
            destination == AppDestination.ServerSetup &&
            destinationName == AppDestination.LoginMethods.name
        ) {
            webLoginViewModel.returnToHostChoice()
        }
        if (destination != AppDestination.SessionDetail) {
            preparedSessionDraft = null
        }
        if (destination == AppDestination.NewSession || destination == AppDestination.NewProject) {
            initialNewSessionProjectId = null
        }
        if (
            destination == AppDestination.DeviceSetup &&
            destinationName != AppDestination.DeviceSetup.name
        ) {
            deviceSetupReturnDestinationName = destinationName
        }
        destinationName = destination.name
    }

    val realtimeServerUrl = sessionStore.readServerUrl()
    val realtimeAccessToken = sessionStore.readAccessToken()
    val devicePairingMonitor = remember(realtimeServerUrl, realtimeAccessToken) { DevicePairingMonitor() }
    val devicePairingStates by devicePairingMonitor.states.collectAsState()
    LaunchedEffect(devicePairingMonitor, appVisible, hasAuthSession) {
        if (!hasAuthSession || !appVisible) return@LaunchedEffect
        devicePairingMonitor.observe(
            loadDevice = devicesController::getDevice,
            onOnline = { device ->
                if (dashboardAccountIsCurrent()) {
                    dashboardFence.devicesChanged()
                    sessionsState = sessionsState.withPatchedDevice(device)
                    refreshSessions()
                }
            },
        )
    }
    LaunchedEffect(authSessionId, accountCacheScope) {
        val cacheScope = accountCacheScope ?: return@LaunchedEffect
        val stamp = dashboardFence.stamp()
        val preview = dashboardPreviewStore.read(cacheScope)
        if (preview != null && dashboardAccountIsCurrent() && dashboardFence.acceptsHydration(stamp)) {
            dashboardPreview = preview
            if (!dashboardActiveLoaded) reportFirstActive("disk")
        }
    }
    LaunchedEffect(authSessionId, appVisible) {
        if (!dashboardAccountIsCurrent() || !appVisible) return@LaunchedEffect
        // The existing socket is authoritative when it arrives; active HTTP never waits for it.
        refreshSessions()
    }
    LaunchedEffect(authSessionId, dashboardAccessDenied, dashboardProjectsLoaded, dashboardActiveLoaded, sessionsState.sessions, sessionsState.projects) {
        val cacheScope = accountCacheScope ?: return@LaunchedEffect
        if (!dashboardActiveLoaded || !dashboardProjectsLoaded || dashboardAccessDenied) return@LaunchedEffect
        val projection = sessionsState
        dashboardPreviewStore.write(cacheScope, projection) { dashboardAccountIsCurrent() && !dashboardAccessDenied }
    }
    LaunchedEffect(authSessionId, appVisible, realtimeServerUrl, dashboardRealtimeController) {
        if (!dashboardAccountIsCurrent()) return@LaunchedEffect
        if (!appVisible) {
            dashboardSocketHasSnapshot = false
            dashboardStale = dashboardActiveLoaded
            dashboardHttpActiveFresh = false
            return@LaunchedEffect
        }
        dashboardRealtimeController.start(
            scope = this,
            onSnapshot = { snapshot ->
                val loaded = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Default) {
                    sessionsController.dashboardSnapshotState(snapshot)
                }
                kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Main.immediate) {
                    if (!dashboardAccountIsCurrent()) return@withContext
                    dashboardFence.snapshotAccepted()
                    dashboardSocketHasSnapshot = true
                    dashboardDeviceInventory = snapshot.deviceRuntimeInventory()
                    dashboardAccessDenied = false
                    dashboardStale = false
                    dashboardHttpActiveFresh = false
                    dashboardActiveLoaded = true
                    dashboardProjectsLoaded = true
                    dashboardDevicesLoaded = true
                    projectLastSuccessAt = SystemClock.elapsedRealtime()
                    sessionsState = sessionsState.replacedByDashboardSnapshot(loaded)
                    // The current wire sends the full inventory. Do not retain a project-only
                    // list that could resurrect a deleted or no-longer-visible session.
                    if (!loaded.activeHasMore && !loaded.archivedHasMore) {
                        projectSessionsById = emptyMap()
                        projectSessionErrors = emptyMap()
                    } else {
                        val projects = loaded.projects.mapTo(mutableSetOf(), AgentProject::id)
                        projectSessionsById = projectSessionsById.filterKeys { it in projects }
                    }
                    reportFirstActive("ws")
                }
            },
            onSnapshotUnavailable = {
                kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Main.immediate) {
                    if (!dashboardAccountIsCurrent()) return@withContext
                    dashboardSocketHasSnapshot = false
                    dashboardStale = true
                }
            },
            onAccessDenied = { error ->
                kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Main.immediate) {
                    if (dashboardAccountIsCurrent()) rejectDashboardAccess(error)
                }
            },
        ).join()
    }

    // Start or stop the background listener with the preference and the sign-in
    // state. Stopping it when signed out matters: the service shows an ongoing
    // notification, which must not outlive the session it watches.
    LaunchedEffect(Unit) {
        com.agentsanywhere.app.feature.notifications.MorningBriefScheduler.schedule(context.applicationContext)
    }
    LaunchedEffect(hasAuthSession, notificationsEnabled) {
        if (hasAuthSession && notificationsEnabled) {
            sessionNotifier.ensureChannel()
            SessionMonitorService.start(context)
        } else {
            SessionMonitorService.stop(context)
        }
    }

    // SessionMonitorService is the single publisher of session notifications: it
    // watches the same stream in the background, and two publishers would alert
    // twice for one event. All this side does is tell it which session is on
    // screen, so changes the user is already reading stay silent.
    LaunchedEffect(selectedSessionId, destinationName) {
        SessionMonitorService.setOpenSession(
            selectedSessionId.takeIf { destinationName == AppDestination.SessionDetail.name },
        )
    }

    // A tapped notification opens the session it is about, through the same path
    // a tap in the session list uses.
    LaunchedEffect(pendingNotificationSessionId) {
        val sessionId = pendingNotificationSessionId ?: return@LaunchedEffect
        if (!hasAuthSession) return@LaunchedEffect
        selectedSessionId = sessionId
        destinationName = AppDestination.SessionDetail.name
        onNotificationSessionConsumed()
    }

    LaunchedEffect(oauthCallbackUri) {
        val uri = oauthCallbackUri ?: return@LaunchedEffect
        if (currentDestination == AppDestination.ServerSetup &&
            webLoginViewModel.state is WebLoginState.WebLogin
        ) {
            webLoginViewModel.handleCallback(uri.toString())
        }
        onOAuthCallbackConsumed()
    }

    // DESIGN.md §5.1.4: a floating notice follows the configured corner instead of
    // interrupting the screen with a modal dialog.
    var shownReminder by remember { mutableStateOf<Pair<String, String>?>(null) }
    LaunchedEffect(usageReminder) {
        val next = usageReminder
        if (next == null) {
            shownReminder = null
        } else {
            shownReminder = next
            delay(6_000)
            usageReminder = null
        }
    }
    val reminderReduced = rememberReducedMotion()
    val reminderSlide = if (reminderReduced) snap() else AAMotion.snappy(IntOffset.VisibilityThreshold)
    val reminderFade = if (reminderReduced) snap() else AAMotion.fade<Float>()
    val reminderAtBottom = shownReminder?.second?.startsWith("bottom") == true
    AnimatedVisibility(
        visible = shownReminder != null,
        enter = fadeIn(animationSpec = reminderFade) +
            slideInVertically(animationSpec = reminderSlide) { if (reminderAtBottom) it / 3 else -it / 3 },
        exit = fadeOut(animationSpec = reminderFade),
    ) {
        shownReminder?.let { (text, position) ->
            val colors = LocalAAColors.current
            val atBottom = position.startsWith("bottom")
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(horizontal = 16.dp)
                    .padding(top = if (atBottom) 0.dp else 72.dp, bottom = if (atBottom) 24.dp else 0.dp),
                contentAlignment = if (atBottom) Alignment.BottomCenter else Alignment.TopCenter,
            ) {
                Column(
                    modifier = Modifier
                        .widthIn(max = 420.dp)
                        .shadow(
                            elevation = if (colors.isDark) 0.dp else 8.dp,
                            shape = AARadius.Card,
                            ambientColor = colors.appShadow,
                            spotColor = colors.appShadow,
                        )
                        .clip(AARadius.Card)
                        .background(colors.ink)
                        .semantics { liveRegion = LiveRegionMode.Polite }
                        .padding(horizontal = 14.dp, vertical = 10.dp),
                ) {
                    Text(
                        text = stringResource(R.string.usage_peak_reminder_title),
                        style = AAText.label,
                        color = colors.canvas,
                    )
                    Text(text = text, style = AAText.secondary, color = colors.canvas)
                    Box(
                        modifier = Modifier
                            .align(Alignment.End)
                            .heightIn(min = 44.dp)
                            .noRippleClickable { usageReminder = null }
                            .padding(horizontal = 8.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Text(
                            text = stringResource(R.string.usage_acknowledge),
                            style = AAText.label,
                            color = colors.canvas,
                        )
                    }
                }
            }
        }
    }
    AgentsAnywhereNavHost(
        currentDestination = currentDestination,
        sessionsState = sessionsState,
        isRefreshingSessions = isRefreshingSessions,
        selectedSessionId = selectedSessionId,
        preparedSessionDraft = preparedSessionDraft,
        selectedDeviceId = selectedDeviceId,
        deviceDetailReturnDestination = AppDestination.valueOf(deviceDetailReturnDestinationName),
        deviceSetupReturnDestination = AppDestination.valueOf(deviceSetupReturnDestinationName),
        selectedHomeTab = HomeTab.valueOf(selectedHomeTabName),
        userId = authController.savedUserId(),
        role = authController.savedRole(),
        serverUrl = authController.savedServerUrl(),
        appearanceMode = appearanceMode,
        projectSessionsById = projectSessionsById,
        loadingProjectRequests = loadingProjectRequests,
        projectSessionErrors = projectSessionErrors,
        initialNewSessionProjectId = initialNewSessionProjectId,
        sessionDetailController = sessionDetailController,
        tasksController = tasksController,
        searchController = searchController,
        sessionRealtimeController = sessionRealtimeController,
        filesController = filesController,
        pendingMobileLoginQr = pendingMobileLoginQr,
        webLoginViewModel = webLoginViewModel,
        usageController = usageController,
        appVisible = appVisible,
        dashboardInventory = dashboardDeviceInventory.takeIf { dashboardSocketHasSnapshot && dashboardAccountIsCurrent() },
        navigate = navigate,
        dashboardPreview = dashboardPreview,
        dashboardActiveLoaded = dashboardActiveLoaded,
        dashboardProjectsLoaded = dashboardProjectsLoaded,
        dashboardDevicesLoaded = dashboardDevicesLoaded,
        dashboardShowingStale = dashboardStale || (dashboardPreview != null && (!dashboardActiveLoaded || !dashboardProjectsLoaded)),
        dashboardReadOnly = dashboardAccessDenied || (dashboardStale && !dashboardHttpActiveFresh) || (dashboardPreview != null && (!dashboardActiveLoaded || !dashboardProjectsLoaded)),
        onRefreshSessions = {
            if (!dashboardAccountIsCurrent()) return@AgentsAnywhereNavHost
            if (!dashboardSocketHasSnapshot) dashboardRealtimeController.requestImmediateReconnect()
            invalidateProjectReads()
            refreshSessions(showRefreshIndicator = true, forceProjects = true)
        },
        onLoadMoreSessions = ::loadMoreSessions,
        onOpenSessionId = { id ->
            if (dashboardAccountIsCurrent()) {
                preparedSessionDraft = null
                selectedSessionId = id
                destinationName = AppDestination.SessionDetail.name
            }
        },
        onOpenSession = { session ->
            if (!dashboardAccountIsCurrent()) return@AgentsAnywhereNavHost
            preparedSessionDraft = null
            selectedSessionId = session.id
            destinationName = AppDestination.SessionDetail.name
            if (session.unread && !dashboardAccessDenied && (!dashboardStale || dashboardHttpActiveFresh)) {
                val request = sessionsState.beginSessionRequest(listOf(session.id))
                sessionsState = request.state
                scope.launch {
                    sessionsController.markSessionRead(session.id, sessionsState.devices)
                        .onSuccess { updated ->
                            applySessionChange { it.withPatchedSession(updated, request.generation) }
                        }
                        .onFailure { error ->
                            Toast.makeText(
                                context,
                                error.message ?: "Could not mark this session as read.",
                                Toast.LENGTH_SHORT,
                            ).show()
                        }
                }
            }
        },
        onOpenDevice = { device ->
            deviceDetailReturnDestinationName = destinationName
            selectedDeviceId = device.id
            destinationName = AppDestination.DeviceDetail.name
        },
        onHomeTabSelected = { tab ->
            selectedHomeTabName = tab.name
        },
        onAppearanceModeChange = onAppearanceModeChange,
        notificationsEnabled = notificationsEnabled,
        onNotificationsEnabledChange = { enabled ->
            notificationsEnabled = enabled
            notificationPreferences.setEnabled(enabled)
        },
        onLoadAccount = { authController.me() },
        onUpdateDisplayName = { displayName -> authController.updateDisplayName(displayName) },
        onBindEmail = { email, code -> authController.bindEmail(email, code) },
        onUpdateAvatar = { avatar -> authController.updateAvatar(avatar) },
        onClearAvatar = { authController.clearAvatar() },
        onChangePassword = { password -> authController.changePassword(password) },
        onSignOut = {
            clearSessionAndReturnToLogin()
        },
        onRenameDevice = { connectorId, name ->
            if (!hasAuthSession) {
                Result.failure(IllegalStateException("Sign in again to rename this device."))
            } else {
                devicesController.renameDevice(connectorId, name)
                    .onSuccess { device ->
                        if (!dashboardAccountIsCurrent()) return@onSuccess
                        dashboardFence.devicesChanged()
                        sessionsState = sessionsState.withPatchedDevice(device)
                    }
            }
        },
        onDeleteDevice = { connectorId ->
            if (!hasAuthSession) {
                Result.failure(IllegalStateException("Sign in again to delete this device."))
            } else {
                devicesController.deleteDevice(connectorId)
                    .onSuccess {
                        if (!dashboardAccountIsCurrent()) return@onSuccess
                        dashboardFence.sessionsChanged()
                        dashboardFence.devicesChanged()
                        dashboardFence.projectsChanged()
                        val removedProjects = sessionsState.projects.filter { it.connectorId == connectorId }.mapTo(mutableSetOf(), AgentProject::id)
                        projectSessionsById = projectSessionsById.filterKeys { it !in removedProjects }
                        projectLastSuccessAt = null
                        sessionsState = sessionsState.withDeletedDevice(connectorId)
                        if (selectedDeviceId == connectorId) selectedDeviceId = null
                        destinationName = AppDestination.Devices.name
                    }
            }
        },
        onPrepareDeviceSetup = { connectorId ->
            if (!hasAuthSession) {
                Result.failure(IllegalStateException("Sign in again to set up this device."))
            } else {
                devicesController.prepareDeviceSetup(connectorId)
                    .onSuccess { credential ->
                        if (!dashboardAccountIsCurrent()) return@onSuccess
                        dashboardFence.devicesChanged()
                        sessionsState = sessionsState.withPatchedDevice(credential.device)
                    }
            }
        },
        onCreateDeviceSetup = { name ->
            if (!hasAuthSession) {
                Result.failure(IllegalStateException("Sign in again to pair a new device."))
            } else {
                devicesController.createDeviceSetup(name)
                    .onSuccess { credential ->
                        if (!dashboardAccountIsCurrent()) return@onSuccess
                        dashboardFence.devicesChanged()
                        sessionsState = sessionsState.withPatchedDevice(credential.device)
                    }
            }
        },
        onClaimDevicePairCode = { credential, code ->
            if (!hasAuthSession) {
                Result.failure(IllegalStateException("Sign in again to claim this pair code."))
            } else {
                devicesController.claimDevicePairCode(credential, code)
                    .onSuccess { device ->
                        if (!dashboardAccountIsCurrent()) return@onSuccess
                        dashboardFence.devicesChanged()
                        sessionsState = sessionsState.withPatchedDevice(device)
                    }
            }
        },
        devicePairingStates = devicePairingStates,
        onWaitForPairingDevice = devicePairingMonitor::waitForDevice,
        onClearDevicePairing = devicePairingMonitor::clear,
        onDevicePairingComplete = {
            refreshSessions()
        },
        onListDeviceRuntimes = { connectorId ->
            if (!hasAuthSession) {
                Result.failure(IllegalStateException("Sign in again to load runtimes."))
            } else {
                devicesController.listDeviceRuntimes(connectorId)
            }
        },
        deviceAgents = devicesController,
        deviceSettings = devicesController,
        deviceApps = devicesController,
        deviceMetrics = devicesController,
        devicePower = devicesController,
        onBulkSetSessionsArchived = { ids, archived ->
            if (!hasAuthSession) {
                Result.failure(IllegalStateException("Sign in again to update sessions."))
            } else {
                val request = sessionsState.beginSessionRequest(ids)
                sessionsState = request.state
                sessionsController.bulkSetSessionsArchived(ids, archived, sessionsState.devices)
                    .onSuccess { update ->
                        applySessionChange { it.withPatchedSessions(update.sessions, request.generation).withMissingSessionsRemoved(update.notFound, request.generation) }
                        reloadProjects()
                    }
            }
        },
        onArchiveAllDeviceSessions = { connectorId, archived, scope ->
            if (!hasAuthSession) {
                Result.failure(IllegalStateException("Sign in again to update sessions."))
            } else {
                val targetIds = (sessionsState.sessions + sessionsState.archivedSessions)
                    .filter { session ->
                        session.connectorId == connectorId && when (scope) {
                            "active" -> !session.archived
                            "archived" -> session.archived
                            else -> true
                        }
                    }
                    .map { it.id }
                val request = sessionsState.beginSessionRequest(targetIds)
                sessionsState = request.state
                sessionsController.archiveAllDeviceSessions(connectorId, archived, scope, sessionsState.devices)
                    .onSuccess { sessions ->
                        applySessionChange { it.withPatchedSessions(sessions, request.generation) }
                        reloadProjects()
                    }
            }
        },
        onRenameSession = { sessionId, title ->
            if (!hasAuthSession) {
                Result.failure(IllegalStateException("Sign in again to update this session."))
            } else {
                val request = sessionsState.beginSessionRequest(listOf(sessionId))
                sessionsState = request.state
                sessionsController.renameSession(sessionId, title, sessionsState.devices)
                    .onSuccess { session ->
                        applySessionChange { it.withPatchedSession(session, request.generation) }
                    }
            }
        },
        onSetSessionPinned = { sessionId, pinned ->
            if (!hasAuthSession) {
                Result.failure(IllegalStateException("Sign in again to update this session."))
            } else {
                val request = sessionsState.beginSessionRequest(listOf(sessionId))
                sessionsState = request.state
                sessionsController.setSessionPinned(sessionId, pinned, sessionsState.devices)
                    .onSuccess { session ->
                        applySessionChange { it.withPatchedSession(session, request.generation) }
                        reloadProjects()
                    }
            }
        },
        onSetSessionArchived = { sessionId, archived ->
            if (!hasAuthSession) {
                Result.failure(IllegalStateException("Sign in again to update this session."))
            } else {
                val request = sessionsState.beginSessionRequest(listOf(sessionId))
                sessionsState = request.state
                sessionsController.setSessionArchived(sessionId, archived, sessionsState.devices)
                    .onSuccess { session ->
                        applySessionChange { it.withPatchedSession(session, request.generation) }
                        reloadProjects()
                    }
            }
        },
        onLoadProjectSessions = ::loadProjectSessions,
        onLoadProjects = { reloadProjects() },
        onLoadArchivedPage = { projectId, cursor ->
            sessionsController.loadArchivedSessionPage(projectId, cursor, sessionsState.devices)
        },
        onRestoreProject = { projectId ->
            val ids = sessionsState.archivedSessions.filter { it.projectId == projectId }.map { it.id }
            val request = sessionsState.beginSessionRequest(ids)
            sessionsState = request.state
            sessionsController.archiveProjectSessions(projectId, sessionsState.devices, archived = false, scope = "archived")
                .mapCatching { sessions ->
                    check(sessions.isNotEmpty() && sessions.none { it.archived }) { "Could not restore all sessions in this project." }
                    sessions
                }.onSuccess { sessions ->
                    if (!dashboardAccountIsCurrent()) return@onSuccess
                    applySessionChange { it.withPatchedSessions(sessions, request.generation) }
                    projectSessionsById = projectSessionsById + (projectId to
                        (sessions + projectSessionsById[projectId].orEmpty()).distinctBy { it.id })
                    reloadProjects()
                }
        },
        onUpdateProject = { projectId, name, pinned ->
            if (!hasAuthSession) {
                Result.failure(IllegalStateException("Sign in again to update this project."))
            } else {
                sessionsController.updateProject(projectId, name, pinned)
                    .onSuccess { project ->
                        dashboardFence.projectsChanged()
                        projectLastSuccessAt = null
                        if (!dashboardAccountIsCurrent()) return@onSuccess
                        sessionsState = sessionsState.withPatchedProject(project)
                    }
            }
        },
        onArchiveProjectSessions = { projectId ->
            if (!hasAuthSession) {
                Result.failure(IllegalStateException("Sign in again to archive project sessions."))
            } else {
                val targetIds = (projectSessionsById[projectId].orEmpty() + sessionsState.sessions)
                    .filter { it.projectId == projectId && !it.archived }
                    .map(AgentSession::id)
                    .distinct()
                val request = sessionsState.beginSessionRequest(targetIds)
                sessionsState = request.state
                sessionsController.archiveProjectSessions(projectId, sessionsState.devices, scope = "all")
                    .onSuccess { sessions ->
                        if (!dashboardAccountIsCurrent()) return@onSuccess
                        applySessionChange { it.withPatchedSessions(sessions, request.generation) }
                        projectSessionsById = projectSessionsById + (projectId to
                            (projectSessionsById[projectId].orEmpty() + sessions).associateBy { it.id }.values.toList())
                        projectSessionsLoadedAt = projectSessionsLoadedAt.filterKeys { it.projectId != projectId }
                        reloadProjects()
                    }
            }
        },
        onCreateProject = { name, connectorId, workspacePath ->
            if (!hasAuthSession) {
                Result.failure(IllegalStateException("Sign in again to create a project."))
            } else {
                sessionsController.createProject(name, connectorId, workspacePath)
                    .onSuccess { project ->
                        dashboardFence.projectsChanged()
                        projectLastSuccessAt = null
                        if (!dashboardAccountIsCurrent()) return@onSuccess
                        sessionsState = sessionsState.withPatchedProject(project)
                    }
            }
        },
        onNewSessionInProject = { project ->
            initialNewSessionProjectId = project.id
            destinationName = AppDestination.NewSession.name
        },
        onCreateSession = { draft ->
            if (!hasAuthSession) {
                NewSessionCreateOutcome.Failed(IllegalStateException("Sign in again to create a session."))
            } else {
                val readStamp = dashboardFence.stamp()
                val refresh = sessionsState.beginSessionRequest()
                sessionsState = refresh.state
                NewSessionPreferenceStore(context, sessionStore.readServerUrl(), sessionStore.readUserId()).save(
                    connectorId = draft.connectorId,
                    runtimeId = draft.runtimeId,
                    selections = draft.selections,
                )
                val outcome = sessionsController.createAndStartSession(
                    draft = draft,
                    devices = sessionsState.devices,
                    projects = sessionsState.projects,
                )
                val refreshedState = when (outcome) {
                    is NewSessionCreateOutcome.Created -> outcome.refreshedState
                    is NewSessionCreateOutcome.Failed -> outcome.refreshedState
                }
                if (!dashboardAccountIsCurrent()) return@AgentsAnywhereNavHost NewSessionCreateOutcome.Failed(IllegalStateException("Account changed."))
                if (refreshedState != null && dashboardFence.acceptsSessions(readStamp) && dashboardFence.acceptsProjects(readStamp) && dashboardFence.acceptsDevices(readStamp)) {
                    // Existing reconciliation is only used to identify the newly created session.
                    // Its other list responses are not authoritative dashboard replacements.
                    refreshSessions()
                }
                if (outcome is NewSessionCreateOutcome.Created) {
                    applySessionChange { it.withPatchedSession(outcome.session.copy(optimisticTopUntil = System.currentTimeMillis() + 1_000), refresh.generation) }
                    reloadProjects()
                }
                outcome
            }
        },
        onPrepareSession = { draft ->
            preparedSessionDraft = draft
            selectedSessionId = null
            destinationName = AppDestination.SessionDetail.name
        },
        onPreparedSessionCreated = { session ->
            applySessionChange { it.withPatchedSession(session) }
            preparedSessionDraft = null
            selectedSessionId = session.id
        },
        onListDirectory = { connectorId, root, path ->
            if (!hasAuthSession) {
                Result.failure(IllegalStateException("Sign in again to browse files."))
            } else {
                sessionsController.listNewSessionDirectory(
                    connectorId = connectorId,
                    root = root,
                    path = path,
                )
            }
        },
        onListNewSessionRuntimes = { connectorId ->
            sessionsController.listNewSessionRuntimes(connectorId)
        },
        onLoadNewSessionRuntimeCapabilities = { connectorId, runtime ->
            sessionsController.loadNewSessionRuntimeCapabilities(connectorId, runtime)
        },
        onPrepareRuntimeWorkspace = { connector, runtime, project -> sessionsController.prepareRuntimeWorkspace(connector, runtime, project) },
        onLoadNewSessionModelCatalog = { connectorId, runtime ->
            sessionsController.loadNewSessionModelCatalog(connectorId, runtime)
        },
        onLoadNewSessionPermissionCatalog = { connectorId, runtime ->
            sessionsController.loadNewSessionPermissionCatalog(connectorId, runtime)
        },
        onSessionChanged = { session ->
            applySessionChange { it.withPatchedSession(session) }
        },
        onMobileLoginQrRequested = { payload ->
            pendingMobileLoginQr = payload
            destinationName = AppDestination.QrWaiting.name
        },
    )
    com.agentsanywhere.app.ui.screens.home.RuntimeWorkflowDialog(sessionsController.workflows) {
        sessionsController.openAcceptedWorkflow(sessionsState.devices).onSuccess { session ->
            applySessionChange { it.withPatchedSession(session) }
            preparedSessionDraft = null
            selectedSessionId = session.id
            destinationName = AppDestination.SessionDetail.name
        }
    }
    AnnouncementGate(
        api = announcementsApi,
        serverUrl = announcementsServerUrl.ifBlank { AppConfig.OFFICIAL_SERVER_URL },
        page = when {
            currentDestination == AppDestination.LoginMethods -> AnnouncementPage.Login
            announcementsAllowed -> AnnouncementPage.App
            else -> null
        },
        appVisible = appVisible,
        blocked = false,
    )
}


private fun Context.hasUsableNetwork(): Boolean {
    val connectivityManager = getSystemService(ConnectivityManager::class.java)
    val activeNetwork = connectivityManager.activeNetwork ?: return false
    val capabilities = connectivityManager.getNetworkCapabilities(activeNetwork) ?: return false
    return capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
}

private val NewSessionDraftSaver = listSaver<NewSessionDraft?, Any>(
    save = { draft ->
        if (draft == null) {
            emptyList()
        } else {
            listOf(
                draft.connectorId,
                draft.runtime,
                draft.title.orEmpty(),
                draft.cwd.orEmpty(),
                draft.deviceName,
                draft.runtimeLabel,
                ArrayList(draft.knownSessionIds),
                draft.selections.model.orEmpty(),
                draft.selections.permission.orEmpty(),
                draft.runtimeId,
                draft.runtimeType,
                draft.runtimeName,
                draft.attachmentsEnabled,
                draft.localSessionId,
                draft.projectId,
            )
        }
    },
    restore = { values ->
        if (values.isEmpty()) {
            null
        } else {
            @Suppress("UNCHECKED_CAST")
            NewSessionDraft(
                connectorId = values[0] as String,
                runtime = values[1] as String,
                title = (values[2] as String).takeIf(String::isNotBlank),
                cwd = (values[3] as String).takeIf(String::isNotBlank),
                deviceName = values[4] as String,
                runtimeLabel = values[5] as String,
                knownSessionIds = (values[6] as ArrayList<String>).toSet(),
                selections = com.agentsanywhere.app.feature.sessions.NewSessionSelections(
                    model = (values[7] as String).takeIf(String::isNotBlank),
                    permission = (values[8] as String).takeIf(String::isNotBlank),
                ),
                runtimeId = (values.getOrNull(9) as? String)?.takeIf(String::isNotBlank)
                    ?: values[1] as String,
                runtimeType = (values.getOrNull(10) as? String)?.takeIf(String::isNotBlank)
                    ?: values[1] as String,
                runtimeName = (values.getOrNull(11) as? String)?.takeIf(String::isNotBlank)
                    ?: values[5] as String,
                attachmentsEnabled = values.getOrNull(12) as? Boolean ?: true,
                localSessionId = (values.getOrNull(13) as? String)?.takeIf(String::isNotBlank)
                    ?: (values.getOrNull(12) as? String)?.takeIf(String::isNotBlank)
                    ?: com.agentsanywhere.app.feature.sessions.NewSessionDraft.newLocalSessionId(),
                projectId = (values.getOrNull(14) as? String).orEmpty(),
            )
        }
    },
)

/** The reminder's configured position, clamped to the safe content area. */
private fun reminderAlignment(position: String): Alignment = when (position) {
    "top-left" -> Alignment.TopStart
    "bottom-right" -> Alignment.BottomEnd
    "bottom-left" -> Alignment.BottomStart
    "top-center" -> Alignment.TopCenter
    else -> Alignment.TopEnd
}

@Preview(showBackground = true, widthDp = 390, heightDp = 844)
@Composable
private fun AgentsAnywhereAppPreview() {
    AgentsAnywhereTheme {
        val context = LocalContext.current
        val application = context.applicationContext as android.app.Application
        AgentsAnywhereApp(
            webLoginViewModel = WebLoginViewModel(application),
        )
    }
}
