package com.agentary.app.ui.screens.sessiondetail

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import com.agentary.app.ui.designsystem.AABottomSheet
import com.agentary.app.ui.designsystem.AAButton
import com.agentary.app.ui.designsystem.AAButtonStyle
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.AuthErrorNotice
import com.agentary.app.ui.designsystem.LocalAAColors
import com.composables.icons.lucide.Check
import com.composables.icons.lucide.Lucide
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.util.UUID

@Composable
internal fun NativeHistoryControls(
    sessionId: String,
    generation: String,
    revision: String,
    canContinue: Boolean,
    canRelease: Boolean,
    reason: String?,
    onAction: suspend (JSONObject, Boolean) -> Result<Unit>,
    onSettled: suspend () -> Unit,
) {
    var confirming by remember(sessionId) { mutableStateOf(false) }
    var cliExited by remember(sessionId) { mutableStateOf(false) }
    var busy by remember(sessionId) { mutableStateOf(false) }
    var releasing by remember(sessionId) { mutableStateOf(false) }
    var error by remember(sessionId) { mutableStateOf<String?>(null) }
    var pending by remember(sessionId) { mutableStateOf<JSONObject?>(null) }
    val scope = rememberCoroutineScope()
    val context = androidx.compose.ui.platform.LocalContext.current
    val colors = LocalAAColors.current
    fun execute(close: Boolean) {
        if (busy) return
        val body = if (close) JSONObject().put("ownerGeneration", generation).put("closeOperationId", UUID.randomUUID().toString())
            else pending ?: JSONObject().put("operationId", UUID.randomUUID().toString()).put("expectedGeneration", generation)
                .put("sourceRevision", revision).put("cliExited", true).also { pending = it }
        busy = true
        releasing = close
        error = null
        confirming = false
        scope.launch {
            try {
                onAction(body, close).fold(
                    onSuccess = { pending = null },
                    onFailure = {
                        if (it is com.agentary.app.feature.sessiondetail.NativeHistoryRejected || (it is com.agentary.app.api.ApiException && it.statusCode in 400..499)) pending = null
                        error = com.agentary.app.ui.designsystem.runtimeOperationErrorMessage(context, it, R.string.runtime_error_native_history_recovery_failed)
                    },
                )
                onSettled()
            } finally { busy = false }
        }
    }
    // 暂不展示 AA 持有会话时的状态卡片，保留判断及恢复、释放逻辑供后续使用。
    if (canRelease) return
    if (!canContinue && pending == null && !busy && error == null && reason.isNullOrBlank()) return

    val shape = RoundedCornerShape(12.dp)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 16.dp, vertical = 4.dp)
            .clip(shape)
            .background(colors.well)
            .border(1.dp, colors.border, shape)
            .padding(horizontal = 12.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            if (busy) CircularProgressIndicator(modifier = Modifier.size(14.dp), strokeWidth = 2.dp, color = colors.muted)
            Text(
                text = stringResource(if (busy && releasing) R.string.native_history_releasing else if (busy) R.string.native_history_preparing else R.string.native_history_title),
                modifier = Modifier.weight(1f),
                style = AAText.secondary.copy(fontWeight = FontWeight.SemiBold),
                color = colors.ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            AAButton(
                label = stringResource(if (canRelease) R.string.native_history_release else if (pending != null) R.string.native_history_check else R.string.native_history_continue),
                onClick = {
                    if (canRelease) execute(true) else if (pending != null) execute(false) else { cliExited = false; confirming = true }
                },
                style = AAButtonStyle.Secondary,
                enabled = !busy && (canContinue || canRelease || pending != null),
                height = 44.dp,
            )
        }
        if (error != null) {
            AuthErrorNotice(error!!)
        } else if (!reason.isNullOrBlank()) {
            Text(
                text = reason!!,
                style = AAText.caption,
                color = colors.muted,
            )
        }
    }
    if (confirming) {
        AABottomSheet(
            title = stringResource(R.string.native_history_continue),
            onDismissRequest = { confirming = false },
        ) {
            CliExitedCheckRow(checked = cliExited, onCheckedChange = { cliExited = it })
            Row(
                modifier = Modifier.fillMaxWidth().padding(top = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.End),
            ) {
                AAButton(
                    label = stringResource(android.R.string.cancel),
                    onClick = { confirming = false },
                    style = AAButtonStyle.Secondary,
                )
                AAButton(
                    label = stringResource(R.string.native_history_continue),
                    onClick = { execute(false) },
                    enabled = cliExited,
                    loading = busy,
                )
            }
        }
    }
}

/** Self-drawn 20dp check box on a 44dp row; Material's Checkbox is not themed by the app. */
@Composable
private fun CliExitedCheckRow(checked: Boolean, onCheckedChange: (Boolean) -> Unit) {
    val colors = LocalAAColors.current
    val interactionSource = remember { MutableInteractionSource() }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 44.dp)
            .toggleable(
                value = checked,
                role = Role.Checkbox,
                interactionSource = interactionSource,
                indication = null,
                onValueChange = onCheckedChange,
            ),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(
            modifier = Modifier
                .size(20.dp)
                .clip(RoundedCornerShape(8.dp))
                .background(if (checked) colors.accent else Color.Transparent)
                .border(1.dp, if (checked) colors.accent else colors.borderStrong, RoundedCornerShape(8.dp)),
            contentAlignment = Alignment.Center,
        ) {
            if (checked) {
                Icon(
                    imageVector = Lucide.Check,
                    contentDescription = null,
                    tint = colors.onPrimaryAction,
                    modifier = Modifier.size(16.dp),
                )
            }
        }
        Text(text = stringResource(R.string.native_history_cli_exited), style = AAText.body, color = colors.ink)
    }
}
