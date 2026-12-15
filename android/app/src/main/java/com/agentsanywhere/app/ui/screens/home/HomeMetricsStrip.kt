package com.agentsanywhere.app.ui.screens.home

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.Crossfade
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.feature.devices.DeviceMetricsController
import com.agentsanywhere.app.feature.devices.DeviceMetricsFormat
import com.agentsanywhere.app.feature.devices.DeviceMetricsOperations
import com.agentsanywhere.app.model.AgentDevice
import com.agentsanywhere.app.ui.designsystem.AAMotion
import com.agentsanywhere.app.ui.designsystem.AAMetricSeverity
import com.agentsanywhere.app.ui.designsystem.AAMetricSeverityRules
import com.agentsanywhere.app.ui.designsystem.AARadius
import com.agentsanywhere.app.ui.designsystem.AAStatusDot
import com.agentsanywhere.app.ui.designsystem.AASurfaceCard
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.aaSpec
import com.agentsanywhere.app.ui.designsystem.color
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.ChevronRight
import com.composables.icons.lucide.Lucide
import kotlinx.coroutines.delay

/**
 * Compact single-line device health strip under the header (DESIGN.md §5.2).
 *
 * Shows the online machine's name, live `CPU · 内存 · 温度` readouts with
 * threshold-driven semantic colouring, and an `N/M` switcher when several
 * machines are online. Tapping anywhere opens the device detail page. When a
 * reading crosses its threshold a warm notice appears under the strip.
 */
@Composable
internal fun HomeMetricsStrip(
    devices: List<AgentDevice>,
    operations: DeviceMetricsOperations,
    compact: Boolean,
    onOpenDevice: (AgentDevice) -> Unit,
) {
    val onlineDevices = remember(devices) { devices.filter { it.online } }
    val colors = LocalAAColors.current

    if (onlineDevices.isEmpty()) {
        // Calm empty state instead of an empty strip.
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 44.dp)
                .padding(horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = stringResource(R.string.device_metrics_offline),
                style = AAText.secondary,
                color = colors.muted,
                maxLines = 1,
            )
        }
        return
    }

    var activeIndex by rememberSaveable { mutableIntStateOf(0) }
    val safeIndex = activeIndex % onlineDevices.size
    val device = onlineDevices[safeIndex]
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

    val cpuSeverity = AAMetricSeverityRules.cpu(metrics?.cpu?.percent)
    val memSeverity = AAMetricSeverityRules.memory(metrics?.memory?.percent)
    val tempSeverity = AAMetricSeverityRules.temperature(
        metrics?.temperature?.cpuCelsius ?: metrics?.temperature?.celsius,
    )
    val hasAlert = cpuSeverity != AAMetricSeverity.Normal ||
        memSeverity != AAMetricSeverity.Normal ||
        tempSeverity != AAMetricSeverity.Normal
    val cpuLabel = stringResource(R.string.device_metrics_cpu)
    val memoryLabel = stringResource(R.string.device_metrics_memory)

    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        AASurfaceCard(shape = AARadius.Control) {
            Row(
                modifier = Modifier.fillMaxWidth().heightIn(min = 44.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Row(
                    modifier = Modifier
                        .weight(1f)
                        .heightIn(min = 44.dp)
                        .noRippleClickable {
                            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                            onOpenDevice(device)
                        }
                        .padding(start = 12.dp, end = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    AAStatusDot(color = colors.signalLive)
                    Text(
                        text = device.name,
                        modifier = Modifier.weight(1f, fill = false),
                        style = AAText.secondary,
                        color = colors.ink,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(3.dp),
                    ) {
                        if (metrics != null) {
                            Text(
                                text = "$cpuLabel ${DeviceMetricsFormat.percent(metrics.cpu?.percent) ?: "—"}",
                                style = AAText.numeric,
                                color = cpuSeverity.color(default = colors.muted),
                                maxLines = 1,
                            )
                            Text(text = "·", style = AAText.numeric, color = colors.faint)
                            Text(
                                text = "$memoryLabel ${DeviceMetricsFormat.percent(metrics.memory?.percent) ?: "—"}",
                                style = AAText.numeric,
                                color = memSeverity.color(default = colors.muted),
                                maxLines = 1,
                            )
                            Text(text = "·", style = AAText.numeric, color = colors.faint)
                            Text(
                                text = DeviceMetricsFormat.celsius(
                                    metrics.temperature?.cpuCelsius ?: metrics.temperature?.celsius,
                                ) ?: "—",
                                style = AAText.numeric,
                                color = tempSeverity.color(default = colors.muted),
                                maxLines = 1,
                            )
                        } else {
                            Text(
                                text = homeMetricsAge(ageSeconds) ?: stringResource(R.string.device_metrics_loading),
                                style = AAText.numeric,
                                color = colors.muted,
                                maxLines = 1,
                            )
                        }
                    }
                }

                if (onlineDevices.size > 1) {
                    Box(
                        modifier = Modifier
                            .heightIn(min = 44.dp)
                            .padding(horizontal = 12.dp)
                            .noRippleClickable {
                                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                activeIndex = (safeIndex + 1) % onlineDevices.size
                            },
                        contentAlignment = Alignment.Center,
                    ) {
                        Crossfade(
                            targetState = safeIndex,
                            animationSpec = aaSpec(AAMotion.fade()),
                            label = "home-device-switcher",
                        ) { index ->
                            Text(
                                text = "${index + 1}/${onlineDevices.size}",
                                style = AAText.numeric,
                                color = colors.muted,
                                maxLines = 1,
                            )
                        }
                    }
                }
            }
        }

        AnimatedVisibility(
            visible = hasAlert,
            enter = expandVertically(animationSpec = aaSpec(AAMotion.accordion())) +
                fadeIn(animationSpec = aaSpec(AAMotion.fade())),
            exit = shrinkVertically(animationSpec = aaSpec(AAMotion.accordion())) +
                fadeOut(animationSpec = aaSpec(AAMotion.fade())),
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 44.dp)
                    .clip(AARadius.Control)
                    .background(colors.signalWarmSoft)
                    .noRippleClickable { onOpenDevice(device) }
                    .padding(horizontal = 12.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                AAStatusDot(color = colors.signalWarm)
                Text(
                    text = stringResource(R.string.home_metrics_alert),
                    modifier = Modifier.weight(1f),
                    style = AAText.secondary,
                    color = colors.ink,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Icon(
                    imageVector = Lucide.ChevronRight,
                    contentDescription = null,
                    tint = colors.signalWarm,
                    modifier = Modifier.size(16.dp),
                )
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
