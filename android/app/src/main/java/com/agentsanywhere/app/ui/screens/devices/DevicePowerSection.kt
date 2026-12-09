package com.agentsanywhere.app.ui.screens.devices

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import kotlinx.coroutines.launch
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.feature.devices.DevicePowerController
import com.agentsanywhere.app.feature.devices.DevicePowerOperations
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.MonitorOff
import com.composables.icons.lucide.Zap

/** Kept across recompositions; the page disposes it when it is left. */
@Composable
private fun rememberDevicePowerController(
    connectorId: String,
    operations: DevicePowerOperations,
): DevicePowerController {
    return remember(connectorId, operations) { DevicePowerController(operations) }
}

/**
 * Power control for the working device. The Connector is the only one that can
 * do it, so the card is renderable only when the page is online; every field is
 * optional, and a missing value is left out rather than shown as a false off.
 *
 * The three controls stay separate because they do not pull the same way:
 * staying awake protects running work, turning the panel off saves real
 * wattage, and a profile trades battery for throughput.
 */
@Composable
internal fun DevicePowerSection(
    connectorId: String,
    online: Boolean,
    operations: DevicePowerOperations,
) {
    val controller = rememberDevicePowerController(connectorId, operations)
    val state = controller.state
    val power = state.state
    val colors = LocalAAColors.current
    val scope = rememberCoroutineScope()

    LaunchedEffect(controller, online) {
        if (online) controller.refresh(connectorId)
    }

    SectionBlock(title = stringResource(R.string.device_power_section)) {
        PowerToggleRow(
            title = stringResource(R.string.device_power_inhibit_title),
            description = stringResource(R.string.device_power_inhibit_description),
            checked = power?.inhibited == true,
            enabled = power?.supportsInhibit == true && !state.loading,
            onCheckedChange = { scope.launch { controller.setInhibit(connectorId, it) } },
        )

        PowerActionRow(
            title = stringResource(R.string.device_power_display_title),
            description = stringResource(R.string.device_power_display_description),
            label = stringResource(R.string.device_power_display_off),
            enabled = power?.supportsDisplayOff == true && !state.loading,
            onClick = { scope.launch { controller.turnOffDisplay(connectorId) } },
        )

        if (power?.supportsProfile == true) {
            Text(
                text = stringResource(R.string.device_power_profile_title),
                color = colors.ink,
                fontSize = 16.5.sp,
                fontWeight = FontWeight.Bold,
                modifier = Modifier.padding(top = 8.dp),
            )
            Text(
                text = stringResource(
                    R.string.device_power_profile_current,
                    power.profile ?: stringResource(R.string.device_power_profile_unknown),
                ),
                color = colors.muted,
                fontSize = 11.5.sp,
                fontWeight = FontWeight.Medium,
                lineHeight = 15.sp,
            )
            Row(
                modifier = Modifier.padding(bottom = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                ProfileButton(
                    label = stringResource(R.string.device_power_profile_performance),
                    selected = power.profile == "performance",
                    enabled = !state.loading,
                    onClick = { scope.launch { controller.setProfile(connectorId, "performance") } },
                )
                ProfileButton(
                    label = stringResource(R.string.device_power_profile_balanced),
                    selected = power.profile == "balanced",
                    enabled = !state.loading,
                    onClick = { scope.launch { controller.setProfile(connectorId, "balanced") } },
                )
                ProfileButton(
                    label = stringResource(R.string.device_power_profile_saver),
                    selected = power.profile == "power-saver",
                    enabled = !state.loading,
                    onClick = { scope.launch { controller.setProfile(connectorId, "power-saver") } },
                )
            }
        }

        when {
            state.error != null -> Text(
                text = state.error,
                color = colors.errorText,
                fontSize = 12.5.sp,
                fontWeight = FontWeight.SemiBold,
                lineHeight = 17.sp,
                modifier = Modifier.padding(vertical = 8.dp),
            )

            !online -> EmptyText(stringResource(R.string.device_power_offline))
        }
    }
}

@Composable
private fun PowerToggleRow(
    title: String,
    description: String,
    checked: Boolean,
    enabled: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = title,
                color = LocalAAColors.current.ink,
                fontSize = 16.5.sp,
                fontWeight = FontWeight.Bold,
            )
            Text(
                text = description,
                color = LocalAAColors.current.muted,
                fontSize = 11.5.sp,
                fontWeight = FontWeight.Medium,
                lineHeight = 15.sp,
            )
        }
        AgentSwitch(checked = checked, enabled = enabled, onCheckedChange = onCheckedChange)
    }
}

@Composable
private fun PowerActionRow(
    title: String,
    description: String,
    label: String,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = title,
                color = LocalAAColors.current.ink,
                fontSize = 16.5.sp,
                fontWeight = FontWeight.Bold,
            )
            Text(
                text = description,
                color = LocalAAColors.current.muted,
                fontSize = 11.5.sp,
                fontWeight = FontWeight.Medium,
                lineHeight = 15.sp,
            )
        }
        SmallActionButton(
            icon = Lucide.MonitorOff,
            label = label,
            danger = false,
            enabled = enabled,
            onClick = onClick,
        )
    }
}

@Composable
private fun ProfileButton(
    label: String,
    selected: Boolean,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    SmallActionButton(
        icon = Lucide.Zap,
        label = label,
        danger = selected,
        enabled = enabled,
        onClick = onClick,
    )
}