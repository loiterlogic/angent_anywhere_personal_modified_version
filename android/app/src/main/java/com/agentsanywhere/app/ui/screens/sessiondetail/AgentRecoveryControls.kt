package com.agentsanywhere.app.ui.screens.sessiondetail

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.ApiException
import com.agentsanywhere.app.feature.sessiondetail.NativeHistoryRejected
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AASurfaceCard
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.runtimeOperationErrorMessage
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.util.UUID

/** Resumes a session whose Agent connection was lost. Native history keeps its own controls. */
@Composable
internal fun AgentRecoveryControls(
    sessionId: String,
    generation: String,
    enabled: Boolean,
    onRecover: suspend (JSONObject) -> Result<Unit>,
    onSettled: suspend () -> Unit,
) {
    var busy by remember(sessionId) { mutableStateOf(false) }
    var error by remember(sessionId) { mutableStateOf<String?>(null) }
    var pending by remember(sessionId) { mutableStateOf<JSONObject?>(null) }
    val scope = rememberCoroutineScope()
    val context = LocalContext.current
    val colors = LocalAAColors.current

    AASurfaceCard(modifier = Modifier.fillMaxWidth()) {
        Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
            Text(
                text = stringResource(if (busy) R.string.agent_recovery_preparing else R.string.agent_recovery_title),
                style = AAText.cardTitle,
                color = colors.ink,
            )
            Text(
                text = error ?: stringResource(R.string.agent_recovery_hint),
                style = AAText.body,
                color = if (error != null) colors.errorText else colors.muted,
            )
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                if (busy) CircularProgressIndicator(modifier = Modifier.size(16.dp), strokeWidth = 2.dp, color = colors.ink)
                AAButton(
                    label = stringResource(if (pending != null) R.string.agent_recovery_check else R.string.agent_recovery_action),
                    onClick = {
                        val body = pending ?: JSONObject().put("operationId", UUID.randomUUID().toString())
                            .put("expectedGeneration", generation).also { pending = it }
                        busy = true
                        error = null
                        scope.launch {
                            try {
                                onRecover(body).fold(
                                    onSuccess = { pending = null },
                                    onFailure = {
                                        if (it is NativeHistoryRejected || (it is ApiException && it.statusCode in 400..499)) pending = null
                                        error = runtimeOperationErrorMessage(context, it)
                                    },
                                )
                                onSettled()
                            } finally { busy = false }
                        }
                    },
                    style = AAButtonStyle.Secondary,
                    enabled = enabled && !busy,
                )
            }
        }
    }
}
