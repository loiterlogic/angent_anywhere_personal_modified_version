package com.agentary.app.feature.outbox

import com.agentary.app.api.ApiException
import com.agentary.app.api.RemoteAttachmentRef
import com.agentary.app.api.RemoteRpcResponse
import com.agentary.app.api.SessionsApi
import com.agentary.app.api.UploadFilePart
import com.agentary.app.feature.auth.AuthSessionReader
import com.agentary.app.feature.cache.offlineAccountScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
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
        expectedRunId: String,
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
        expectedRunId: String,
    ): RemoteRpcResponse = api.interruptSession(serverUrl, token, sessionId, expectedRunId)

    override suspend fun uploadPendingAttachments(
        serverUrl: String,
        token: String,
        sessionId: String,
        attachments: List<OutboxAttachment>,
    ): List<OutboxAttachment> {
        val pendingIndexes = attachments.indices.filter { index ->
            val item = attachments[index]
            item.fileId.isBlank() && (item.localPath != null || item.dataBase64 != null)
        }
        if (pendingIndexes.isEmpty()) return attachments
        val parts = pendingIndexes.map { index ->
            val item = attachments[index]
            val localPath = item.localPath
            if (!localPath.isNullOrBlank()) {
                val file = java.io.File(localPath)
                check(file.isFile) { "pending attachment file is missing" }
                UploadFilePart.fromFile(file, item.name, item.mediaType)
            } else {
                val data = item.dataBase64 ?: error("pending attachment lost its bytes")
                UploadFilePart(
                    name = item.name,
                    mediaType = item.mediaType,
                    bytes = java.util.Base64.getDecoder().decode(data),
                )
            }
        }
        val uploaded = api.uploadSessionAttachments(serverUrl, token, sessionId, parts)
        check(uploaded.size == parts.size) { "attachment upload response mismatch" }
        val byIndex = pendingIndexes.zip(uploaded).toMap()
        return attachments.mapIndexed { index, item ->
            val remote = byIndex[index] ?: return@mapIndexed item
            OutboxAttachment(
                fileId = remote.fileId,
                name = remote.name,
                mediaType = remote.mediaType,
                size = remote.size,
                sha256 = remote.sha256,
            )
        }
    }
}

