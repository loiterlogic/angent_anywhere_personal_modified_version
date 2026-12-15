package com.agentsanywhere.app.ui.screens.home

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.model.AgentSession
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AARadius
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.TriangleAlert

/**
 * DESIGN.md §5.2 first-screen focus: sessions waiting for approval surface at the
 * top of Home on the warm approval surface, paged `1/N`, with a direct way in.
 * The decision itself stays in the conversation, where the command and the
 * "always allow" choice are visible.
 */
@Composable
internal fun HomeApprovalCard(sessions: List<AgentSession>, onOpen: (AgentSession) -> Unit) {
    if (sessions.isEmpty()) return
    val colors = LocalAAColors.current
    var index by rememberSaveable { mutableIntStateOf(0) }
    val safeIndex = index % sessions.size
    val session = sessions[safeIndex]
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(AARadius.Card)
            .background(colors.signalWarmSoft)
            .border(1.dp, colors.signalWarmBorder, AARadius.Card)
            .padding(14.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Icon(
                imageVector = Lucide.TriangleAlert,
                contentDescription = null,
                tint = colors.signalWarm,
                modifier = Modifier.size(18.dp),
            )
            Text(
                text = stringResource(R.string.home_approval_title),
                modifier = Modifier.weight(1f),
                style = AAText.label,
                color = colors.signalWarm,
            )
            if (sessions.size > 1) {
                Text(
                    text = "${safeIndex + 1}/${sessions.size}",
                    style = AAText.numeric,
                    color = colors.signalWarm,
                )
            }
        }
        Text(
            text = session.title,
            style = AAText.cardTitle,
            color = colors.ink,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
        session.summary.takeIf { it.isNotBlank() }?.let { preview ->
            Text(
                text = preview,
                style = AAText.secondary,
                color = colors.muted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            AAButton(
                label = stringResource(R.string.home_approval_open),
                onClick = { onOpen(session) },
                modifier = Modifier.weight(1f),
                style = AAButtonStyle.Primary,
            )
            if (sessions.size > 1) {
                AAButton(
                    label = stringResource(R.string.home_approval_next),
                    onClick = { index = safeIndex + 1 },
                    style = AAButtonStyle.Secondary,
                )
            }
        }
    }
}
