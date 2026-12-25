package com.agentary.app.feature.notifications

import android.app.KeyguardManager
import android.app.NotificationManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import androidx.core.content.getSystemService
import com.agentary.app.api.SessionsApi
import com.agentary.app.feature.auth.AuthSessionStore
import com.agentary.app.feature.cache.offlineAccountScope
import com.agentary.app.feature.outbox.OutboxDispatcher
import com.agentary.app.feature.outbox.OutboxScheduler
import com.agentary.app.feature.outbox.OutboxKind
import com.agentary.app.feature.outbox.OutboxPayloads
import com.agentary.app.feature.outbox.OutboxStore
import com.agentary.app.feature.outbox.SessionsOutboxTransport
import com.agentary.app.feature.outbox.noticeResponseKey
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch

/**
 * One-tap approval for a waiting approval notice.
 *
 * The notification only says "approval needed"; the exact command and the
 * "always allow" choice still require opening the session. This receiver
 * refuses to run while the device is locked, so a lock-screen tap cannot
 * approve a command with the phone in someone else's hand.
 *
 * The approval is written to the durable outbox keyed by `noticeId:actionId`.
 * The same key is used by the session page, so a repeated tap or a retry from
 * the page cannot respond to one notice twice.
 */
class NotificationApproveReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val sessionId = intent.getStringExtra(SessionNotifier.EXTRA_SESSION_ID).orEmpty()
        if (sessionId.isBlank()) return
        val keyguard = context.getSystemService<KeyguardManager>()
        if (keyguard?.isKeyguardLocked == true) return
        val pending = goAsync()
        val appContext = context.applicationContext
        CoroutineScope(SupervisorJob() + Dispatchers.IO).launch {
            val store = OutboxStore(appContext)
            try {
                val sessionStore = AuthSessionStore(appContext)
                val serverUrl = sessionStore.readServerUrl()
                val token = sessionStore.readAccessToken()
                if (serverUrl.isBlank() || token.isBlank()) return@launch
                val scope = offlineAccountScope(serverUrl, sessionStore.readUserId()) ?: return@launch
                val api = SessionsApi()
                val notice = api.getSessionRuntimeNotices(serverUrl, token, sessionId).notices
                    .firstOrNull {
                        it.responseRequired && it.status in setOf("open", "pending") &&
                            it.interactionType == "approval"
                    } ?: return@launch
                val action = notice.actions.firstOrNull { it.style == "primary" }
                    ?: notice.actions.firstOrNull()
                    ?: return@launch
                val key = noticeResponseKey(notice.noticeId, action.actionId)
                store.enqueue(
                    scope = scope,
                    sessionId = sessionId,
                    kind = OutboxKind.NoticeResponse,
                    idempotencyKey = key,
                    payload = OutboxPayloads.noticeResponse(notice.noticeId, action.actionId),
                ).also {
                    OutboxScheduler.notifyChanged()
                    OutboxScheduler.wake(appContext)
                } ?: return@launch
                OutboxDispatcher(
                    store = store,
                    transport = SessionsOutboxTransport(api),
                    sessionStore = sessionStore,
                ).flush(scope, limit = 4)
                if (store.find(scope, OutboxKind.NoticeResponse, key) == null) {
                    appContext.getSystemService(NotificationManager::class.java)
                        ?.cancel(sessionId.hashCode())
                }
            } catch (_: Exception) {
                // Keep the notification; opening the session remains the safe fallback.
            } finally {
                store.close()
                pending.finish()
            }
        }
    }
}
