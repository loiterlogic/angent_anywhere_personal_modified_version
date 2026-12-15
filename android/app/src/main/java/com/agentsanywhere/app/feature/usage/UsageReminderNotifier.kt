package com.agentsanywhere.app.feature.usage

import android.content.Context
import androidx.core.app.NotificationChannelCompat
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import com.agentsanywhere.app.MainActivity
import com.agentsanywhere.app.R
import android.app.PendingIntent
import android.content.Intent

/**
 * Peak/off-peak switch reminders. The Server owns the schedule; this only posts
 * the reminder the user asked for, in its own low-importance channel so a
 * pricing notice never looks like a session event.
 */
internal class UsageReminderNotifier(private val context: Context) {
    fun ensureChannel() {
        val manager = NotificationManagerCompat.from(context)
        if (manager.getNotificationChannelCompat(CHANNEL_ID) != null) return
        manager.createNotificationChannel(
            NotificationChannelCompat.Builder(CHANNEL_ID, NotificationManagerCompat.IMPORTANCE_DEFAULT)
                .setName(context.getString(R.string.usage_peak_reminder_title))
                .setDescription(context.getString(R.string.usage_peak_reminder_title))
                .build(),
        )
    }

    fun post(body: String) {
        val manager = NotificationManagerCompat.from(context)
        if (!manager.areNotificationsEnabled()) return
        ensureChannel()
        val intent = Intent(context, MainActivity::class.java).apply {
            flags = Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP
        }
        val pending = PendingIntent.getActivity(
            context,
            NOTIFICATION_ID,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
        val built = NotificationCompat.Builder(context, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_launcher_foreground)
            .setContentTitle(context.getString(R.string.usage_peak_reminder_title))
            .setContentText(body)
            .setStyle(NotificationCompat.BigTextStyle().bigText(body))
            .setContentIntent(pending)
            .setAutoCancel(true)
            .setCategory(NotificationCompat.CATEGORY_STATUS)
            .build()
        manager.notify(NOTIFICATION_ID, built)
    }

    companion object {
        const val CHANNEL_ID = "usage_peak_switches"
        private const val NOTIFICATION_ID = 0x55A6E
    }
}

/** Which peak period the next switch enters, in the user's own words. */
internal fun peakPeriodLabel(context: Context, period: String?): String = when (period) {
    "peak" -> context.getString(R.string.usage_peak_period_peak)
    "base" -> context.getString(R.string.usage_peak_period_base)
    else -> period.orEmpty()
}
