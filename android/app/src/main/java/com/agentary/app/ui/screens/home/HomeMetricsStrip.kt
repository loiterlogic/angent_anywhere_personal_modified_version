package com.agentary.app.ui.screens.home

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.feature.devices.DeviceDataCache
import com.agentary.app.feature.devices.DeviceMetricsController
import com.agentary.app.feature.devices.DeviceMetricsFormat
import com.agentary.app.feature.devices.DeviceMetricsOperations
import com.agentary.app.model.AgentDevice
import com.agentary.app.ui.designsystem.AAMetricSeverityRules
import com.agentary.app.ui.designsystem.AARadius
import com.agentary.app.ui.designsystem.AAStatusDot
import com.agentary.app.ui.designsystem.AASurfaceCard
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.color
import com.agentary.app.ui.designsystem.noRippleClickable
import kotlinx.coroutines.delay

/**
 * Compact device health card under the header (DESIGN.md §5.2).
 *
 * Shows the online machine's name, live `内存 · 温度 · 电池 · 风扇` readouts with
 * threshold-driven semantic colouring, and an `N/M` switcher when several
 * machines are online. Tapping anywhere opens the device detail page.
 */
@Composable
internal fun HomeMetricsStrip(
    devices: List<AgentDevice>,
    operations: DeviceMetricsOperations,
    compact: Boolean,
    onOpenDevice: (AgentDevice) -> Unit,
    modifier: Modifier = Modifier,
    cache: DeviceDataCache? = null,
) {
    val onlineDevices = remember(devices) { devices.filter { it.online } }
    val colors = LocalAAColors.current

    if (onlineDevices.isEmpty()) {
        Row(
            modifier = modifier
                .fillMaxWidth()
                .heightIn(min = 44.dp)
                .padding(horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = stringResource(R.string.device_metrics_offline_short),
                style = AAText.secondary,
                color = colors.muted,
                maxLines = 1,
            )
        }
        return
    }

    val device = onlineDevices.first()
    val haptic = LocalHapticFeedback.current

    val controller = remember(device.id, operations, cache) {
        DeviceMetricsController(operations, cache = cache, initialConnectorId = device.id)
    }
    val state = controller.state

    LaunchedEffect(controller, device.id) {
        controller.start(this, device.id)
    }
    DisposableEffect(controller) {
        onDispose { controller.stop() }
    }

    val metrics = state.metrics
    val capturedAtMillis = remember(metrics?.capturedAt) { metrics?.capturedAt.toInstantMillis() }
    var nowMillis by remember(metrics?.capturedAt, state.lastUpdatedAt) {
        mutableLongStateOf(System.currentTimeMillis())
    }
    LaunchedEffect(metrics?.capturedAt, state.lastUpdatedAt) {
        while (true) {
            delay(1_000)
            nowMillis = System.currentTimeMillis()
        }
    }
    val ageSeconds = DeviceMetricsFormat.ageSeconds(
        capturedAtMillis = capturedAtMillis ?: state.lastUpdatedAt,
        nowMillis = nowMillis,
    )

    val memSeverity = AAMetricSeverityRules.memory(metrics?.memory?.percent)
    val tempSeverity = AAMetricSeverityRules.temperature(
        metrics?.temperature?.cpuCelsius ?: metrics?.temperature?.celsius,
    )
    val batterySeverity = AAMetricSeverityRules.battery(
        metrics?.battery?.percent,
        metrics?.battery?.plugged,
    )
    val memoryLabel = stringResource(R.string.device_metrics_memory)
    val batteryLabel = stringResource(R.string.device_metrics_battery)
    val fanLabel = stringResource(R.string.device_metrics_fan)

    AASurfaceCard(
        modifier = modifier.fillMaxWidth(),
        shape = AARadius.Control,
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .noRippleClickable {
                    haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                    onOpenDevice(device)
                },
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 40.dp)
                    .padding(start = 12.dp, end = 4.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                AAStatusDot(color = colors.signalLive)
                Text(
                    text = device.name,
                    modifier = Modifier.weight(1f),
                    style = AAText.secondary,
                    color = colors.ink,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(start = 12.dp, end = 12.dp, bottom = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                if (metrics != null) {
                    Text(
                        text = "$memoryLabel ${DeviceMetricsFormat.percent(metrics.memory?.percent) ?: "—"}",
                        style = AAText.numeric,
                        color = memSeverity.color(default = colors.signalLive),
                        maxLines = 1,
                    )
                    Text(text = "·", style = AAText.numeric, color = colors.faint)
                    Text(
                        text = DeviceMetricsFormat.celsius(
                            metrics.temperature?.cpuCelsius ?: metrics.temperature?.celsius,
                        ) ?: "—",
                        style = AAText.numeric,
                        color = tempSeverity.color(default = colors.signalLive),
                        maxLines = 1,
                    )
                    Text(text = "·", style = AAText.numeric, color = colors.faint)
                    Text(
                        text = "$batteryLabel ${DeviceMetricsFormat.percent(metrics.battery?.percent) ?: "—"}",
                        style = AAText.numeric,
                        color = batterySeverity.color(default = colors.signalLive),
                        maxLines = 1,
                    )
                    Text(text = "·", style = AAText.numeric, color = colors.faint)
                    Text(
                        text = "$fanLabel ${DeviceMetricsFormat.rpm(metrics.fans?.rpm) ?: "—"}",
                        style = AAText.numeric,
                        color = colors.signalLive,
                        maxLines = 1,
                    )
                } else {
                    Text(
                        text = homeMetricsAge(ageSeconds) ?: stringResource(R.string.device_loading_short),
                        style = AAText.numeric,
                        color = colors.muted,
                        maxLines = 1,
                    )
                }
            }
        }
    }
}

@Composable
private fun homeMetricsAge(seconds: Long?): String? {
    if (seconds == null) return null
    return when {
        seconds < 60L -> stringResource(R.string.device_metrics_age_seconds, seconds)
        seconds < 3_600L -> stringResource(R.string.device_metrics_age_minutes, seconds / 60L)
        else -> stringResource(R.string.device_metrics_age_hours, seconds / 3_600L)
    }
}

private fun String?.toInstantMillis(): Long? {
    if (this.isNullOrBlank()) return null
    return runCatching { java.time.Instant.parse(this).toEpochMilli() }.getOrNull()
}
