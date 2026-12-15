package com.agentsanywhere.app.ui.screens.sessiondetail

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.RemoteSessionQueueItem
import com.agentsanywhere.app.api.RemoteSessionQueueState
import com.agentsanywhere.app.feature.sessiondetail.QueuePause
import com.agentsanywhere.app.feature.sessiondetail.SessionRuntimeStatus
import com.agentsanywhere.app.feature.sessiondetail.editable
import com.agentsanywhere.app.feature.sessiondetail.queuePause
import com.agentsanywhere.app.ui.designsystem.AABottomSheet
import com.agentsanywhere.app.ui.designsystem.AABottomSheetItem
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AAConfirmDialog
import com.agentsanywhere.app.ui.designsystem.AARadius
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AATextField
import com.agentsanywhere.app.ui.designsystem.AuthErrorNotice
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.noRippleClickable

private const val COLLAPSED_QUEUE_ITEMS = 2

/** What the user asked the queue to do. */
internal sealed interface QueueAction {
    data class Edit(val messageId: String, val content: String) : QueueAction
    data class Delete(val messageId: String) : QueueAction
    data class Retry(val messageId: String) : QueueAction
    data class SendNow(val messageId: String) : QueueAction
    data object Resume : QueueAction
    data object Clear : QueueAction
}

/** Messages waiting on the Server for this session, shown above the composer. */
@Composable
internal fun SessionMessageQueuePanel(
    queue: RemoteSessionQueueState?,
    runtimeStatus: SessionRuntimeStatus,
    darkMode: Boolean,
    canControl: Boolean,
    canInterrupt: Boolean,
    busyId: String?,
    onAction: (QueueAction) -> Unit,
) {
    val items = queue?.items.orEmpty()
    if (items.isEmpty()) return
    val colors = LocalAAColors.current
    var expanded by remember(queue?.sessionId) { mutableStateOf(false) }
    var editing by remember(queue?.sessionId) { mutableStateOf<Pair<String, String>?>(null) }
    var confirming by remember(queue?.sessionId) { mutableStateOf<QueueAction?>(null) }
    var actionsFor by remember(queue?.sessionId) { mutableStateOf<String?>(null) }
    val pause = queuePause(runtimeStatus, queue)
    val shown = if (expanded) items else items.take(COLLAPSED_QUEUE_ITEMS)
    val idle = busyId == null

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 4.dp)
            .clip(AARadius.Card)
            .background(colors.raisedSurface)
            .border(1.dp, colors.border, AARadius.Card)
            .padding(horizontal = 12.dp, vertical = 6.dp),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                text = stringResource(R.string.session_queue_title, items.size),
                style = AAText.label,
                color = colors.ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f),
            )
            if (pause == QueuePause.Error && canControl) {
                AAButton(
                    label = stringResource(R.string.session_queue_resume),
                    onClick = { onAction(QueueAction.Resume) },
                    style = AAButtonStyle.Ghost,
                    enabled = idle,
                    height = 44.dp,
                )
            }
            if (canControl && items.size > 1) {
                AAButton(
                    label = stringResource(R.string.session_queue_clear),
                    onClick = { confirming = QueueAction.Clear },
                    style = AAButtonStyle.Ghost,
                    enabled = idle,
                    height = 44.dp,
                )
            }
        }
        when (pause) {
            QueuePause.Error -> AuthErrorNotice(stringResource(R.string.session_queue_paused_error))
            QueuePause.Failed -> AuthErrorNotice(stringResource(R.string.session_queue_paused_failed))
            null -> Unit
        }
        shown.forEach { item ->
            QueueRow(
                item = item,
                busy = busyId == item.messageId,
                canControl = canControl,
                onOpenActions = { actionsFor = item.messageId },
            )
        }
        if (items.size > COLLAPSED_QUEUE_ITEMS) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 44.dp)
                    .noRippleClickable { expanded = !expanded },
                contentAlignment = Alignment.CenterStart,
            ) {
                Text(
                    text = if (expanded) stringResource(R.string.session_queue_collapse)
                    else stringResource(R.string.session_queue_show_all, items.size),
                    style = AAText.secondary,
                    color = colors.muted,
                )
            }
        }
    }

    val actionsItem = items.firstOrNull { it.messageId == actionsFor }
    if (actionsItem != null) {
        val failed = actionsItem.status == "failed"
        AABottomSheet(
            title = stringResource(R.string.session_queue_item_actions),
            onDismissRequest = { actionsFor = null },
        ) {
            if (failed) {
                AABottomSheetItem(
                    text = stringResource(R.string.session_queue_retry),
                    onClick = { actionsFor = null; onAction(QueueAction.Retry(actionsItem.messageId)) },
                )
            } else if (canInterrupt && !actionsItem.interruptRequested) {
                AABottomSheetItem(
                    text = stringResource(R.string.session_queue_send_now),
                    onClick = { actionsFor = null; onAction(QueueAction.SendNow(actionsItem.messageId)) },
                )
            }
            AABottomSheetItem(
                text = stringResource(R.string.session_queue_edit),
                onClick = { actionsFor = null; editing = actionsItem.messageId to actionsItem.content },
            )
            AABottomSheetItem(
                text = stringResource(R.string.session_queue_delete),
                danger = true,
                onClick = { actionsFor = null; confirming = QueueAction.Delete(actionsItem.messageId) },
            )
        }
    }

    editing?.let { (messageId, draft) ->
        AABottomSheet(
            title = stringResource(R.string.session_queue_edit_title),
            onDismissRequest = { editing = null },
        ) {
            AATextField(
                value = draft,
                onValueChange = { editing = messageId to it },
                singleLine = false,
                modifier = Modifier.fillMaxWidth(),
            )
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.End),
            ) {
                AAButton(
                    label = stringResource(R.string.session_queue_cancel),
                    onClick = { editing = null },
                    style = AAButtonStyle.Secondary,
                    height = 44.dp,
                )
                AAButton(
                    label = stringResource(R.string.session_queue_save),
                    onClick = {
                        onAction(QueueAction.Edit(messageId, draft.trim()))
                        editing = null
                    },
                    enabled = idle && draft.isNotBlank(),
                    height = 44.dp,
                )
            }
        }
    }

    confirming?.let { action ->
        val deleting = action is QueueAction.Delete
        AAConfirmDialog(
            title = stringResource(
                if (deleting) R.string.session_queue_delete_confirm_title else R.string.session_queue_clear_confirm_title,
            ),
            body = if (deleting) {
                stringResource(R.string.session_queue_delete_confirm_body)
            } else {
                stringResource(R.string.session_queue_clear_confirm_body, items.size)
            },
            confirmLabel = stringResource(if (deleting) R.string.session_queue_delete else R.string.session_queue_clear),
            danger = true,
            onDismiss = { confirming = null },
            onConfirm = {
                onAction(action)
                confirming = null
            },
        )
    }
}

