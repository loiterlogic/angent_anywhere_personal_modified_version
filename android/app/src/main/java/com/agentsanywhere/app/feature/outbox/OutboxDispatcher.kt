package com.agentsanywhere.app.feature.outbox

import com.agentsanywhere.app.api.ApiException
import com.agentsanywhere.app.api.RemoteAttachmentRef
import com.agentsanywhere.app.api.RemoteRpcResponse
import com.agentsanywhere.app.api.SessionsApi
import com.agentsanywhere.app.api.UploadFilePart
import com.agentsanywhere.app.feature.auth.AuthSessionReader
import com.agentsanywhere.app.feature.cache.offlineAccountScope
import kotlinx.coroutines.CancellationException
import org.json.JSONObject

/** Transport seam so outbox policy is testable without HTTP. */
interface OutboxTransport {
    suspend fun sendMessage(
        serverUrl: String,
        token: String,
        sessionId: String,
        content: String,
        clientMessageId: String,
        attachments: List<OutboxAttachment>,
        delivery: String,
        queue: String?,
    ): RemoteRpcResponse

    suspend fun respondNotice(
        serverUrl: String,
        token: String,
        sessionId: String,
        noticeId: String,
        actionId: String,
        input: Map<String, Any?>?,
    ): RemoteRpcResponse

    suspend fun interruptSession(
        serverUrl: String,
        token: String,
        sessionId: String,
    ): RemoteRpcResponse = RemoteRpcResponse(ok = true, errorCode = null, errorMessage = null)

    suspend fun uploadPendingAttachments(
        serverUrl: String,
        token: String,
        sessionId: String,
        attachments: List<OutboxAttachment>,
    ): List<OutboxAttachment> = attachments
}

class SessionsOutboxTransport(private val api: SessionsApi = SessionsApi()) : OutboxTransport {
    override suspend fun sendMessage(
        serverUrl: String,
        token: String,
        sessionId: String,
        content: String,
        clientMessageId: String,
        attachments: List<OutboxAttachment>,
        delivery: String,
        queue: String?,
    ): RemoteRpcResponse {
        val refs = attachments.map { RemoteAttachmentRef(it.fileId) }
        return if (delivery == "steer") {
            api.steerSession(
                serverUrl = serverUrl,
                authorizationToken = token,
                sessionId = sessionId,
                content = content,
                clientMessageId = clientMessageId,
                attachments = refs,
            )
        } else {
            api.sendSessionMessage(
                serverUrl = serverUrl,
                authorizationToken = token,
                sessionId = sessionId,
                content = content,
                clientMessageId = clientMessageId,
                attachments = refs,
                queue = queue,
            )
        }
    }

    override suspend fun respondNotice(
        serverUrl: String,
        token: String,
        sessionId: String,
        noticeId: String,
        actionId: String,
        input: Map<String, Any?>?,
    ): RemoteRpcResponse = api.respondRuntimeNotice(
        serverUrl = serverUrl,
        authorizationToken = token,
        sessionId = sessionId,
        noticeId = noticeId,
        actionId = actionId,
        input = input,
    )

    override suspend fun interruptSession(
        serverUrl: String,
        token: String,
        sessionId: String,
    ): RemoteRpcResponse = api.interruptSession(serverUrl, token, sessionId)

    override suspend fun uploadPendingAttachments(
        serverUrl: String,
        token: String,
        sessionId: String,
        attachments: List<OutboxAttachment>,
    ): List<OutboxAttachment> {
        val pending = attachments.filter { it.dataBase64 != null }
        if (pending.isEmpty()) return attachments
        val parts = pending.map { item ->
            val data = item.dataBase64 ?: error("pending attachment lost its bytes")
            UploadFilePart(
                name = item.name,
                mediaType = item.mediaType,
                bytes = java.util.Base64.getDecoder().decode(data),
            )
        }
        val uploaded = api.uploadSessionAttachments(serverUrl, token, sessionId, parts)
            .associateBy { it.name }
        return attachments.map { item ->
            if (item.dataBase64 == null) {
                item
            } else {
                val remote = uploaded[item.name]
                if (remote == null) item else OutboxAttachment(
                    fileId = remote.fileId,
                    name = remote.name,
                    mediaType = remote.mediaType,
                    size = remote.size,
                    sha256 = remote.sha256,
                )
            }
        }
    }
}

data class OutboxFlushSummary(
    val completed: Int = 0,
    val retried: Int = 0,
    val failed: Int = 0,
    val stopped: Boolean = false,
)

/**
 * Drains the durable outbox for the signed-in account. A network or 5xx
 * failure keeps the same idempotency key queued; a rejected request is marked
 * failed instead of retried forever.
 */
