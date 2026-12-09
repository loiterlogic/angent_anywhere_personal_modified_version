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
import com.agentsanywhere.app.MainActivity
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.RealtimeApi
import com.agentsanywhere.app.api.RealtimeTransport
import com.agentsanywhere.app.feature.auth.AuthSessionStore
import com.agentsanywhere.app.feature.realtime.RealtimeClientIdStore
import com.agentsanywhere.app.feature.realtime.channelListener
import com.agentsanywhere.app.feature.realtime.reconnectDelayMillis
import com.agentsanywhere.app.feature.notifications.toNotificationSession
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.WebSocket
import java.util.concurrent.atomic.AtomicBoolean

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
    private var reconnectSignal: Channel<Unit>? = null
    private var notifier: SessionNotifier? = null
    private var previousSnapshots: Map<String, SessionSnapshot> = emptyMap()

    override fun onCreate() {
        super.onCreate()
        notifier = SessionNotifier(this)
        notifier?.ensureChannel()
        createChannel()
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
        reconnectSignal?.close()
        scope.cancel()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun startListening() {
        if (connectionJob?.isActive == true) return
        val store = AuthSessionStore(this)
        val clientId = RealtimeClientIdStore(this).readOrCreate()
        val transport: RealtimeTransport = RealtimeApi()
        val signal = Channel<Unit>(Channel.CONFLATED)
        reconnectSignal = signal
        connectionJob = scope.launch {
            var attempt = 0
            while (isActive) {
                val serverUrl = store.readServerUrl()
                val accessToken = store.readAccessToken()
                if (serverUrl.isBlank() || accessToken.isBlank()) {
                    // Signed out: nothing to watch, and staying alive would keep
                    // an idle foreground notification on screen.
                    stopSelf()
                    return@launch
                }
                val incoming = Channel<String>(Channel.UNLIMITED)
                var socket: WebSocket? = null
                val opened = AtomicBoolean(false)
                try {
                    val ticket = transport.createDashboardTicket(serverUrl, accessToken, clientId)
                    socket = transport.openWebSocket(
                        transport.dashboardWebSocketUrl(serverUrl, ticket.ticket),
                        channelListener(incoming) { opened.set(true) },
                    )
                    for (message in incoming) {
                        val snapshot = transport.parseDashboardMessage(message) ?: continue
                        attempt = 0
                        handleSnapshot(snapshot.sessions.map { it.toNotificationSession() })
                    }
                } catch (cancelled: CancellationException) {
                    throw cancelled
                } catch (_: Exception) {
                    // A dropped socket is expected when the phone changes
                    // network; the loop below reconnects with backoff.
                } finally {
                    socket?.cancel()
                    incoming.close()
                }
                if (!isActive) break
                if (opened.get()) attempt = 0 else attempt = (attempt + 1).coerceAtMost(30)
                val requested = withTimeoutOrNull(reconnectDelayMillis(attempt)) { signal.receive() } != null
                if (requested) attempt = 0
            }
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

    private fun createChannel() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val manager = getSystemService(NotificationManager::class.java)
        if (manager.getNotificationChannel(CHANNEL_ID) != null) return
        manager.createNotificationChannel(
            NotificationChannel(
                CHANNEL_ID,
                getString(R.string.session_monitor_channel_name),
                NotificationManager.IMPORTANCE_MIN,
            ).apply {
                description = getString(R.string.session_monitor_channel_description)
                setShowBadge(false)
            },
        )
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
        val notification: Notification = Notification.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_launcher_foreground)
            .setContentTitle(getString(R.string.session_monitor_title))
            .setContentText(getString(R.string.session_monitor_text))
            .setContentIntent(open)
            .setCategory(Notification.CATEGORY_SERVICE)
            .setOngoing(true)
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

        private const val CHANNEL_ID = "session_monitor"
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
    }
}
