package com.agentsanywhere.app.feature.notifications

import android.Manifest
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.RemoteInput
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.drawable.Icon
import android.os.Build
import androidx.core.content.ContextCompat
import com.agentsanywhere.app.MainActivity
import com.agentsanywhere.app.R

/**
 * Posts session notifications and owns their channel.
 *
 * Tapping a notification opens [MainActivity] with the session id, which the
 * activity forwards to the same navigation path a tap in the session list uses.
 */
internal class SessionNotifier(private val context: Context) {
    private val manager = context.getSystemService(NotificationManager::class.java)

    fun ensureChannel() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        if (manager.getNotificationChannel(CHANNEL_ID) != null) return
        val channel = NotificationChannel(
            CHANNEL_ID,
            context.getString(R.string.session_notification_channel_name),
            // Default, not low: the point of these is to be noticed.
            NotificationManager.IMPORTANCE_DEFAULT,
        ).apply {
            description = context.getString(R.string.session_notification_channel_description)
            setShowBadge(true)
        }
        manager.createNotificationChannel(channel)
    }

    /** True when the user has both granted the runtime permission and left the channel on. */
    fun canPost(): Boolean {
        val granted = Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU ||
            ContextCompat.checkSelfPermission(context, Manifest.permission.POST_NOTIFICATIONS) ==
            PackageManager.PERMISSION_GRANTED
        if (!granted) return false
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return true
        val channel = manager.getNotificationChannel(CHANNEL_ID) ?: return true
        return channel.importance != NotificationManager.IMPORTANCE_NONE
    }

    fun post(notification: SessionNotification) {
        if (!canPost()) return
        ensureChannel()
        val intent = Intent(context, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
            putExtra(EXTRA_SESSION_ID, notification.sessionId)
        }
        val pendingIntent = PendingIntent.getActivity(
            context,
            notification.sessionId.hashCode(),
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val title = when (notification.kind) {
            SessionNotificationKind.Completed -> R.string.session_notification_completed_title
            SessionNotificationKind.Failed -> R.string.session_notification_failed_title
            SessionNotificationKind.WaitingForInput -> R.string.session_notification_waiting_title
        }
        val body = notification.title.takeIf { it.isNotBlank() }
            ?: context.getString(R.string.session_notification_untitled)
        val builder = Notification.Builder(context, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_launcher_foreground)
            .setContentTitle(context.getString(title))
            .setContentText(body)
            // Without a style the body is ellipsised to one line, and session
            // titles are often long paths or prompts.
            .setStyle(Notification.BigTextStyle().bigText(body))
            .setContentIntent(pendingIntent)
            .setAutoCancel(true)
            .setCategory(Notification.CATEGORY_MESSAGE)
        if (notification.kind == SessionNotificationKind.WaitingForInput) {
            builder.addAction(approveAction(notification.sessionId))
            builder.addAction(replyAction(notification.sessionId))
        }
        val built = builder.build()
        // One notification per session: a new event replaces the previous one
        // for the same session instead of stacking duplicates.
        manager.notify(notification.sessionId.hashCode(), built)
    }

    private fun approveAction(sessionId: String): Notification.Action {
        val approveIntent = Intent(context, NotificationApproveReceiver::class.java)
            .setAction(ACTION_APPROVE)
            .putExtra(EXTRA_SESSION_ID, sessionId)
        val approvePending = PendingIntent.getBroadcast(
            context,
            sessionId.hashCode() xor 0x41505052,
            approveIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        return Notification.Action.Builder(
            Icon.createWithResource(context, R.drawable.ic_launcher_foreground),
            context.getString(R.string.session_notification_approve),
            approvePending,
        ).build()
    }

    private fun replyAction(sessionId: String): Notification.Action {
        val remoteInput = RemoteInput.Builder(EXTRA_REPLY_TEXT)
            .setLabel(context.getString(R.string.session_notification_reply_hint))
            .build()
        val replyIntent = Intent(context, NotificationReplyReceiver::class.java)
            .setAction(ACTION_REPLY)
            .putExtra(EXTRA_SESSION_ID, sessionId)
        val replyPending = PendingIntent.getBroadcast(
            context,
            sessionId.hashCode() xor 0x5245504C,
            replyIntent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_MUTABLE,
        )
        return Notification.Action.Builder(
            Icon.createWithResource(context, R.drawable.ic_launcher_foreground),
            context.getString(R.string.session_notification_reply),
            replyPending,
        )
            .addRemoteInput(remoteInput)
            .setAllowGeneratedReplies(true)
            .build()
    }

    companion object {
        const val CHANNEL_ID = "session_updates"
        const val EXTRA_SESSION_ID = "com.agentsanywhere.app.extra.SESSION_ID"
        const val EXTRA_REPLY_TEXT = "com.agentsanywhere.app.extra.REPLY_TEXT"
        const val ACTION_REPLY = "com.agentsanywhere.app.action.SESSION_REPLY"
        const val ACTION_APPROVE = "com.agentsanywhere.app.action.SESSION_APPROVE"
    }
}
