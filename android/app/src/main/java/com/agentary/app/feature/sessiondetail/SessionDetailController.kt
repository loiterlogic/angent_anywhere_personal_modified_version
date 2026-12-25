package com.agentary.app.feature.sessiondetail

import com.agentary.app.feature.sessions.SessionLabels
import com.agentary.app.api.RemoteSessionQueueState
import com.agentary.app.api.ApiException
import com.agentary.app.api.RemoteRpcResponse
import com.agentary.app.api.RemoteSessionEventEnvelope
import com.agentary.app.api.RemoteRuntimeModelCatalog
import com.agentary.app.api.RemoteRuntimePermissionCatalog
import com.agentary.app.api.SessionsApi
import com.agentary.app.api.UploadFilePart
import com.agentary.app.api.toMap
import com.agentary.app.feature.auth.AuthSessionReader
import com.agentary.app.feature.cache.OfflineReadStore
import com.agentary.app.feature.cache.offlineAccountScope
import com.agentary.app.feature.outbox.OutboxAttachmentFiles
import com.agentary.app.feature.outbox.OutboxKind
import com.agentary.app.feature.outbox.OutboxPayloads
import com.agentary.app.feature.outbox.OutboxStore
import com.agentary.app.feature.outbox.OutboxScheduler
import com.agentary.app.feature.outbox.isTransientOutboxFailure
import com.agentary.app.feature.outbox.noticeResponseKey
import com.agentary.app.feature.outbox.toOutboxAttachment
import com.agentary.app.feature.outbox.toTimelineAttachment
import com.agentary.app.feature.sessions.toAgentSession
import com.agentary.app.model.AgentDevice
import com.agentary.app.model.AgentSession
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.withContext
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlin.math.max
import org.json.JSONObject

private const val INITIAL_TIMELINE_LIMIT = 100
private const val TIMELINE_PAGE_LIMIT = 100
class NativeHistoryRejected(val code: String?, message: String) : IllegalStateException(message)