data class OutboxFlushSummary(
    val completed: Int = 0,
    val retried: Int = 0,
    val failed: Int = 0,
    val expired: Int = 0,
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

    private data class AccountSnapshot(
        val scope: String,
        val serverUrl: String,
        val userId: String,
        val authSessionId: String?,
        val token: String,
    )

    private fun snapshot(): AccountSnapshot? {
        val serverUrl = sessionStore.readServerUrl()
        val userId = sessionStore.readUserId()
        val token = sessionStore.readAccessToken()
        if (serverUrl.isBlank() || token.isBlank()) return null
        val scope = offlineAccountScope(serverUrl, userId) ?: return null
        return AccountSnapshot(
            scope = scope,
            serverUrl = serverUrl,
            userId = userId,
            authSessionId = sessionStore.readAuthSessionId(),
            token = token,
        )
    }

    private fun stillCurrent(snapshot: AccountSnapshot): Boolean {
        val current = snapshot() ?: return false
        // The access token may rotate within one auth session (401 refresh);
        // that is the same account and must not stop the batch.
        return current.scope == snapshot.scope &&
            current.serverUrl == snapshot.serverUrl &&
            current.userId == snapshot.userId &&
            current.authSessionId == snapshot.authSessionId
    }

    suspend fun flushCurrentAccount(limit: Int = 20): OutboxFlushSummary? {
        val snapshot = snapshot() ?: return null
        return flush(snapshot.scope, limit)
    }

    /**
     * Runs as the signed-in account only. The account, origin and auth session
     * are captured once: a login switch during a slow upload never redirects
     * queued work to the new account, and the old rows stay recoverable.
     */
    suspend fun flush(scope: String, limit: Int = 20): OutboxFlushSummary {
        val initial = snapshot()
        if (initial == null || initial.scope != scope) {
            return OutboxFlushSummary(stopped = true)
        }
        return OutboxScopeGate.lock(scope) {
            var completed = 0
            var retried = 0
            var failed = 0
            var expired = 0
            var processed = 0
            while (processed < limit) {
                val snapshot = snapshot()
                if (snapshot == null || snapshot.scope != scope) {
                    return@lock OutboxFlushSummary(completed, retried, failed, expired, stopped = true)
                }
                expired += store.discardExpired(scope, clock())
                val action = store.claimDue(scope, clock(), leaseMillis, 1).firstOrNull()
                    ?: return@lock OutboxFlushSummary(completed, retried, failed, expired)
                val token = action.leaseToken ?: error("claimed action has no lease token")
                if (store.isRevoked(scope, action.sessionId)) {
                    store.complete(action.id, token)
                    completed++
                    continue
                }
                if (!stillCurrent(snapshot)) {
                    store.release(action.id, token)
                    return@lock OutboxFlushSummary(completed, retried, failed, expired, stopped = true)
                }
                processed++
                when (runLease(action, token, snapshot)) {
                    OutboxOutcome.Completed -> completed++
                    OutboxOutcome.Retry -> retried++
                    OutboxOutcome.Failed -> failed++
                    OutboxOutcome.Expired -> expired++
                    OutboxOutcome.Missing -> Unit
                }
            }
            // The batch limit was reached. Any remaining due rows are picked up
            // by the scheduler immediately; this call does not exceed its cap.
            OutboxFlushSummary(completed, retried, failed, expired)
        }
    }

    /**
     * Holds the lease while a network call runs. The dispatcher never holds a
     * database lock across the call; only the short store operations do.
     */
    private suspend fun runLease(
        action: OutboxAction,
        token: String,
        snapshot: AccountSnapshot,
    ): OutboxOutcome {
        val guard = coroutineScope {
            val renewer = launch {
                while (isActive) {
                    delay((leaseMillis / 3).coerceAtLeast(1))
                    if (!store.renew(action.id, token, clock(), leaseMillis)) break
                }
            }
            try {
                dispatch(action, token, snapshot)
            } finally {
                renewer.cancel()
                renewer.join()
            }
        }
        return guard
    }

    private suspend fun dispatch(
        action: OutboxAction,
        token: String,
        snapshot: AccountSnapshot,
    ): OutboxOutcome {
        if (!stillCurrent(snapshot)) {
            store.release(action.id, token)
            return OutboxOutcome.Missing
        }
        return try {
            val payload = JSONObject(action.payload)
            if (action.expiresAt != null && action.expiresAt <= clock()) {
                if (store.complete(action.id, token)) {
                    cleanupPendingAttachmentFiles(action)
                    OutboxOutcome.Expired
                } else {
                    OutboxOutcome.Missing
                }
            } else {
                val response = when (action.kind) {
                    OutboxKind.Message -> {
                        val attachments = transport.uploadPendingAttachments(
                            serverUrl = snapshot.serverUrl,
                            token = snapshot.token,
                            sessionId = action.sessionId,
                            attachments = OutboxPayloads.parseAttachments(action.payload),
                        )
                        if (attachments.any { it.fileId.isBlank() }) {
                            throw IllegalStateException("attachment upload did not return a file id")
                        }
                        if (!stillCurrent(snapshot)) {
                            store.release(action.id, token)
                            return OutboxOutcome.Missing
                        }
                        transport.sendMessage(
                            serverUrl = snapshot.serverUrl,
                            token = snapshot.token,
                            sessionId = action.sessionId,
                            content = payload.getString("content"),
                            clientMessageId = payload.optString("clientMessageId").ifBlank { action.idempotencyKey },
                            attachments = attachments,
                            delivery = payload.optString("delivery", "send"),
                            queue = payload.optString("queue").takeIf { it.isNotBlank() && it != "null" },
                        )
                    }
                    OutboxKind.NoticeResponse -> transport.respondNotice(
                        serverUrl = snapshot.serverUrl,
                        token = snapshot.token,
                        sessionId = action.sessionId,
                        noticeId = payload.getString("noticeId"),
                        actionId = payload.getString("actionId"),
                        input = payload.optJSONObject("input")?.let(::jsonObjectToMap),
                    )
                    OutboxKind.Interrupt -> {
                        val runId = OutboxPayloads.parseInterrupt(action.payload)
                            ?: throw IllegalArgumentException("interrupt target is missing")
                        if (!stillCurrent(snapshot)) {
                            store.release(action.id, token)
                            return OutboxOutcome.Missing
                        }
                        transport.interruptSession(
                            serverUrl = snapshot.serverUrl,
                            token = snapshot.token,
                            sessionId = action.sessionId,
                            expectedRunId = runId,
                        )
                    }
                }
                if (!stillCurrent(snapshot)) {
                    // The request may have reached the old account; leave rows
                    // under the old scope untouched by the new login.
                    return OutboxOutcome.Missing
                }
                when {
                    action.kind == OutboxKind.Interrupt &&
                        (response.rejectionCode == "run_mismatch" || response.resultOk == false) -> {
                        if (store.complete(action.id, token)) {
                            cleanupPendingAttachmentFiles(action)
                            OutboxOutcome.Expired
                        } else {
                            OutboxOutcome.Missing
                        }
                    }
                    response.accepted -> {
                        if (store.complete(action.id, token)) cleanupPendingAttachmentFiles(action)
                        OutboxOutcome.Completed
                    }
                    else -> {
                        store.fail(action.id, token, retryable = false, error = response.failureText(), at = clock())
                        cleanupPendingAttachmentFiles(action)
                        OutboxOutcome.Failed
                    }
                }
            }
        } catch (cancelled: CancellationException) {
            store.release(action.id, token)
            throw cancelled
        } catch (error: ApiException) {
            if (!stillCurrent(snapshot)) return OutboxOutcome.Missing
            if (action.kind == OutboxKind.Interrupt && error.errorCode == "run_mismatch") {
                if (store.complete(action.id, token)) {
                    cleanupPendingAttachmentFiles(action)
                    OutboxOutcome.Expired
                } else {
                    OutboxOutcome.Missing
                }
            } else {
                val retryable = error.isTransientOutboxFailure()
                store.fail(action.id, token, retryable, error.message, clock())
                if (retryable) {
                    OutboxOutcome.Retry
                } else {
                    cleanupPendingAttachmentFiles(action)
                    OutboxOutcome.Failed
                }
            }
        } catch (error: Exception) {
            if (!stillCurrent(snapshot)) return OutboxOutcome.Missing
            store.fail(action.id, token, retryable = true, error = error.message, at = clock())
            OutboxOutcome.Retry
        }
    }

    private fun cleanupPendingAttachmentFiles(action: OutboxAction) {
        OutboxPayloads.parseAttachments(action.payload).forEach { attachment ->
            attachment.localPath
                ?.takeIf(String::isNotBlank)
                ?.let { path -> runCatching { java.io.File(path).delete() } }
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

internal enum class OutboxOutcome { Completed, Retry, Failed, Expired, Missing }

/** 401 is retried so a re-login can finish the action; 4xx rejections are terminal. */
fun ApiException.isTransientOutboxFailure(): Boolean {
    val code = statusCode ?: return true
    // A conflicting reuse of the clientMessageId is terminal; an in-flight
    // duplicate or an unknown outcome is retried once it resolves, in both
    // cases by re-sending the same clientMessageId through the idempotent path.
    if (errorCode == "idempotency_key_conflict") return false
    if (errorCode == "message_in_progress" || errorCode == "outcome_unknown") return true
    return code == 401 || code == 408 || code == 425 || code == 429 || code >= 500
}

/**
 * One dispatcher run per account scope in this process. WorkManager and the
 * foreground loop may both ask for work; the lease still guards correctness,
 * and this gate avoids pointless retry loops competing on the same rows.
 */
internal object OutboxScopeGate {
    private val gates = java.util.concurrent.ConcurrentHashMap<String, Mutex>()
    suspend fun <T> lock(scope: String, block: suspend () -> T): T =
        gates.getOrPut(scope) { Mutex() }.withLock { block() }
}
