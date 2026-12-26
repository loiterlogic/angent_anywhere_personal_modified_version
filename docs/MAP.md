# MAP — 源文件地图

> 自动生成，勿手改：`./scripts/gen-repo-index.sh`。按目录分组；行数可取整。
> 列：`文件 | 行 | 一句话（文件头注释 / KDoc 首行）`。无注释的写出其最大符号。

## android/java  (319)

| 文件 | 行 | 说明 |
|---|---:|---|
| `android/app/src/androidTest/java/com/agentary/app/app/AgentaryNavHostWorkspaceTest.kt` | 305 | Real assembly smoke tests; no network authentication, so remote loading fails locally. |
| `android/app/src/androidTest/java/com/agentary/app/app/SessionWorkspaceTest.kt` | 186 | 符号: SessionWorkspaceTest, actualParentConstraintsChooseSinglePaneAndBoundedSidebar, collapseRestoresAndNeverHidesNarrowListOrLosesAccessibleReopen, sessionIdent |
| `android/app/src/androidTest/java/com/agentary/app/ui/screens/home/HomeSidebarTest.kt` | 206 | The header strip is not under test here; it must simply never resolve a sample. |
| `android/app/src/androidTest/java/com/agentary/app/ui/screens/sessiondetail/MessageListRestorationTest.kt` | 334 | Real MessageList, the same external per-session saveable boundary as the workspace, no cached UI/controller. |
| `android/app/src/androidTest/java/com/agentary/app/ui/screens/sessiondetail/MessageListScrollFollowTest.kt` | 880 | Regression coverage for issue #427: while an agent was streaming, reading an |
| `android/app/src/debug/java/com/agentary/app/ui/designsystem/AABottomSheetPreview.kt` | 85 |  |
| `android/app/src/main/java/com/agentary/app/MainActivity.kt` | 92 | 符号: MainActivity, attachBaseContext, onCreate, onNewIntent |
| `android/app/src/main/java/com/agentary/app/api/ApiClient.kt` | 608 | Streams a GET response to [consume]. A 401 refreshes the access token and |
| `android/app/src/main/java/com/agentary/app/api/ApiJson.kt` | 126 | JSON text, such as a configuration field the user typed, as Kotlin values. Trailing text is an error. |
| `android/app/src/main/java/com/agentary/app/api/ApiUrls.kt` | 79 |  |
| `android/app/src/main/java/com/agentary/app/api/Auth.kt` | 136 | 符号: AuthApi, me, authConfig, requireHealthyServer |
| `android/app/src/main/java/com/agentary/app/api/AuthDtos.kt` | 40 | 符号: AuthResponse, AuthMeResponse, AuthConfigResponse, OAuthTokenResponse |
| `android/app/src/main/java/com/agentary/app/api/DeviceAppsApi.kt` | 122 | A launchable desktop app on a work device (docs/api/device-apps.md). |
| `android/app/src/main/java/com/agentary/app/api/DevicesApi.kt` | 602 | Saves the given switches only; the Server keeps the others. |
| `android/app/src/main/java/com/agentary/app/api/DevicesDtos.kt` | 187 | "cli", "desktop" and so on; null when the Server does not say. |
| `android/app/src/main/java/com/agentary/app/api/FilesApi.kt` | 199 | Upper bound for files the preview page downloads to share or save. |
| `android/app/src/main/java/com/agentary/app/api/FilesDtos.kt` | 37 | 符号: RemoteDirectory, RemoteDirectoryEntry, RemoteFileTransfer, RemoteTextFile |
| `android/app/src/main/java/com/agentary/app/api/GatewayApi.kt` | 67 | Read-only view of the desktop gateway config (`GET /api/v2/gateway/config`). |
| `android/app/src/main/java/com/agentary/app/api/GoalDtos.kt` | 10 | 符号: RemoteGoal, RemoteGoalState, toGoal, toGoalState |
| `android/app/src/main/java/com/agentary/app/api/PlanningDtos.kt` | 24 | 符号: PlanDocument, PlanReview, PlanDraft, RemotePlanningState |
| `android/app/src/main/java/com/agentary/app/api/ProjectsDtos.kt` | 33 | 符号: RemoteProject, RemoteProjectListResponse, RemoteProjectResponse, RemoteProjectCreateResponse |
| `android/app/src/main/java/com/agentary/app/api/RealtimeApi.kt` | 178 | HTTP compensation endpoint (`GET /sessions/{id}/events?after=`). |
| `android/app/src/main/java/com/agentary/app/api/RealtimeDtos.kt` | 100 | Every runtime instance the user can see, across devices. |
| `android/app/src/main/java/com/agentary/app/api/RuntimeCatalogDtos.kt` | 205 | Provider / relay that routes a model (DSH only); Codex and Claude send null or omit it. |
| `android/app/src/main/java/com/agentary/app/api/RuntimeIdentity.kt` | 12 | 符号: isValidRuntimeType, isValidRuntimeInstanceId |
| `android/app/src/main/java/com/agentary/app/api/RuntimeModelConnectionDtos.kt` | 53 | 符号: toModelConnectionCapability, toModelConnectionStatus |
| `android/app/src/main/java/com/agentary/app/api/RuntimeWorkflowApi.kt` | 16 | 符号: RuntimeWorkflowApi, operate, recover, closeSession |
| `android/app/src/main/java/com/agentary/app/api/SessionQueueDtos.kt` | 52 | One message waiting in the server-owned session queue. |
| `android/app/src/main/java/com/agentary/app/api/SessionsApi.kt` | 1143 | Subagent conversations of one session, oldest first; 404 on a Server that has none. |
| `android/app/src/main/java/com/agentary/app/api/SessionsDtos.kt` | 334 | `chat` or `subagent`; Servers that predate subagents omit it. |
| `android/app/src/main/java/com/agentary/app/api/UsageApi.kt` | 38 | The raw body is returned too, so the caller can keep a cache without a second request. |
| `android/app/src/main/java/com/agentary/app/api/UsageDtos.kt` | 158 | One calendar day and hour; only facts that carry hour granularity are listed. |
| `android/app/src/main/java/com/agentary/app/api/UsageSettingsDtos.kt` | 89 | 符号: UsageRates, UsageWindow, UsagePeak, UsagePriceVersion |
| `android/app/src/main/java/com/agentary/app/app/AgentaryApp.kt` | 1378 | Session id from a tapped notification, if the app was opened that way. |
| `android/app/src/main/java/com/agentary/app/app/AgentaryNavHost.kt` | 442 |  |
| `android/app/src/main/java/com/agentary/app/app/SessionWorkspace.kt` | 131 | Phone: one pane at a time, pushed with the navigation spring. |
| `android/app/src/main/java/com/agentary/app/config/AppConfig.kt` | 11 | Local build configuration fixes the server address; runtime changes are only |
| `android/app/src/main/java/com/agentary/app/feature/auth/AuthController.kt` | 177 | 符号: AuthController, savedServerUrl, savedUserId, savedRole |
| `android/app/src/main/java/com/agentary/app/feature/auth/AuthSessionRefresher.kt` | 47 | 符号: AuthRefreshSession, AuthRefreshSessionStore, readAuthRefreshSession, saveRefreshedAuthSession |
| `android/app/src/main/java/com/agentary/app/feature/auth/AuthSessionStore.kt` | 149 | 符号: AuthSessionStore, readServerUrl, readAccessToken, readUserId |
| `android/app/src/main/java/com/agentary/app/feature/auth/LoginServer.kt` | 29 | The local stack serves the API on 8000 and the login page on 5174. |
| `android/app/src/main/java/com/agentary/app/feature/auth/WebLoginModels.kt` | 187 | 符号: WebLoginSession, consumeCallback, WebLoginCallback, Success |
| `android/app/src/main/java/com/agentary/app/feature/auth/WebLoginViewModel.kt` | 147 | 符号: WebLoginState, HostChoice, WebLogin, Exchanging |
| `android/app/src/main/java/com/agentary/app/feature/cache/CacheManager.kt` | 74 | Single registry for account-scoped read caches. |
| `android/app/src/main/java/com/agentary/app/feature/cache/OfflineReadCache.kt` | 211 | A disposable read cache, never the source of truth for drafts, mutations or permissions. |
| `android/app/src/main/java/com/agentary/app/feature/cache/SessionHotCachePolicy.kt` | 91 | Budgets are for detached data only; Android's normal per-app heap, not total RAM or largeHeap. |
| `android/app/src/main/java/com/agentary/app/feature/devices/DeviceAgentOperations.kt` | 119 | Server operations behind Agent management; each call reads or writes the current account's data. |
| `android/app/src/main/java/com/agentary/app/feature/devices/DeviceAgentPreviewState.kt` | 73 | An empty entry is a known device with no Agents, not a missing snapshot. |
| `android/app/src/main/java/com/agentary/app/feature/devices/DeviceAgentsController.kt` | 247 | Instance or type an Agent operation is working on; one runs at a time. |
| `android/app/src/main/java/com/agentary/app/feature/devices/DeviceDataCache.kt` | 69 | Last-good device reads shared above the navigation host. Re-entering a device |
| `android/app/src/main/java/com/agentary/app/feature/devices/DeviceDetailState.kt` | 50 | 符号: DeviceDetailState, DeviceDetailWorkspace, deviceDetailState, workspaceTitle |
| `android/app/src/main/java/com/agentary/app/feature/devices/DeviceMetricsController.kt` | 133 | One health sample of a working device; see docs/api/device-metrics.md. |
| `android/app/src/main/java/com/agentary/app/feature/devices/DeviceMetricsFormat.kt` | 66 | Text for the metrics card. Values are formatted here rather than in the composable |
| `android/app/src/main/java/com/agentary/app/feature/devices/DevicePowerController.kt` | 110 | Retains the current login identity across a live read and its following action. |
| `android/app/src/main/java/com/agentary/app/feature/devices/DeviceRuntimeState.kt` | 284 | Step inside a non-error status, e.g. syncing sessions while starting. |
| `android/app/src/main/java/com/agentary/app/feature/devices/DeviceRuntimeTypes.kt` | 176 | A type the device can add; [DeviceRuntime] is an instance that already exists on it. |
| `android/app/src/main/java/com/agentary/app/feature/devices/DeviceSettings.kt` | 57 | Behaviour switches the user chose for one device; the Server sends them to its Connector. |
| `android/app/src/main/java/com/agentary/app/feature/devices/DevicesController.kt` | 467 | Device apps operations: list launchable desktop apps, launch and stop them remotely. |
| `android/app/src/main/java/com/agentary/app/feature/devices/RuntimeConfigForm.kt` | 501 | Display text a schema node offers: translation keys with the schema's own text as fallback. |
| `android/app/src/main/java/com/agentary/app/feature/files/DeviceDownloads.kt` | 140 | Folder inside the public Downloads directory that receives saved files. |
| `android/app/src/main/java/com/agentary/app/feature/files/FilePreviewCache.kt` | 78 | Cache directory shared with other apps through the `file-previews/` FileProvider path. |
| `android/app/src/main/java/com/agentary/app/feature/files/FilePreviewKind.kt` | 163 | How the file preview page renders a downloaded file. |
| `android/app/src/main/java/com/agentary/app/feature/files/FilesController.kt` | 394 | The Server keeps a prepared transfer for five minutes; leave a margin. |
| `android/app/src/main/java/com/agentary/app/feature/files/FilesState.kt` | 75 | A file on a work device that the file preview page opens. |
| `android/app/src/main/java/com/agentary/app/feature/files/GeneratedFiles.kt` | 51 | Extensions an agent hands over as a deliverable: reports, decks, sheets, pages and archives. |
| `android/app/src/main/java/com/agentary/app/feature/files/ImageFileSupport.kt` | 14 | Inline timeline thumbnails stay well below the file browser's download limit. |
| `android/app/src/main/java/com/agentary/app/feature/files/RemoteFileNavigation.kt` | 240 | Resolves [path] against [workspaceRoot] the way the Server does (relative |
| `android/app/src/main/java/com/agentary/app/feature/files/SessionFileLinks.kt` | 250 | First words that turn `open report.pdf` into a command rather than a file name. |
| `android/app/src/main/java/com/agentary/app/feature/files/preview/MarkdownHtmlConverter.kt` | 124 | Host the preview WebView intercepts; it never reaches the network. |
| `android/app/src/main/java/com/agentary/app/feature/files/preview/PreviewHtml.kt` | 124 | Wraps converted content in a mobile page: documents are drawn as white |
| `android/app/src/main/java/com/agentary/app/feature/files/preview/PreviewText.kt` | 83 | Text read for a preview, with a flag when the file was longer than the limit. |
| `android/app/src/main/java/com/agentary/app/feature/notifications/MorningBriefReceiver.kt` | 132 | A local 08:00 summary of the sessions that ran overnight. |
| `android/app/src/main/java/com/agentary/app/feature/notifications/NotificationApproveReceiver.kt` | 89 | One-tap approval for a waiting approval notice. |
| `android/app/src/main/java/com/agentary/app/feature/notifications/NotificationReplyReceiver.kt` | 88 | Sends the quick reply typed on a session notification through the same |
| `android/app/src/main/java/com/agentary/app/feature/notifications/NotificationSessionMappers.kt` | 30 | Bridges the two session representations into the shape the planner reads. |
| `android/app/src/main/java/com/agentary/app/feature/notifications/SessionMonitorService.kt` | 242 | Keeps the dashboard stream open while the app is in the background, so session |
| `android/app/src/main/java/com/agentary/app/feature/notifications/SessionNotificationPlanner.kt` | 137 | What a session change is worth telling the user about while the app is not on |
| `android/app/src/main/java/com/agentary/app/feature/notifications/SessionNotificationPreferences.kt` | 26 | The one user-facing switch for session notifications. |
| `android/app/src/main/java/com/agentary/app/feature/notifications/SessionNotifier.kt` | 140 | Posts session notifications and owns their channel. |
| `android/app/src/main/java/com/agentary/app/feature/outbox/OutboxAction.kt` | 132 | Opaque token identifying the current lease holder; null before first claim. |
| `android/app/src/main/java/com/agentary/app/feature/outbox/OutboxAttachmentFiles.kt` | 47 | App-private storage for attachment bytes waiting in the Outbox. Pending |
| `android/app/src/main/java/com/agentary/app/feature/outbox/OutboxDatabase.kt` | 305 | Room schema for the offline outbox. |
| `android/app/src/main/java/com/agentary/app/feature/outbox/OutboxDispatcher.kt` | 454 | Transport seam so outbox policy is testable without HTTP. |
| `android/app/src/main/java/com/agentary/app/feature/outbox/OutboxStore.kt` | 275 | Durable account-scoped outbox for sends and notice responses. |
| `android/app/src/main/java/com/agentary/app/feature/outbox/OutboxWorker.kt` | 149 | Background actor for the durable outbox. It shares the Room database and |
| `android/app/src/main/java/com/agentary/app/feature/realtime/DashboardFrameReducer.kt` | 49 | A single socket's authoritative inventory. Never reuse this across reconnects. |
| `android/app/src/main/java/com/agentary/app/feature/realtime/DashboardRealtimeController.kt` | 47 | Handle used by callers that need the dashboard stream. |
| `android/app/src/main/java/com/agentary/app/feature/realtime/RealtimeClientIdStore.kt` | 23 | 符号: RealtimeClientIdStore, readOrCreate |
| `android/app/src/main/java/com/agentary/app/feature/realtime/RealtimeRetry.kt` | 14 |  |
| `android/app/src/main/java/com/agentary/app/feature/realtime/RealtimeV3Broker.kt` | 871 | Process-wide v3 multiplexed realtime owner. |
| `android/app/src/main/java/com/agentary/app/feature/realtime/SessionRealtimeController.kt` | 86 | Handle used by callers that need a session realtime stream. |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/PlanTimeline.kt` | 76 | Plans placed by timeline group key; [end] holds plans with no later user message. |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/PlanningCommand.kt` | 17 | 符号: PlanningCommand, parse, PlanningFailure, Reason |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/RuntimeCommandModel.kt` | 187 | Slash-command rules shared with Web, Desktop and iOS |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/RuntimeModelSections.kt` | 46 | One rendered block of a model picker; [header] is null for a headerless section. |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/RuntimeNoticeContent.kt` | 178 | Pure readers for the notice `context` contract (`rust/aa-contract/src/display.rs`). |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/SessionAttachmentTransfer.kt` | 126 | 符号: SessionAttachmentTransfer, upload, uploadDraft, imageRequest |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/SessionCacheMemoryCallbacks.kt` | 45 | Android 14+ primarily sends UI_HIDDEN and BACKGROUND; keep older pressure levels supported. |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/SessionDetailController.kt` | 1548 | CacheManager entry point: drops cached visits, markdown parses and pending |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/SessionDetailMappers.kt` | 144 | 符号: toRuntimeNotice, toEffectiveCapabilities, toRuntimeCapabilities, toEffectiveCapability |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/SessionDetailReducer.kt` | 486 | 符号: applyTimelineRealtimeItems, applyMetaObservation, applyRuntimeObservation, applyCapabilitiesObservation |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/SessionDetailState.kt` | 169 | The server-owned message queue; replaced whole, newest revision wins. |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/SessionLiveDomainCache.kt` | 122 | Short-lived in-memory reuse of the REST runtime domains read for a session. |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/SessionMarkdown.kt` | 416 | CommonMark nodes are owned by this parse result and only read by the renderer. |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/SessionMessageQueue.kt` | 103 | How the composer hands a message to the session. |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/SessionOfflineHistory.kt` | 101 | A single committed history page and its matching cursor, never a View/WS state dump. |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/SessionOptimisticMessageStore.kt` | 80 | Process-local storage for user messages that have not yet been confirmed by the server. |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/SessionRuntimeState.kt` | 687 | Connector-assigned identity of the current executing run; stops target it. |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/SessionStateCache.kt` | 250 | Data only. Leave room for the child to publish a final reading position during disposal. |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/SessionTimelineProjection.kt` | 1026 | Fast path for one live timeline item: replaces a single row in place or |
| `android/app/src/main/java/com/agentary/app/feature/sessiondetail/SessionTimelineState.kt` | 167 | Server-owned ordering data kept separately from visible Android rows. |
| `android/app/src/main/java/com/agentary/app/feature/sessions/AgentForm.kt` | 79 | ACP form values stay typed; empty text, false and cancellation are distinct. |
| `android/app/src/main/java/com/agentary/app/feature/sessions/ArchivedSessionsState.kt` | 36 | 符号: ArchivedSessionsState, accept, ArchivedSessionGroup, groupArchivedSessions |
| `android/app/src/main/java/com/agentary/app/feature/sessions/DashboardPreviewStore.kt` | 111 | Only the active sidebar's display data; no credentials, workspace paths, devices, status, or permissions. |
| `android/app/src/main/java/com/agentary/app/feature/sessions/DashboardReadState.kt` | 98 | Main-thread fence. An unversioned HTTP result must not replace a newer observation. |
| `android/app/src/main/java/com/agentary/app/feature/sessions/NewSessionDraft.kt` | 93 | A locally prepared session. The Server session and runtime thread are created only when the |
| `android/app/src/main/java/com/agentary/app/feature/sessions/NewSessionPreferenceStore.kt` | 132 | Adopt the old unscoped preference once, for the account performing the upgrade. |
| `android/app/src/main/java/com/agentary/app/feature/sessions/NewSessionRuntimeInventory.kt` | 12 |  |
| `android/app/src/main/java/com/agentary/app/feature/sessions/NewSessionRuntimeSelectionState.kt` | 661 | Whether this runtime publishes a usable model catalog: `null` while the |
| `android/app/src/main/java/com/agentary/app/feature/sessions/NewSessionState.kt` | 160 | 符号: NewSessionWorkspace, NewSessionPathEntry, NewSessionDirectory, NewSessionAttachmentPart |
| `android/app/src/main/java/com/agentary/app/feature/sessions/NewSessionWorkspaces.kt` | 61 | Match Desktop's combined session order before keeping the first occurrence of each CWD. |
| `android/app/src/main/java/com/agentary/app/feature/sessions/ProjectMappers.kt` | 22 | 符号: toAgentProject |
| `android/app/src/main/java/com/agentary/app/feature/sessions/RuntimeLabels.kt` | 16 | Stable runtimes show no badge; the others say how far along they are. |
| `android/app/src/main/java/com/agentary/app/feature/sessions/RuntimeWorkflowCoordinator.kt` | 8 | A runtime or workflow failure with its stable code; the UI translates known codes. |
| `android/app/src/main/java/com/agentary/app/feature/sessions/SessionListIndicator.kt` | 20 | 符号: SessionListIndicator, listIndicator |
| `android/app/src/main/java/com/agentary/app/feature/sessions/SessionMappers.kt` | 146 | Resolves string resources outside composables. Controllers get one from the |
| `android/app/src/main/java/com/agentary/app/feature/sessions/SessionsController.kt` | 788 | Converts changed delta rows off the main thread; apply on it with [applyPreparedDashboardDelta]. |
| `android/app/src/main/java/com/agentary/app/feature/sessions/SessionsState.kt` | 473 | Subagents are read inside their parent conversation; they never enter a session list. |
| `android/app/src/main/java/com/agentary/app/feature/sessions/SidebarSelectors.kt` | 88 | 符号: ProjectSessionStatusFilter, ProjectSessionLoadKey, ProjectDeviceAgentFilter, matches |
| `android/app/src/main/java/com/agentary/app/feature/sessions/WorkspaceProjectResolver.kt` | 27 |  |
| `android/app/src/main/java/com/agentary/app/feature/sessions/WorkspaceProjects.kt` | 74 | The Connector keeps its own state (runtime scratch dirs, logs, sockets) in |
| `android/app/src/main/java/com/agentary/app/feature/usage/UsageCache.kt` | 106 | Last-good reads only. Old `cacheDir/usage` entries lacked origin isolation and aren't reused. |
| `android/app/src/main/java/com/agentary/app/feature/usage/UsageController.kt` | 147 | Last successful read kept in memory so a re-entered screen paints before the network answers. |
| `android/app/src/main/java/com/agentary/app/feature/usage/UsageReadFlights.kt` | 24 | Work belongs to the login's owner scope, not to the first screen awaiting it. |
| `android/app/src/main/java/com/agentary/app/feature/usage/UsageReminderNotifier.kt` | 65 | Peak/off-peak switch reminders. The Server owns the schedule; this only posts |
| `android/app/src/main/java/com/agentary/app/model/AgentProject.kt` | 19 | 符号: AgentProject, ProjectSessionCounts |
| `android/app/src/main/java/com/agentary/app/model/AgentSession.kt` | 80 | `chat` or `subagent`. A subagent is never listed; it is read-only inside its parent. |
| `android/app/src/main/java/com/agentary/app/model/ModelConnection.kt` | 40 | Model connections: a gateway address, a write-only key and models, written to |
| `android/app/src/main/java/com/agentary/app/model/RuntimeIdentity.kt` | 30 | 符号: RuntimeInstanceLabels, runtimeTypeLabel, runtimeInstanceLabels |
| `android/app/src/main/java/com/agentary/app/navigation/AppDestination.kt` | 16 | 符号: AppDestination |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/AABottomSheet.kt` | 248 | Shared native sheet: one surface, header, dismissal policy and scrollable content area. |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/AAButtons.kt` | 448 | 44dp circular icon button with a 0.92 press scale (DESIGN.md §4.3, §6). |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/AAChartPalette.kt` | 29 | Desktop chart tokens (DESIGN.md §1.3.5) mapped onto Android. The same agent |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/AAConfirmDialog.kt` | 109 | The one confirmation dialog (DESIGN.md §5.1.3): 16dp card, title at page-title |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/AADropdownMenu.kt` | 213 | Place inside the selector's anchor Box. Selection and dismissal stay with the caller. |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/AAMetricCard.kt` | 52 | Compact telemetry card: small label, large readout, optional detail line. |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/AAMetricSeverity.kt` | 55 | Hardware telemetry severity thresholds. |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/AAMotion.kt` | 87 | Motion constants from DESIGN.md §6, in one place so every screen uses the same |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/AASkeleton.kt` | 43 | Loading placeholder that breathes between `subtle` and a slightly stronger |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/AASurfaces.kt` | 231 | Semantic surface primitives mirroring the desktop `.ui-panel` / `.card` |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/AATextField.kt` | 117 | The one text input: 12dp radius, hairline border that strengthens on focus and |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/AAToast.kt` | 142 | `PhoneToast` from DESIGN.md §5.1.4: an inverted capsule pinned near the top of |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/AATokens.kt` | 65 | Spacing and radius scale (DESIGN.md §1.4 / §1.5). Screens should reach for |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/AATypography.kt` | 221 | Typography ladder from DESIGN.md (Warm Alabaster Parchment), kept in proportion |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/AAWordmark.kt` | 32 |  |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/Components.kt` | 103 | 44dp back button: raised surface, hairline ring, 20dp chevron. |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/Glyphs.kt` | 82 |  |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/NoRippleClickable.kt` | 81 | Click without a Material ripple, but with a quiet pressed / focused wash so the |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/RuntimeErrorText.kt` | 107 |  |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/RuntimeOperationLocalization.kt` | 53 | The stable code an API, workflow or native-history failure carries, if any. |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/RuntimePermissionLocalization.kt` | 84 | 符号: LocalizedRuntimePermission, RuntimePermissionLocalizer, localize, runtimePermissionLocalizer |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/ScreenScaffold.kt` | 38 |  |
| `android/app/src/main/java/com/agentary/app/ui/designsystem/Theme.kt` | 461 | Design tokens mirror DESIGN.md §1–3 (Warm Alabaster Parchment). |
| `android/app/src/main/java/com/agentary/app/ui/screens/auth/AuthScreens.kt` | 150 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/auth/WebLoginScreen.kt` | 369 | 符号: SecureLoginWebViewClient, onPageStarted, onPageFinished, shouldOverrideUrlLoading |
| `android/app/src/main/java/com/agentary/app/ui/screens/common/AppEmptyState.kt` | 74 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/common/RuntimeMaturityBadge.kt` | 44 | "Beta" / "Experimental" for a runtime's maturity; null for stable or unknown. |
| `android/app/src/main/java/com/agentary/app/ui/screens/devices/DeviceActionsSheet.kt` | 181 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/devices/DeviceAgentsPanel.kt` | 358 | Loads the device's Agents and keeps them current while the caller is shown: saved |
| `android/app/src/main/java/com/agentary/app/ui/screens/devices/DeviceAgentsSection.kt` | 519 | Errors that mean "not running yet", not "something is broken". |
| `android/app/src/main/java/com/agentary/app/ui/screens/devices/DeviceAppsSheet.kt` | 200 | Lists launchable desktop apps on the device and launches one remotely, |
| `android/app/src/main/java/com/agentary/app/ui/screens/devices/DeviceConfirmDialog.kt` | 97 | Thin wrapper over the shared [AAConfirmDialog] so every confirm looks the same. |
| `android/app/src/main/java/com/agentary/app/ui/screens/devices/DeviceDetailControls.kt` | 77 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/devices/DeviceDetailScreen.kt` | 505 | A chosen option, not a warning: filled with the primary action colour. |
| `android/app/src/main/java/com/agentary/app/ui/screens/devices/DeviceMetricsSection.kt` | 209 | Live health of the working device. The Connector samples on demand, so the |
| `android/app/src/main/java/com/agentary/app/ui/screens/devices/DevicePowerSection.kt` | 276 | Power controls for the working device, shown inside the device "more" sheet. |
| `android/app/src/main/java/com/agentary/app/ui/screens/devices/DeviceRuntimeActionsSheet.kt` | 142 | Configure, rename or delete one configured Agent. [onRename] returns an error to show, or null. |
| `android/app/src/main/java/com/agentary/app/ui/screens/devices/DeviceRuntimeConfigureSheet.kt` | 736 | Edits a runtime configuration from its schema. Swipe and outside taps never discard |
| `android/app/src/main/java/com/agentary/app/ui/screens/devices/DeviceSettingsSection.kt` | 81 | Switches the user chose for this device, saved on the Server and sent to the device. |
| `android/app/src/main/java/com/agentary/app/ui/screens/devices/DevicesScreen.kt` | 403 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/devices/RuntimeConfigText.kt` | 70 | Runtime schemas name their copy with the Web translation keys; these are the ones Android translates. |
| `android/app/src/main/java/com/agentary/app/ui/screens/files/FileActions.kt` | 144 | The explicit entry points the preview page offers for every file. |
| `android/app/src/main/java/com/agentary/app/ui/screens/files/FilePreviewRenderers.kt` | 528 | What the preview body needs from the screen around it. |
| `android/app/src/main/java/com/agentary/app/ui/screens/files/RemoteFilePreviewScreen.kt` | 756 | What the content area of the preview page shows. |
| `android/app/src/main/java/com/agentary/app/ui/screens/gateway/GatewayScreen.kt` | 235 | Read-only view of the desktop gateway config. No editing or request forwarding. |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/ArchivedProjectPicker.kt` | 95 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/ArchivedSessionComponents.kt` | 291 | 符号: archivedGroupBorder |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/ArchivedSessionsScreen.kt` | 242 | 符号: ArchivedSessionsStore, ArchivedSessionsScreen, load, restoreProject |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/HomeApprovalCard.kt` | 103 | Compact approval card: sessions waiting for approval surface at the top of |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/HomeLists.kt` | 71 | Loading placeholder for the home list. It lives in the same container as the |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/HomeMetricsStrip.kt` | 214 | Compact device health card under the header (DESIGN.md §5.2). |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/HomeProjectComponents.kt` | 872 | Archiving is reversible, so this is a plain confirm rather than a danger one. |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/HomeProjectMenus.kt` | 15 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/HomeProjectPreferences.kt` | 57 | 符号: HomeProjectPreferences, readProjectOrder, setProjectExpanded, setProjectOrder |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/HomeProjectSessionRow.kt` | 167 | Session row per DESIGN.md §5.2: frameless runtime glyph on the left, a single |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/HomeScreen.kt` | 798 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/HomeSessionActions.kt` | 376 | 符号: HomeSessionActionMenu, HomeSessionActionOverlay, HomeSessionHighlightRow, HomeSessionActionMenuCard |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/NewProjectScreen.kt` | 105 | Full-page project editor shared by the home shortcut and the new-session picker. |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/NewSessionCommonComponents.kt` | 85 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/NewSessionConfigurationCard.kt` | 193 | Model provider group; drives section headers when the options span 2+ groups. |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/NewSessionDataCache.kt` | 114 | Last-good reads for the new session form, kept above the navigation host so |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/NewSessionHeader.kt` | 150 | 符号: textFieldValueAtEnd |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/NewSessionPathSection.kt` | 320 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/NewSessionRuntimeInventory.kt` | 102 | 符号: NewSessionRuntimeInventory, refresh, rememberNewSessionRuntimeInventory |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/NewSessionScreen.kt` | 1288 | One-line summary that stands in for the low-frequency settings until asked for. |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/NewSessionSetupPanel.kt` | 74 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/NewSessionSetupState.kt` | 67 | Resolve prerequisites before rendering controls that require a running Agent. |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/NewSessionWorkspaceSection.kt` | 165 | 符号: WorkspaceChoice, WorkspaceSection, WorkspaceOptionRow, WorkspaceActionRow |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/ProjectsScreen.kt` | 380 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/SessionAgentIcon.kt` | 54 | Match the Web sidebar's runtime aliases, including custom runtime instances. |
| `android/app/src/main/java/com/agentary/app/ui/screens/home/WorkspaceMarqueeText.kt` | 70 | Matches Web's 350 ms pause and 30 ms per logical pixel, stopping at the end. |
| `android/app/src/main/java/com/agentary/app/ui/screens/profile/ProfileSettingsComponents.kt` | 226 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/profile/ProfileSettingsDetails.kt` | 207 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/profile/ProfileSettingsDialogs.kt` | 167 | Shows a spinner before the label while the action runs. |
| `android/app/src/main/java/com/agentary/app/ui/screens/profile/ProfileSettingsDrawer.kt` | 448 | 符号: ProfileDetailPage, titleLabel, ProfileSettingsDrawer, DrawerNavEntry |
| `android/app/src/main/java/com/agentary/app/ui/screens/profile/ProfileSettingsSupport.kt` | 23 | "Follow system" without the effective mode reads as a shrug; say which one is live. |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/AgentMarkdownText.kt` | 2022 | Notices raised by nested blocks (save / copy results); the host wires them to its toast. |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/AgentRecoveryControls.kt` | 113 | Resumes a session whose Agent connection was lost. Native history keeps its own controls. |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/AttachmentImages.kt` | 557 | Server draft upload identifier for a new session not yet created. |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/CodeBlockPreview.kt` | 942 | AA token snapshot for the editor, which is configured outside composition. |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/DiffPreviewParser.kt` | 47 | 符号: DiffPreviewText, diffPreview |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/FullscreenSystemBars.kt` | 75 | 符号: SystemBarState, findActivity |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/GeneratedFileCards.kt` | 117 | Cards for the documents an agent message links to (reports, decks, sheets, |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/MarkdownImages.kt` | 179 | 符号: MarkdownImagePart, Words, Picture, splitMarkdownImages |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/NativeHistoryControls.kt` | 202 | Self-drawn 20dp check box on a 44dp row; Material's Checkbox is not themed by the app. |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/RuntimeNoticeDraftStore.kt` | 135 | Non-interactive notices (`usage_limit`, `compact`, …) have no respond RPC. |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/SessionAgentFilesScreen.kt` | 1390 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/SessionCameraCapture.kt` | 183 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/SessionComposer.kt` | 834 | Other ways to send, offered on long-press of the send button while the Agent runs. |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/SessionComposerDraftStore.kt` | 236 | Persist immediately (restore, clear, explicit checkpoints). |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/SessionDetailGlyphs.kt` | 120 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/SessionDetailHeader.kt` | 184 | Height of the compact session header; the transcript and subagent row clear it. |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/SessionDetailScreen.kt` | 2784 | Success belongs to the submitted snapshot, not to whatever is typed now. |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/SessionGoalPanel.kt` | 163 |  |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/SessionMessageQueuePanel.kt` | 289 | What the user asked the queue to do. |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/SessionMessages.kt` | 2428 | Space the transcript keeps clear for whatever sits over its top edge. |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/SessionNoticeDetails.kt` | 420 | Display fields shared by the three runtimes' approval cards |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/SessionPlanningPanel.kt` | 294 | Planning status and the live draft; finished plan versions are placed in the timeline. |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/SessionRuntimeControls.kt` | 991 | Prefix-matched catalog commands for a slash draft. Blocked rows stay visible |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/SessionRuntimeSettingsSheet.kt` | 536 | 符号: RuntimeSettingsPage, ModelOptionGroup, effortDisplayLabel, List |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/SessionSelectionCopy.kt` | 155 | 符号: SessionSelectionClipboard, getClipEntry, setClipEntry, rewriteClipEntry |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/SessionSubagentEntry.kt` | 81 | Subagents belong to the conversation that spawned them, so the only way in sits |
| `android/app/src/main/java/com/agentary/app/ui/screens/sessiondetail/TimelineReadingState.kt` | 475 | Session-owned UI state. Layout callbacks observe; one coroutine owns scroll corrections, except |
| `android/app/src/main/java/com/agentary/app/ui/screens/usage/UsageComponents.kt` | 333 | `.aa-surface-card`: 16dp card, hairline border, 16dp inset. |
| `android/app/src/main/java/com/agentary/app/ui/screens/usage/UsageDashboard.kt` | 762 | Same order as the desktop `TOOL_ORDER`; unknown agents sort after the known four. |
| `android/app/src/main/java/com/agentary/app/ui/screens/usage/UsageFilters.kt` | 176 | Custom range on a month grid: 7 × 44dp cells, no typing. |
| `android/app/src/main/java/com/agentary/app/ui/screens/usage/UsageFormat.kt` | 68 | One set of number and date formats for every usage surface. The session strip |
| `android/app/src/main/java/com/agentary/app/ui/screens/usage/UsagePrices.kt` | 471 | Four rates in a 2 × 2 grid, each with its own error state. |
| `android/app/src/main/java/com/agentary/app/ui/screens/usage/UsageRankings.kt` | 256 | Tool consumption ranking; tapping a row toggles that agent in the report query. |
| `android/app/src/main/java/com/agentary/app/ui/screens/usage/UsageScreen.kt` | 524 | 符号: UsagePanel, UsageReport, UsageReport, rankFilter |
| `android/app/src/test/java/com/agentary/app/api/ApiClientTokenRefreshTest.kt` | 295 | 符号: ApiClientTokenRefreshTest, expiredAccessTokenRefreshesAndRetries, retryPreservesJsonMethodAndBody, multipartAlsoRefreshesAndRetries |
| `android/app/src/test/java/com/agentary/app/api/AttachmentUploadTest.kt` | 218 | 符号: AttachmentUploadTest, sha256, streamingMultipartMeasuresBytesAndDigestAndUploadsContent, streamingMultipartEnforcesActualByteLimitWithoutDeclaredSize |
| `android/app/src/test/java/com/agentary/app/api/DeviceAppsApiTest.kt` | 127 | 符号: DeviceAppsApiTest, parsesAppsList, missingFieldsUseDefaultsAndInvalidEntriesAreSkipped, unmanagedAppsAreFilteredOut |
| `android/app/src/test/java/com/agentary/app/api/DevicesApiDeviceSettingsTest.kt` | 48 | 符号: DevicesApiDeviceSettingsTest, parsesDeviceSettingsResponse, readResponseHasNoDeliveryAndMissingFieldsUseDefaults, parsesConnectorKind |
| `android/app/src/test/java/com/agentary/app/api/DevicesApiMetricsTest.kt` | 131 | 符号: DevicesApiMetricsTest, parsesFullMetricsPayload, nullSectionsStayNullInsteadOfZero, absentSectionsAndFieldsAreNull |
| `android/app/src/test/java/com/agentary/app/api/DevicesApiRuntimeTypesTest.kt` | 72 | 符号: DevicesApiRuntimeTypesTest, parsesRuntimeTypesAndSkipsInvalidIdentities, nestedConfigBecomesNestedJson, jsonTextRoundTripsThroughKotlinValues |
| `android/app/src/test/java/com/agentary/app/api/RemoteRpcResponseTest.kt` | 51 | 符号: RemoteRpcResponseTest, acceptedRequiresOuterAndInnerSuccess, innerRejectionUsesItsOwnCodeAndMessage, queuedDeliveryIsAccepted |
| `android/app/src/test/java/com/agentary/app/api/RuntimeCatalogDtosTest.kt` | 53 | 符号: RuntimeCatalogDtosTest, parseModels, parsesModelGroupWhenPresent, parsesGroupItemDisplayNameWhenPresent |
| `android/app/src/test/java/com/agentary/app/app/SessionWorkspaceLayoutTest.kt` | 16 | 符号: SessionWorkspaceLayoutTest, widthUsesAvailableWindowAndClampsSidebar |
| `android/app/src/test/java/com/agentary/app/feature/auth/AuthSessionStoreTest.kt` | 77 | 符号: AuthSessionStoreTest, setUp, refreshUpdatesAccessTokenWithoutReplacingRefreshToken, refreshCannotRestoreSignedOutSession |
| `android/app/src/test/java/com/agentary/app/feature/auth/WebLoginModelsTest.kt` | 63 | 符号: WebLoginModelsTest, scriptRegistrationAllowsIdpLayoutRecoveryButRestrictsApiRewriting, scriptRegistrationRejectsWildcardOriginBeforeRegisteringAnything, api |
| `android/app/src/test/java/com/agentary/app/feature/cache/CacheManagerTest.kt` | 78 | 符号: CacheManagerTest |
| `android/app/src/test/java/com/agentary/app/feature/cache/OfflineReadCacheTest.kt` | 83 | 符号: OfflineReadCacheTest, cache |
| `android/app/src/test/java/com/agentary/app/feature/devices/DeviceAgentOperationsTest.kt` | 114 | Instance names are unique on a device, whatever their type. |
| `android/app/src/test/java/com/agentary/app/feature/devices/DeviceAgentsControllerTest.kt` | 195 | 符号: DeviceAgentsControllerTest, aReopenedControllerShowsTheCachedAgentsWhileRefreshingQuietly, aFirstLoadFailureCanBeRetried, aConnectorThatIsStillStartingIsAsk |
| `android/app/src/test/java/com/agentary/app/feature/devices/DeviceDataCacheTest.kt` | 27 | 符号: DeviceDataCacheTest, mapsAreBoundedWithLruEviction |
| `android/app/src/test/java/com/agentary/app/feature/devices/DeviceMetricsControllerTest.kt` | 135 | 符号: DeviceMetricsControllerTest, pollsUntilStopped, repeatedStartAndManualReadDontDuplicateTheActiveSample, getDeviceMetrics |
| `android/app/src/test/java/com/agentary/app/feature/devices/DeviceMetricsFormatTest.kt` | 54 | 符号: DeviceMetricsFormatTest, percentDropsTheDecimalWhenWhole, bytesAreGigabytesWithOneDecimal, memoryUsageNeedsBothHalves |
| `android/app/src/test/java/com/agentary/app/feature/devices/DevicePowerControllerTest.kt` | 99 | 符号: DevicePowerControllerTest, noWriteAfterFailedOrUnsupportedLiveRead, duplicateActionAndAvailabilityChangeCannotWriteUsingAnInFlightSample, actionUsesLiveCapa |
| `android/app/src/test/java/com/agentary/app/feature/devices/DeviceRuntimeStateTest.kt` | 85 | 符号: DeviceRuntimeStateTest, runtime, deletionRemovesTheInstance, deletionKeepsASuccessorFromAnOlderServer |
| `android/app/src/test/java/com/agentary/app/feature/devices/DeviceRuntimeTypesTest.kt` | 125 | 符号: DeviceRuntimeTypesTest, singleTypesCanBeAddedOnceAndAgainAfterBeingCleared, multipleTypesRespectTheirInstanceLimit, antigravityAcpHasItsOwnLabel |
| `android/app/src/test/java/com/agentary/app/feature/devices/DeviceSettingsStateTest.kt` | 59 | 符号: DeviceSettingsStateTest, onlyDesktopDevicesHaveDeviceSettings, cannotEditUntilLoaded, saveShowsNewValueAndLocksUntilDone |
| `android/app/src/test/java/com/agentary/app/feature/devices/FakeDeviceAgentOperations.kt` | 123 | In-memory Server for Agent operations; records every write in [calls]. |
| `android/app/src/test/java/com/agentary/app/feature/devices/RuntimeConfigFormTest.kt` | 207 | 符号: RuntimeConfigFormTest, codexForm, fieldsFollowTheUiOrderThenTheSchemaOrder, componentsUnderUiFieldsAndEnumNamesAreUnderstood |
| `android/app/src/test/java/com/agentary/app/feature/files/FilePreviewKindTest.kt` | 137 | 符号: FilePreviewKindTest, requestedFormatsHaveRenderers, extensionWinsOverAGenericMediaType, documentsOpenThePreviewWhileSourceFilesKeepTheCodeBrowser |
| `android/app/src/test/java/com/agentary/app/feature/files/FilesControllerPreviewTest.kt` | 137 | 符号: FilesControllerPreviewTest, setUp, dispatch, tearDown |
| `android/app/src/test/java/com/agentary/app/feature/files/GeneratedFilesTest.kt` | 43 | 符号: GeneratedFilesTest, linkedDocumentsBecomeFileCardsInOrder, webLinksCodeBlocksAndDuplicatesAreSkipped, cardCountIsLimited |
| `android/app/src/test/java/com/agentary/app/feature/files/SessionFileLinksTest.kt` | 130 | %E6%8A alone is not valid UTF-8. |
| `android/app/src/test/java/com/agentary/app/feature/files/WorkspacePathTest.kt` | 43 | 符号: WorkspacePathTest, posixPathsInsideWorkspaceResolve, posixPathsOutsideWorkspaceAreRejected, windowsPathsInsideWorkspaceResolve |
| `android/app/src/test/java/com/agentary/app/feature/notifications/SessionNotificationPlannerTest.kt` | 180 | 符号: SessionNotificationPlannerTest, aSessionSeenForTheFirstTimeDoesNotNotify, enteringWaitingApprovalNotifiesOnce, aFinishedTurnNotifiesWhenTheSessionBecomesUnr |
| `android/app/src/test/java/com/agentary/app/feature/outbox/OutboxAttachmentCleanupTest.kt` | 74 | 符号: OutboxAttachmentCleanupTest, setUp, revokingSessionAndClearingScopeDeletePendingAttachmentFiles, enqueueWithFile |
| `android/app/src/test/java/com/agentary/app/feature/outbox/OutboxAttachmentStoreTest.kt` | 100 | 符号: OutboxAttachmentStoreTest, pendingAttachmentsSaveToFilesAndRoundTripThroughPayload, pendingUploadsMatchingByIndexNotFileName |
| `android/app/src/test/java/com/agentary/app/feature/outbox/OutboxDispatcherTest.kt` | 358 | 符号: OutboxDispatcherTest, setUp, tearDown, dispatcher |
| `android/app/src/test/java/com/agentary/app/feature/outbox/OutboxStoreTest.kt` | 290 | 符号: OutboxStoreTest, setUp, tearDown, store |
| `android/app/src/test/java/com/agentary/app/feature/outbox/OutboxTestIo.kt` | 12 | Room rejects main-thread queries in production; Robolectric test bodies run |
| `android/app/src/test/java/com/agentary/app/feature/outbox/SessionOutboxIntegrationTest.kt` | 207 | 符号: SessionOutboxIntegrationTest, setUp, tearDown, offlineSendIsPersistedAndRetriedWithTheSameClientMessageId |
| `android/app/src/test/java/com/agentary/app/feature/realtime/DashboardFrameReducerTest.kt` | 69 | 符号: DashboardFrameReducerTest, snapshotOrNull, snapshot, delta |
| `android/app/src/test/java/com/agentary/app/feature/realtime/RealtimeV3BrokerTest.kt` | 186 | 符号: RealtimeV3BrokerTest, v3SubscriptionMarksConnectionReadyAndRefreshesRuntime, v3RecoveredEventWithoutSubscribedAckStillMarksConnectionReady, FakeStore |
| `android/app/src/test/java/com/agentary/app/feature/realtime/RealtimeV3CorrectnessTest.kt` | 583 | 符号: RealtimeV3CorrectnessTest, FakeStore, readServerUrl, readAuthSessionId |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/FailedSendDiscardTest.kt` | 145 | The next visit starts from these stored messages. |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/PlanTimelineTest.kt` | 54 | 符号: PlanTimelineTest, message, plan, approvedPlanSitsDirectlyAboveTheImplementation |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/RuntimeCatalogsRequestKeyTest.kt` | 35 | Slow permission response must still apply after the model was applied. |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/RuntimeCommandModelTest.kt` | 128 | 符号: RuntimeCommandModelTest, command, pathsAndProseAreNotCommands, exactMatchUsesIdOrAliasCaseInsensitively |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/RuntimeModelSectionsTest.kt` | 138 | 符号: RuntimeModelSectionsTest, Item, group, List |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/RuntimePermissionTranslationTest.kt` | 53 | 符号: RuntimePermissionTranslationTest, claudeModesMapToTheirOwnTranslations, claudeModesComeFromCatalogLabelKeyToo, codexIdsStillResolveWithoutClaudeBranch |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/SessionCacheRecoveryTest.kt` | 201 | 符号: SessionCacheRecoveryTest, returningRefreshesPlanningWithoutReloadingTheTimeline, temporaryPlanningReadFailureRetainsTheCachedPlan, revokedPlanningAccessIsPr |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/SessionCapabilityFreshnessTest.kt` | 564 | Mirrors the server: stored capability projections are not replayed while online. |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/SessionDisplayContractTest.kt` | 530 | P4 display contract tests: shared tool envelope for the three runtimes, |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/SessionHotCacheTest.kt` | 165 | 符号: SessionHotCacheTest, normalHeapAndLowRamDriveBothLimits, backgroundAndCriticalTrimDoNotRetireTheActiveVisitOrPermitImmediateRefill, store |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/SessionLiveDomainCacheTest.kt` | 232 | 符号: SessionLiveDomainCacheTest, cacheReturnsSameTypedValueWithinTtlAndDropsAfterExpiry, cacheIsScopedToAccountAndSession, invalidateDropsOnlyThatDomain |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/SessionMarkdownStreamingTest.kt` | 110 | 符号: SessionMarkdownStreamingTest, dump, visit, boundarySkipsFencedCodeAndListContinuations |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/SessionMessageQueueTest.kt` | 299 | 符号: SessionMessageQueueTest, queueEventReplacesTheWholeQueueAndIgnoresOlderRevisions, repeatedQueueProjectionIsNotDroppedAsADuplicateEvent, snapshotKeepsTheNewe |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/SessionOfflineHistoryTest.kt` | 121 | 符号: SessionOfflineHistoryTest, Store, read, write |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/SessionRuntimeNoticeRealtimeTest.kt` | 72 | 符号: SessionRuntimeNoticeRealtimeTest, opened, event, notice |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/SessionSelectionLifetimeTest.kt` | 65 | 符号: SessionSelectionLifetimeTest, returningSendWaitsForASelectionWrittenByTheDepartedView, dispatch, readServerUrl |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/SessionStateCacheTest.kt` | 174 | History paging is not proof that intervening stream changes were consumed. |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/SessionTimelineProjectionFastPathTest.kt` | 154 | 符号: SessionTimelineProjectionFastPathTest, item, newSingleItemInsertsAtSortedPosition, singleItemUpdateReplacesRowInPlace |
| `android/app/src/test/java/com/agentary/app/feature/sessiondetail/TimelineZeroOrderSeqTest.kt` | 65 | 符号: TimelineZeroOrderSeqTest, item, zeroBasedFirstItemStaysFirst, zeroOrderSeqSurvivesIncrementalMerge |
| `android/app/src/test/java/com/agentary/app/feature/sessions/ConnectorStatePathTest.kt` | 41 | 符号: ConnectorStatePathTest, project, connectorStateDirectoriesAreNotWorkspaces, projectsBackedByStateDirectoriesAreFilteredOut |
| `android/app/src/test/java/com/agentary/app/feature/sessions/DashboardReadStateTest.kt` | 306 | 符号: DashboardReadStateTest, read, write, remove |
| `android/app/src/test/java/com/agentary/app/feature/sessions/NewSessionModelCatalogTest.kt` | 67 | 符号: NewSessionModelCatalogTest, capabilities, state, unknownCapabilitiesReportNoDecision |
| `android/app/src/test/java/com/agentary/app/feature/sessions/NewSessionTitleTest.kt` | 23 | 符号: NewSessionTitleTest, untouchedPlaceholderIsNotSentAsTitle, blankTitleIsNotSent, userTypedTitleIsTrimmedAndSent |
| `android/app/src/test/java/com/agentary/app/feature/sessions/ProjectDeviceAgentFilterTest.kt` | 76 | 符号: ProjectDeviceAgentFilterTest, project, session, deviceAndAgentFilterMatchesOnlyVisibleSessions |
| `android/app/src/test/java/com/agentary/app/feature/usage/UsageCacheTest.kt` | 96 | 符号: UsageCacheTest, reportKeyIsFilesystemSafeAndRepresentsTheWireInputs, accountIsolationAndInvalidationRejectsOlderWrites, sameKeySharesARequestAndCancellingOn |
| `android/app/src/test/java/com/agentary/app/ui/designsystem/RuntimeErrorTextTest.kt` | 28 | 符号: RuntimeErrorTextTest, knownCodesMapToResourcesAndUnknownCodesFallBack, failuresKeepTheirStableCode |
| `android/app/src/test/java/com/agentary/app/ui/screens/home/NewSessionDataCacheTest.kt` | 72 | 符号: NewSessionDataCacheTest, eachDomainKeepsItsOwnFreshnessTimestamp, entriesAreBoundedWithLruEviction, homePathsAreBoundedToo |
| `android/app/src/test/java/com/agentary/app/ui/screens/sessiondetail/SessionComposerDraftStoreTest.kt` | 97 | The debounced write has not reached SharedPreferences yet. |
| `android/app/src/test/java/com/agentary/app/ui/screens/sessiondetail/SessionMessagesAutoFollowTest.kt` | 32 | 符号: SessionMessagesAutoFollowTest, readingOnlyResumesFollowingAfterExplicitReturn, expansionSurvivesGroupAppendSplitAndMerge |
| `android/app/src/test/java/com/agentary/app/ui/screens/sessiondetail/SessionRuntimeSettingsSheetGroupingTest.kt` | 60 | 符号: SessionRuntimeSettingsSheetGroupingTest, modelOption, sameDisplayNameFromDifferentGroupsIsNotMerged, modelNameContainingSeparatorIsNotSplit |

## desktop/charts  (136)

| 文件 | 行 | 说明 |
|---|---:|---|
| `desktop/charts/src/App.tsx` | 532 |  |
| `desktop/charts/src/AppContext.tsx` | 25 |  |
| `desktop/charts/src/TokenSplitPie.tsx` | 104 |  |
| `desktop/charts/src/TrendCard.tsx` | 285 |  |
| `desktop/charts/src/api.ts` | 24 |  |
| `desktop/charts/src/components/DropdownSelect.tsx` | 196 |  |
| `desktop/charts/src/components/charts/animation.ts` | 76 | Default clip-reveal easing for cartesian charts. |
| `desktop/charts/src/components/charts/arc-path.ts` | 47 | SVG path `d` for an annular sector centred on the origin (d3 `arc` |
| `desktop/charts/src/components/charts/area-gradient-defs.tsx` | 117 | 0–1: where the bottom stop sits (1 = full-height gradient). |
| `desktop/charts/src/components/charts/area.tsx` | 616 | Closed area `d` for one data-morph frame: the animated top edge, then back |
| `desktop/charts/src/components/charts/band-config.ts` | 116 | Default `<Band>` colour (kept in sync with `Band`'s `fill` default). |
| `desktop/charts/src/components/charts/candlestick.tsx` | 564 | Above this many drawn candles, data changes snap instead of morphing. |
| `desktop/charts/src/components/charts/chart-center-typography.ts` | 10 | Primary stat — ~22% of center width, clamped between text-sm and text-3xl. |
| `desktop/charts/src/components/charts/chart-child-passthrough.ts` | 199 | Marker on wrapper components whose single child should inherit clip classification. |
| `desktop/charts/src/components/charts/chart-config-context.tsx` | 92 | Crosshair indicator, tooltip dot, date pill. |
| `desktop/charts/src/components/charts/chart-context.tsx` | 774 | Default scatter series colors from the chart palette (`--chart-1` … `--chart-5`). |
| `desktop/charts/src/components/charts/chart-defs.ts` | 72 | Vendored pattern exports use short names (e.g. `Lines`); also match *Pattern* displayNames. |
| `desktop/charts/src/components/charts/chart-formatters.ts` | 101 | Tooltip value for a `<Band>` row: `"low – high"` (ordered), the value itself |
| `desktop/charts/src/components/charts/chart-legend-hover.tsx` | 44 |  |
| `desktop/charts/src/components/charts/chart-loading-label.tsx` | 56 | Label shown centered over the chart. |
| `desktop/charts/src/components/charts/chart-parent-size.tsx` | 211 | `useLayoutEffect` in the browser, `useEffect` on the server (no SSR warning). |
| `desktop/charts/src/components/charts/chart-phase.ts` | 56 | Loading animation style: the default traveling pulse, or a diagonal |
| `desktop/charts/src/components/charts/chart-reveal-clip.tsx` | 99 | Bumps when motion settings change to replay the reveal. |
| `desktop/charts/src/components/charts/chart-stat-flow.tsx` | 137 | Subset of `Intl.NumberFormatOptions` supported by NumberFlow |
| `desktop/charts/src/components/charts/composed-chart.tsx` | 478 | Data array — each row typically has a date and multiple numeric series |
| `desktop/charts/src/components/charts/crosshair-store.ts` | 90 | Cursor y published by `ChartCrosshair`, read by the matching `YAxis`. |
| `desktop/charts/src/components/charts/dash-tail-stroke.tsx` | 75 | SVG path `d` for the full series (single curved path). |
| `desktop/charts/src/components/charts/date-pill-store.ts` | 67 | Whether a `ChartTooltip` date pill is mounted in a chart. `XAxis` reads it |
| `desktop/charts/src/components/charts/decimate-time-series.ts` | 163 | ~1.5 points per pixel — enough for crisp curves without over-drawing. |
| `desktop/charts/src/components/charts/dither/dither-core.ts` | 312 | Classic recursive Bayer matrix, values normalised to (0, 1). |
| `desktop/charts/src/components/charts/fade-edges.ts` | 263 | Whether the left edge should fade out. |
| `desktop/charts/src/components/charts/fast-path.ts` | 119 | Formats like d3-path's `appendRound(3)`: `String(Math.round(v * 1000) / 1000)`. |
| `desktop/charts/src/components/charts/filter-data-by-x-domain.ts` | 59 | Brush track extent — optionally extends past the last data row (e.g. projections). |
| `desktop/charts/src/components/charts/generate-chart-skeleton-data.ts` | 42 | Key used for y values in each row. Default: `"value"`. |
| `desktop/charts/src/components/charts/grid-lines.tsx` | 212 | Grid rows / columns that render what `@visx/grid` 4.0.0 `GridRows` and |
| `desktop/charts/src/components/charts/grid.tsx` | 325 | Show horizontal grid lines. Default: true |
| `desktop/charts/src/components/charts/highlight-segment-bounds.ts` | 74 | Left edge of the highlight band, in pixels. |
| `desktop/charts/src/components/charts/highlight-segment.tsx` | 174 | Soft glow behind the highlight segment: a blurred copy of its stroke. |
| `desktop/charts/src/components/charts/indicator-fade.ts` | 64 | Opacity stops for the crosshair vertical gradient. |
| `desktop/charts/src/components/charts/line-loading-pulse.tsx` | 240 | Bumps to restart loop cycles without remounting the stroke. |
| `desktop/charts/src/components/charts/line-loading-timing.ts` | 12 | Idle gap before the loading line pulse restarts (milliseconds). |
| `desktop/charts/src/components/charts/line-path.tsx` | 111 | Line / closed-area path helpers that reproduce what `@visx/shape` 4.0.0 |
| `desktop/charts/src/components/charts/line.tsx` | 720 | Soft outer glow drawn as a blurred copy of the stroke behind the line. |
| `desktop/charts/src/components/charts/loading-sweep.tsx` | 477 | Shared "sweep" loading visuals. A soft diagonal shimmer band travels across a |
| `desktop/charts/src/components/charts/local-point.ts` | 108 | Native/React mouse, pointer, touch or focus event, or a `Touch`. |
| `desktop/charts/src/components/charts/motion-utils.ts` | 85 | Duration and ease of a data-change morph — the same values as the |
| `desktop/charts/src/components/charts/path-stroke-utils.ts` | 94 | Caller passes the references that drive the rendered path (renderData, |
| `desktop/charts/src/components/charts/pie-center.tsx` | 141 | Label shown below the value. Default: "Total" when not hovering |
| `desktop/charts/src/components/charts/pie-chart.tsx` | 546 | Default hover offset in pixels |
| `desktop/charts/src/components/charts/pie-context.tsx` | 205 | Display label for the slice |
| `desktop/charts/src/components/charts/pie-slice.tsx` | 526 | Hover effect types |
| `desktop/charts/src/components/charts/polar-frame-context.ts` | 21 | Geometry of a polar chart (pie, ring, …) for children that paint relative |
| `desktop/charts/src/components/charts/profit-loss-legend-hover.tsx` | 29 |  |
| `desktop/charts/src/components/charts/profit-loss-line.tsx` | 205 | Semantic trend tokens with Tailwind fallbacks for apps without `--chart-positive` / `--chart-negative`. |
| `desktop/charts/src/components/charts/projection-config.ts` | 129 | Collect {@link ProjectionLine} props from chart children for domain extension. |
| `desktop/charts/src/components/charts/projection-utils.ts` | 438 | How the projection segment is drawn between anchor and horizon. |
| `desktop/charts/src/components/charts/reference-area-config.ts` | 111 | Collect {@link ReferenceArea} props from chart children for axis label styling. |
| `desktop/charts/src/components/charts/reference-area-geometry.ts` | 209 | Category axis of a bar chart (band scale), for reference areas on bars. |
| `desktop/charts/src/components/charts/reference-area-registration-context.tsx` | 16 |  |
| `desktop/charts/src/components/charts/responsive-chart-label-count.ts` | 33 |  |
| `desktop/charts/src/components/charts/scatter-jitter.ts` | 176 | Jitter for `ScatterChart` — spreads points that share the same (or nearby) |
| `desktop/charts/src/components/charts/scatter.tsx` | 132 | How non-active points are de-emphasised while hovering. |
| `desktop/charts/src/components/charts/series-bar-layout.ts` | 61 | Half-width of the bar group at each x — used to pad reveal clips. |
| `desktop/charts/src/components/charts/series-bar.tsx` | 418 | Key in data for bar height (y value) |
| `desktop/charts/src/components/charts/series-dash-tail-overlay.tsx` | 82 |  |
| `desktop/charts/src/components/charts/series-highlight-layer.tsx` | 65 | Caller already gated `showHighlight && showLine`; this just routes through. |
| `desktop/charts/src/components/charts/series-hover-dim.tsx` | 60 | Skip the dim entirely. |
| `desktop/charts/src/components/charts/series-markers.tsx` | 453 | Marker fill color. Defaults to series stroke or chart palette color. |
| `desktop/charts/src/components/charts/series-path-utils.ts` | 301 | Missing value kept as a break in the path (`connectNulls={false}`). |
| `desktop/charts/src/components/charts/series-point-marker.tsx` | 262 | Fill color for the inner circle |
| `desktop/charts/src/components/charts/static-chart-preview-context.tsx` | 22 | Disables cartesian reveal clip-path for static docs previews. |
| `desktop/charts/src/components/charts/time-series-chart-shell.tsx` | 916 | Bleed around the series reveal clip so glyphs centred on the plot edge |
| `desktop/charts/src/components/charts/tooltip/chart-tooltip.tsx` | 840 | Props passed to a custom `datePill` renderer. |
| `desktop/charts/src/components/charts/tooltip/cursor-tooltip-box.tsx` | 249 | Whether the tooltip is visible |
| `desktop/charts/src/components/charts/tooltip/date-ticker.tsx` | 553 | Full scroll stacks are skipped above this count — single label + instant updates. |
| `desktop/charts/src/components/charts/tooltip/index.ts` | 32 |  |
| `desktop/charts/src/components/charts/tooltip/liquid-glass.tsx` | 200 | Liquid glass for small capsules (the date pill): the backdrop is refracted |
| `desktop/charts/src/components/charts/tooltip/tooltip-box.tsx` | 810 | X position in pixels (relative to container) |
| `desktop/charts/src/components/charts/tooltip/tooltip-content.tsx` | 96 | Optional additional content (e.g., markers) |
| `desktop/charts/src/components/charts/tooltip/tooltip-dot.tsx` | 242 | Core dot radius; half-extent for ring squares. Default: 5 |
| `desktop/charts/src/components/charts/tooltip/tooltip-indicator.tsx` | 252 | X position in pixels (center of the indicator) |
| `desktop/charts/src/components/charts/tooltip/use-velocity-stretch.ts` | 82 | Tuning for the date pill's velocity swell (see `ChartTooltip` `datePillVelocity`). |
| `desktop/charts/src/components/charts/use-animated-series-path.ts` | 361 | Y-scale at the end of the y-domain tween. Data morphs animate toward this |
| `desktop/charts/src/components/charts/use-animated-y-domains.ts` | 266 | When true, tweens y-domains on target changes while the chart is in the ready phase (e.g. brush zoom). |
| `desktop/charts/src/components/charts/use-chart-interaction.ts` | 433 | `<Band>` configs — edge y-positions for tooltip dots. |
| `desktop/charts/src/components/charts/use-chart-phase-orchestrator.ts` | 289 | Signature of motion URL state — replays clip reveal in Studio. |
| `desktop/charts/src/components/charts/use-drawn-keys.ts` | 16 | Keys drawn in the previous commit (`null` before the first one). Shapes |
| `desktop/charts/src/components/charts/use-enter-complete.ts` | 28 | Returns true once a mount-progress MotionValue reaches 1. |
| `desktop/charts/src/components/charts/use-grid-shimmer.ts` | 111 | When false, shimmer animation is paused (e.g. during exit transition). |
| `desktop/charts/src/components/charts/use-highlight-segment.ts` | 100 | @param enabled set false when there is no stroke to highlight (e.g. an area |
| `desktop/charts/src/components/charts/use-mount-progress.ts` | 33 | Drives 0→1 enter progress using the studio motion transition (spring or tween). |
| `desktop/charts/src/components/charts/use-scheduled-tooltip.ts` | 118 | rAF-coalesced tooltip updates. Keeps the tooltip in React state, or in the |
| `desktop/charts/src/components/charts/use-value-morph.ts` | 90 | Tweens a few numbers (slice angles, radii…) from what is on screen to new |
| `desktop/charts/src/components/charts/x-axis-hover.ts` | 66 | Highlight strength while hovering (`"highlight"` effect): `1` + `active` |
| `desktop/charts/src/components/charts/x-axis.tsx` | 741 | How labels react to the crosshair while hovering: |
| `desktop/charts/src/components/charts/y-axis-scales.ts` | 109 | Default axis id when `yAxisId` is omitted (Recharts-style `0` / primary left axis). |
| `desktop/charts/src/components/charts/y-axis-ticks.ts` | 25 | Minimum valid `numTicks` for `scale.ticks()` — values ≤ 0 yield no ticks. |
| `desktop/charts/src/components/charts/y-axis.tsx` | 318 | Half the `ChartCrosshair` value pill height (h-6 + py-1). |
| `desktop/charts/src/components/charts/y-domain-utils.ts` | 389 | Per-axis y-domain override: a fixed `[min, max]`, or a function that |
| `desktop/charts/src/components/shimmering-text.tsx` | 98 | Highlight band painted across the text. The gradient is 3× the text width |
| `desktop/charts/src/components/ui/button.tsx` | 195 | What the button does, in a few words. An icon-only button needs one — |
| `desktop/charts/src/components/ui/card.tsx` | 143 | The framed card. The root is the `frame` recipe — the surface plane and a |
| `desktop/charts/src/components/ui/chart-card.tsx` | 108 | Sits at the top right — a time range, an export menu, a link out. |
| `desktop/charts/src/components/ui/dashboard-grid.tsx` | 134 | How wide a cell is, either at every size or one width per breakpoint. |
| `desktop/charts/src/components/ui/dialog.tsx` | 173 | A class naming one of the theme's type registers — type-display and its kin. |
| `desktop/charts/src/components/ui/dropdown-menu.tsx` | 271 |  |
| `desktop/charts/src/components/ui/empty-state.tsx` | 118 | Sits in a muted tile above the title. Sized to 4 unless it sets its own size. |
| `desktop/charts/src/components/ui/empty.tsx` | 103 |  |
| `desktop/charts/src/components/ui/error-state.tsx` | 100 | `error.message` when there is one, the value itself otherwise — never throws on an odd shape. |
| `desktop/charts/src/components/ui/kbd-shortcut.tsx` | 159 | Turns a shortcut string into the key labels to render, e.g. "mod+shift+k" → ["⌘", "⇧", "K"] on mac, ["Ctrl", "Shift", "K"] elsewhere. |
| `desktop/charts/src/components/ui/kbd.tsx` | 28 |  |
| `desktop/charts/src/components/ui/loading-skeletons.tsx` | 178 | Cell widths cycle so a skeleton table does not read as a perfect grid of identical bars. |
| `desktop/charts/src/components/ui/metric-delta.tsx` | 97 | The arrow each trend draws. Exported so anything else rendering a delta chip draws the same one. |
| `desktop/charts/src/components/ui/number-roll.tsx` | 122 | Rounds to whole units — the roll passes fractional values through every frame. |
| `desktop/charts/src/components/ui/page-header.tsx` | 197 | Swaps the plain anchor for a router link. Declared here rather than imported |
| `desktop/charts/src/components/ui/reveal.tsx` | 148 | The theme's own base duration, in milliseconds; the literal is the fallback for an install without the theme. |
| `desktop/charts/src/components/ui/section-header.tsx` | 98 | The heading's id, so a table or a list under it can be named by it (`aria-labelledby`). |
| `desktop/charts/src/components/ui/select.tsx` | 202 |  |
| `desktop/charts/src/components/ui/settings-layout.tsx` | 190 | Sits before the title; sized to 4 unless it sets its own size. |
| `desktop/charts/src/components/ui/skeleton.tsx` | 46 | The placeholder plane: the warm recessed track, breathing at 1.2s. |
| `desktop/charts/src/components/ui/stat-card-group.tsx` | 189 | Collapses the cards into one bordered panel separated by hairlines. |
| `desktop/charts/src/components/ui/stat-card.tsx` | 314 | Whether a `controls` value names a panel: a non-empty id. A tile is a tab |
| `desktop/charts/src/components/ui/tooltip.tsx` | 149 | The id of the copy of its words a described trigger points at, or nothing. |
| `desktop/charts/src/components/ui/widget.tsx` | 259 | The title's id, so a table or a chart inside can be named by it (`aria-labelledby`). |
| `desktop/charts/src/lib/appFormat.tsx` | 195 |  |
| `desktop/charts/src/lib/format.ts` | 208 | Formats a number with locale thousands separators, e.g. 1234567.891 → "1,234,567.89". |
| `desktop/charts/src/lib/utils.ts` | 6 |  |
| `desktop/charts/src/mount.tsx` | 8 |  |
| `desktop/charts/src/pages/CodexPage.tsx` | 749 |  |
| `desktop/charts/src/pages/GatewayPage.tsx` | 1023 |  |
| `desktop/charts/src/pages/PricingPage.tsx` | 1155 |  |
| `desktop/charts/src/pages/SettingsPage.tsx` | 469 |  |
| `desktop/charts/src/pages/StatusPage.tsx` | 1046 |  |
| `desktop/charts/src/pages/UsagePage.tsx` | 628 |  |
| `desktop/charts/src/vite-env.d.ts` | 1 | <reference types="vite/client" /> |
| `desktop/charts/vite.config.ts` | 28 |  |

## desktop/host  (16)

| 文件 | 行 | 说明 |
|---|---:|---|
| `desktop/build.rs` | 45 | 符号: embed_binary, main |
| `desktop/src/api.rs` | 689 | 符号: API_NAMESPACE, OAUTH_CLIENT_ID, ApiError, new |
| `desktop/src/auth.rs` | 397 | 符号: LoginState, default, set_login, reset_login |
| `desktop/src/autostart.rs` | 64 | Prefer the AppImage path when running from one, so autostart survives updates. |
| `desktop/src/binding.rs` | 378 | Retains the registration key when a confirmed replacement response is lost. |
| `desktop/src/codex_accounts/mod.rs` | 1470 | Shared Codex account management (GUI + daemon).  Account store layout is compatible with Codex Switcher `accounts.json`. |
| `desktop/src/codex_accounts/oauth.rs` | 854 | Browser ChatGPT OAuth (PKCE S256) for the Codex account store. |
| `desktop/src/codex_accounts/usage.rs` | 1233 | ChatGPT usage API, on-demand OAuth token refresh and shared usage cache. |
| `desktop/src/connector.rs` | 665 | 符号: CONNECTOR_BIN_EMBED, CONNECTOR_BIN_SHA256, file_sha256, ensure_binary |
| `desktop/src/daemon.rs` | 728 | 符号: DAEMON_LOG, USAGE_REFRESH_INTERVAL, SharedTrayHandle, DaemonTray |
| `desktop/src/gateway.rs` | 1251 | Local model-gateway management for `aa-gateway`.  The gateway is a standalone Rust binary (embedded like `aa-connector` and materialized under `~/.agentary/desk |
| `desktop/src/gateway_service.rs` | 131 | systemd user-unit management for `aa-gateway`.  The gateway runs as the `aa-gateway.service` user unit so it survives the GUI closing and is restarted automatic |
| `desktop/src/ipc.rs` | 172 | 符号: socket_path, CallError, call_raw, call_with_timeout |
| `desktop/src/lib.rs` | 10 |  |
| `desktop/src/main.rs` | 978 | 符号: get_app_state, codex_usage_view, notify_daemon_codex_changed, spawn_codex_login_notifier |
| `desktop/src/state.rs` | 593 | 符号: VERSION, DEFAULT_API_BASE_URL, SERVER_HINT, now_ms |

## rust/aa-connector  (44)

| 文件 | 行 | 说明 |
|---|---:|---|
| `rust/aa-connector/src/cli.rs` | 112 | `aa-connector` local commands. |
| `rust/aa-connector/src/config.rs` | 113 | Connector configuration, matching the JSON schema used by `connector.json`. |
| `rust/aa-connector/src/control.rs` | 776 | Local control plane and shared runtime state for `aa-connector rpc`. |
| `rust/aa-connector/src/delivery.rs` | 645 | Durable ordered delivery for Connector ingest notifications.  Runtime adapters enqueue notifications instead of waiting on the Server. A single worker sends the |
| `rust/aa-connector/src/error.rs` | 21 | 符号: ConnectorError |
| `rust/aa-connector/src/http.rs` | 326 | Shared HTTP/1.1 client for connector-to-Server traffic.  Every request goes through one pooled client so TCP/TLS setup is paid once per connection instead of pe |
| `rust/aa-connector/src/ingest.rs` | 507 | HTTP ingest reporter used by native runtime adapters and the DSH sync service. |
| `rust/aa-connector/src/lib.rs` | 28 | `aa-connector`: Rust implementation of the connector's local data plane.  Implemented here: - SQLite WAL state store + transactional checkpoints - persistent ou |
| `rust/aa-connector/src/local.rs` | 1479 | Native local operations for the Rust connector: workspace files, host metrics, power controls and desktop applications. These replace the Python `connector.loca |
| `rust/aa-connector/src/main.rs` | 33 | Send tracing diagnostics to a per-process log file when `AA_CONNECTOR_TRACE_LOG` |
| `rust/aa-connector/src/queue.rs` | 477 | Bounded, persistent sync outbox backed by SQLite.  Every pending/inflight row counts against a byte budget. Leases expire so a crashed process can recover its i |
| `rust/aa-connector/src/runtime/acp.rs` | 715 | Native ACP (Agent Client Protocol) client over stdio.  Used by the `dsh` and `antigravity-acp` runtime adapters. ACP messages are newline-delimited JSON-RPC; th |
| `rust/aa-connector/src/runtime/antigravity_acp.rs` | 4293 | Antigravity runtime adapter over the official `agy acp` stdio server.  Replaces the removed `antigravity-desktop` bridge. One resident `agy acp` subprocess per  |
| `rust/aa-connector/src/runtime/attachments.rs` | 575 | Download and materialize Server-stored session attachments for runtimes.  The Server exposes every uploaded attachment to its owning Connector over `GET /api/v2 |
| `rust/aa-connector/src/runtime/claude.rs` | 3569 | Claude Code runtime adapter over a resident `claude --print --input-format stream-json --output-format stream-json` connection.  One long-lived CLI subprocess p |
| `rust/aa-connector/src/runtime/claude_protocol.rs` | 1014 | Claude Code CLI stream-json wire protocol: launch arguments, control request/response framing and message classification.  Reference: orca `src/main/claude/stru |
| `rust/aa-connector/src/runtime/claude_translate.rs` | 2206 | Pure translation of Claude CLI stream-json frames into [`DriverEvent`]s.  One [`ClaudeTranslator`] per session connection. It owns: * streaming block state (`st |
| `rust/aa-connector/src/runtime/codex.rs` | 8254 | Native Codex runtime backed by the installed `codex app-server` process.  The adapter speaks newline-delimited JSON-RPC over stdio. It never proxies model traff |
| `rust/aa-connector/src/runtime/codex_approval.rs` | 531 | Approval notice display fields for Codex: command args tokenizer and fileChange diff summaries (orca `acp-simple-command-tokenizer` semantics, adapted to approv |
| `rust/aa-connector/src/runtime/codex_config.rs` | 617 | Read-only `$CODEX_HOME/config.toml` mirror for Codex defaults and feature flags (orca `configuration/settings/codex-config-mirror.ts` + `configuration/toml/conf |
| `rust/aa-connector/src/runtime/codex_delta.rs` | 491 | Delta merging and tolerant `item/*` field readers for Codex app-server (orca `app-server/codex-agent-message-delta-merging.ts` + `codex-item-field-readers.ts`). |
| `rust/aa-connector/src/runtime/codex_driver.rs` | 207 | Thin `AgentDriver` adapter over the native Codex app-server runtime (`codex.rs`). P1 only puts Codex behind the trait shape; the behavior is the existing one, d |
| `rust/aa-connector/src/runtime/codex_frame.rs` | 285 | Oversized NDJSON frame protection for `codex app-server` stdout (orca `app-server/codex-app-server-frame-size-error.ts` + `shared/json-stream/main-process-ndjso |
| `rust/aa-connector/src/runtime/codex_ipc.rs` | 398 | Client for the Codex IPC owner/follower protocol.  Codex Desktop (and the IDE extension) coordinate thread ownership over a length-prefixed JSON socket at `$COD |
| `rust/aa-connector/src/runtime/codex_trust.rs` | 643 | Codex project trust store (orca `codex/trust/project-trust/` + `trust/toml/`).  Storage format (verified on codex-cli 0.172.0): `$CODEX_HOME/config.toml` ```tom |
| `rust/aa-connector/src/runtime/driver.rs` | 406 | Unified agent-session driver abstraction (design doc `docs/design/adapters-and-orchestration.md` §2.1).  Every native runtime adapter (Claude stream-json, Codex |
| `rust/aa-connector/src/runtime/driver_host.rs` | 1061 | Turns [`DriverEvent`]s from any [`AgentDriver`] into the Server's existing notification contract. This is the *only* place that knows how a driver event maps on |
| `rust/aa-connector/src/runtime/dsh.rs` | 1939 | Native DSH runtime adapters for the Rust connector.  Drives the official DSH ACP stdio profile (`dsh --profile acp`) and projects local persisted session logs u |
| `rust/aa-connector/src/runtime/mod.rs` | 8366 | Native runtime manager for the Rust connector.  Replaces the Python runtime worker. The manager owns configured runtime instances and routes the connector RPC s |
| `rust/aa-connector/src/state.rs` | 758 | Embedded SQLite state store (WAL + schema version + transactions).  This is the single writable store for sync checkpoints, key/value state, credentials and the |
| `rust/aa-connector/src/time.rs` | 10 | 符号: utc_now |
| `rust/aa-connector/src/transport.rs` | 881 | Authenticated connector transport to the Server (HTTP auth + WebSocket JSON-RPC). |
| `rust/aa-connector/src/usage/mod.rs` | 5 |  |
| `rust/aa-connector/src/usage/parsers.rs` | 696 | Streaming DSH/Codex/Claude/Antigravity JSONL usage parsers. |
| `rust/aa-connector/src/usage/record.rs` | 296 | Usage record shape, matching `connector/usage/record.py` field for field. |
| `rust/aa-connector/src/usage/scan.rs` | 584 | Streaming usage log scanner backed by the SQLite state store.  Mirrors `connector/usage/state.py`: file fingerprints skip unchanged logs, records are staged in  |
| `rust/aa-connector/src/usage/sources.rs` | 474 | Local desktop usage log discovery.  Finds DSH, Codex, Claude Code and Antigravity session logs, including zstd compressed DSH files. Antigravity project labels  |
| `rust/aa-connector/src/usage/sync.rs` | 446 | Background usage collection and upload.  Mirrors the Python connector's `_usage_loop`: scan every local desktop usage source on an interval, stage normalized re |
| `rust/aa-connector/tests/attachments.rs` | 174 | Connector attachment download and runtime materialization tests. |
| `rust/aa-connector/tests/codex_p3.rs` | 944 | End-to-end P3 tests for Codex adapter against a fake `codex` executable and an in-memory mock ingest endpoint. Never touches real `~/.codex`. |
| `rust/aa-connector/tests/delivery.rs` | 270 | Delivery and pooled-HTTP behaviour for Connector ingest. |
| `rust/aa-connector/tests/ingest_token.rs` | 148 | The reporter must keep working after the 900 s access token expires.  A connector WebSocket stays connected for hours, so every HTTP upload used to carry the to |
| `rust/aa-connector/tests/transport_control.rs` | 376 | 符号: MockState, auth_handler, ws_handler, handle_socket |
| `rust/aa-connector/tests/usage_golden.rs` | 90 | 符号: fixture_dir, dsh_codex_and_antigravity_projection_matches_golden_records, scans_65500_line_log |

## rust/aa-contract  (5)

| 文件 | 行 | 说明 |
|---|---:|---|
| `rust/aa-contract/src/canonical.rs` | 139 | Canonical wire primitives shared by every Agentary surface.  The canonical JSON writer matches the existing Python/TypeScript encoding for objects, arrays, stri |
| `rust/aa-contract/src/codex.rs` | 73 | Codex adapter P3 contract: project trust preflight, configured model, delta merging, frame-size protection and approval notice fields.  Error codes reuse `contr |
| `rust/aa-contract/src/display.rs` | 777 | Session display contract shared by Connector, Server, Android and Desktop (design doc `docs/design/adapters-and-orchestration.md` §2.5, P4).  Every runtime (Cla |
| `rust/aa-contract/src/lib.rs` | 14 |  |
| `rust/aa-contract/src/timeline.rs` | 162 | Wire types for the stable public protocol.  These types intentionally keep string tags open for forward compatibility: unknown runtime timeline kinds must survi |

## rust/aa-core  (3)

| 文件 | 行 | 说明 |
|---|---:|---|
| `rust/aa-core/src/lib.rs` | 7 |  |
| `rust/aa-core/src/timeline.rs` | 235 | Pure protocol/domain logic shared by Server, Connector and generated clients.  Nothing in this crate performs IO or owns state: callers pass immutable values an |
| `rust/aa-core/tests/golden_contract.rs` | 66 | 符号: fixture, canonical_json_matches_checked_in_golden_vectors, legacy_content_hash_matches_checked_in_golden_vectors, title_projection_matches_checked_in_golden |

## rust/aa-gateway  (19)

| 文件 | 行 | 说明 |
|---|---:|---|
| `rust/aa-gateway/src/checkin.rs` | 452 | Daily check-in ("签到") and account availability probes for the gateway channels. Every channel's check-in wire differs; all results are normalized to `{ status:  |
| `rust/aa-gateway/src/config.rs` | 413 | Shared gateway configuration and credential storage.  `~/.agentary/desktop/gateway.json` is the single source of truth shared by the desktop UI, the Android rea |
| `rust/aa-gateway/src/credits.rs` | 339 | Remaining-credit queries for the four gateway channels.  Each channel exposes a different upstream billing endpoint, so this module keeps the wire quirks next t |
| `rust/aa-gateway/src/error.rs` | 126 | 符号: GatewayResult, GatewayError, status, code |
| `rust/aa-gateway/src/lib.rs` | 19 | `aa-gateway`: local OpenAI/Anthropic-compatible model gateway for Agentary.  The gateway exposes a single local HTTP surface (`/v1/*`) backed by the `trae`, `ra |
| `rust/aa-gateway/src/main.rs` | 152 | `aa-gateway` entry point: run the local `/v1/*` gateway, refresh model catalogs, or print status. |
| `rust/aa-gateway/src/model.rs` | 190 | Internal unified chat model shared by every provider and protocol adapter. |
| `rust/aa-gateway/src/pool.rs` | 1719 | Account pool: ordered fallback and per-account concurrency.  The order in `gateway.json` is the fallback order. The first account that is enabled and has a free |
| `rust/aa-gateway/src/protocol/mod.rs` | 1213 | Protocol adapters: OpenAI Chat Completions, Anthropic Messages and Responses API. |
| `rust/aa-gateway/src/providers/common.rs` | 188 | Small helpers shared by the four provider adapters. |
| `rust/aa-gateway/src/providers/http.rs` | 64 | Shared upstream HTTP helpers: timeouts, error mapping and stream handoff. |
| `rust/aa-gateway/src/providers/mod.rs` | 81 | Provider adapters for the four channel backends.  Every provider implements the same [`Provider`] contract: model discovery, credential expiry/refresh, display  |
| `rust/aa-gateway/src/providers/raccoon.rs` | 1055 | Raccoon (商汤小浣熊) channel adapter.  Mirrors the `raccoon` implementation in the EcoViny/dsh-our-free-model channel pack (MIT): OpenAI-compatible SSE chat at `http |
| `rust/aa-gateway/src/providers/raccoon_login.rs` | 436 | Raccoon (商汤小浣熊) web login.  Mirrors the desktop client's loopback web-login flow (the client itself falls back to it when the `office-raccoon://` deep link is n |
| `rust/aa-gateway/src/providers/trae.rs` | 1045 | TRAE SOLO channel adapter.  The wire contract mirrors the `trae` implementation in the `dsh-our-free-model` channel pack (MIT, Copyright (c) 2026 Ebony-Vinyl):  |
| `rust/aa-gateway/src/providers/trae_agent_v3.rs` | 1405 | TRAE agent-v3 (`create_agent_task`) transport.  Trae CN rejects the lightweight `/api/agent/v3/llm_utils_chat` helper with HTTP 403 `{"code":4011,"message":"acc |
| `rust/aa-gateway/src/providers/workbuddy.rs` | 1093 | WorkBuddy (TechBuddy / CodeBuddy, CN + global) channel adapter.  Mirrors the `dsh-connect-workbuddy` plugin wire contract (MIT, Copyright (c) 2026 LaoDing): `PO |
| `rust/aa-gateway/src/providers/workbuddy_login.rs` | 310 | WorkBuddy (CN + global) web login.  Mirrors the `dsh-connect-workbuddy` plugin's `src/oauth.ts` flow: 1. `POST {base}/v2/plugin/auth/state?platform=workbuddy` → |
| `rust/aa-gateway/src/server.rs` | 1513 | Local HTTP surface (`/v1/*`) for the gateway.  Only `127.0.0.1` is bound by the caller. Every `/v1/*` route requires the API key from `gateway.json` (Bearer tok |

## rust/aa-server  (77)

| 文件 | 行 | 说明 |
|---|---:|---|
| `rust/aa-server/src/auth.rs` | 365 | Authentication compatible with the Python server's token and password formats.  - User access token: HS256 JWT `{"sub": userId, "exp": epoch}` with a sorted-key |
| `rust/aa-server/src/backup.rs` | 174 | `aa-server backup\|restore\|backup-verify` helpers around PostgreSQL's `pg_dump` / `pg_restore` with a SHA-256 manifest for integrity checks. |
| `rust/aa-server/src/config.rs` | 196 | Environment-driven configuration, matching the Python server's variable names. |
| `rust/aa-server/src/db.rs` | 23 | PostgreSQL pool factory. |
| `rust/aa-server/src/error.rs` | 78 | Error envelope compatible with the FastAPI server's `{"detail": ...}` shape. |
| `rust/aa-server/src/files.rs` | 503 | Local blob storage for uploaded attachments.  Mirrors Python `agent_server/infra/files/local.py`: one directory per session containing a `<file_id>.bin` blob an |
| `rust/aa-server/src/fs_transfers.rs` | 223 | Ephemeral in-process relay for connector-to-client file downloads.  Mirrors Python `agent_server/infra/fs_downloads.py` single-process mode: a transfer is creat |
| `rust/aa-server/src/hub.rs` | 114 | In-process broadcast hub. PostgreSQL remains the sole authority: hints only wake subscribers, which then read committed rows. |
| `rust/aa-server/src/lib.rs` | 438 | `aa-server`: Rust data-plane slice of the Agentary server.  Phase 2 scope implemented here: compatible auth token formats, connector HTTP ingest with per-sessio |
| `rust/aa-server/src/main.rs` | 199 | 符号: main, shutdown_signal, flag_value |
| `rust/aa-server/src/maintenance.rs` | 33 | Periodic data-plane maintenance.  Runs a slow sweep (hourly) for data that can accumulate without anyone reading it: uploaded attachments that no message refere |
| `rust/aa-server/src/migrations.rs` | 299 | Embedded SQL migrations.  `aa-server migrate` is the only migration authority. Fresh databases apply the consolidated v2.64 baseline (`0000_baseline_v2_64.sql`) |
| `rust/aa-server/src/models.rs` | 372 | Wire models shared by the HTTP and WebSocket handlers. |
| `rust/aa-server/src/queue_dispatcher.rs` | 405 | Background dispatcher for the server-owned session message queue.  Leadership is a PostgreSQL session advisory lock so multiple aa-server processes never race t |
| `rust/aa-server/src/repo/accounts.rs` | 164 | Account mutations: first-admin bootstrap, password change and mobile login. Email verification, profile editing and avatar upload are intentionally omitted for  |
| `rust/aa-server/src/repo/attachments.rs` | 553 | Attachment metadata and persistence helpers shared by message send, session creation and queue dispatch.  Android uploads files through `POST /sessions/{id}/att |
| `rust/aa-server/src/repo/auth.rs` | 239 | Authentication and account repository queries. |
| `rust/aa-server/src/repo/capabilities.rs` | 104 | Session capability admission shared by session action routes.  Mirrors Python `_require_session_action_capability`: ask the Connector for the live `session.capa |
| `rust/aa-server/src/repo/connector_rpc.rs` | 462 | In-process Connector WebSocket registry.  The Rust server owns the authenticated connector WebSocket at `/api/v2/connector/ws`. Each connector has at most one l |
| `rust/aa-server/src/repo/connectors.rs` | 380 | Connector (device) CRUD, token rotation and device settings.  Mirrors the Python `/api/v2/connectors` control-plane routes. Status returned to clients is the ef |
| `rust/aa-server/src/repo/dashboard.rs` | 449 | Dashboard snapshot and delta projections. |
| `rust/aa-server/src/repo/events.rs` | 294 | Durable event recovery for the per-session WebSocket. |
| `rust/aa-server/src/repo/goals.rs` | 731 | Session goal control (`/api/v2/sessions/{id}/goal`).  Mirrors the Python `GoalService` / `GoalRepository` control path: the Connector owns live goal state via ` |
| `rust/aa-server/src/repo/idempotency.rs` | 123 | Request idempotency backed by PostgreSQL advisory locks and a small table. |
| `rust/aa-server/src/repo/ingest.rs` | 2274 | Connector timeline ingest with a single transaction per session.  The transaction locks the session row, reserves consecutive revisions, upserts timeline rows,  |
| `rust/aa-server/src/repo/message_operations.rs` | 233 | Durable receipts for ordinary runtime message send / steer requests.  Each `clientMessageId` gets at most one accepted response. The record is created as a leas |
| `rust/aa-server/src/repo/mod.rs` | 31 |  |
| `rust/aa-server/src/repo/notices.rs` | 407 | Persisted RuntimeLive notice projection.  The Connector owns notice semantics; the Server keeps the latest payload per `(session_id, notice_id)` so a reconnecti |
| `rust/aa-server/src/repo/oauth.rs` | 401 | First-party OAuth authorization-code repository.  Mirrors `server/agent_server/core/oauth_clients.py` and the `OAuthRepositoryMixin` authorization-code methods  |
| `rust/aa-server/src/repo/oauth_tokens.rs` | 126 | Database-backed, revocable OAuth refresh tokens. |
| `rust/aa-server/src/repo/planning.rs` | 735 | Session planning (`/api/v2/sessions/{id}/planning`, `/plans`).  Mirrors Python `PlanningService` / `PlanningRepositoryMixin`: the Connector owns live plan state |
| `rust/aa-server/src/repo/projects.rs` | 489 | Project (workspace) control-plane repository.  Mirrors the Python `/api/v2/projects` CRUD paths: workspace normalization, connector-state path rejection, per-us |
| `rust/aa-server/src/repo/queue.rs` | 855 | Per-session message queue owned by the Server.  Mirrors the Python `session_queued_messages` / `session_queue_state` persistence: every mutation locks the sessi |
| `rust/aa-server/src/repo/runtime_config.rs` | 270 | Runtime config schema validation and client-safe views.  Mirrors Python `core/device_runtime.py::validate_config` / `public_runtime_view` and `services/device_r |
| `rust/aa-server/src/repo/runtime_projections.rs` | 420 | Persisted live Runtime projections pushed by the Connector.  The Connector owns capability sets, model/permission catalogs, planning state and goal state. It ma |
| `rust/aa-server/src/repo/runtime_types.rs` | 650 | Runtime type discovery persistence for the Rust server.  Mirrors `replace_connector_runtime_types`: unseen types are marked `present=0`, discovered descriptors  |
| `rust/aa-server/src/repo/secret_fields.rs` | 206 | Write-only runtime config fields.  Mirrors Python `core/secret_fields.py`: a runtime config may carry secrets (for example an API key). The Server keeps them so |
| `rust/aa-server/src/repo/session_create.rs` | 1287 | Session creation (`POST /api/v2/sessions` and `/sessions/create-and-start`).  Mirrors Python `SessionRunService.create_session` / `create_and_start_session` for |
| `rust/aa-server/src/repo/session_delta_cache.rs` | 134 | Cross-connection cache for committed session timeline deltas.  Every v3 control connection that subscribes to the same session runs `list_timeline_since` + `tim |
| `rust/aa-server/src/repo/session_runtime.rs` | 766 | Session runtime state, catalogs and selection updates.  Mirrors Python `read_runtime_state_live`, `session.modelCatalog` / `session.permissionCatalog` and `Sess |
| `rust/aa-server/src/repo/sessions.rs` | 1097 | Session and timeline reads. Every list is a single SQL statement; fixed query counts are asserted by the integration tests. |
| `rust/aa-server/src/repo/trust_retry.rs` | 369 | Server-owned one-shot trust questions for `project_untrusted` rejections.  The Connector already prompts interactively on interactive calls; when a non-interact |
| `rust/aa-server/src/repo/usage_ingest.rs` | 660 | Connector usage ingestion (`POST /api/v2/connector/usage`).  Mirrors Python `ModelUsageRepositoryMixin.ingest_model_usage` and the `UsageIngest` wire contract:  |
| `rust/aa-server/src/repo/usage_report.rs` | 981 | Model usage report reads.  Ports Python `infra/repositories/model_usage_report.py`, `core/model_usage_report.py` and `services/usage_report.py` (admin side). Re |
| `rust/aa-server/src/repo/usage_settings.rs` | 278 | Model usage account settings (`/api/v2/usage/settings`, `/usage/price`).  Display, groups, channels and price versions are stored per user and read back by the  |
| `rust/aa-server/src/repo/workflows.rs` | 334 | Session-scoped `/api/v2/runtime-workflows/sessions/{id}/*` routes.  Mirrors Python `RuntimeWorkflowService.session_action`: read the session's live `session.cap |
| `rust/aa-server/src/routes/auth.rs` | 206 | 符号: PasswordSaltRequest, config, password_salt, login |
| `rust/aa-server/src/routes/connector.rs` | 226 | `POST /api/v2/connector/auth` — exchange the long-lived connector credential |
| `rust/aa-server/src/routes/connector_files.rs` | 678 | Connector workspace file routes (`/api/v2/connectors/{id}/fs/*`).  Mirrors Python `agent_server/api/connector_files.py`: ownership/online checks, workspace path |
| `rust/aa-server/src/routes/connector_ws.rs` | 431 | `GET /api/v2/connector/ws` — authenticated Connector transport.  The Rust server accepts the same access-token Bearer header and `X-Device-OS` header as the Pyt |
| `rust/aa-server/src/routes/connectors.rs` | 251 | `/api/v2/connectors` control-plane routes (Rust migration slice). |
| `rust/aa-server/src/routes/device_tools.rs` | 369 | Device health / power / apps routes.  The Server authenticates, checks ownership and the Connector's online state, then forwards `system.metrics`, `system.power |
| `rust/aa-server/src/routes/gateway.rs` | 144 | Read-only model gateway configuration for the Android management view.  The desktop app and the gateway share `~/.agentary/desktop/gateway.json`. Android reads  |
| `rust/aa-server/src/routes/goals.rs` | 43 | `/api/v2/sessions/{id}/goal` control routes. |
| `rust/aa-server/src/routes/health.rs` | 80 | 符号: health, ready |
| `rust/aa-server/src/routes/mod.rs` | 83 | 符号: bearer_token, require_user, require_connector |
| `rust/aa-server/src/routes/oauth_flows.rs` | 654 | First-party OAuth authorization-code flow (PKCE S256).  Mirrors `server/agent_server/api/oauth.py` for the two public first-party clients (`agentary-mobile`, `a |
| `rust/aa-server/src/routes/planning.rs` | 84 | `/api/v2/sessions/{id}/planning` and `/plans` routes. |
| `rust/aa-server/src/routes/projects.rs` | 185 | `/api/v2/projects` control-plane routes. |
| `rust/aa-server/src/routes/queue.rs` | 159 | `/api/v2/sessions/{id}/runtime/queue` control routes. |
| `rust/aa-server/src/routes/realtime.rs` | 44 | 符号: TicketScope, TicketRequest, create_ws_ticket, DASHBOARD_FRAME_OVERHEAD |
| `rust/aa-server/src/routes/realtime_v3.rs` | 1221 | Multiplexed v3 control WebSocket: one connection carries the dashboard and any number of session channels. |
| `rust/aa-server/src/routes/runtime_control.rs` | 495 | Runtime Control sub-routes: capability/catalog/command reads plus the "ensure running" admission shared with runtime activation.  Mirrors Python `DeviceRuntimeS |
| `rust/aa-server/src/routes/runtime_types.rs` | 85 | Runtime type discovery HTTP endpoints.  Mirrors the Python `/connectors/{connector_id}/runtime-types` read and `/runtime-types/discover` routes. |
| `rust/aa-server/src/routes/runtime_workflows.rs` | 104 | `/api/v2/runtime-workflows/*` session routes. |
| `rust/aa-server/src/routes/runtimes.rs` | 482 | Runtime instance routes under `/api/v2/connectors/{connector_id}/runtimes`.  CRUD, discovery state, active flags, config schema validation, secret redaction and |
| `rust/aa-server/src/routes/session_files.rs` | 779 | Session attachment routes.  Mirrors Python `agent_server/api/sessions_fs.py` (+ `services/attachments.py`): user uploads (`POST /sessions/{id}/attachments`), JS |
| `rust/aa-server/src/routes/sessions.rs` | 1243 | 符号: ListQuery, list, meta, TimelineQuery |
| `rust/aa-server/src/routes/usage.rs` | 48 | `/api/v2/usage/{settings,price}` and `/api/v2/connector/usage` routes. |
| `rust/aa-server/src/routes/usage_reports.rs` | 293 | `/api/v2/usage/report`.  Mirrors the Python query validation in `api/model_usage_reports.py` (bounded raw query, repeated scalar rejection, strict field whiteli |
| `rust/aa-server/src/routes/web.rs` | 68 | Embedded desktop/mobile login and OAuth consent page.  The single-file page is shared between the Python and Rust servers. It handles bootstrap registration, em |
| `rust/aa-server/src/setup_token.rs` | 130 | First-run bootstrap token, matching the Python server's `SetupToken`.  When the `users` table is empty, `/auth/register` requires this token so a public deploym |
| `rust/aa-server/src/state.rs` | 403 | Shared application state and helper constructors. |
| `rust/aa-server/src/thumbnails.rs` | 211 | WebP thumbnail generation for stored image attachments.  Mirrors Python `agent_server/services/thumbnails.py`: widths snap to 256/512/1024 px, previews live bes |
| `rust/aa-server/src/tickets.rs` | 102 | In-memory one-shot WebSocket tickets, matching the Python manager's scope and TTL semantics. |
| `rust/aa-server/src/time.rs` | 30 | Small time helpers shared by the response layer. |
| `rust/aa-server/tests/postgres_data_plane.rs` | 12386 | PostgreSQL-backed integration tests for the Phase 2 data plane.  Run with a disposable database: `AA_TEST_DATABASE_URL=postgres://... cargo test -p aa-server -- |
