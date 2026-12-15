package com.agentsanywhere.app.feature.sessions

import android.content.Context
import androidx.annotation.StringRes
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.RemoteSession
import com.agentsanywhere.app.model.AgentDevice
import com.agentsanywhere.app.model.AgentSession
import com.agentsanywhere.app.model.SessionStatus
import com.agentsanywhere.app.model.runtimeInstanceLabels
import java.time.Duration
import java.time.Instant
import java.time.format.DateTimeParseException

/**
 * Resolves string resources outside composables. Controllers get one from the
 * composition; plain JVM tests pass a literal lambda.
 */
fun interface SessionLabels {
    fun text(@StringRes id: Int, vararg args: Any): String

    companion object {
        fun of(context: Context): SessionLabels = SessionLabels { id, args -> context.getString(id, *args) }
    }
}

internal fun RemoteSession.toAgentSession(labels: SessionLabels, devicesById: Map<String, AgentDevice>): AgentSession {
    val workspace = cwd.workspaceName()
    val statusValue = status.toSessionStatus()
    val displayTitle = title?.takeIf { it.isNotBlank() }
        ?: externalSessionId?.takeIf { it.isNotBlank() }
        ?: labels.text(R.string.session_untitled)
    val activityAt = sortAt ?: lastActivityAt ?: lastItemAt ?: lastSyncedAt ?: sourceObservedAt
    val runtimeLabels = runtimeInstanceLabels(runtimeName, runtimeType)
    val deviceName = devicesById[connectorId]?.name ?: connectorId.take(8).ifBlank { labels.text(R.string.session_device_fallback) }
    val metaParts = listOfNotNull(
        runtimeLabels.primary,
        runtimeLabels.secondary,
        deviceName.takeIf { it.isNotBlank() },
        workspace.takeIf { it.isNotBlank() },
    )

    return AgentSession(
        id = id,
        connectorId = connectorId,
        projectId = projectId,
        deviceName = deviceName,
        title = displayTitle,
        summary = summaryText(labels, statusValue, cwd, connectorStatus),
        cwd = cwd,
        workspaceLabel = workspace,
        runtime = runtimeType,
        runtimeLabel = runtimeLabels.primary,
        status = statusValue,
        statusLabel = statusValue.statusLabel(labels),
        updatedAtLabel = activityAt.relativeTimeLabel(labels),
        metaLabel = metaParts.joinToString("  ·  "),
        pinned = pinned,
        archived = archived,
        unread = unread,
        lastReadSeq = lastReadSeq,
        connectorOnline = connectorStatus == "online",
        live = statusValue in setOf(
            SessionStatus.Waiting,
            SessionStatus.Pending,
            SessionStatus.Running,
            SessionStatus.WaitingApproval,
        ),
        sortKey = sortAt ?: lastActivityAt ?: lastItemAt ?: "",
        updatedSeq = updatedSeq,
        runtimeId = runtimeId,
        runtimeType = runtimeType,
        runtimeName = this.runtimeName,
        archivedAt = archivedAt,
        sortAt = sortAt,
        kind = kind,
        parentSessionId = parentSessionId,
    )
}

private fun summaryText(labels: SessionLabels, status: SessionStatus, cwd: String?, connectorStatus: String): String {
    return when {
        status == SessionStatus.WaitingApproval -> labels.text(R.string.session_summary_waiting_approval)
        status in setOf(SessionStatus.Waiting, SessionStatus.Pending, SessionStatus.Running) -> labels.text(R.string.session_summary_running)
        status == SessionStatus.Error -> labels.text(R.string.session_summary_error)
        !cwd.isNullOrBlank() -> cwd
        connectorStatus == "offline" -> labels.text(R.string.session_summary_offline)
        else -> labels.text(R.string.session_summary_ready)
    }
}

internal fun String.toSessionStatus(): SessionStatus {
    return when (this) {
        "idle" -> SessionStatus.Idle
        "waiting" -> SessionStatus.Waiting
        "pending" -> SessionStatus.Pending
        "running" -> SessionStatus.Running
        "stopping" -> SessionStatus.Stopping
        "waiting_approval" -> SessionStatus.WaitingApproval
        "error" -> SessionStatus.Error
        "blocked" -> SessionStatus.Blocked
        else -> SessionStatus.Unknown
    }
}

private fun SessionStatus.statusLabel(labels: SessionLabels): String {
    return when (this) {
        SessionStatus.Idle -> labels.text(R.string.session_status_idle)
        SessionStatus.Waiting -> labels.text(R.string.session_status_waiting)
        SessionStatus.Pending -> labels.text(R.string.session_status_pending)
        SessionStatus.Running -> labels.text(R.string.session_status_running)
        SessionStatus.Stopping -> labels.text(R.string.session_status_stopping)
        SessionStatus.WaitingApproval -> labels.text(R.string.session_status_waiting_approval)
        SessionStatus.Error -> labels.text(R.string.session_status_error)
        SessionStatus.Blocked -> labels.text(R.string.session_status_blocked)
        SessionStatus.Unknown -> labels.text(R.string.session_status_unknown)
    }
}

private fun String?.workspaceName(): String {
    val trimmed = this?.trim()?.trimEnd('/') ?: return ""
    if (trimmed.isBlank()) return ""
    return trimmed.substringAfterLast('/').ifBlank { trimmed }
}

internal fun String?.relativeTimeLabel(labels: SessionLabels): String {
    if (isNullOrBlank()) return ""
    val instant = try {
        Instant.parse(this)
    } catch (_: DateTimeParseException) {
        return ""
    }
    val elapsed = Duration.between(instant, Instant.now()).coerceAtLeast(Duration.ZERO)
    val minutes = elapsed.toMinutes()
    val hours = elapsed.toHours()
    val days = elapsed.toDays()
    return when {
        minutes < 1 -> labels.text(R.string.session_time_now)
        minutes < 60 -> labels.text(R.string.session_time_minutes, minutes)
        hours < 24 -> labels.text(R.string.session_time_hours, hours)
        days == 1L -> labels.text(R.string.session_time_yesterday)
        days < 7 -> labels.text(R.string.session_time_days, days)
        days < 365 -> labels.text(R.string.session_time_weeks, days / 7)
        else -> labels.text(R.string.session_time_years, days / 365)
    }
}
