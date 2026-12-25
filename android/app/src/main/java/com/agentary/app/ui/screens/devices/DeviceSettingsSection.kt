package com.agentary.app.ui.screens.devices

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.feature.devices.DeviceSettingsState
import com.agentary.app.ui.designsystem.AASpace
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.LocalAAColors
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.RefreshCw

/** Switches the user chose for this device, saved on the Server and sent to the device. */
@Composable
internal fun DeviceSettingsSection(
    state: DeviceSettingsState,
    onConfirmQuitOnShutdownChange: (Boolean) -> Unit,
    onRetry: () -> Unit,
) {
    val colors = LocalAAColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = AASpace.Touch)
            .padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(
            text = stringResource(R.string.device_settings_confirm_quit_title),
            color = colors.ink,
            style = AAText.rowTitle,
            modifier = Modifier.weight(1f),
        )
        AgentSwitch(
            checked = state.settings?.confirmQuitOnShutdown ?: false,
            enabled = state.canEdit,
            onCheckedChange = onConfirmQuitOnShutdownChange,
        )
    }
    when {
        state.loadFailed -> Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(vertical = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = stringResource(R.string.device_settings_load_failed),
                color = colors.errorText,
                style = AAText.secondary.copy(fontWeight = FontWeight.SemiBold),
                modifier = Modifier.weight(1f),
            )
            SmallActionButton(
                icon = Lucide.RefreshCw,
                label = stringResource(R.string.common_retry),
                danger = false,
                enabled = !state.loading,
                onClick = onRetry,
            )
        }
        state.settings == null -> Text(
            text = stringResource(R.string.device_loading_short),
            color = colors.muted,
            style = AAText.caption,
            modifier = Modifier.padding(vertical = 4.dp),
        )
        else -> Unit
    }
}
