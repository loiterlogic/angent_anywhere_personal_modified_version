package com.agentsanywhere.app.ui.screens.home

import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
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
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentsanywhere.app.feature.sessions.SessionListIndicator
import com.agentsanywhere.app.feature.sessions.listIndicator
import com.agentsanywhere.app.model.AgentSession
import com.agentsanywhere.app.model.runtimeTypeLabel
import com.agentsanywhere.app.ui.designsystem.AAStatusDot
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.LocalAAColors

/**
 * Session row per DESIGN.md §5.2: frameless runtime glyph on the left, title on
 * top, one-line preview, then a metadata line with the semantic status dot on the
 * right. The previous 44dp single-line row lost the preview and the status text.
 */
@Composable
internal fun HomeProjectSessionRow(
    session: AgentSession,
    inset: Boolean = true,
    onClick: () -> Unit,
    onLongPress: (Rect) -> Unit,
    selected: Boolean = false,
    deviceOnline: Boolean = true,
) {
    val colors = LocalAAColors.current
    val haptic = LocalHapticFeedback.current
    var bounds by remember { mutableStateOf(Rect.Zero) }
    val preview = session.summary.takeIf { it.isNotBlank() }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 44.dp)
            .onGloballyPositioned { bounds = it.boundsInRoot() }
            .background(if (selected) colors.subtle else Color.Transparent)
            .semantics { this.selected = selected }
            .combinedClickable(
                onClick = onClick,
                onLongClick = {
                    haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                    onLongPress(bounds)
                },
            )
            .padding(
                start = if (inset) 16.dp else 0.dp,
                end = 12.dp,
                top = 12.dp,
                bottom = 12.dp,
            ),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.Top,
    ) {
        SessionAgentIcon(
            runtime = session.runtime,
            runtimeType = session.runtimeType,
            modifier = Modifier.padding(top = 2.dp),
        )
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            Text(
                text = session.title,
                style = AAText.cardTitle,
                color = colors.ink,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            if (!preview.isNullOrBlank()) {
                Text(
                    text = preview,
                    style = AAText.secondary,
                    color = colors.muted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 1.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
            ) {
                Text(
                    text = buildString {
                        append(session.runtime.runtimeTypeLabel())
                        session.updatedAtLabel?.let { append(" · ").append(it) }
                        if (session.pinned) append(" · 置顶")
                        if (!deviceOnline) append(" · 设备离线")
                    },
                    modifier = Modifier.weight(1f, fill = false),
                    style = AAText.caption,
                    color = colors.faint,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                SessionStatusDot(session.listIndicator())
            }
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
            Text(text = "待批准", style = AAText.caption, color = colors.signalWarm, fontSize = 10.5.sp)
        }
        SessionListIndicator.Busy -> {
            AAStatusDot(color = colors.signalLive)
            Text(text = "运行中", style = AAText.caption, color = colors.signalLive, fontSize = 10.5.sp)
        }
        SessionListIndicator.Unread -> AAStatusDot(color = colors.ink)
        SessionListIndicator.None -> Unit
    }
}

