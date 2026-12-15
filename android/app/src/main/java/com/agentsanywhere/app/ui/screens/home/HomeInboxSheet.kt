package com.agentsanywhere.app.ui.screens.home

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.model.AgentProject
import com.agentsanywhere.app.model.AgentSession
import com.agentsanywhere.app.model.SessionStatus
import com.agentsanywhere.app.ui.designsystem.AABottomSheet
import com.agentsanywhere.app.ui.designsystem.AARadius
import com.agentsanywhere.app.ui.designsystem.AASpace
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.LocalAAColors

/**
 * One place for every session that is waiting on the user, failed, or still
 * running. The home card is the summary; this sheet is the working list.
 */
@Composable
internal fun HomeInboxSheet(
    sessions: List<AgentSession>,
    projects: List<AgentProject>,
    onOpenSession: (AgentSession) -> Unit,
    onDismiss: () -> Unit,
) {
    val waiting = sessions.filter { it.status == SessionStatus.WaitingApproval }
    val failed = sessions.filter { it.status == SessionStatus.Error || it.status == SessionStatus.Blocked }
    val running = sessions.filter { it.status.isInboxRunning() }
    val projectNames = projects.associate { it.id to it.name }
    // AABottomSheetContent already owns a verticalScroll column; a second one here
    // is measured with unbounded height and throws before the sheet ever draws.
    AABottomSheet(title = stringResource(R.string.inbox_title), onDismissRequest = onDismiss) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = AASpace.Xl)
                .padding(bottom = AASpace.Xl),
            verticalArrangement = Arrangement.spacedBy(AASpace.Lg),
        ) {
            InboxSection(
                title = stringResource(R.string.inbox_waiting),
                sessions = waiting,
                projectNames = projectNames,
                emptyText = stringResource(R.string.inbox_waiting_empty),
                onOpenSession = onOpenSession,
            )
            InboxSection(
                title = stringResource(R.string.inbox_failed),
                sessions = failed,
                projectNames = projectNames,
                emptyText = stringResource(R.string.inbox_failed_empty),
                onOpenSession = onOpenSession,
            )
            InboxSection(
                title = stringResource(R.string.inbox_running),
                sessions = running,
                projectNames = projectNames,
                emptyText = stringResource(R.string.inbox_running_empty),
                onOpenSession = onOpenSession,
            )
        }
    }
}

@Composable
private fun InboxSection(
    title: String,
    sessions: List<AgentSession>,
    projectNames: Map<String, String>,
    emptyText: String,
    onOpenSession: (AgentSession) -> Unit,
) {
    val colors = LocalAAColors.current
    Column(verticalArrangement = Arrangement.spacedBy(AASpace.Sm)) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(text = title, style = AAText.label, color = colors.muted, modifier = Modifier.weight(1f))
            Text(text = sessions.size.toString(), style = AAText.numeric, color = colors.faint)
        }
        if (sessions.isEmpty()) {
            Text(text = emptyText, style = AAText.secondary, color = colors.faint)
        } else {
            sessions.forEach { session ->
                InboxRow(
                    session = session,
                    projectName = projectNames[session.projectId.orEmpty()],
                    onOpen = { onOpenSession(session) },
                )
            }
        }
    }
}

@Composable
private fun InboxRow(
    session: AgentSession,
    projectName: String?,
    onOpen: () -> Unit,
) {
    val colors = LocalAAColors.current
    val accent = when (session.status) {
        SessionStatus.WaitingApproval -> colors.signalWarm
        SessionStatus.Error, SessionStatus.Blocked -> colors.signalDanger
        else -> colors.signalLive
    }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(onClick = onOpen)
            .background(colors.subtle, AARadius.Control)
            .padding(horizontal = AASpace.Md, vertical = AASpace.Md),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(AASpace.Md),
    ) {
        androidx.compose.foundation.layout.Box(
            modifier = Modifier.size(8.dp).background(accent, CircleShape),
        )
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                text = session.title.ifBlank { stringResource(R.string.session_title_fallback) },
                style = AAText.cardTitle,
                color = colors.ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = listOfNotNull(
                    projectName,
                    session.deviceName.takeIf { it.isNotBlank() },
                    session.statusLabel.takeIf { it.isNotBlank() },
                    session.updatedAtLabel.takeIf { it.isNotBlank() },
                ).joinToString(" · "),
                style = AAText.secondary,
                color = colors.muted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Text(text = stringResource(R.string.inbox_open), style = AAText.secondary, color = colors.inkSoft)
    }
}

private fun SessionStatus.isInboxRunning(): Boolean = when (this) {
    SessionStatus.Running,
    SessionStatus.Waiting,
    SessionStatus.Pending,
    SessionStatus.Stopping,
    -> true
    else -> false
}
