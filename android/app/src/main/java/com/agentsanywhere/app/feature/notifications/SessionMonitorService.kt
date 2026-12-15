package com.agentsanywhere.app.feature.notifications

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.Build
import android.os.IBinder
import android.provider.Settings
import com.agentsanywhere.app.MainActivity
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.RealtimeApi
import com.agentsanywhere.app.feature.auth.AuthSessionStore
import com.agentsanywhere.app.feature.realtime.DashboardRealtimeController
import com.agentsanywhere.app.feature.realtime.RealtimeClientIdStore
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/**
 * Keeps the dashboard stream open while the app is in the background, so session
 * notifications still arrive when the phone screen is off or another app is in
 * front.
 *
 * The in-app socket in [com.agentsanywhere.app.app.AgentsAnywhereApp] is
 * deliberately tied to foreground visibility, which is the right trade for the
 * session list but means nothing is listening once the user leaves. This service
 * is the minimum needed to close that gap:
 *
 * * it holds one dashboard WebSocket and nothing else,
 * * it never renders UI and never touches the session list state,
 * * it runs the same [SessionNotificationPlanner] the foreground uses, so the
 *   rules cannot drift between the two paths,
 * * it stops itself when the user signs out.
 *
 * It is started and stopped by the app based on the notification preference, so
 * a user who turns notifications off pays nothing.
 */
