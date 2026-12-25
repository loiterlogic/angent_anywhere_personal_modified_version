package com.agentary.app.feature.outbox

import com.agentary.app.feature.sessiondetail.TimelineAttachment
import org.json.JSONArray
import org.json.JSONObject

enum class OutboxKind(val wire: String) {
    Message("message"),
    NoticeResponse("notice_response"),
    Interrupt("interrupt"),
}

enum class OutboxState(val wire: String) {
    Pending("pending"),
    Failed("failed"),
}

data class OutboxAction(
    val id: String,
    val scope: String,
    val sessionId: String,
    val kind: OutboxKind,
    val idempotencyKey: String,
    val payload: String,
    val state: OutboxState,
    val attempts: Int,
    val nextAttemptAt: Long,
    val leaseUntil: Long,
    val createdAt: Long,
    val updatedAt: Long,
    val lastError: String?,
    /** Opaque token identifying the current lease holder; null before first claim. */
    val leaseToken: String? = null,
    /** Point after which the action must not be sent (stops, approval responses). */
    val expiresAt: Long? = null,
)

data class OutboxCounts(val pending: Int, val failed: Int)

/** One attachment reference as persisted in an outbox message payload. */
data class OutboxAttachment(
    val fileId: String,
    val name: String = "",
    val mediaType: String = "",
    val size: Long = 0,
    val sha256: String? = null,
    /** App-private file holding bytes until upload completes. */
    val localPath: String? = null,
    /** Legacy rows may still carry Base64 payloads; new writes use [localPath]. */
    val dataBase64: String? = null,
)

internal fun TimelineAttachment.toOutboxAttachment(): OutboxAttachment = OutboxAttachment(
    fileId = fileId,
    name = name,
    mediaType = mediaType,
    size = size,
    sha256 = sha256,
)

internal fun OutboxAttachment.toTimelineAttachment(): TimelineAttachment = TimelineAttachment(
    fileId = fileId,
    name = name,
    mediaType = mediaType,
    size = size,
    sha256 = sha256,
)

object OutboxPayloads {
    fun message(
        content: String,
        clientMessageId: String,
        delivery: String,
        queue: String?,
        attachments: List<OutboxAttachment>,
    ): String = JSONObject()
        .put("content", content)
        .put("clientMessageId", clientMessageId)
        .put("delivery", delivery)
        .put("queue", queue ?: JSONObject.NULL)
        .put("attachments", JSONArray(attachments.map { attachment ->
            JSONObject()
                .put("fileId", attachment.fileId)
                .put("name", attachment.name)
                .put("mediaType", attachment.mediaType)
                .put("size", attachment.size)
                .put("sha256", attachment.sha256 ?: JSONObject.NULL)
                .put("localPath", attachment.localPath ?: JSONObject.NULL)
                .put("dataBase64", attachment.dataBase64 ?: JSONObject.NULL)
        }))
        .toString()

    fun interrupt(expectedRunId: String): String = JSONObject()
        .put("expectedRunId", expectedRunId)
        .toString()

    internal fun parseInterrupt(value: String): String? =
        JSONObject(value).optString("expectedRunId").takeIf { it.isNotBlank() }

    fun noticeResponse(
        noticeId: String,
        actionId: String,
        input: Map<String, Any?>? = null,
    ): String = JSONObject()
        .put("noticeId", noticeId)
        .put("actionId", actionId)
        .put("input", input?.let { JSONObject(it) } ?: JSONObject.NULL)
        .toString()

    internal fun parseAttachments(value: String): List<OutboxAttachment> {
        val array = JSONObject(value).optJSONArray("attachments") ?: return emptyList()
        return List(array.length()) { index ->
            val item = array.optJSONObject(index) ?: return@List null
            val fileId = item.optString("fileId")
            val data = item.optString("dataBase64").takeIf { it.isNotBlank() && it != "null" }
            val localPath = item.optString("localPath").takeIf { it.isNotBlank() && it != "null" }
            if (fileId.isBlank() && data == null && localPath == null) return@List null
            OutboxAttachment(
                fileId = fileId,
                name = item.optString("name"),
                mediaType = item.optString("mediaType"),
                size = item.optLong("size"),
                sha256 = item.optString("sha256").takeIf { it.isNotBlank() && it != "null" },
                localPath = localPath,
                dataBase64 = data,
            )
        }.filterNotNull()
    }
}

/** Stable key for a notice response shared by the page and notification actions. */
fun noticeResponseKey(noticeId: String, actionId: String): String = "notice:$noticeId:$actionId"
