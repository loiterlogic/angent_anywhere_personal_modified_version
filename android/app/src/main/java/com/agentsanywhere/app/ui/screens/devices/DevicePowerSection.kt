package com.agentsanywhere.app.ui.screens.devices

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.agentsanywhere.app.ui.designsystem.AAText
import kotlinx.coroutines.delay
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
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.MonitorOff
import com.composables.icons.lucide.RefreshCw
import com.composables.icons.lucide.Zap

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
    online: Boolean,
    available: Boolean,
    controller: DevicePowerController,
) {
    val state = controller.state
    val power = state.state
    val colors = LocalAAColors.current
    val scope = rememberCoroutineScope()
    var confirmDisplayOff by remember { mutableStateOf(false) }
    var displayOffSentAt by remember { mutableLongStateOf(0L) }
    var nowMillis by remember { mutableLongStateOf(System.currentTimeMillis()) }
    LaunchedEffect(displayOffSentAt) {
        while (System.currentTimeMillis() - displayOffSentAt < 5_000L) {
            nowMillis = System.currentTimeMillis()
            delay(1_000)
        }
        nowMillis = System.currentTimeMillis()
    }
    val secondsSinceDisplayOff = ((nowMillis - displayOffSentAt) / 1_000L).toInt()
    val displayCoolingDown = displayOffSentAt > 0L && secondsSinceDisplayOff < 5

    val canAct = available && state.canAct
    LaunchedEffect(available) {
        if (!available) confirmDisplayOff = false
    }

    SectionBlock(
        title = stringResource(R.string.device_power_section),
        action = {
            if (available && state.error != null) {
                SmallActionButton(
                    icon = Lucide.RefreshCw,
                    label = stringResource(R.string.common_retry),
                    danger = false,
                    enabled = !state.loading,
                    onClick = { scope.launch { controller.refresh() } },
                )
            }
        },
    ) {
        PowerToggleRow(
            title = stringResource(R.string.device_power_inhibit_title),
            description = stringResource(R.string.device_power_inhibit_description),
            checked = power?.inhibited == true,
            enabled = power?.supportsInhibit == true && canAct,
            onCheckedChange = { scope.launch { controller.setInhibit(it) } },
        )

        PowerActionRow(
            title = stringResource(R.string.device_power_display_title),
            description = stringResource(R.string.device_power_display_description),
            label = stringResource(R.string.device_power_display_off),
            enabled = power?.supportsDisplayOff == true && canAct && !displayCoolingDown,
            onClick = { confirmDisplayOff = true },
        )
        if (displayCoolingDown) {
            Text(
                text = stringResource(R.string.device_power_display_sent_ago, secondsSinceDisplayOff),
                style = AAText.caption,
                color = colors.faint,
                modifier = Modifier.padding(bottom = 8.dp),
            )
        }

        if (power?.supportsProfile == true) {
            Text(
                text = stringResource(R.string.device_power_profile_title),
                color = colors.ink,
                style = AAText.cardTitle,
                modifier = Modifier.padding(top = 8.dp),
            )
            Text(
                text = stringResource(
                    R.string.device_power_profile_current,
                    power.profile ?: stringResource(R.string.device_power_profile_unknown),
                ),
                color = colors.muted,
                style = AAText.caption,
            )
            Row(
                modifier = Modifier.padding(bottom = 8.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                ProfileButton(
                    label = stringResource(R.string.device_power_profile_performance),
                    selected = power.profile == "performance",
                    enabled = canAct,
                    onClick = { scope.launch { controller.setProfile("performance") } },
                )
                ProfileButton(
                    label = stringResource(R.string.device_power_profile_balanced),
                    selected = power.profile == "balanced",
                    enabled = canAct,
                    onClick = { scope.launch { controller.setProfile("balanced") } },
                )
                ProfileButton(
                    label = stringResource(R.string.device_power_profile_saver),
                    selected = power.profile == "power-saver",
                    enabled = canAct,
                    onClick = { scope.launch { controller.setProfile("power-saver") } },
                )
            }
        }

        when {
            state.error != null -> Text(
                text = state.error,
                color = colors.errorText,
                style = AAText.secondary.copy(fontWeight = FontWeight.SemiBold),
                modifier = Modifier.padding(vertical = 8.dp),
            )

            !online -> EmptyText(stringResource(R.string.device_power_offline))
        }
    }
    if (confirmDisplayOff && available) {
        DeviceConfirmDialog(
            title = stringResource(R.string.device_power_display_confirm_title),
            body = stringResource(R.string.device_power_display_confirm_body),
            confirmLabel = stringResource(R.string.device_power_display_off),
            danger = true,
            busy = state.loading,
            onDismiss = { confirmDisplayOff = false },
            onConfirm = {
                confirmDisplayOff = false
                if (canAct) scope.launch {
                    if (controller.turnOffDisplay()) {
                        displayOffSentAt = System.currentTimeMillis()
                        nowMillis = displayOffSentAt
                    }
                }
            },
        )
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
                style = AAText.cardTitle,
            )
            Text(
                text = description,
                color = LocalAAColors.current.muted,
                style = AAText.caption,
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
                style = AAText.cardTitle,
            )
            Text(
                text = description,
                color = LocalAAColors.current.muted,
                style = AAText.caption,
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
        danger = false,
        selected = selected,
        enabled = enabled,
        onClick = onClick,
    )
}