package com.agentary.app.ui.screens.sessiondetail

import android.content.Context
import android.content.SharedPreferences
import android.net.Uri
import android.os.Handler
import android.os.Looper
import com.agentary.app.feature.sessiondetail.TimelineAttachment
import org.json.JSONArray
import org.json.JSONObject
import java.security.MessageDigest

internal data class SessionComposerDraft(
    val text: String = "",
    val attachments: List<PendingAttachment> = emptyList(),
    val clientMessageId: String? = null,
)

class SessionComposerDraftStore(
    context: Context? = null,
    userId: String = "",
    serverUrl: String = "",
) {
    private val drafts = mutableMapOf<String, SessionComposerDraft>()
    private val preferences = context?.applicationContext?.let { appContext ->
        val account = draftPreferencesName(serverUrl, userId)
        val preferences = appContext.getSharedPreferences(account, Context.MODE_PRIVATE)
        migrateLegacyDrafts(appContext, preferences, userId)
        preferences
    }
    private val pendingWrites = mutableMapOf<String, Runnable>()
    private val handler = Handler(Looper.getMainLooper())

    internal fun restore(sessionId: String?, uploadCancelledMessage: String): SessionComposerDraft {
        if (sessionId == null) return SessionComposerDraft()
        val draft = drafts[sessionId]
            ?: preferences?.getString(sessionId, null)?.let(::decodeDraft)
            ?: return SessionComposerDraft()
        val normalized = draft.copy(
            attachments = draft.attachments.map { attachment ->
                if (attachment.uploadState == AttachmentUploadState.Uploading) {
                    attachment.copy(
                        uploadState = AttachmentUploadState.Failed,
                        errorMessage = attachment.errorMessage ?: uploadCancelledMessage,
                    )
                } else {
                    attachment
                }
            },
        )
        save(
            sessionId,
            normalized.text,
            normalized.attachments,
            normalized.clientMessageId,
        )
        return normalized
    }

    /** Persist immediately (restore, clear, explicit checkpoints). */
    internal fun save(
        sessionId: String?,
        text: String,
        attachments: List<PendingAttachment>,
        clientMessageId: String? = null,
    ) {
        if (sessionId == null) return
        pendingWrites.remove(sessionId)?.let(handler::removeCallbacks)
        if (text.isBlank() && attachments.isEmpty()) {
            clear(sessionId)
        } else {
            val draft = SessionComposerDraft(
                text = text,
                attachments = attachments,
                clientMessageId = clientMessageId?.takeIf(String::isNotBlank),
            )
            drafts[sessionId] = draft
            preferences?.edit()?.putString(sessionId, encodeDraft(draft))?.apply()
        }
    }

    /**
     * Update the in-memory draft immediately and debounce the disk write so
     * each keystroke does not rebuild the attachment JSON and touch SharedPreferences.
     */
    internal fun update(
        sessionId: String?,
        text: String,
        attachments: List<PendingAttachment>,
        clientMessageId: String? = null,
    ) {
        if (sessionId == null) return
        if (text.isBlank() && attachments.isEmpty()) {
            clear(sessionId)
            return
        }
        drafts[sessionId] = SessionComposerDraft(
            text = text,
            attachments = attachments,
            clientMessageId = clientMessageId?.takeIf(String::isNotBlank),
        )
        pendingWrites.remove(sessionId)?.let(handler::removeCallbacks)
        val write = Runnable {
            pendingWrites.remove(sessionId)
            val latest = drafts[sessionId] ?: return@Runnable
            preferences?.edit()?.putString(sessionId, encodeDraft(latest))?.apply()
        }
        pendingWrites[sessionId] = write
        handler.postDelayed(write, DRAFT_DEBOUNCE_MS)
    }

    /** Flush a pending debounced write immediately (background, navigation). */
    internal fun flush(sessionId: String?) {
        if (sessionId == null) return
        pendingWrites.remove(sessionId)?.let { write ->
            handler.removeCallbacks(write)
            val latest = drafts[sessionId] ?: return
            preferences?.edit()?.putString(sessionId, encodeDraft(latest))?.apply()
        }
    }

    internal fun flushAll() {
        pendingWrites.keys.toList().forEach(::flush)
    }

    internal fun clear(sessionId: String?) {
        if (sessionId == null) return
        drafts.remove(sessionId)
        pendingWrites.remove(sessionId)?.let(handler::removeCallbacks)
        preferences?.edit()?.remove(sessionId)?.apply()
    }

    private fun encodeDraft(draft: SessionComposerDraft): String {
        return JSONObject()
            .put("text", draft.text)
            .put("clientMessageId", draft.clientMessageId)
            .put(
                "attachments",
                JSONArray(
                    draft.attachments.map { attachment ->
                        JSONObject()
                            .put("uri", attachment.uri.toString())
                            .put("name", attachment.name)
                            .put("mediaType", attachment.mediaType)
                            .put("size", attachment.size)
                            .put("id", attachment.id)
                            .put("uploadId", attachment.uploadId)
                            .put("uploadState", attachment.uploadState.name)
                            .put("errorMessage", attachment.errorMessage)
                            .put(
                                "remote",
                                attachment.remote?.let { remote ->
                                    JSONObject()
                                        .put("fileId", remote.fileId)
                                        .put("name", remote.name)
                                        .put("mediaType", remote.mediaType)
                                        .put("size", remote.size)
                                        .put("sha256", remote.sha256)
                                },
                            )
                    },
                ),
            )
            .toString()
    }

    private fun decodeDraft(raw: String): SessionComposerDraft? = runCatching {
        val source = JSONObject(raw)
        val attachments = source.optJSONArray("attachments") ?: JSONArray()
        SessionComposerDraft(
            text = source.optString("text", ""),
            attachments = List(attachments.length()) { index ->
                val attachment = attachments.getJSONObject(index)
                val remote = attachment.optJSONObject("remote")?.let {
                    TimelineAttachment(
                        fileId = it.getString("fileId"),
                        name = it.optString("name", it.getString("fileId")),
                        mediaType = it.optString("mediaType", ""),
                        size = it.optLong("size", 0L),
                        sha256 = it.optString("sha256", "").takeIf(String::isNotBlank),
                    )
                }
                PendingAttachment(
                    uri = Uri.parse(attachment.optString("uri", "")),
                    name = attachment.optString("name", "attachment"),
                    mediaType = attachment.optString("mediaType", ""),
                    size = attachment.optLong("size", 0L),
                    id = attachment.optString("id", ""),
                    uploadState = runCatching {
                        AttachmentUploadState.valueOf(attachment.optString("uploadState"))
                    }.getOrDefault(AttachmentUploadState.Failed),
                    remote = remote,
                    uploadId = attachment.optString("uploadId", "").takeIf(String::isNotBlank),
                    errorMessage = attachment.optString("errorMessage", "").takeIf(String::isNotBlank),
                )
            },
            clientMessageId = source.optString("clientMessageId", "").takeIf(String::isNotBlank),
        )
    }.getOrNull()

    companion object {
        const val DRAFT_DEBOUNCE_MS = 350L
    }
}

/**
 * Drafts are scoped by server + user so two servers that share a userId (or a
 * hashCode collision) cannot read each other's drafts.
 */
private fun draftPreferencesName(serverUrl: String, userId: String): String {
    val digest = MessageDigest.getInstance("SHA-256")
        .digest("$serverUrl\u0000$userId".toByteArray(Charsets.UTF_8))
    val key = digest.joinToString("") { "%02x".format(it) }
    return "session-composer-drafts-$key"
}

/** Copies drafts written under the old userId-hashCode file once, then drops them. */
private fun migrateLegacyDrafts(
    context: Context,
    preferences: SharedPreferences,
    userId: String,
) {
    if (preferences.all.isNotEmpty()) return
    val legacy = context.getSharedPreferences(
        "session-composer-drafts-${userId.hashCode()}",
        Context.MODE_PRIVATE,
    )
    val entries = legacy.all
    if (entries.isEmpty()) return
    val editor = preferences.edit()
    entries.forEach { (key, value) ->
        if (value is String) editor.putString(key, value)
    }
    editor.apply()
    legacy.edit().clear().apply()
}
