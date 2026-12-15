package com.agentsanywhere.app.feature.notifications

import android.app.AlarmManager
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.os.Build
import com.agentsanywhere.app.MainActivity
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.SessionsApi
import com.agentsanywhere.app.feature.auth.AuthSessionStore
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import java.util.Calendar

/**
 * A local 08:00 summary of the sessions that ran overnight.
 *
 * It asks the server once for the active page, counts the states the user acts
 * on, and posts one quiet notification. No prompt or message content is read,
 * so a locked phone never shows project text on the lock screen.
 */
class MorningBriefReceiver : BroadcastReceiver() {
    override fun onReceive(context: Context, intent: Intent) {
        if (!SessionNotificationPreferences(context).isEnabled()) return
        val pending = goAsync()
        val appContext = context.applicationContext
        CoroutineScope(SupervisorJob() + Dispatchers.IO).launch {
            try {
                val store = AuthSessionStore(appContext)
                val serverUrl = store.readServerUrl()
                val token = store.readAccessToken()
                if (serverUrl.isBlank() || token.isBlank()) return@launch
                val sessions = SessionsApi().listSessions(
                    serverUrl = serverUrl,
                    authorizationToken = token,
                    archived = false,
                    limit = 100,
                ).sessions.filterNot { it.kind == "subagent" }
                val running = sessions.count { it.status in setOf("running", "waiting", "pending", "stopping") }
                val waiting = sessions.count { it.status == "waiting_approval" }
                val failed = sessions.count { it.status in setOf("error", "blocked") }
                MorningBriefNotifier(appContext).post(running, waiting, failed)
            } catch (_: Exception) {
                // A morning summary is best-effort; the app still opens normally.
            } finally {
                pending.finish()
            }
        }
    }
}

internal class MorningBriefNotifier(private val context: Context) {
    private val manager = context.getSystemService(NotificationManager::class.java)

    fun post(running: Int, waiting: Int, failed: Int) {
        ensureChannel()
        val open = PendingIntent.getActivity(
            context,
            0,
            Intent(context, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
            },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val text = context.getString(R.string.morning_brief_body, running, waiting, failed)
        val notification: Notification = Notification.Builder(context, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_launcher_foreground)
            .setContentTitle(context.getString(R.string.morning_brief_title))
            .setContentText(text)
            .setStyle(Notification.BigTextStyle().bigText(text))
            .setContentIntent(open)
            .setAutoCancel(true)
            .setCategory(Notification.CATEGORY_STATUS)
            .build()
        manager.notify(NOTIFICATION_ID, notification)
    }

    private fun ensureChannel() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        if (manager.getNotificationChannel(CHANNEL_ID) != null) return
        manager.createNotificationChannel(
            NotificationChannel(
                CHANNEL_ID,
                context.getString(R.string.morning_brief_channel_name),
                NotificationManager.IMPORTANCE_DEFAULT,
            ).apply {
                description = context.getString(R.string.morning_brief_channel_description)
                setShowBadge(false)
            },
        )
    }

    private companion object {
        const val CHANNEL_ID = "morning_brief"
        const val NOTIFICATION_ID = 2201
    }
}

object MorningBriefScheduler {
    private const val REQUEST_CODE = 2201

    fun schedule(context: Context) {
        val manager = context.getSystemService(AlarmManager::class.java) ?: return
        val intent = Intent(context, MorningBriefReceiver::class.java)
        val pending = PendingIntent.getBroadcast(
            context,
            REQUEST_CODE,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val next = Calendar.getInstance().apply {
            set(Calendar.HOUR_OF_DAY, 8)
            set(Calendar.MINUTE, 0)
            set(Calendar.SECOND, 0)
            set(Calendar.MILLISECOND, 0)
            if (timeInMillis <= System.currentTimeMillis()) add(Calendar.DAY_OF_YEAR, 1)
        }
        manager.setInexactRepeating(
            AlarmManager.RTC_WAKEUP,
            next.timeInMillis,
            AlarmManager.INTERVAL_DAY,
            pending,
        )
    }
}
