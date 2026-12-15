package com.agentsanywhere.app.ui.screens.home

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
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
import com.agentsanywhere.app.ui.designsystem.AARadius
import com.agentsanywhere.app.ui.designsystem.AASpace
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.TriangleAlert

/**
 * The first screen's answer to "do I need to touch anything right now?".
 *
 * Session lists are organised by project; that is the wrong shape when the
 * user has been away and has 30 conversations running. This card surfaces the
 * three states that need a decision and leaves everything else to the inbox.
 */
@Composable
internal fun HomeNowPanel(
    sessions: List<AgentSession>,
    projects: List<AgentProject>,
    onOpenSession: (AgentSession) -> Unit,
    onOpenInbox: () -> Unit,
    onOpenTasks: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalAAColors.current
    val waiting = sessions.filter { it.status == SessionStatus.WaitingApproval }
    val running = sessions.filter { it.status.isRunningNow() }
    val failed = sessions.filter { it.status == SessionStatus.Error || it.status == SessionStatus.Blocked }
    val spotlight = waiting.firstOrNull() ?: failed.firstOrNull() ?: running.firstOrNull()
    val projectNames = projects.associate { it.id to it.name }

    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(top = AASpace.Sm)
            .background(colors.raisedSurface, AARadius.Card)
            .border(1.dp, if (waiting.isNotEmpty()) colors.signalWarmBorder else colors.border, AARadius.Card)
            .padding(horizontal = AASpace.Lg, vertical = AASpace.Md),
        verticalArrangement = Arrangement.spacedBy(AASpace.Sm),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = stringResource(R.string.now_title),
                style = AAText.label,
                color = colors.muted,
                modifier = Modifier.weight(1f),
            )
            Row(horizontalArrangement = Arrangement.spacedBy(AASpace.Sm)) {
                Text(
                    text = stringResource(R.string.now_tasks),
                    style = AAText.secondary,
                    color = colors.inkSoft,
                    modifier = Modifier
                        .clickable(onClick = onOpenTasks)
                        .padding(horizontal = 4.dp, vertical = 4.dp),
                )
                Text(
                    text = stringResource(R.string.now_open_inbox),
                    style = AAText.secondary,
                    color = colors.inkSoft,
                    modifier = Modifier
                        .clickable(onClick = onOpenInbox)
                        .padding(horizontal = 4.dp, vertical = 4.dp),
                )
            }
        }
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(AASpace.Md),
        ) {
            NowStat(
                value = running.size,
                label = stringResource(R.string.now_running),
                color = colors.ink,
                modifier = Modifier.weight(1f),
            )
            NowStat(
                value = waiting.size,
                label = stringResource(R.string.now_waiting),
                color = if (waiting.isEmpty()) colors.ink else colors.signalWarm,
                modifier = Modifier.weight(1f),
            )
            NowStat(
                value = failed.size,
                label = stringResource(R.string.now_failed),
                color = if (failed.isEmpty()) colors.ink else colors.signalDanger,
                modifier = Modifier.weight(1f),
            )
        }
        if (spotlight == null) {
            Text(
                text = stringResource(R.string.now_all_clear),
                style = AAText.secondary,
                color = colors.muted,
            )
        } else {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clickable { onOpenSession(spotlight) }
                    .padding(top = AASpace.Xs),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AASpace.Sm),
            ) {
                if (waiting.isNotEmpty()) {
                    Icon(
                        imageVector = Lucide.TriangleAlert,
                        contentDescription = null,
                        tint = colors.signalWarm,
                        modifier = Modifier.size(16.dp),
                    )
                }
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = spotlight.title.ifBlank { stringResource(R.string.session_title_fallback) },
                        style = AAText.cardTitle,
                        color = colors.ink,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Text(
                        text = listOfNotNull(
                            projectNames[spotlight.projectId],
                            spotlight.deviceName.takeIf { it.isNotBlank() },
                            spotlight.statusLabel.takeIf { it.isNotBlank() },
                        ).joinToString(" · "),
                        style = AAText.secondary,
                        color = colors.muted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
                Text(
                    text = stringResource(R.string.now_open),
                    style = AAText.secondary,
                    color = colors.inkSoft,
                )
            }
        }
    }
}

@Composable
private fun NowStat(
    value: Int,
    label: String,
    color: androidx.compose.ui.graphics.Color,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Text(text = value.toString(), style = AAText.pageTitle, color = color)
        Text(text = label, style = AAText.secondary, color = LocalAAColors.current.muted, maxLines = 1)
    }
}

private fun SessionStatus.isRunningNow(): Boolean = when (this) {
    SessionStatus.Running,
    SessionStatus.Waiting,
    SessionStatus.Pending,
    SessionStatus.Stopping,
    -> true
    else -> false
}
