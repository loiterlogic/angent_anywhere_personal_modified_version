package com.agentary.app.ui.screens.sessiondetail

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.api.RemoteGoalState
import com.agentary.app.ui.designsystem.AABottomSheet
import com.agentary.app.ui.designsystem.AAButton
import com.agentary.app.ui.designsystem.AAButtonStyle
import com.agentary.app.ui.designsystem.AAConfirmDialog
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.AATextField
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.noRippleClickable

@Composable
internal fun SessionGoalPanel(state: RemoteGoalState?, busy: Boolean, onAction: (String, String?) -> Unit) {
    val g = state?.goal
    val colors = LocalAAColors.current
    var editing by remember(g?.id) { mutableStateOf(false) }
    var resuming by remember(g?.id) { mutableStateOf(false) }
    var clearing by remember(g?.id) { mutableStateOf(false) }
    var draft by remember(g?.id) { mutableStateOf("") }
    LaunchedEffect(g?.objective, busy) { if (editing && !busy && g?.objective == draft.trim()) editing = false }
    if (g != null) {
        val actions = if (state.freshness == "fresh") state.actions else emptyList()
        val canEdit = !busy && "edit" in actions
        Row(
            modifier = Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 2.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = stringResource(
                    when (g.status) {
                        "active" -> R.string.goal_active
                        "paused" -> R.string.goal_paused
                        "blocked" -> R.string.goal_blocked
                        "usageLimited" -> R.string.goal_usage_limited
                        "budgetLimited" -> R.string.goal_budget_limited
                        else -> R.string.goal_title
                    },
                ),
                style = AAText.label,
                color = colors.muted,
                maxLines = 1,
            )
            Text(
                text = g.objective,
                modifier = Modifier
                    .weight(1f)
                    .then(
                        if (canEdit) Modifier.noRippleClickable { draft = g.objective; editing = true } else Modifier,
                    ),
                style = AAText.secondary,
                color = colors.inkSoft,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            if (g.budget != null && g.tokens != null && g.status in listOf("active", "budgetLimited")) {
                Text(text = "${g.tokens ?: 0} / ${g.budget}", style = AAText.numeric, color = colors.muted, maxLines = 1)
            }
            if (g.status == "active" && "pause" in actions) {
                GoalTextAction(label = stringResource(R.string.goal_pause), enabled = !busy) { onAction("pause", null) }
            }
            if (g.status in listOf("paused", "blocked", "usageLimited") && "resume" in actions) {
                GoalTextAction(label = stringResource(R.string.goal_resume), enabled = !busy) { resuming = true }
            }
            if ("clear" in actions) {
                GoalTextAction(label = stringResource(R.string.goal_clear), enabled = !busy) { clearing = true }
            }
        }
    }
    if (resuming) {
        AAConfirmDialog(
            title = stringResource(R.string.goal_resume_title),
            body = g?.objective ?: "",
            confirmLabel = stringResource(R.string.goal_resume),
            dismissLabel = stringResource(R.string.goal_cancel),
            busy = busy,
            onDismiss = { resuming = false },
            onConfirm = { onAction("resume", null); resuming = false },
        )
    }
    if (clearing) {
        AAConfirmDialog(
            title = stringResource(R.string.session_goal_clear_confirm_title),
            body = stringResource(R.string.session_goal_clear_confirm_body),
            confirmLabel = stringResource(R.string.goal_clear),
            danger = true,
            busy = busy,
            onDismiss = { clearing = false },
            onConfirm = { onAction("clear", null); clearing = false },
        )
    }
    if (editing) {
        AABottomSheet(
            title = stringResource(R.string.goal_edit),
            onDismissRequest = { if (!busy) editing = false },
            dismissEnabled = !busy,
        ) {
            AATextField(
                value = draft,
                onValueChange = { draft = it },
                enabled = !busy,
                label = stringResource(R.string.goal_objective),
                singleLine = false,
                modifier = Modifier.fillMaxWidth(),
            )
            Row(
                modifier = Modifier.fillMaxWidth().padding(top = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.End),
            ) {
                AAButton(
                    label = stringResource(R.string.goal_cancel),
                    onClick = { editing = false },
                    style = AAButtonStyle.Secondary,
                )
                AAButton(
                    label = stringResource(R.string.goal_save),
                    onClick = { onAction("edit", draft.trim()) },
                    enabled = !busy && draft.trim().isNotEmpty() && draft.trim() != g?.objective,
                )
            }
        }
    }
}

@Composable
private fun GoalTextAction(label: String, enabled: Boolean, onClick: () -> Unit) {
    val colors = LocalAAColors.current
    Box(
        modifier = Modifier
            .heightIn(min = 44.dp)
            .then(if (enabled) Modifier.noRippleClickable(onClick = onClick) else Modifier)
            .padding(horizontal = 6.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = label,
            style = AAText.secondary.copy(fontWeight = FontWeight.SemiBold),
            color = if (enabled) colors.inkSoft else colors.faint,
            maxLines = 1,
        )
    }
}
