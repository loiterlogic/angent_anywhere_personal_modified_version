package com.agentary.app.feature.notifications

import android.app.NotificationManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import androidx.core.app.RemoteInput
import com.agentary.app.api.SessionsApi
import com.agentary.app.feature.auth.AuthSessionStore
import com.agentary.app.feature.cache.offlineAccountScope
import com.agentary.app.feature.outbox.OutboxDispatcher
import com.agentary.app.feature.outbox.OutboxScheduler
import com.agentary.app.feature.outbox.OutboxKind
import com.agentary.app.feature.outbox.OutboxPayloads
import com.agentary.app.feature.outbox.OutboxStore
import com.agentary.app.feature.outbox.SessionsOutboxTransport
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import java.util.UUID

/**
 * Sends the quick reply typed on a session notification through the same
 * durable outbox the session page uses. If the network is down the reply stays
 * queued with its idempotency key and is retried when the app reconnects; the
 * notification is only cleared after the action actually completed.
 */
class NotificationReplyReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        val sessionId = intent.getStringExtra(SessionNotifier.EXTRA_SESSION_ID).orEmpty()
        val text = RemoteInput.getResultsFromIntent(intent)
            ?.getCharSequence(SessionNotifier.EXTRA_REPLY_TEXT)
            ?.toString()
            ?.trim()
            .orEmpty()
        if (sessionId.isBlank() || text.isBlank()) return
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
                val clientMessageId = "notification_${UUID.randomUUID()}"
                store.enqueue(
                    scope = scope,
                    sessionId = sessionId,
                    kind = OutboxKind.Message,
                    idempotencyKey = clientMessageId,
                    payload = OutboxPayloads.message(
                        content = text,
                        clientMessageId = clientMessageId,
                        delivery = "send",
                        queue = null,
                        attachments = emptyList(),
                    ),
                ).also {
                    OutboxScheduler.notifyChanged()
                    OutboxScheduler.wake(appContext)
                } ?: return@launch
                OutboxDispatcher(
                    store = store,
                    transport = SessionsOutboxTransport(SessionsApi()),
                    sessionStore = sessionStore,
                ).flush(scope, limit = 4)
                if (store.find(scope, OutboxKind.Message, clientMessageId) == null) {
                    val manager = appContext.getSystemService(NotificationManager::class.java)
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                        manager.cancel(sessionId.hashCode())
                    } else {
                        @Suppress("DEPRECATION")
                        manager.cancel(sessionId.hashCode())
                    }
                }
            } catch (_: Exception) {
                // Leave both the queued action (if any) and notification visible for recovery.
            } finally {
                store.close()
                pending.finish()
            }
        }
    }
}