class SessionDetailController(
    private val labels: SessionLabels,
    private val sessionsApi: SessionsApi,
    private val sessionStore: AuthSessionReader,
    private val offlineCache: OfflineReadStore? = null,
    val sessionCache: SessionStateCache = SessionStateCache(),
    private val outboxStore: OutboxStore? = null,
    private val outboxAttachmentFiles: OutboxAttachmentFiles? = null,
) {
    private fun outboxScope(): String? =
        offlineAccountScope(sessionStore.readServerUrl(), sessionStore.readUserId())

    fun closeVisit(visit: SessionVisit, state: SessionDetailState) {
        // Token refresh may replace the composition without changing the account. A logout or
        // account switch must not publish the departing screen, even before controller disposal.
        if (visit.scope == cacheScope()) sessionCache.close(visit, state)
    }

    fun cacheScope(): String {
        val account = offlineAccountScope(sessionStore.readServerUrl(), sessionStore.readUserId()) ?: "unscoped"
        return account + "\u0000" + sessionStore.readAuthSessionId().orEmpty()
    }

    /**
     * CacheManager entry point: drops cached visits, markdown parses and pending
     * optimistic messages owned by [accountScope] only. A stale registration from
     * a replaced controller therefore cannot wipe the newly signed-in account.
     */
    fun clearAccountCache(accountScope: String) {
        if (sessionCache.clearScope(accountScope)) optimisticStore.clearAll()
        liveDomainCache.clear()
    }

    fun visitKey(): String = cacheScope() + "\u0000" + sessionStore.readAccessToken()

    fun openVisit(sessionId: String): SessionVisit =
        sessionCache.open(cacheScope(), sessionId, sessionStore.readAccessToken())

    fun isCurrentVisit(visit: SessionVisit): Boolean = sessionCache.isCurrent(visit) &&
        visit.scope == cacheScope() && visit.token == sessionStore.readAccessToken()

    private val selectionScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val selectionWrites = mutableMapOf<String, Deferred<Result<SessionRuntimeState?>>>()

    /** Short-lived reuse of the six runtime domains across connection activations. */
    internal val liveDomainCache = SessionLiveDomainCache()

    private fun domainScope(): String = cacheScope()

    private val offlineMutex = Mutex()
    private val offlineScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private fun offlineAccountFor(visit: SessionVisit): String? =
        offlineAccountScope(sessionStore.readServerUrl(), sessionStore.readUserId())
            .takeIf { visit.scope == cacheScope() && visit.token == sessionStore.readAccessToken() }

    suspend fun readOfflineHistory(visit: SessionVisit): SessionDetailState? = withContext(Dispatchers.IO) {
        val store = offlineCache ?: return@withContext null
        offlineMutex.withLock {
            if (!isCurrentVisit(visit) || !sessionCache.isOfflineAllowed(visit)) return@withLock null
            val account = offlineAccountFor(visit) ?: return@withLock null
            val cached = try {
                store.read(account, visit.sessionId)?.let { SessionOfflineHistory.decode(it, visit.sessionId) }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (_: Exception) {
                null
            }
            cached.takeIf { isCurrentVisit(visit) }
        }
    }

    fun rememberOfflineHistory(visit: SessionVisit, authoritativePage: SessionDetailState) {
        val store = offlineCache ?: return
        if (authoritativePage.session?.id != visit.sessionId) return
        sessionCache.allowOffline(visit)
        val order = visit.historyWriteGeneration.incrementAndGet()
        offlineScope.launch {
            val payload = SessionOfflineHistory.encode(authoritativePage) ?: return@launch
            offlineMutex.withLock {
                if (!isCurrentVisit(visit) || visit.historyWriteGeneration.get() != order) return@withLock
                val account = offlineAccountFor(visit) ?: return@withLock
                runCatching { store.write(account, visit.sessionId, payload) }
            }
        }
    }

    fun invalidateVisit(visit: SessionVisit) {
        if (!isCurrentVisit(visit)) return
        sessionCache.invalidate(visit)
        liveDomainCache.invalidateSession(domainScope(), visit.sessionId)
        optimisticStore.clear(visit.sessionId)
        val outbox = outboxScope()
        val store = offlineCache
        val account = offlineAccountFor(visit)
        // Room rejects main-thread queries; revoking the session's outbox rows
        // is a small transaction but must not run on the UI thread.
        offlineScope.launch {
            if (outbox != null) runCatching { outboxStore?.revokeSession(outbox, visit.sessionId) }
            if (store == null || account == null) return@launch
            offlineMutex.withLock {
                if (offlineAccountFor(visit) != account || sessionCache.isOfflineAllowed(visit)) return@withLock
                runCatching { store.remove(account, visit.sessionId) }
            }
        }
    }

    fun dispose() {
        sessionCache.clear()
        liveDomainCache.clear()
        selectionScope.cancel()
        offlineScope.cancel()
        synchronized(selectionWrites) { selectionWrites.clear() }
    }

    private suspend fun awaitSelectionWrite(sessionId: String) {
        synchronized(selectionWrites) { selectionWrites[sessionId] }?.await()?.getOrThrow()
    }

    private val optimisticStore = SessionOptimisticMessageStore()
    private val attachmentTransfer = SessionAttachmentTransfer(sessionsApi)

    suspend fun submitPlanning(sessionId: String, command: PlanningCommand, attachments: List<TimelineAttachment>) =
        executePlanning(sessionId, JSONObject().put("command", command.command).put("content", command.content)
            .put("operationId", java.util.UUID.randomUUID().toString()).put("attachments", org.json.JSONArray(attachments.map { JSONObject().put("fileId", it.fileId) })))

    suspend fun respondPlanning(sessionId: String, target: com.agentary.app.api.RemotePlanningState, action: String, feedback: String) =
        executePlanning(sessionId, JSONObject().put("command", action).put("operationId", java.util.UUID.randomUUID().toString())
            .put("reviewId", target.review?.reviewId).put("planId", target.review?.planId).put("planRevision", target.review?.planRevision)
            .put("contentHash", target.review?.contentHash).put("epoch", target.epoch).put("feedback", feedback))

    fun clearPlanningEntry(sessionId: String) { optimisticStore.clear(sessionId) }

    suspend fun loadGoal(sessionId:String) = withContext(Dispatchers.IO) {
        runCatching {
            val auth=authSession()
            var snapshot=sessionsApi.goal(auth.serverUrl,auth.accessToken,sessionId)
            snapshot.pendingOperationId?.let { id ->
                sessionsApi.goalOperation(auth.serverUrl,auth.accessToken,sessionId,id)
                snapshot=sessionsApi.goal(auth.serverUrl,auth.accessToken,sessionId)
            }
            snapshot
        }
    }
    suspend fun executeGoal(sessionId:String,revision:Long,action:String,objective:String?=null,attachments:List<TimelineAttachment> = emptyList()) = withContext(Dispatchers.IO) {
        runCatching {
            val auth=authSession();val id=java.util.UUID.randomUUID().toString()
            val request=JSONObject().put("operationId",id).put("expectedRevision",revision).put("action",action)
            if(objective!=null)request.put("objective",objective)
            request.put("attachments",org.json.JSONArray(attachments.map{JSONObject().put("fileId",it.fileId)}))
            var result=sessionsApi.executeGoal(auth.serverUrl,auth.accessToken,sessionId,request)
            liveDomainCache.invalidate(domainScope(), sessionId, LiveDomainNames.RUNTIME)
            var tries=0
            while(result.optString("outcome") in listOf("pending","unknown") && tries++<10) {
                kotlinx.coroutines.delay(300);result=sessionsApi.goalOperation(auth.serverUrl,auth.accessToken,sessionId,id)
            }
            if(!result.optBoolean("ok"))throw GoalFailure(result.optString("code","goal_outcome_unknown"),result.optString("message").takeIf{it.isNotBlank()&&it!="null"})
            sessionsApi.goal(auth.serverUrl,auth.accessToken,sessionId)
        }
    }
    class GoalFailure(val code:String,override val message:String?):RuntimeException(message)
    suspend fun loadPlanning(sessionId: String) = withContext(Dispatchers.IO) {
        runCatching { val auth = authSession(); sessionsApi.planning(auth.serverUrl, auth.accessToken, sessionId) }
    }

    suspend fun executePlanning(sessionId: String, request: JSONObject) = withContext(Dispatchers.IO) {
        runCatching {
            val auth = authSession()
            val response = sessionsApi.executePlanning(auth.serverUrl, auth.accessToken, sessionId, request)
            liveDomainCache.invalidate(domainScope(), sessionId, LiveDomainNames.PLANNING)
            if (!response.optBoolean("ok")) {
                val message = response.optString("message").takeIf { it.isNotBlank() }
                if (message != null) throw IllegalStateException(message)
                throw PlanningFailure(PlanningFailure.Reason.OutcomeUnknown)
            }
            sessionsApi.planning(auth.serverUrl, auth.accessToken, sessionId)
        }
    }
    suspend fun nativeHistoryAction(sessionId: String, body: JSONObject, close: Boolean): Result<Unit> =
        withContext(Dispatchers.IO) {
            runCatching {
                val auth = authSession()
                val workflow = com.agentary.app.api.RuntimeWorkflowApi()
                if (close) {
                    val result = workflow.closeSession(auth.serverUrl, auth.accessToken, sessionId, body)
                    if (!result.optBoolean("closed")) throw com.agentary.app.feature.sessions.RuntimeOperationFailure("native_history_release_unconfirmed", "Execution release is unconfirmed.")
                } else {
                    var completed = false
                    repeat(360) {
                        if (!completed) {
                            val result = workflow.recover(auth.serverUrl, auth.accessToken, sessionId, body)
                            when (result.optString("phase")) {
                                "completed" -> completed = true
                                "running" -> kotlinx.coroutines.delay(1000)
                                "rejected", "failed" -> {
                                    val failure = result.optJSONObject("failure")
                                    throw NativeHistoryRejected(
                                        failure?.optString("code")?.takeIf(String::isNotBlank) ?: "native_history_recovery_failed",
                                        failure?.optString("message")?.takeIf(String::isNotBlank) ?: "Recovery failed.",
                                    )
                                }
                                else -> throw com.agentary.app.feature.sessions.RuntimeOperationFailure("native_history_recovery_unconfirmed", "Recovery is unconfirmed. Check the existing operation.")
                            }
                        }
                    }
                    if (!completed) throw com.agentary.app.feature.sessions.RuntimeOperationFailure("native_history_recovery_unconfirmed", "Recovery is unconfirmed. Check the existing operation.")
                }
            }.onFailure { if (it is kotlinx.coroutines.CancellationException) throw it }
        }

    suspend fun load(
        sessionId: String,
        devices: List<AgentDevice>,
        currentState: SessionDetailState? = null,
    ): Result<SessionDetailState> = loadInitialSnapshot(sessionId, devices, currentState)

    suspend fun loadInitialSnapshot(
        sessionId: String,
        devices: List<AgentDevice>,
        currentState: SessionDetailState? = null,
    ): Result<SessionDetailState> {
        return withContext(Dispatchers.IO) {
            runCatching {
                val auth = authSession()
                val snapshot = sessionsApi.getSessionHistorySnapshot(
                    serverUrl = auth.serverUrl,
                    authorizationToken = auth.accessToken,
                    sessionId = sessionId,
                    limit = INITIAL_TIMELINE_LIMIT,
                )
                kotlinx.coroutines.currentCoroutineContext().ensureActive()
                check(snapshot.session.id == sessionId && snapshot.eventCursor == "seq:${snapshot.timeline.nextSeq}" &&
                    snapshot.timeline.items.all { it.sessionId == sessionId && it.updatedSeq <= snapshot.timeline.nextSeq }
                ) { "Invalid session history snapshot." }
                val projection = mergeRemoteTimelineItems(
                    currentOrdering = emptyList(),
                    currentMessages = emptyList(),
                    incoming = snapshot.timeline.items,
                    replace = true,
                )
                restoreOutboxOptimisticMessages(
                    sessionId = sessionId,
                    serverUrl = auth.serverUrl,
                    baseOrder = maxOf(
                        snapshot.timeline.nextSeq,
                        projection.orderingItems.maxOfOrNull { it.orderSeq } ?: 0,
                    ),
                )
                val messages = mergeOptimistic(
                    sessionId = sessionId,
                    realMessages = projection.messages,
                    currentMessages = currentState?.messages.orEmpty(),
                    orderingItems = projection.orderingItems,
                    queue = currentState?.queue,
                )
                SessionDetailState(
                    planning = currentState?.planning,
                    queue = currentState?.queue,
                    meta = SessionMeta(
                        session = snapshot.session.toAgentSession(labels, devices.associateBy { it.id }),
                        serverTime = snapshot.serverTime,
                    ),
                    timeline = SessionTimelineState(
                        messages = messages,
                        orderingItems = projection.orderingItems,
                        nextSeq = snapshot.timeline.nextSeq,
                        hasMore = snapshot.timeline.hasMore,
                        eventCursor = snapshot.eventCursor,
                    ),
                    catalogs = currentState?.catalogs ?: RuntimeCatalogs(),
                    commands = currentState?.commands ?: RuntimeCommands(),
                    realtime = (currentState?.realtime ?: SessionRealtimeState()).copy(
                        cursor = snapshot.eventCursor,
                        recovering = false,
                        lastErrorMessage = null,
                    ),
                    initialized = true,
                    actionError = currentState?.actionError,
                    sending = currentState?.sending ?: messages.hasPendingOptimisticSend(),
                    interrupting = currentState?.interrupting ?: false,
                    selectionUpdating = currentState?.selectionUpdating ?: false,
                    commandExecuting = currentState?.commandExecuting ?: false,
                    respondingNoticeIds = currentState?.respondingNoticeIds.orEmpty(),
                )
            }.recoverCatching { error ->
                if (error is ApiException || error is CancellationException) throw error
                throw IllegalStateException(error.message ?: "Could not load messages.", error)
            }
        }
    }

    fun applyRealtimeEvent(
        current: SessionDetailState,
        event: RemoteSessionEventEnvelope,
        devices: List<AgentDevice>,
    ): SessionDetailState {
        val next = reduceRealtimeEvent(labels, current, event, devices)
        current.session?.id?.let { sessionId ->
            optimisticStore.replace(sessionId, next.messages.filter { it.optimistic })
            invalidateLiveDomainsForEvents(sessionId, listOf(event))
        }
        return next
    }

    fun applyRealtimeEvents(
        current: SessionDetailState,
        events: List<RemoteSessionEventEnvelope>,
        devices: List<AgentDevice>,
    ): SessionDetailState {
        val next = com.agentary.app.feature.sessiondetail.reduceRealtimeEvents(labels, current, events, devices)
        current.session?.id?.let { sessionId ->
            optimisticStore.replace(sessionId, next.messages.filter { it.optimistic })
            invalidateLiveDomainsForEvents(sessionId, events)
        }
        return next
    }

    private fun invalidateLiveDomainsForEvents(sessionId: String, events: List<RemoteSessionEventEnvelope>) {
        val scope = domainScope()
        for (event in events) {
            when (event.type) {
                "session.meta.updated" -> liveDomainCache.invalidate(scope, sessionId, LiveDomainNames.META)
                "runtime.state.updated" -> liveDomainCache.invalidate(scope, sessionId, LiveDomainNames.RUNTIME)
                "runtime.capability.updated" -> liveDomainCache.invalidate(scope, sessionId, LiveDomainNames.CAPABILITIES)
                "runtime.notice.updated", "runtime.notice.snapshot" ->
                    liveDomainCache.invalidate(scope, sessionId, LiveDomainNames.NOTICES)
                "runtime.usage.updated" -> liveDomainCache.invalidate(scope, sessionId, LiveDomainNames.USAGE)
                "planning.state.updated" -> liveDomainCache.invalidate(scope, sessionId, LiveDomainNames.PLANNING)
                "runtime.queue.updated" -> liveDomainCache.invalidate(scope, sessionId, LiveDomainNames.QUEUE)
            }
        }
    }

    /** Pure event reduction; callers run it off the main thread and apply on it. */
    fun reduceRealtimeEvents(
        current: SessionDetailState,
        events: List<RemoteSessionEventEnvelope>,
        devices: List<AgentDevice>,
    ): SessionDetailState = com.agentary.app.feature.sessiondetail.reduceRealtimeEvents(
        labels,
        current,
        events,
        devices,
    )

    /** Persists the optimistic rows of a state that was reduced off the main thread. */
    fun rememberOptimisticMessages(sessionId: String?, state: SessionDetailState) {
        sessionId?.let { optimisticStore.replace(it, state.messages.filter { it.optimistic }) }
    }

    fun mergeRuntimeLiveState(
        current: SessionDetailState,
        requestState: SessionDetailState,
        refreshed: SessionDetailState,
    ): SessionDetailState = reduceRuntimeLiveState(current, requestState, refreshed)

    fun mergeSnapshotWithLiveState(
        sessionId: String,
        snapshot: SessionDetailState,
        live: SessionDetailState,
        requestState: SessionDetailState,
        replaceHistory: Boolean = false,
    ): SessionDetailState {
        val next = reduceSnapshotWithLiveState(snapshot, live, requestState, replaceHistory).copy(
            // The history response cannot replace independently observed live facts.
            meta = if (live.liveMetaConfirmed) live.meta else snapshot.meta,
            runtime = live.runtime,
            capabilities = live.capabilities,
            notices = live.notices,
            liveMetaConfirmed = live.liveMetaConfirmed,
            liveNoticesConfirmed = live.liveNoticesConfirmed,
        )
        optimisticStore.replace(sessionId, next.messages.filter { it.optimistic })
        return next
    }

    suspend fun refreshDomains(
        sessionId: String,
        devices: List<AgentDevice>,
        current: SessionDetailState,
    ): SessionDetailState = withContext(Dispatchers.IO) {
        val auth = authSession()
        coroutineScope {
            val metaRequest = async {
                runCatching { sessionsApi.getSessionMeta(auth.serverUrl, auth.accessToken, sessionId) }
            }
            val timelineRequest = async {
                runCatching {
                    sessionsApi.getSessionTimelineChanges(
                        auth.serverUrl,
                        auth.accessToken,
                        sessionId,
                        afterSeq = current.timeline.nextSeq,
                        limit = TIMELINE_PAGE_LIMIT,
                    )
                }
            }
            val runtimeRequest = async {
                runCatching { sessionsApi.getSessionRuntimeState(auth.serverUrl, auth.accessToken, sessionId) }
            }
            val capabilitiesRequest = async {
                runCatching { sessionsApi.getSessionRuntimeCapabilities(auth.serverUrl, auth.accessToken, sessionId) }
            }
            val noticesRequest = async {
                runCatching { sessionsApi.getSessionRuntimeNotices(auth.serverUrl, auth.accessToken, sessionId) }
            }
            val usageRequest = async {
                runCatching { sessionsApi.getSessionRuntimeUsage(auth.serverUrl, auth.accessToken, sessionId) }
            }
            var next = current
            val domainScope = domainScope()
            liveDomainCache.useScope(domainScope)
            metaRequest.await().fold(
                onSuccess = { response ->
                    liveDomainCache.put(domainScope, sessionId, LiveDomainNames.META, response)
                    next = next.applyMetaObservation(
                        response.session.toAgentSession(labels, devices.associateBy { it.id }),
                        response.serverTime,
                    )
                },
                onFailure = { error ->
                    next = next.copy(
                        meta = next.meta.copy(isLoading = false, errorMessage = error.userMessage()),
                    )
                },
            )
            timelineRequest.await().fold(
                onSuccess = { page ->
                    val projection = mergeRemoteTimelineItems(
                        currentOrdering = next.timeline.orderingItems,
                        currentMessages = next.messages.filterNot { it.optimistic },
                        incoming = page.items,
                        replace = false,
                    )
                    next = next.copy(
                        timeline = next.timeline.copy(
                            messages = mergeOptimistic(
                                sessionId,
                                projection.messages,
                                next.messages,
                                projection.orderingItems,
                                queue = next.queue,
                            ),
                            orderingItems = projection.orderingItems,
                            nextSeq = max(next.timeline.nextSeq, page.nextSeq),
                            eventCursor = "seq:${max(next.timeline.nextSeq, page.nextSeq)}",
                            isLoading = false,
                            errorMessage = null,
                        ),
                    )
                },
                onFailure = { error ->
                    next = next.copy(
                        timeline = next.timeline.copy(isLoading = false, errorMessage = error.userMessage()),
                    )
                },
            )
            runtimeRequest.await().fold(
                onSuccess = { response ->
                    liveDomainCache.put(domainScope, sessionId, LiveDomainNames.RUNTIME, response)
                    val observed = response.state.toSessionRuntimeState(response.serverTime)
                    next = next.applyRuntimeObservation(observed)
                },
                onFailure = { error ->
                    next = next.copy(
                        runtime = next.runtime.copy(isLoading = false, errorMessage = error.userMessage()),
                    )
                },
            )
            capabilitiesRequest.await().fold(
                onSuccess = { response ->
                    liveDomainCache.put(domainScope, sessionId, LiveDomainNames.CAPABILITIES, response)
                    val observed = response.capabilitySet.toEffectiveCapabilities(
                        connectorId = response.connectorId,
                        serverTime = response.serverTime,
                    )
                    next = next.applyCapabilitiesObservation(observed)
                },
                onFailure = { error ->
                    next = next.copy(
                        capabilities = next.capabilities.afterReadFailure(error).copy(isLoading = false),
                    )
                },
            )
            noticesRequest.await().fold(
                onSuccess = { response ->
                    liveDomainCache.put(domainScope, sessionId, LiveDomainNames.NOTICES, response)
                    next = next.applyNoticeObservation(
                        incoming = response.notices,
                        serverTime = response.serverTime,
                        replace = true,
                    )
                },
                onFailure = { error ->
                    next = next.copy(
                        notices = next.notices.copy(isLoading = false, errorMessage = error.userMessage()),
                    )
                },
            )
            usageRequest.await().fold(
                onSuccess = { response ->
                    liveDomainCache.put(domainScope, sessionId, LiveDomainNames.USAGE, response)
                    next = next.copy(usage = response.usage?.toSessionUsageSnapshot(response.serverTime))
                },
                onFailure = { _ ->
                    // Usage is a live projection; a read failure keeps the last snapshot.
                },
            )
            next.copy(initialized = true)
        }
    }

    /** Each REST domain publishes as it completes; a slow Connector cannot delay other facts. */
    suspend fun observeRuntimeLiveDomains(
        sessionId: String,
        devices: List<AgentDevice>,
        requestState: SessionDetailState,
        onAccessRevoked: suspend (ApiException) -> Unit,
        publish: suspend ((SessionDetailState) -> SessionDetailState) -> Unit,
    ) = coroutineScope {
        val auth = authSession()
        suspend fun <T> observe(
            optional: Boolean = false,
            read: () -> T,
            failure: ((SessionDetailState, Exception) -> SessionDetailState)? = null,
            merge: (SessionDetailState, T) -> SessionDetailState,
        ) {
            val value = try {
                withContext(Dispatchers.IO) { read() }
            } catch (cancelled: CancellationException) {
                throw cancelled
            } catch (error: Exception) {
                if (error is ApiException && (error.statusCode == 403 || error.statusCode == 404 &&
                        (!optional || error.message.equals("session not found", ignoreCase = true)))
                ) onAccessRevoked(error)
                else if (failure != null) publish { failure(it, error) }
                return
            }
            publish { merge(it, value) }
        }
        val scope = domainScope()
        liveDomainCache.useScope(scope)
        // All live domains are launched together: each publishes as soon as its
        // own read returns, so a slow Connector RPC (runtime state/capabilities)
        // no longer holds back notices, usage, planning and queue. The HTTP
        // client's dispatcher has room for all of them in parallel.
        // A domain observed moments ago with no live event since is replayed
        // from memory instead of refetched on every quick reconnect.
        launch {
            observe(read = {
                liveDomainCache.meta(scope, sessionId)
                    ?: sessionsApi.getSessionMeta(auth.serverUrl, auth.accessToken, sessionId).also {
                        liveDomainCache.put(scope, sessionId, LiveDomainNames.META, it)
                    }
            }) { current, value ->
                val observed = value.session.toAgentSession(labels, devices.associateBy { it.id })
                val session = current.session
                if (session != null && session.updatedSeq > observed.updatedSeq) current
                else current.applyMetaObservation(observed, value.serverTime).copy(liveMetaConfirmed = true)
            }
        }
        launch {
            observe(read = {
                liveDomainCache.runtime(scope, sessionId)
                    ?: sessionsApi.getSessionRuntimeState(auth.serverUrl, auth.accessToken, sessionId).also {
                        liveDomainCache.put(scope, sessionId, LiveDomainNames.RUNTIME, it)
                    }
            }) { current, value ->
                current.applyRuntimeObservation(value.state.toSessionRuntimeState(value.serverTime))
            }
        }
        launch {
            observe(
                read = {
                    liveDomainCache.capabilities(scope, sessionId)
                        ?: sessionsApi.getSessionRuntimeCapabilities(auth.serverUrl, auth.accessToken, sessionId).also {
                            liveDomainCache.put(scope, sessionId, LiveDomainNames.CAPABILITIES, it)
                        }
                },
                failure = { current, error ->
                    if (current.capabilities !== requestState.capabilities) current else
                        current.copy(capabilities = current.capabilities.afterReadFailure(error))
                },
            ) { current, value ->
                if (current.capabilities !== requestState.capabilities && current.capabilities.isLoaded) current
                else current.applyCapabilitiesObservation(value.capabilitySet.toEffectiveCapabilities(value.connectorId, value.serverTime))
            }
        }
        // Projections that do not gate the composer.
        launch {
            observe(read = {
                liveDomainCache.notices(scope, sessionId)
                    ?: sessionsApi.getSessionRuntimeNotices(auth.serverUrl, auth.accessToken, sessionId).also {
                        liveDomainCache.put(scope, sessionId, LiveDomainNames.NOTICES, it)
                    }
            }) { current, value ->
                if (current.notices !== requestState.notices && current.notices.isLoaded) {
                    current.copy(liveNoticesConfirmed = true)
                } else {
                    current.applyNoticeObservation(value.notices, value.serverTime, replace = true)
                        .copy(liveNoticesConfirmed = true)
                }
            }
        }
        launch {
            observe(optional = true, read = {
                liveDomainCache.usage(scope, sessionId)
                    ?: sessionsApi.getSessionRuntimeUsage(auth.serverUrl, auth.accessToken, sessionId).also {
                        liveDomainCache.put(scope, sessionId, LiveDomainNames.USAGE, it)
                    }
            }) { current, value ->
                if (current.usage !== requestState.usage) current
                else current.copy(usage = value.usage?.toSessionUsageSnapshot(value.serverTime))
            }
        }
        launch {
            observe(optional = true, read = {
                liveDomainCache.planning(scope, sessionId)
                    ?: sessionsApi.planning(auth.serverUrl, auth.accessToken, sessionId).also {
                        liveDomainCache.put(scope, sessionId, LiveDomainNames.PLANNING, it)
                    }
            }) { current, value ->
                if (current.planning !== requestState.planning) current else current.copy(planning = value)
            }
        }
        launch {
            observe(optional = true, read = {
                liveDomainCache.queue(scope, sessionId)
                    ?: sessionsApi.getSessionQueue(auth.serverUrl, auth.accessToken, sessionId).also {
                        liveDomainCache.put(scope, sessionId, LiveDomainNames.QUEUE, it)
                    }
            }) { current, value ->
                applyQueueObservation(sessionId, current, value).also {
                    // applyQueueObservation invalidates the live cache because a
                    // local queue action changed it; a REST read is fresh again.
                    liveDomainCache.put(scope, sessionId, LiveDomainNames.QUEUE, value)
                }
            }
        }
    }

    suspend fun refreshRuntimeLiveDomains(
        sessionId: String,
        current: SessionDetailState,
    ): SessionDetailState = withContext(Dispatchers.IO) {
        // Failure is surfaced by the selection action; live facts still need refreshing.
        try { awaitSelectionWrite(sessionId) }
        catch (cancelled: kotlinx.coroutines.CancellationException) { throw cancelled }
        catch (_: Exception) { }
        val auth = authSession()
        coroutineScope {
            val runtimeRequest = async {
                runCatching { sessionsApi.getSessionRuntimeState(auth.serverUrl, auth.accessToken, sessionId) }
            }
            val capabilitiesRequest = async {
                runCatching { sessionsApi.getSessionRuntimeCapabilities(auth.serverUrl, auth.accessToken, sessionId) }
            }
            val noticesRequest = async {
                runCatching { sessionsApi.getSessionRuntimeNotices(auth.serverUrl, auth.accessToken, sessionId) }
            }
            val usageRequest = async {
                runCatching { sessionsApi.getSessionRuntimeUsage(auth.serverUrl, auth.accessToken, sessionId) }
            }
            val modelCatalogRequest = current.catalogs.model?.let {
                async {
                    runCatching {
                        sessionsApi.getSessionRuntimeModelCatalog(
                            auth.serverUrl,
                            auth.accessToken,
                            sessionId,
                        ).catalog
                    }
                }
            }
            // Planning projections are not replayed by event recovery.
            val planningRequest = async {
                runCatching { sessionsApi.planning(auth.serverUrl, auth.accessToken, sessionId) }
            }
            val permissionCatalogRequest = current.catalogs.permission?.let {
                async {
                    runCatching {
                        sessionsApi.getSessionRuntimePermissionCatalog(
                            auth.serverUrl,
                            auth.accessToken,
                            sessionId,
                        ).catalog
                    }
                }
            }
            var next = current
            val domainScope = domainScope()
            liveDomainCache.useScope(domainScope)
            planningRequest.await().fold(
                onSuccess = {
                    liveDomainCache.put(domainScope, sessionId, LiveDomainNames.PLANNING, it)
                    next = next.copy(planning = it)
                },
                onFailure = { error ->
                    if (error is kotlinx.coroutines.CancellationException ||
                        error is ApiException && error.statusCode in listOf(403, 404)) throw error
                    // Keep the readable cached plan on a transient failure.
                },
            )
            runtimeRequest.await().fold(
                onSuccess = { response ->
                    liveDomainCache.put(domainScope, sessionId, LiveDomainNames.RUNTIME, response)
                    next = next.applyRuntimeObservation(response.state.toSessionRuntimeState(response.serverTime))
                },
                onFailure = { error ->
                    if (error is kotlinx.coroutines.CancellationException ||
                        error is ApiException && error.statusCode in listOf(403, 404)) throw error
                    next = next.copy(runtime = next.runtime.copy(errorMessage = error.userMessage()))
                },
            )
            capabilitiesRequest.await().fold(
                onSuccess = { response ->
                    liveDomainCache.put(domainScope, sessionId, LiveDomainNames.CAPABILITIES, response)
                    next = next.applyCapabilitiesObservation(
                        response.capabilitySet.toEffectiveCapabilities(response.connectorId, response.serverTime),
                    )
                },
                onFailure = { error ->
                    if (error is kotlinx.coroutines.CancellationException ||
                        error is ApiException && error.statusCode in listOf(403, 404)) throw error
                    next = next.copy(capabilities = next.capabilities.afterReadFailure(error))
                },
            )
            noticesRequest.await().fold(
                onSuccess = { response ->
                    liveDomainCache.put(domainScope, sessionId, LiveDomainNames.NOTICES, response)
                    next = next.applyNoticeObservation(response.notices, response.serverTime, replace = true)
                },
                onFailure = { error ->
                    if (error is kotlinx.coroutines.CancellationException ||
                        error is ApiException && error.statusCode in listOf(403, 404)) throw error
                    next = next.copy(notices = next.notices.copy(errorMessage = error.userMessage()))
                },
            )
            usageRequest.await().fold(
                onSuccess = { response ->
                    liveDomainCache.put(domainScope, sessionId, LiveDomainNames.USAGE, response)
                    next = next.copy(usage = response.usage?.toSessionUsageSnapshot(response.serverTime))
                },
                onFailure = { error ->
                    if (error is kotlinx.coroutines.CancellationException ||
                        error is ApiException && error.statusCode in listOf(403, 404)) throw error
                    // Keep the last snapshot on a transient read failure.
                },
            )
            modelCatalogRequest?.await()?.fold(
                onSuccess = { catalog ->
                    if (next.catalogs.model?.let { catalog.revision >= it.revision } != false) {
                        next = next.copy(
                            catalogs = next.catalogs.copy(
                                model = catalog,
                                modelLoading = false,
                                modelStale = false,
                                modelErrorMessage = null,
                            ),
                        )
                    }
                },
                onFailure = { error ->
                    if (error is kotlinx.coroutines.CancellationException) throw error
                    next = next.copy(
                        catalogs = next.catalogs.copy(
                            modelLoading = false,
                            modelStale = next.catalogs.model != null,
                            modelErrorMessage = error.userMessage(),
                        ),
                    )
                },
            )
            permissionCatalogRequest?.await()?.fold(
                onSuccess = { catalog ->
                    if (next.catalogs.permission?.let { catalog.revision >= it.revision } != false) {
                        next = next.copy(
                            catalogs = next.catalogs.copy(
                                permission = catalog,
                                permissionLoading = false,
                                permissionStale = false,
                                permissionErrorMessage = null,
                            ),
                        )
                    }
                },
                onFailure = { error ->
                    if (error is kotlinx.coroutines.CancellationException) throw error
                    next = next.copy(
                        catalogs = next.catalogs.copy(
                            permissionLoading = false,
                            permissionStale = next.catalogs.permission != null,
                            permissionErrorMessage = error.userMessage(),
                        ),
                    )
                },
            )
            next
        }
    }

    suspend fun loadOlder(
        sessionId: String,
        beforeOrderSeq: Int,
    ): Result<SessionTimelineState> {
        return withContext(Dispatchers.IO) {
            runCatching {
                val auth = authSession()
                val page = sessionsApi.getSessionTimelineHistory(
                    serverUrl = auth.serverUrl,
                    authorizationToken = auth.accessToken,
                    sessionId = sessionId,
                    beforeOrderSeq = beforeOrderSeq,
                    limit = TIMELINE_PAGE_LIMIT,
                )
                val projection = mergeRemoteTimelineItems(
                    currentOrdering = emptyList(),
                    currentMessages = emptyList(),
                    incoming = page.items,
                    replace = true,
                )
                SessionTimelineState(
                    messages = projection.messages,
                    orderingItems = projection.orderingItems,
                    nextSeq = page.nextSeq,
                    hasMore = page.hasMore,
                )
            }.recoverCatching { error ->
                if (error is ApiException) throw error
                throw IllegalStateException(error.message ?: "Could not load older messages.", error)
            }
        }
    }

    suspend fun sendMessage(
        sessionId: String,
        content: String,
        clientMessageId: String,
        attachments: List<UploadFilePart> = emptyList(),
        uploadedAttachments: List<TimelineAttachment> = emptyList(),
        delivery: MessageDelivery = MessageDelivery.Send,
    ): Result<SendMessageResult> {
        return withContext(Dispatchers.IO) {
            runCatching {
                awaitSelectionWrite(sessionId)
                val auth = authSession()
                var uploaded: List<TimelineAttachment> = emptyList()
                try {
                    uploaded = if (uploadedAttachments.isNotEmpty()) {
                        uploadedAttachments
                    } else if (attachments.isEmpty()) {
                        emptyList()
                    } else {
                        attachmentTransfer.upload(auth.serverUrl, auth.accessToken, sessionId, attachments)
                    }
                    val refs = uploaded.map { it.toRemoteAttachmentRef() }
                    if (delivery == MessageDelivery.Steer) {
                        val response = sessionsApi.steerSession(
                            serverUrl = auth.serverUrl,
                            authorizationToken = auth.accessToken,
                            sessionId = sessionId,
                            content = content,
                            clientMessageId = clientMessageId,
                            attachments = refs,
                        )
                        // The turn may end just before the message reaches it.
                        if (!response.accepted) {
                            throw SteerRejected(response.rejectionMessage("Runtime rejected the message."))
                        }
                        completeOutboxMessage(auth.serverUrl, clientMessageId)
                        val scope = domainScope()
                        liveDomainCache.invalidate(scope, sessionId, LiveDomainNames.RUNTIME)
                        liveDomainCache.invalidate(scope, sessionId, LiveDomainNames.CAPABILITIES)
                        return@runCatching SendMessageResult(attachments = uploaded)
                    }
                    val response = sessionsApi.sendSessionMessage(
                        serverUrl = auth.serverUrl,
                        authorizationToken = auth.accessToken,
                        sessionId = sessionId,
                        content = content,
                        clientMessageId = clientMessageId,
                        attachments = refs,
                        queue = delivery.queueField,
                    )
                    if (!response.accepted) {
                        throw IllegalStateException(response.rejectionMessage("Runtime rejected the message."))
                    }
                    completeOutboxMessage(auth.serverUrl, clientMessageId)
                    val scope = domainScope()
                    liveDomainCache.invalidate(scope, sessionId, LiveDomainNames.RUNTIME)
                    liveDomainCache.invalidate(scope, sessionId, LiveDomainNames.CAPABILITIES)
                    SendMessageResult(
                        attachments = uploaded,
                        queued = response.delivery == "queued",
                        queue = response.queue,
                    )
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (error: Exception) {
                    if (enqueueTransientSendFailure(
                            sessionId = sessionId,
                            serverUrl = auth.serverUrl,
                            content = content,
                            clientMessageId = clientMessageId,
                            uploaded = uploaded,
                            pending = if (uploadedAttachments.isEmpty()) attachments else emptyList(),
                            delivery = delivery,
                            error = error,
                        )
                    ) {
                        SendMessageResult(attachments = uploaded, outboxQueued = true)
                    } else {
                        throw error
                    }
                }
            }
        }
    }

    private fun completeOutboxMessage(serverUrl: String, clientMessageId: String) {
        val store = outboxStore ?: return
        val scope = offlineAccountScope(serverUrl, sessionStore.readUserId()) ?: return
        store.completeByKey(scope, OutboxKind.Message, clientMessageId)
    }

    private fun enqueueTransientSendFailure(
        sessionId: String,
        serverUrl: String,
        content: String,
        clientMessageId: String,
        uploaded: List<TimelineAttachment>,
        delivery: MessageDelivery,
        error: Throwable,
        pending: List<com.agentary.app.api.UploadFilePart> = emptyList(),
    ): Boolean {
        val store = outboxStore ?: return false
        val scope = offlineAccountScope(serverUrl, sessionStore.readUserId()) ?: return false
        if ((error as? ApiException)?.isTransientOutboxFailure() != true) {
            store.completeByKey(scope, OutboxKind.Message, clientMessageId)
            return false
        }
        val pendingAttachments = pending.map { part ->
            val savedPath = outboxAttachmentFiles?.save(part) ?: return false
            com.agentary.app.feature.outbox.OutboxAttachment(
                fileId = "",
                name = part.name,
                mediaType = part.mediaType,
                size = part.uploadedSize.takeIf { it >= 0 } ?: part.declaredSize ?: 0L,
                sha256 = part.uploadedSha256,
                localPath = savedPath,
            )
        }
        val payload = OutboxPayloads.message(
            content = content,
            clientMessageId = clientMessageId,
            delivery = if (delivery == MessageDelivery.Steer) "steer" else "send",
            queue = delivery.queueField,
            attachments = uploaded.map { it.toOutboxAttachment() } + pendingAttachments,
        )
        return store.enqueue(scope, sessionId, OutboxKind.Message, clientMessageId, payload)?.also {
            OutboxScheduler.notifyChanged()
        } != null
    }

    private fun restoreOutboxOptimisticMessages(sessionId: String, serverUrl: String, baseOrder: Int) {
        val store = outboxStore ?: return
        val scope = offlineAccountScope(serverUrl, sessionStore.readUserId()) ?: return
        store.pending(scope, sessionId)
            .filter { it.kind == OutboxKind.Message }
            .forEachIndexed { index, action ->
                val content = runCatching {
                    JSONObject(action.payload).optString("content")
                }.getOrNull().orEmpty()
                if (content.isBlank()) return@forEachIndexed
                val payloadClientId = runCatching {
                    JSONObject(action.payload).optString("clientMessageId")
                }.getOrNull().orEmpty().ifBlank { action.idempotencyKey }
                val order = baseOrder + index + 1
                val message = TimelineMessage(
                    id = payloadClientId,
                    sourceItemId = payloadClientId,
                    author = MessageAuthor.User,
                    text = content,
                    attachments = OutboxPayloads.parseAttachments(action.payload).map { it.toTimelineAttachment() },
                    status = "pending",
                    badge = "Sending",
                    orderSeq = order,
                    updatedSeq = order,
                    clientMessageId = payloadClientId,
                    optimistic = true,
                    localOutboxWaiting = true,
                )
                optimisticStore.upsert(sessionId, message)
            }
    }

    suspend fun loadQueue(sessionId: String): Result<RemoteSessionQueueState> = queueAction { auth ->
        sessionsApi.getSessionQueue(auth.serverUrl, auth.accessToken, sessionId)
    }

    /**
     * Apply one queue projection and immediately drop local Outbox bubbles
     * that the Server has now accepted into its queue. The queue panel is the
     * single accepted-queue view; the local bubble never pretends to be sent.
     */
    fun applyQueueObservation(
        sessionId: String,
        current: SessionDetailState,
        observed: RemoteSessionQueueState?,
    ): SessionDetailState {
        liveDomainCache.invalidate(domainScope(), sessionId, LiveDomainNames.QUEUE)
        val next = current.copy(queue = mergeQueueState(current.queue, observed))
            .reconcileQueueAcceptedOutbox()
        optimisticStore.replace(sessionId, next.messages.filter { it.optimistic })
        return next
    }

    /** The parent's direct subagent conversations; a Server without the route hides the entry. */
    suspend fun loadSubagents(sessionId: String): Result<List<com.agentary.app.api.RemoteSession>> {
        return withContext(Dispatchers.IO) {
            runCatching {
                val auth = authSession()
                sessionsApi.subagents(auth.serverUrl, auth.accessToken, sessionId)
            }.onFailure { if (it is kotlinx.coroutines.CancellationException) throw it }
        }
    }

    suspend fun editQueueItem(sessionId: String, messageId: String, content: String) = queueAction { auth ->
        sessionsApi.updateSessionQueueItem(auth.serverUrl, auth.accessToken, sessionId, messageId, content)
    }

    suspend fun deleteQueueItem(sessionId: String, messageId: String) = queueAction { auth ->
        sessionsApi.deleteSessionQueueItem(auth.serverUrl, auth.accessToken, sessionId, messageId)
    }

    suspend fun retryQueueItem(sessionId: String, messageId: String) = queueAction { auth ->
        sessionsApi.retrySessionQueueItem(auth.serverUrl, auth.accessToken, sessionId, messageId)
    }

    suspend fun sendQueueItemNow(sessionId: String, messageId: String) = queueAction { auth ->
        sessionsApi.sendSessionQueueItemNow(auth.serverUrl, auth.accessToken, sessionId, messageId)
    }

    suspend fun resumeQueue(sessionId: String) = queueAction { auth ->
        sessionsApi.resumeSessionQueue(auth.serverUrl, auth.accessToken, sessionId)
    }

    suspend fun clearQueue(sessionId: String) = queueAction { auth ->
        sessionsApi.clearSessionQueue(auth.serverUrl, auth.accessToken, sessionId)
    }

    private suspend fun queueAction(
        action: (ApiAuth) -> RemoteSessionQueueState,
    ): Result<RemoteSessionQueueState> = withContext(Dispatchers.IO) {
        runCatching { action(authSession()) }.onFailure { if (it is kotlinx.coroutines.CancellationException) throw it }
    }

    suspend fun uploadAttachments(
        sessionId: String,
        attachments: List<UploadFilePart>,
    ): Result<List<TimelineAttachment>> {
        return withContext(Dispatchers.IO) {
            runCatching {
                val auth = authSession()
                attachmentTransfer.upload(auth.serverUrl, auth.accessToken, sessionId, attachments)
            }
        }
    }

    suspend fun uploadDraftAttachments(
        attachments: List<UploadFilePart>,
    ): Result<DraftAttachmentUpload> {
        return withContext(Dispatchers.IO) {
            runCatching {
                val auth = authSession()
                attachmentTransfer.uploadDraft(auth.serverUrl, auth.accessToken, attachments)
            }
        }
    }

    fun attachmentImageRequest(
        sessionId: String,
        attachment: TimelineAttachment,
    ): Result<AttachmentImageRequest> {
        return runCatching {
            val auth = authSession()
            attachmentTransfer.imageRequest(auth.serverUrl, auth.accessToken, sessionId, attachment)
        }
    }

    suspend fun downloadAttachment(
        sessionId: String,
        attachment: TimelineAttachment,
    ): Result<DownloadedAttachment> {
        return withContext(Dispatchers.IO) {
            runCatching {
                val auth = authSession()
                attachmentTransfer.download(auth.serverUrl, auth.accessToken, sessionId, attachment)
            }
        }
    }

    /** Returns true when a transient failure was durably queued (with its run target). */
    suspend fun interrupt(sessionId: String, observedRunId: String? = null): Result<Boolean> {
        return withContext(Dispatchers.IO) {
            runCatching {
                val auth = authSession()
                // Prefer a fresh read at action time. If only the read fails
                // transiently (offline), the last observed id is still safe:
                // the request is bound to it, expires in five minutes, and is
                // rejected by both Server and Connector if another run began.
                val runId = try {
                    sessionsApi.getSessionRuntimeState(
                        auth.serverUrl,
                        auth.accessToken,
                        sessionId,
                    ).state.runId?.takeIf { it.isNotBlank() }
                        ?: throw IllegalStateException("The current run is not confirmed; the stop request was not sent.")
                } catch (error: Exception) {
                    if (error is CancellationException) throw error
                    if ((error as? ApiException)?.isTransientOutboxFailure() != true) throw error
                    observedRunId?.takeIf { it.isNotBlank() }
                        ?: throw error
                }
                val response = try {
                    sessionsApi.interruptSession(
                        auth.serverUrl,
                        auth.accessToken,
                        sessionId,
                        expectedRunId = runId,
                    )
                } catch (error: Exception) {
                    if (error is CancellationException) throw error
                    val store = outboxStore
                    val scope = offlineAccountScope(auth.serverUrl, sessionStore.readUserId())
                    if (store != null && scope != null &&
                        (error as? ApiException)?.isTransientOutboxFailure() == true
                    ) {
                        val now = System.currentTimeMillis()
                        store.enqueue(
                            scope = scope,
                            sessionId = sessionId,
                            kind = OutboxKind.Interrupt,
                            idempotencyKey = "interrupt:$sessionId:$runId",
                            payload = OutboxPayloads.interrupt(runId),
                            createdAt = now,
                            expiresAt = now + OutboxStore.INTERRUPT_TTL_MILLIS,
                        )
                        OutboxScheduler.notifyChanged()
                        return@runCatching true
                    }
                    throw error
                }
                if (!response.accepted) {
                    if (response.rejectionCode == "run_mismatch") {
                        throw IllegalStateException("The task has already changed or finished; the stop request expired.")
                    }
                    throw IllegalStateException(response.rejectionMessage("Runtime rejected the interrupt."))
                }
                val scope = domainScope()
                liveDomainCache.invalidate(scope, sessionId, LiveDomainNames.RUNTIME)
                liveDomainCache.invalidate(scope, sessionId, LiveDomainNames.CAPABILITIES)
                false
            }
        }
    }

    suspend fun loadSessionModelCatalog(sessionId: String): Result<RemoteRuntimeModelCatalog> {
        return withContext(Dispatchers.IO) {
            runCatching {
                val auth = authSession()
                sessionsApi.getSessionRuntimeModelCatalog(
                    auth.serverUrl,
                    auth.accessToken,
                    sessionId,
                ).catalog
            }
        }
    }

    suspend fun loadSessionPermissionCatalog(sessionId: String): Result<RemoteRuntimePermissionCatalog> {
        return withContext(Dispatchers.IO) {
            runCatching {
                val auth = authSession()
                sessionsApi.getSessionRuntimePermissionCatalog(
                    auth.serverUrl,
                    auth.accessToken,
                    sessionId,
                ).catalog
            }
        }
    }

    suspend fun updateSelections(
        sessionId: String,
        selections: Map<String, String?>,
    ): Result<SessionRuntimeState?> {
        val auth = authSession()
        val write = synchronized(selectionWrites) {
            val previous = selectionWrites[sessionId]
            selectionScope.async {
                previous?.await()
                runCatching {
                    val response = sessionsApi.patchSessionRuntimeSelections(
                        auth.serverUrl, auth.accessToken, sessionId, selections,
                    )
                    if (!response.ok) throw IllegalStateException("Runtime rejected the selection update.")
                    val scope = domainScope()
                    liveDomainCache.invalidate(scope, sessionId, LiveDomainNames.RUNTIME)
                    liveDomainCache.invalidate(scope, sessionId, LiveDomainNames.CAPABILITIES)
                    response.state?.toSessionRuntimeState(response.serverTime)
                }
            }.also { selectionWrites[sessionId] = it }
        }
        write.invokeOnCompletion {
            synchronized(selectionWrites) {
                if (selectionWrites[sessionId] === write) selectionWrites.remove(sessionId)
            }
        }
        return write.await()
    }

    suspend fun loadCommands(sessionId: String): Result<List<RuntimeCommand>> {
        return withContext(Dispatchers.IO) {
            runCatching {
                val auth = authSession()
                sessionsApi.getSessionRuntimeCommands(
                    auth.serverUrl,
                    auth.accessToken,
                    sessionId,
                ).commands.map { it.toRuntimeCommand() }
            }
        }
    }

    suspend fun executeCommand(
        sessionId: String,
        request: RuntimeCommandRequest,
    ): RuntimeCommandOutcome {
        return withContext(Dispatchers.IO) {
            runCatching {
                awaitSelectionWrite(sessionId)
                val auth = authSession()
                val response = sessionsApi.executeSessionRuntimeCommand(
                    auth.serverUrl,
                    auth.accessToken,
                    sessionId,
                    request.command,
                    request.args,
                    request.raw,
                )
                RuntimeCommandOutcome.fromResponse(
                    ok = response.ok,
                    code = response.code,
                    message = response.message,
                    result = (response.result as? JSONObject).toMap(),
                )
            }.getOrElse(RuntimeCommandOutcome::fromTransportFailure)
        }
    }

    suspend fun respondNotice(
        sessionId: String,
        noticeId: String,
        actionId: String,
        input: Map<String, Any?>?,
    ): Result<Unit> {
        return withContext(Dispatchers.IO) {
            runCatching {
                val auth = authSession()
                val response = sessionsApi.respondRuntimeNotice(
                    auth.serverUrl,
                    auth.accessToken,
                    sessionId,
                    noticeId,
                    actionId,
                    input,
                )
                if (!response.accepted) {
                    throw RuntimeNoticeResponseException(
                        code = response.rejectionCode,
                        message = response.rejectionMessage("Runtime rejected the response."),
                    )
                }
                val scope = offlineAccountScope(auth.serverUrl, sessionStore.readUserId())
                if (scope != null) {
                    outboxStore?.completeByKey(scope, OutboxKind.NoticeResponse, noticeResponseKey(noticeId, actionId))
                }
                liveDomainCache.invalidate(domainScope(), sessionId, LiveDomainNames.NOTICES)
                Unit
            }
        }
    }

    fun applyOlder(
        sessionId: String,
        current: SessionDetailState,
        older: SessionTimelineState,
        expectedHistoryGeneration: Long,
    ): SessionDetailState {
        if (current.timeline.historyGeneration != expectedHistoryGeneration) return current
        val orderingItems = mergeTimelineOrderingItems(
            current.timeline.orderingItems,
            older.orderingItems,
        )
        val realMessages = mergeTimelineMessages(
            current = current.messages.filterNot { it.optimistic },
            incoming = older.messages,
            orderingItems = orderingItems,
        )
        val messages = mergeOptimistic(
            sessionId = sessionId,
            realMessages = realMessages,
            currentMessages = current.messages,
            orderingItems = orderingItems,
            queue = current.queue,
        )
        return current.copy(
            timeline = current.timeline.copy(
                messages = messages,
                orderingItems = orderingItems,
                nextSeq = max(current.nextSeq, older.nextSeq),
                hasMore = older.hasMore,
                loadingOlder = false,
                historyErrorMessage = null,
            ),
        )
    }

    fun addOptimisticMessage(
        sessionId: String,
        state: SessionDetailState,
        text: String,
        clientMessageId: String,
        attachments: List<TimelineAttachment> = emptyList(),
    ): SessionDetailState {
        val lastOrderSeq = maxOf(
            state.timeline.orderingItems.maxOfOrNull { it.orderSeq } ?: 0,
            state.messages.maxOfOrNull { it.orderSeq } ?: 0,
        )
        val optimisticOrderSeq = maxOf(lastOrderSeq + 1, state.nextSeq + 1)
        val message = TimelineMessage(
            id = clientMessageId,
            sourceItemId = clientMessageId,
            author = MessageAuthor.User,
            text = text,
            attachments = attachments,
            status = "pending",
            badge = "Sending",
            orderSeq = optimisticOrderSeq,
            updatedSeq = optimisticOrderSeq,
            clientMessageId = clientMessageId,
            optimistic = true,
        )
        optimisticStore.upsert(sessionId, message)
        return state.copy(
            timeline = state.timeline.copy(
                messages = mergeOptimistic(
                    sessionId = sessionId,
                    realMessages = state.messages,
                    currentMessages = state.messages + message,
                    orderingItems = state.timeline.orderingItems,
                    queue = state.queue,
                ),
            ),
            sending = true,
            actionError = null,
        )
    }

    fun markOptimisticMessage(
        sessionId: String,
        state: SessionDetailState,
        clientMessageId: String,
        status: String,
        attachments: List<TimelineAttachment> = emptyList(),
        errorMessage: String? = null,
        localOutboxWaiting: Boolean = false,
    ): SessionDetailState {
        val updatedMessages = state.messages.map { message ->
            if (message.id == clientMessageId && message.optimistic) {
                message.copy(
                    status = status,
                    badge = status.statusLabel(),
                    attachments = attachments.ifEmpty { message.attachments },
                    errorMessage = errorMessage,
                    localOutboxWaiting = localOutboxWaiting && status == "pending",
                )
            } else {
                message
            }
        }
        optimisticStore.replace(
            sessionId = sessionId,
            messages = updatedMessages.filter { it.optimistic },
        )
        return state.copy(
            timeline = state.timeline.copy(
                messages = mergeOptimistic(
                    sessionId = sessionId,
                    realMessages = state.messages,
                    currentMessages = updatedMessages,
                    orderingItems = state.timeline.orderingItems,
                    queue = state.queue,
                ),
            ),
            sending = status == "pending",
            actionError = if (status == "failed") state.actionError else null,
        )
    }

    /**
     * Deletes a send that failed on this device. Messages the Server has accepted
     * stay; if the Server did receive this one after all, its echo still appears.
     */
    fun discardFailedMessage(
        sessionId: String,
        state: SessionDetailState,
        messageId: String,
    ): SessionDetailState {
        if (state.messages.none { it.id == messageId && it.isFailedLocalSend }) return state
        optimisticStore.discard(sessionId, messageId)
        return state.copy(
            timeline = state.timeline.copy(
                messages = state.messages.filterNot { it.id == messageId && it.isFailedLocalSend },
            ),
        )
    }

    fun hasServerEcho(state: SessionDetailState, clientMessageId: String): Boolean {
        return state.messages.any { message ->
            !message.optimistic && message.matchesClientMessage(clientMessageId)
        }
    }

    fun optimisticMessages(sessionId: String): List<TimelineMessage> = optimisticStore.read(sessionId)

    fun bindOptimisticSession(localSessionId: String, sessionId: String) {
        optimisticStore.move(localSessionId, sessionId)
    }

    private fun authSession(): ApiAuth {
        val serverUrl = sessionStore.readServerUrl()
        val accessToken = sessionStore.readAccessToken()
        if (serverUrl.isBlank() || accessToken.isBlank()) {
            throw IllegalStateException("Sign in again to load this session.")
        }
        return ApiAuth(serverUrl = serverUrl, accessToken = accessToken)
    }

    private fun Throwable.userMessage(): String {
        return message ?: "Could not refresh this session."
    }

    // As on Web, a failed background read keeps loaded facts rather than
    // disabling the composer; the error only shows before any have loaded.
    private fun EffectiveCapabilities.afterReadFailure(error: Throwable): EffectiveCapabilities =
        if (isLoaded) this else copy(errorMessage = error.userMessage())

    private fun mergeOptimistic(
        sessionId: String,
        realMessages: List<TimelineMessage>,
        currentMessages: List<TimelineMessage>,
        orderingItems: List<TimelineOrderingItem>,
        queue: RemoteSessionQueueState? = null,
    ): List<TimelineMessage> {
        val merged = mergeOptimisticTimelineMessages(
            realMessages = realMessages,
            // A read that began before a failed send was deleted still lists it.
            currentMessages = currentMessages.filterNot { it.optimistic && optimisticStore.isDiscarded(sessionId, it.id) },
            storedMessages = optimisticStore.read(sessionId),
            orderingItems = orderingItems,
        )
        optimisticStore.replace(sessionId, merged.pending.withoutLocalWaitingInServerQueue(queue))
        return merged.messages.withoutLocalWaitingInServerQueue(queue)
    }

    private data class ApiAuth(
        val serverUrl: String,
        val accessToken: String,
    )

}

internal class RuntimeNoticeResponseException(
    val code: String?,
    message: String,
) : IllegalStateException(message)

data class SendMessageResult(
    val attachments: List<TimelineAttachment>,
    /** The Server kept the message in the session queue instead of sending it. */
    val queued: Boolean = false,
    val queue: RemoteSessionQueueState? = null,
    /** The network failed; the message is persisted in the durable outbox and will be retried. */
    val outboxQueued: Boolean = false,
)

/** The running turn declined the message, usually because it had just ended. */
class SteerRejected(message: String?) : IllegalStateException(message)

