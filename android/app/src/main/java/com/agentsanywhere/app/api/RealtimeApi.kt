package com.agentsanywhere.app.api

import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONObject
import java.util.concurrent.TimeUnit

interface RealtimeTransport {
    fun createDashboardTicket(serverUrl: String, authorizationToken: String, clientId: String): RemoteWsTicket
    fun createSessionTicket(
        serverUrl: String,
        authorizationToken: String,
        clientId: String,
        sessionId: String,
    ): RemoteWsTicket
    fun dashboardWebSocketUrl(serverUrl: String, ticket: String): String
    fun dashboardDeltaWebSocketUrl(serverUrl: String, ticket: String): String = dashboardWebSocketUrl(serverUrl, ticket)
    fun sessionWebSocketUrl(serverUrl: String, sessionId: String, ticket: String): String
    fun recoverSessionEvents(
        serverUrl: String,
        authorizationToken: String,
        sessionId: String,
        after: String,
    ): RemoteEventRecoveryResponse
    fun parseDashboardMessage(text: String): RemoteDashboardSnapshot?
    fun parseDashboardFrame(text: String): RemoteDashboardFrame? =
        parseDashboardMessage(text)?.let { RemoteDashboardFrame.Snapshot(it, revision = null) }
    fun parseSessionMessage(text: String): RemoteSessionEventEnvelope?
    fun openWebSocket(url: String, listener: WebSocketListener): WebSocket
    /** Whether the server supports the multiplexed v3 control socket. */
    val supportsRealtimeV3: Boolean get() = false
    fun createControlTicket(serverUrl: String, authorizationToken: String, clientId: String): RemoteWsTicket =
        throw UnsupportedOperationException("realtime v3 is not available")
    fun controlWebSocketUrl(serverUrl: String, ticket: String, clientId: String): String =
        throw UnsupportedOperationException("realtime v3 is not available")
    fun parseRealtimeFrame(text: String): RemoteRealtimeFrame? = null
}

