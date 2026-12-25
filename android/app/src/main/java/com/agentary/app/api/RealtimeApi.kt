package com.agentary.app.api

import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import org.json.JSONObject
import java.util.concurrent.TimeUnit

interface RealtimeTransport {
    fun createControlTicket(serverUrl: String, authorizationToken: String, clientId: String): RemoteWsTicket
    fun controlWebSocketUrl(serverUrl: String, ticket: String, clientId: String): String
    fun openWebSocket(url: String, listener: WebSocketListener): WebSocket
    fun parseRealtimeFrame(text: String): RemoteRealtimeFrame?
}

class RealtimeApi(
    private val client: ApiClient = ApiClient(),
    private val sessionsApi: SessionsApi = SessionsApi(client),
    private val devicesApi: DevicesApi = DevicesApi(client),
    private val socketClient: OkHttpClient = DEFAULT_SOCKET_CLIENT,
) : RealtimeTransport {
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
                val frame = parseDashboardFrameObject(payload) ?: return null
                RemoteRealtimeFrame.Dashboard(frame)
            }
            "event" -> {
                val channel = message.optString("channel")
                if (!channel.startsWith("session:")) return null
                val sessionId = channel.removePrefix("session:")
                val payload = message.optJSONObject("payload") ?: return null
                val event = runCatching { sessionsApi.parseSessionEvent(payload) }.getOrNull() ?: return null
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

    /** HTTP compensation endpoint (`GET /sessions/{id}/events?after=`). */
    fun recoverSessionEvents(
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

    /** Parse a dashboard snapshot/delta frame; only the v3 delta-v1 protocol is accepted. */
    fun parseDashboardFrame(text: String): RemoteDashboardFrame? =
        runCatching { JSONObject(text) }.getOrNull()?.let(::parseDashboardFrameObject)

    /** Parse an already-decoded frame object; v3 payloads must not round-trip through a string. */
    private fun parseDashboardFrameObject(message: JSONObject): RemoteDashboardFrame? = runCatching {
        if (message.optString("type") == "keepalive") return RemoteDashboardFrame.Keepalive
        require(message.get("dashboardProtocol") == DASHBOARD_DELTA_PROTOCOL)
        val rawRevision = message.get("revision")
        require(rawRevision is Int || rawRevision is Long)
        val revision = (rawRevision as Number).toLong()
        require(revision > 0L)
        when (message.optString("type")) {
            "dashboard.snapshot" -> {
                val sessionPages = message.getJSONObject("sessionPages")
                val sessions = message.getJSONArray("sessions").let { array ->
                    List(array.length()) { i -> sessionsApi.parseSession(array.getJSONObject(i)) }
                }
                require(sessions.map { it.id }.toSet().size == sessions.size)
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
                val upsert = message.getJSONArray("sessionsUpsert")
                val remove = message.getJSONArray("sessionIdsRemoved")
                // A hidden subagent can legitimately produce an empty delta;
                // the revision still advances and must be applied.
                require(upsert.length() <= 64 && remove.length() <= 64 && upsert.length() + remove.length() <= 64)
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
