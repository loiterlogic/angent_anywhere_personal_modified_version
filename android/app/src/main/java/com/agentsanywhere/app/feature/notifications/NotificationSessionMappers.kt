package com.agentsanywhere.app.feature.notifications

import com.agentsanywhere.app.api.RemoteSession
import com.agentsanywhere.app.feature.sessions.toSessionStatus
import com.agentsanywhere.app.model.AgentSession

/**
 * Bridges the two session representations into the shape the planner reads.
 *
 * The foreground holds [AgentSession]; the background service only has the wire
 * [RemoteSession]. Mapping both here keeps the notification rules identical on
 * the two paths.
 */
internal fun AgentSession.toNotificationSession(): NotificationSession = NotificationSession(
    id = id,
    title = title,
    status = status,
    statusLabel = statusLabel,
    unread = unread,
    updatedSeq = updatedSeq,
)

internal fun RemoteSession.toNotificationSession(): NotificationSession = NotificationSession(
    id = id,
    title = title?.takeIf { it.isNotBlank() } ?: externalSessionId ?: "",
    status = status.toSessionStatus(),
    statusLabel = status,
    unread = unread,
    updatedSeq = updatedSeq,
)
