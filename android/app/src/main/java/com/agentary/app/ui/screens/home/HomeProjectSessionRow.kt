package com.agentary.app.ui.screens.home

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.feature.sessions.SessionListIndicator
import com.agentary.app.feature.sessions.listIndicator
import com.agentary.app.model.AgentSession
import com.agentary.app.model.runtimeTypeLabel
import com.agentary.app.ui.designsystem.AAMotion
import com.agentary.app.ui.designsystem.AARadius
import com.agentary.app.ui.designsystem.AAStatusDot
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.aaSpec
import com.agentary.app.ui.designsystem.noRippleCombinedClickable

/**
 * Session row per DESIGN.md §5.2: frameless runtime glyph on the left, a single
 * title line, then one compact metadata line (Agent · time · status/pin/offline).
 */
@Composable
internal fun HomeProjectSessionRow(
    session: AgentSession,
    inset: Boolean = true,
    onClick: () -> Unit,
    onLongPress: ((Rect) -> Unit)?,
    selected: Boolean = false,
    deviceOnline: Boolean = true,
    showPresence: Boolean = true,
    showDivider: Boolean = false,
) {
    val colors = LocalAAColors.current
    val haptic = LocalHapticFeedback.current
    var bounds by remember { mutableStateOf(Rect.Zero) }
    val pinnedLabel = stringResource(R.string.home_session_row_pinned)
    val offlineLabel = stringResource(R.string.home_session_row_device_offline)
    val background by animateColorAsState(
        targetValue = if (selected) colors.subtle else Color.Transparent,
        animationSpec = aaSpec(AAMotion.snappy()),
        label = "session-row-selection",
    )

    Column(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 44.dp)
                .onGloballyPositioned { bounds = it.boundsInRoot() }
                .clip(AARadius.Control)
                .background(background)
                .semantics { this.selected = selected }
                .noRippleCombinedClickable(
                    onLongClick = onLongPress?.let { callback -> {
                        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                        callback(bounds)
                    } },
                    onClick = onClick,
                )
                .padding(
                    start = if (inset) 16.dp else 0.dp,
                    end = 12.dp,
                    top = 8.dp,
                    bottom = 8.dp,
                ),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            SessionAgentIcon(
                runtime = session.runtime,
                runtimeType = session.runtimeType,
            )
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                Text(
                    text = session.title,
                    style = AAText.rowTitle,
                    color = colors.ink,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                ) {
                    Text(
                        text = buildString {
                            append(session.runtime.runtimeTypeLabel())
                            session.updatedAtLabel.takeIf(String::isNotBlank)?.let { append(" · ").append(it) }
                            if (session.pinned) append(" · ").append(pinnedLabel)
                            if (showPresence && !deviceOnline) append(" · ").append(offlineLabel)
                        },
                        modifier = Modifier.weight(1f, fill = false),
                        style = AAText.caption,
                        color = colors.faint,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    if (showPresence) SessionStatusDot(session.listIndicator())
                }
            }
        }
        if (showDivider) {
            HorizontalDivider(
                modifier = Modifier.padding(start = if (inset) 44.dp else 28.dp, end = 12.dp),
                thickness = 1.dp,
                color = colors.borderSubtle,
            )
        }
    }
}

/** Semantic status dot + label, replacing the pill chip from the old design. */
@Composable
private fun SessionStatusDot(indicator: SessionListIndicator) {
    val colors = LocalAAColors.current
    when (indicator) {
        SessionListIndicator.WaitingApproval -> {
            AAStatusDot(color = colors.signalWarm)
            Text(
                text = stringResource(R.string.home_session_row_waiting_approval),
                style = AAText.caption,
                color = colors.signalWarm,
            )
        }
        SessionListIndicator.Busy -> {
            AAStatusDot(color = colors.signalLive)
            Text(
                text = stringResource(R.string.home_session_row_running),
                style = AAText.caption,
                color = colors.signalLive,
            )
        }
        SessionListIndicator.Unread -> AAStatusDot(color = colors.ink)
        SessionListIndicator.None -> Unit
    }
}
