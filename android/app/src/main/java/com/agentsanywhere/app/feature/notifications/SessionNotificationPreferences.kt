package com.agentsanywhere.app.feature.notifications

import android.content.Context

/**
 * The one user-facing switch for session notifications.
 *
 * Defaults to on: the notifications are the reason the app can run in the
 * background at all, and a user who does not want them turns them off.
 */
class SessionNotificationPreferences(context: Context) {
    private val preferences = context.applicationContext.getSharedPreferences(
        "session_notifications",
        Context.MODE_PRIVATE,
    )

    fun isEnabled(): Boolean = preferences.getBoolean(KEY_ENABLED, true)

    fun setEnabled(enabled: Boolean) {
        preferences.edit().putBoolean(KEY_ENABLED, enabled).apply()
    }

    private companion object {
        const val KEY_ENABLED = "enabled"
    }
}