class SessionMonitorService : Service() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var connectionJob: Job? = null
    private var notifier: SessionNotifier? = null
    private var previousSnapshots: Map<String, SessionSnapshot> = emptyMap()
    private var notificationChannelId: String = MONITOR_CHANNEL_ID

    override fun onCreate() {
        super.onCreate()
        notifier = SessionNotifier(this)
        notifier?.ensureChannel()
        notificationChannelId = ensureChannel()
        startForegroundNotification()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            stopSelf()
            return START_NOT_STICKY
        }
        startListening()
        // Not sticky: a restart after the process was killed would resume
        // notifications the user never asked to restart, and the app starts the
        // service again on its next launch anyway.
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        connectionJob?.cancel()
        scope.cancel()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun startListening() {
        if (connectionJob?.isActive == true) return
        val store = AuthSessionStore(this)
        if (store.readServerUrl().isBlank() || store.readAccessToken().isBlank()) {
            stopSelf()
            return
        }
        previousSnapshots = emptyMap()
        val controller = DashboardRealtimeController(
            RealtimeApi(), store, RealtimeClientIdStore(this).readOrCreate(),
        )
        connectionJob = scope.launch {
            controller.start(
                scope = this,
                onSnapshot = { snapshot ->
                    handleSnapshot(snapshot.sessions.filterNot { it.kind == "subagent" }.map { it.toNotificationSession() })
                },
                onSnapshotUnavailable = { previousSnapshots = emptyMap() },
                onAccessDenied = { previousSnapshots = emptyMap() },
            ).join()
            // An account change retires this controller, even if the caller
            // does not get a chance to explicitly stop the foreground service.
            stopSelf()
        }
    }

    private fun handleSnapshot(sessions: List<NotificationSession>) {
        val openSessionId = openSessionId.get()
        val notifications = SessionNotificationPlanner.plan(
            previous = previousSnapshots,
            current = sessions,
            openSessionId = openSessionId,
            enabled = notifier?.canPost() == true,
        )
        // Record the snapshot even when notifications are disabled, so turning
        // them back on does not replay everything that happened meanwhile.
        previousSnapshots = SessionNotificationPlanner.snapshot(sessions)
        notifications.forEach { notifier?.post(it) }
    }

    /**
     * Returns the channel used by the foreground-service notification.
     *
     * Android does not allow a foreground service without a notification, and
     * it does not let an app create a blocked channel. The monitor therefore
     * uses a dedicated, minimized channel instead of the real session
     * notification channel. It is silent, has no timestamp and is not ongoing,
     * so it can be swiped away on Android 13+. Users who want it gone for good
     * can turn off this single channel in system settings; the service keeps
     * running and the actual session notifications use a different channel.
     */
    private fun ensureChannel(): String {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return MONITOR_CHANNEL_ID
        val manager = getSystemService(NotificationManager::class.java)
        if (manager.getNotificationChannel(MONITOR_CHANNEL_ID) == null) {
            manager.createNotificationChannel(
                NotificationChannel(
                    MONITOR_CHANNEL_ID,
                    getString(R.string.session_monitor_channel_name),
                    NotificationManager.IMPORTANCE_MIN,
                ).apply {
                    description = getString(R.string.session_monitor_channel_description)
                    setShowBadge(false)
                    setSound(null, null)
                    enableVibration(false)
                },
            )
        }
        // Older builds used the `session_monitor` channel. Remove it so an
        // importance the user (or an OEM) raised on the old channel does not
        // linger; some Android 10/11 builds refuse deletion while a foreground
        // service uses the channel, hence runCatching.
        runCatching { manager.deleteNotificationChannel(LEGACY_CHANNEL_ID) }
        return MONITOR_CHANNEL_ID
    }

    private fun startForegroundNotification() {
        val open = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java).apply {
                flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
            },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val notification: Notification = Notification.Builder(this, notificationChannelId)
            .setSmallIcon(R.drawable.ic_launcher_foreground)
            .setContentTitle(getString(R.string.session_monitor_title))
            .setContentText(getString(R.string.session_monitor_text))
            .setContentIntent(open)
            .setCategory(Notification.CATEGORY_SERVICE)
            .setVisibility(Notification.VISIBILITY_SECRET)
            // Not ongoing: if the channel is visible on this device, the user
            // can swipe it away instead of it being pinned forever.
            .setOngoing(false)
            .setAutoCancel(true)
            .setShowWhen(false)
            .setOnlyAlertOnce(true)
            .build()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(
                NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC,
            )
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    companion object {
        /**
         * The session the user is currently reading, or null.
         *
         * This service is the single owner of session notifications, because two
         * publishers would alert twice for one event. The foreground therefore
         * only reports which session is open, so a session whose changes are
         * already on screen stays silent.
         */
        private val openSessionId = java.util.concurrent.atomic.AtomicReference<String?>(null)

        fun setOpenSession(sessionId: String?) {
            openSessionId.set(sessionId)
        }

        private const val MONITOR_CHANNEL_ID = "session_monitor_v2"
        private const val LEGACY_CHANNEL_ID = "session_monitor"
        private const val NOTIFICATION_ID = 2002
        private const val ACTION_STOP = "com.agentsanywhere.app.action.STOP_SESSION_MONITOR"

        fun start(context: Context) {
            val intent = Intent(context, SessionMonitorService::class.java)
            // The app starts this from a composable effect, which can run while
            // the process is in the background (for example right after a
            // configuration change). Android 12+ rejects a foreground-service
            // start from the background, so a failure here must not crash the
            // app: the next foreground launch starts the service again.
            runCatching { context.startForegroundService(intent) }
        }

        fun stop(context: Context) {
            context.stopService(Intent(context, SessionMonitorService::class.java))
        }

        /** Opens the system channel page where the monitor notification can be turned off. */
        fun openNotificationSettings(context: Context) {
            val intent = Intent(Settings.ACTION_CHANNEL_NOTIFICATION_SETTINGS).apply {
                putExtra(Settings.EXTRA_APP_PACKAGE, context.packageName)
                putExtra(Settings.EXTRA_CHANNEL_ID, MONITOR_CHANNEL_ID)
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            runCatching { context.startActivity(intent) }
        }

        fun isMonitorChannelBlocked(context: Context): Boolean {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return false
            val manager = context.getSystemService(NotificationManager::class.java)
            val channel = manager.getNotificationChannel(MONITOR_CHANNEL_ID) ?: return false
            return channel.importance == NotificationManager.IMPORTANCE_NONE
        }
    }
}
