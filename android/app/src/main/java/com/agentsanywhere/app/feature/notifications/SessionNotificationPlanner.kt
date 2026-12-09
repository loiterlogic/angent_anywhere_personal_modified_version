package com.agentsanywhere.app.feature.notifications

import com.agentsanywhere.app.model.SessionStatus

/**
 * What a session change is worth telling the user about while the app is not on
 * screen.
 *
 * Mirrors the Desktop renderer's `notificationKind` so the phone and the
 * desktop agree on what deserves an interruption: a session that just started
 * waiting for an approval or an answer, one that ended in an error, and one that
 * finished a turn. Everything else stays silent.
 */
internal enum class SessionNotificationKind {
    /** The turn finished and the session is idle again. */
    Completed,

    /** The turn ended with an error or the session is blocked. */
    Failed,

    /** The runtime is waiting for the user to answer or approve something. */
    WaitingForInput,
}

/**
 * Decides which session transitions notify, given the previous and current
 * snapshot.
 *
 * Kept pure and free of Android types so the transition rules can be unit
 * tested: this is the part that is easy to get subtly wrong (notifying on every
 * snapshot, notifying for the user's own message, repeating a notification the
 * user already saw).
 */
internal object SessionNotificationPlanner {
    /**
     * Returns the sessions that should notify now, in a stable order.
     *
     * @param previous session id -> status as of the last observed snapshot.
     * @param current the sessions from the newest snapshot.
     * @param openSessionId the session the user is currently looking at, if any;
     *   its changes are already visible and must not notify.
     */
    fun plan(
        previous: Map<String, SessionSnapshot>,
        current: List<NotificationSession>,
        openSessionId: String?,
        enabled: Boolean,
    ): List<SessionNotification> {
        if (!enabled) return emptyList()
        val notifications = ArrayList<SessionNotification>()
        for (session in current) {
            if (session.id == openSessionId) continue
            val before = previous[session.id]
            // A session seen for the first time is not a transition. Without
            // this, every app start would replay a notification per session.
            if (before == null) continue
            val kind = kindOf(before, session) ?: continue
            notifications += SessionNotification(
                sessionId = session.id,
                title = session.title,
                kind = kind,
                statusLabel = session.statusLabel,
            )
        }
        return notifications
    }

    private fun kindOf(before: SessionSnapshot, session: NotificationSession): SessionNotificationKind? {
        val status = session.status
        // Waiting for the user outranks the other readings: it is the one state
        // where the agent is stuck until the user acts.
        if (status == SessionStatus.WaitingApproval && before.status != SessionStatus.WaitingApproval) {
            return SessionNotificationKind.WaitingForInput
        }
        if (
            (status == SessionStatus.Error || status == SessionStatus.Blocked) &&
            (before.status != status || (!before.unread && session.unread))
        ) {
            return SessionNotificationKind.Failed
        }
        val finished = status == SessionStatus.Idle &&
            (before.status.isBusy() || session.updatedSeq > before.updatedSeq) &&
            session.unread
        if (finished) return SessionNotificationKind.Completed
        return null
    }

    /** Snapshot the planner needs to compare against on the next call. */
    fun snapshot(sessions: List<NotificationSession>): Map<String, SessionSnapshot> {
        return sessions.associate { session ->
            session.id to SessionSnapshot(
                status = session.status,
                unread = session.unread,
                updatedSeq = session.updatedSeq,
            )
        }
    }
}

/**
 * The fields the planner needs, independent of where the session came from.
 *
 * The foreground uses the full `AgentSession`; the background service only has
 * the wire `RemoteSession`. Both map into this, so the two paths run the same
 * rules instead of two copies that can drift.
 */
internal data class NotificationSession(
    val id: String,
    val title: String,
    val status: SessionStatus,
    val statusLabel: String,
    val unread: Boolean,
    val updatedSeq: Int,
)

internal data class SessionSnapshot(
    val status: SessionStatus,
    val unread: Boolean,
    val updatedSeq: Int,
)

internal data class SessionNotification(
    val sessionId: String,
    val title: String,
    val kind: SessionNotificationKind,
    val statusLabel: String,
)

/** States in which the runtime still owns the turn. */
internal fun SessionStatus.isBusy(): Boolean = when (this) {
    SessionStatus.Running,
    SessionStatus.Waiting,
    SessionStatus.Pending,
    SessionStatus.Stopping,
    -> true
    else -> false
}
