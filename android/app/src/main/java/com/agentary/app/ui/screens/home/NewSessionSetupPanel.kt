package com.agentary.app.ui.screens.home

import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.LocalAAColors

@Composable
internal fun NewSessionSetupPanel(
    state: NewSessionSetupState,
    refreshing: Boolean,
    onOpenDevices: () -> Unit,
    onRetry: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalAAColors.current
    val reason = state.reason
    val retry = reason == NewSessionSetupReason.AgentLoadFailed || reason == NewSessionSetupReason.DeviceLoadFailed
    val message = when (reason) {
        NewSessionSetupReason.CheckingDevices, NewSessionSetupReason.CheckingAgents -> return
        NewSessionSetupReason.AgentLoadFailed -> R.string.new_session_agents_unavailable
        NewSessionSetupReason.DeviceLoadFailed -> R.string.new_session_devices_unavailable
        NewSessionSetupReason.NoDevices -> R.string.new_session_connect_device_title
        NewSessionSetupReason.DevicesOffline -> R.string.new_session_devices_offline_title
        NewSessionSetupReason.NeedsAgentSetup -> R.string.new_session_setup_agent_title
        NewSessionSetupReason.NeedsAgentStart -> R.string.new_session_start_agent_title
        NewSessionSetupReason.AgentStarting -> R.string.new_session_agent_starting_title
        else -> R.string.new_session_no_available_agents_short
    }
    val actionLabel = when {
        retry -> R.string.common_retry
        reason == NewSessionSetupReason.NoDevices || reason == NewSessionSetupReason.DevicesOffline ->
            R.string.new_session_view_devices
        else -> R.string.new_session_configure_agent_action
    }
    Box(modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
        Column(
            modifier = Modifier.widthIn(max = 320.dp).fillMaxWidth()
                .verticalScroll(rememberScrollState()).padding(horizontal = 24.dp, vertical = 24.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
        ) {
            Text(
                text = stringResource(message),
                style = AAText.rowTitle,
                color = colors.inkSoft,
                textAlign = TextAlign.Center,
            )
            Spacer(Modifier.height(16.dp))
            Box(Modifier.widthIn(max = 224.dp).fillMaxWidth()) {
                StartChatButton(
                    label = stringResource(actionLabel),
                    enabled = !retry || !refreshing,
                    onClick = if (retry) onRetry else onOpenDevices,
                )
            }
        }
    }
}