class OutboxDispatcher(
    private val store: OutboxStore,
    private val transport: OutboxTransport,
    private val sessionStore: AuthSessionReader,
    private val clock: () -> Long = { System.currentTimeMillis() },
    private val leaseMillis: Long = OutboxStore.DEFAULT_LEASE_MILLIS,
) {
    fun currentScope(): String? = offlineAccountScope(sessionStore.readServerUrl(), sessionStore.readUserId())

    suspend fun flushCurrentAccount(limit: Int = 20): OutboxFlushSummary? {
        val scope = currentScope() ?: return null
        return flush(scope, limit)
    }

    suspend fun flush(scope: String, limit: Int = 20): OutboxFlushSummary {
        var completed = 0
        var retried = 0
        var failed = 0
        var processed = 0
        while (processed < limit) {
            val serverUrl = sessionStore.readServerUrl()
            val token = sessionStore.readAccessToken()
            if (serverUrl.isBlank() || token.isBlank()) {
                return OutboxFlushSummary(completed, retried, failed, stopped = true)
            }
            val action = store.claimDue(scope, clock(), leaseMillis, 1).firstOrNull()
                ?: return OutboxFlushSummary(completed, retried, failed)
            processed++
            if (store.isRevoked(scope, action.sessionId)) {
                store.complete(action.id)
                completed++
                continue
            }
            when (dispatch(action, serverUrl, token)) {
                OutboxOutcome.Completed -> completed++
                OutboxOutcome.Retry -> retried++
                OutboxOutcome.Failed -> failed++
                OutboxOutcome.Missing -> Unit
            }
        }
        return OutboxFlushSummary(completed, retried, failed)
    }

    private suspend fun dispatch(
        action: OutboxAction,
        serverUrl: String,
        token: String,
    ): OutboxOutcome {
        return try {
            val payload = JSONObject(action.payload)
            val response = when (action.kind) {
                OutboxKind.Message -> {
                    val attachments = transport.uploadPendingAttachments(
                        serverUrl = serverUrl,
                        token = token,
                        sessionId = action.sessionId,
                        attachments = OutboxPayloads.parseAttachments(action.payload),
                    )
                    if (attachments.any { it.fileId.isBlank() }) {
                        throw IllegalStateException("attachment upload did not return a file id")
                    }
                    transport.sendMessage(
                        serverUrl = serverUrl,
                        token = token,
                        sessionId = action.sessionId,
                        content = payload.getString("content"),
                        clientMessageId = payload.optString("clientMessageId").ifBlank { action.idempotencyKey },
                        attachments = attachments,
                        delivery = payload.optString("delivery", "send"),
                        queue = payload.optString("queue").takeIf { it.isNotBlank() && it != "null" },
                    )
                }
                OutboxKind.NoticeResponse -> transport.respondNotice(
                    serverUrl = serverUrl,
                    token = token,
                    sessionId = action.sessionId,
                    noticeId = payload.getString("noticeId"),
                    actionId = payload.getString("actionId"),
                    input = payload.optJSONObject("input")?.let(::jsonObjectToMap),
                )
                OutboxKind.Interrupt -> transport.interruptSession(
                    serverUrl = serverUrl,
                    token = token,
                    sessionId = action.sessionId,
                )
            }
            if (response.ok && response.resultOk != false) {
                store.complete(action.id)
                OutboxOutcome.Completed
            } else {
                store.fail(action.id, retryable = false, error = response.failureText(), at = clock())
                OutboxOutcome.Failed
            }
        } catch (cancelled: CancellationException) {
            store.release(action.id)
            throw cancelled
        } catch (error: ApiException) {
            val retryable = error.isTransientOutboxFailure()
            store.fail(action.id, retryable, error.message, clock())
            if (retryable) OutboxOutcome.Retry else OutboxOutcome.Failed
        } catch (error: Exception) {
            store.fail(action.id, retryable = true, error = error.message, at = clock())
            OutboxOutcome.Retry
        }
    }

    private fun RemoteRpcResponse.failureText(): String =
        errorMessage?.takeIf(String::isNotBlank)
            ?: errorCode?.takeIf(String::isNotBlank)
            ?: resultMessage?.takeIf(String::isNotBlank)
            ?: "Runtime rejected the queued action."

    private fun jsonObjectToMap(value: JSONObject): Map<String, Any?> =
        value.keys().asSequence().associateWith { key -> value.opt(key).takeUnless { it == JSONObject.NULL } }
}

internal enum class OutboxOutcome { Completed, Retry, Failed, Missing }

/** 401 is retried so a re-login can finish the action; 4xx rejections are terminal. */
fun ApiException.isTransientOutboxFailure(): Boolean {
    val code = statusCode ?: return true
    return code == 401 || code == 408 || code == 425 || code == 429 || code >= 500
}
