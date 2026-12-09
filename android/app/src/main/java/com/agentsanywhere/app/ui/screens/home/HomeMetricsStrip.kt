package com.agentsanywhere.app.ui.screens.home

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.feature.devices.DeviceMetricsController
import com.agentsanywhere.app.feature.devices.DeviceMetricsFormat
import com.agentsanywhere.app.feature.devices.DeviceMetricsOperations
import com.agentsanywhere.app.model.AgentDevice
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import kotlinx.coroutines.delay

/**
 * The working machine's live health, on the home screen.
 *
 * The device page has the full row-by-row card; this is the compact strip for
 * the screen the user actually looks at. It reads the same endpoint through the
 * same [DeviceMetricsController], so the polling rules, the caching and the
 * "missing value is not zero" behaviour are identical — only the layout differs.
 *
 * Only the device that is currently online is watched: a phone with two paired
 * machines would otherwise poll an offline one forever.
 */
@Composable
internal fun HomeMetricsStrip(
    devices: List<AgentDevice>,
    operations: DeviceMetricsOperations,
    compact: Boolean,
    onOpenDevice: (AgentDevice) -> Unit,
) {
    val device = remember(devices) { devices.firstOrNull { it.online } } ?: return
    val colors = LocalAAColors.current
    val haptic = LocalHapticFeedback.current
    val controller = remember(device.id, operations) { DeviceMetricsController(operations) }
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

    val darkMode = colors.canvas == Color(0xFF09090B)
    val shape = RoundedCornerShape(18.dp)
    val surface = colors.raisedSurface
    val border = if (darkMode) Color.Transparent else Color(0xFFE7E6E2)
    val interactionSource = remember { MutableInteractionSource() }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(surface)
            .border(1.dp, border, shape)
            .clickable(
                interactionSource = interactionSource,
                indication = null,
            ) {
                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                onOpenDevice(device)
            }
            .padding(horizontal = if (compact) 12.dp else 14.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = device.name,
                modifier = Modifier.weight(1f),
                color = colors.ink,
                fontSize = 13.sp,
                fontWeight = FontWeight.Bold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            val age = homeMetricsAge(ageSeconds)
            if (age != null) {
                Text(
                    text = age,
                    color = colors.faint,
                    fontSize = 10.5.sp,
                    fontFamily = FontFamily.Monospace,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                )
            }
        }

        when {
            metrics != null -> {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(if (compact) 6.dp else 10.dp),
                ) {
                    MetricCell(
                        label = stringResource(R.string.device_metrics_cpu),
                        value = DeviceMetricsFormat.percent(metrics.cpu?.percent),
                        modifier = Modifier.weight(1f),
                    )
                    MetricCell(
                        label = stringResource(R.string.device_metrics_memory),
                        value = DeviceMetricsFormat.percent(metrics.memory?.percent),
                        modifier = Modifier.weight(1f),
                    )
                    MetricCell(
                        label = stringResource(R.string.device_metrics_battery),
                        value = DeviceMetricsFormat.percent(metrics.battery?.percent),
                        modifier = Modifier.weight(1f),
                    )
                    MetricCell(
                        label = stringResource(R.string.device_metrics_temperature),
                        value = DeviceMetricsFormat.celsius(
                            metrics.temperature?.cpuCelsius ?: metrics.temperature?.celsius,
                        ),
                        modifier = Modifier.weight(1f),
                    )
                    MetricCell(
                        label = stringResource(R.string.device_metrics_fans),
                        value = DeviceMetricsFormat.rpm(
                            metrics.fans?.rpm ?: metrics.fans?.perFanRpm?.maxOrNull(),
                        ),
                        modifier = Modifier.weight(1f),
                    )
                }
                if (metrics.isEmpty) {
                    Text(
                        text = stringResource(R.string.device_metrics_unavailable),
                        color = colors.muted,
                        fontSize = 11.5.sp,
                        fontWeight = FontWeight.Medium,
                    )
                }
            }
            state.error != null -> {
                Text(
                    text = homeMetricsError(state.errorStatus),
                    color = colors.muted,
                    fontSize = 11.5.sp,
                    fontWeight = FontWeight.Medium,
                    lineHeight = 15.sp,
                )
            }
            else -> {
                Text(
                    text = stringResource(R.string.device_metrics_loading),
                    color = colors.muted,
                    fontSize = 11.5.sp,
                    fontWeight = FontWeight.Medium,
                )
            }
        }
    }
}

/** One reading: the label above, the value below, both centred. */
@Composable
private fun MetricCell(
    label: String,
    value: String?,
    modifier: Modifier = Modifier,
) {
    val colors = LocalAAColors.current
    Column(
        modifier = modifier,
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(1.dp),
    ) {
        Text(
            text = label,
            color = colors.faint,
            fontSize = 10.sp,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        // A dash, never "0", when the machine has no such sensor.
        Text(
            text = value ?: "—",
            color = if (value == null) colors.faint else colors.ink,
            fontSize = 13.sp,
            fontWeight = FontWeight.Bold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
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

@Composable
private fun homeMetricsError(status: Int?): String {
    return when (status) {
        409 -> stringResource(R.string.device_metrics_offline)
        501 -> stringResource(R.string.device_metrics_unsupported)
        502 -> stringResource(R.string.device_metrics_invalid_payload)
        401 -> stringResource(R.string.device_metrics_sign_in_again)
        else -> stringResource(R.string.device_metrics_load_failed)
    }
}

private fun String?.toInstantMillis(): Long? {
    if (this.isNullOrBlank()) return null
    return runCatching { java.time.Instant.parse(this).toEpochMilli() }.getOrNull()
}