class RealtimeApi(
    private val client: ApiClient = ApiClient(),
    private val sessionsApi: SessionsApi = SessionsApi(client),
    private val devicesApi: DevicesApi = DevicesApi(client),
    private val socketClient: OkHttpClient = DEFAULT_SOCKET_CLIENT,
) : RealtimeTransport {
    override fun createDashboardTicket(
        serverUrl: String,
        authorizationToken: String,
        clientId: String,
    ): RemoteWsTicket = createTicket(
        serverUrl = serverUrl,
        authorizationToken = authorizationToken,
        clientId = clientId,
        scope = JSONObject().put("dashboard", true),
    )

    override fun createSessionTicket(
        serverUrl: String,
        authorizationToken: String,
        clientId: String,
        sessionId: String,
    ): RemoteWsTicket = createTicket(
        serverUrl = serverUrl,
        authorizationToken = authorizationToken,
        clientId = clientId,
        scope = JSONObject().put("sessionId", sessionId),
    )

    override fun dashboardWebSocketUrl(serverUrl: String, ticket: String): String = webSocketApiUrl(
        serverUrl,
        "/dashboard/ws?ticket=${ticket.urlEncode()}",
    )

    override fun dashboardDeltaWebSocketUrl(serverUrl: String, ticket: String): String =
        dashboardWebSocketUrl(serverUrl, ticket) + "&mode=$DASHBOARD_DELTA_PROTOCOL"

    override fun sessionWebSocketUrl(serverUrl: String, sessionId: String, ticket: String): String = webSocketApiUrl(
        serverUrl,
        "/sessions/${sessionId.urlEncode()}/ws?ticket=${ticket.urlEncode()}",
    )

    override val supportsRealtimeV3: Boolean = true

    override fun createControlTicket(
        serverUrl: String,
        authorizationToken: String,
        clientId: String,
    ): RemoteWsTicket = createTicket(
        serverUrl = serverUrl,
        authorizationToken = authorizationToken,
        clientId = clientId,
        scope = JSONObject().put("control", true),
    )

    override fun controlWebSocketUrl(serverUrl: String, ticket: String, clientId: String): String =
        webSocketApiUrl(
            serverUrl,
            "/realtime/v3?ticket=${ticket.urlEncode()}&clientId=${clientId.urlEncode()}",
        )

    override fun parseRealtimeFrame(text: String): RemoteRealtimeFrame? {
        val message = runCatching { JSONObject(text) }.getOrNull() ?: return null
        return when (message.optString("type")) {
            "realtime.ready" -> RemoteRealtimeFrame.Ready
            "keepalive", "pong" -> RemoteRealtimeFrame.Keepalive
            "snapshot", "delta" -> {
                val payload = message.optJSONObject("payload") ?: return null
                val frame = parseDashboardFrame(payload.toString()) ?: return null
                RemoteRealtimeFrame.Dashboard(frame)
            }
            "event" -> {
                val channel = message.optString("channel")
                val sessionId = channel.removePrefix("session:")
                val payload = message.optJSONObject("payload") ?: return null
                val event = parseSessionMessage(payload.toString()) ?: return null
                RemoteRealtimeFrame.SessionEvent(sessionId, event)
            }
            "error" -> {
                val payload = message.optJSONObject("payload")
                RemoteRealtimeFrame.ChannelError(
                    channel = message.optNullableString("channel"),
                    code = payload?.optString("code")?.takeIf { it.isNotBlank() } ?: "channel_error",
                    message = payload?.optString("message")?.takeIf { it.isNotBlank() } ?: "channel error",
                )
            }
            else -> null
        }
    }

    override fun recoverSessionEvents(
        serverUrl: String,
        authorizationToken: String,
        sessionId: String,
        after: String,
    ): RemoteEventRecoveryResponse {
        val response = client.getJson(
            serverUrl = serverUrl,
            path = "/sessions/${sessionId.urlEncode()}/events?after=${after.urlEncode()}",
            authorizationToken = authorizationToken,
        )
        return RemoteEventRecoveryResponse(
            events = response.optJSONArray("events").toObjectList { sessionsApi.parseSessionEvent(this) },
            nextCursor = response.optString("nextCursor", after),
            snapshotRequired = response.optBoolean("snapshotRequired", false),
            serverTime = response.optNullableString("serverTime"),
        )
    }

    override fun parseDashboardMessage(text: String): RemoteDashboardSnapshot? =
        (parseDashboardFrame(text) as? RemoteDashboardFrame.Snapshot)?.inventory

    override fun parseDashboardFrame(text: String): RemoteDashboardFrame? = runCatching {
        val message = JSONObject(text)
        if (message.optString("type") == "keepalive") return RemoteDashboardFrame.Keepalive
        val revision = if (!message.has("dashboardProtocol") && !message.has("revision")) {
            null
        } else {
            require(message.get("dashboardProtocol") == DASHBOARD_DELTA_PROTOCOL)
            val rawRevision = message.get("revision")
            require(rawRevision is Int || rawRevision is Long)
            (rawRevision as Number).toLong().also { require(it > 0L) }
        }
        when (message.optString("type")) {
            "dashboard.snapshot" -> {
                val sessionPages = message.getJSONObject("sessionPages")
                val sessions = if (revision != null) {
                    message.getJSONArray("sessions").let { array ->
                        List(array.length()) { i -> sessionsApi.parseSession(array.getJSONObject(i)) }
                    }
                } else {
                    message.optJSONArray("sessions").toObjectList { sessionsApi.parseSession(this) }
                }
                if (revision != null) require(sessions.map { it.id }.toSet().size == sessions.size)
                RemoteDashboardFrame.Snapshot(
                    inventory = RemoteDashboardSnapshot(
                        devices = message.getJSONArray("connectors").toObjectList { devicesApi.parseDevice(this) },
                        projects = message.getJSONArray("projects").toObjectList { sessionsApi.parseProject(this) },
                        sessions = sessions,
                        activePage = sessionPages.getJSONObject("active").toRemoteSessionPageInfo(),
                        archivedPage = sessionPages.getJSONObject("archived").toRemoteSessionPageInfo(),
                        serverTime = message.optNullableString("serverTime"),
                        runtimes = message.optJSONArray("runtimes").toObjectList {
                            runCatching { devicesApi.parseDeviceRuntime(this) }.getOrNull()
                        }.filterNotNull(),
                    ),
                    revision = revision,
                )
            }
            "dashboard.delta" -> {
                requireNotNull(revision)
                val upsert = message.getJSONArray("sessionsUpsert")
                val remove = message.getJSONArray("sessionIdsRemoved")
                require(upsert.length() <= 64 && remove.length() <= 64 && upsert.length() + remove.length() in 1..64)
                val sessions = List(upsert.length()) { i -> sessionsApi.parseSession(upsert.getJSONObject(i)) }
                val removedIds = List(remove.length()) { i ->
                    (remove.get(i) as String).also { require(it.isNotBlank()) }
                }.toSet()
                val upsertIds = sessions.map { it.id }.toSet()
                require(upsertIds.size == sessions.size && removedIds.size == remove.length())
                require(upsertIds.none { it.isBlank() || it in removedIds })
                RemoteDashboardFrame.Delta(revision, sessions, removedIds, message.optNullableString("serverTime"))
            }
            else -> null
        }
    }.getOrNull()

    override fun parseSessionMessage(text: String): RemoteSessionEventEnvelope? {
        val message = runCatching { JSONObject(text) }.getOrNull() ?: return null
        if (message.optString("type") == "keepalive") return null
        return runCatching { sessionsApi.parseSessionEvent(message) }.getOrNull()
    }

    override fun openWebSocket(url: String, listener: WebSocketListener): WebSocket {
        return socketClient.newWebSocket(Request.Builder().url(url).build(), listener)
    }

    private fun createTicket(
        serverUrl: String,
        authorizationToken: String,
        clientId: String,
        scope: JSONObject,
    ): RemoteWsTicket {
        val response = client.postJson(
            serverUrl = serverUrl,
            path = "/ws-ticket",
            body = JSONObject().put("clientId", clientId).put("scope", scope),
            authorizationToken = authorizationToken,
        )
        return RemoteWsTicket(
            ticket = response.getString("ticket"),
            expiresAt = response.getString("expiresAt"),
            serverTime = response.getString("serverTime"),
        )
    }

    private companion object {
        val DEFAULT_SOCKET_CLIENT: OkHttpClient = OkHttpClient.Builder()
            .connectTimeout(15, TimeUnit.SECONDS)
            .readTimeout(0, TimeUnit.MILLISECONDS)
            .pingInterval(20, TimeUnit.SECONDS)
            .build()
    }
}

private fun JSONObject.toRemoteSessionPageInfo(): RemoteSessionPageInfo = RemoteSessionPageInfo(
    hasMore = optBoolean("hasMore", false),
    nextCursor = optNullableString("nextCursor"),
)