@Composable
private fun QueueRow(
    item: RemoteSessionQueueItem,
    busy: Boolean,
    canControl: Boolean,
    onOpenActions: () -> Unit,
) {
    val colors = LocalAAColors.current
    val failed = item.status == "failed"
    val editable = canControl && item.editable()
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 44.dp)
            .then(if (editable && !busy) Modifier.noRippleClickable(onClick = onOpenActions) else Modifier),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = if (failed) "!" else "#${item.position}",
            style = AAText.caption,
            color = if (failed) colors.signalDanger else colors.muted,
        )
        Text(
            text = item.content.ifBlank {
                if (item.attachmentCount > 0) stringResource(R.string.session_queue_attachments, item.attachmentCount) else ""
            },
            style = AAText.body,
            color = if (failed) colors.signalDanger else colors.ink,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            modifier = Modifier.weight(1f),
        )
        if (busy || item.status == "sending") {
            CircularProgressIndicator(strokeWidth = 2.dp, color = colors.muted, modifier = Modifier.size(16.dp))
        }
        Text(
            text = stringResource(
                when {
                    item.status == "sending" -> R.string.session_queue_sending
                    failed -> R.string.session_queue_failed
                    item.interruptRequested -> R.string.session_queue_interrupting
                    else -> R.string.session_queue_waiting
                },
            ),
            style = AAText.caption,
            color = if (failed) colors.signalDanger else colors.muted,
        )
    }
}
