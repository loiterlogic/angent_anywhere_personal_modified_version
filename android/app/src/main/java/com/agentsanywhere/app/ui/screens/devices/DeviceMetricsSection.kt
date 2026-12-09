package com.agentsanywhere.app.ui.screens.devices

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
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
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.RemoteDeviceBatteryMetrics
import com.agentsanywhere.app.api.RemoteDeviceCpuMetrics
import com.agentsanywhere.app.api.RemoteDeviceFanMetrics
import com.agentsanywhere.app.api.RemoteDeviceMemoryMetrics
import com.agentsanywhere.app.api.RemoteDeviceTemperatureMetrics
import com.agentsanywhere.app.feature.devices.DeviceMetricsController
import com.agentsanywhere.app.feature.devices.DeviceMetricsFormat
import com.agentsanywhere.app.feature.devices.DeviceMetricsOperations
import com.agentsanywhere.app.ui.designsystem.AAMetricCard
import com.agentsanywhere.app.ui.designsystem.AAMetricSeverityRules
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import java.time.Instant
import kotlinx.coroutines.delay

/** Kept across recompositions; the page disposes it when it is left. */
@Composable
private fun rememberDeviceMetricsController(
    connectorId: String,
    operations: DeviceMetricsOperations,
): DeviceMetricsController {
    return remember(connectorId, operations) { DeviceMetricsController(operations) }
}

/**
 * Live health of the working device. The Connector samples on demand, so the
 * card polls only while the page is on screen; every section and field is
 * optional, and a missing value is left out rather than shown as zero.
 */
@Composable
internal fun DeviceMetricsSection(
    connectorId: String,
    online: Boolean,
    operations: DeviceMetricsOperations,
) {
    val controller = rememberDeviceMetricsController(connectorId, operations)
    val colors = LocalAAColors.current
    val state = controller.state

    LaunchedEffect(controller, online) {
        if (online) controller.start(this, connectorId) else controller.stop()
    }
    DisposableEffect(controller) {
        onDispose { controller.stop() }
    }

    val metrics = state.metrics
    // The Server's sample time is what the age must show; the local receive time is the fallback.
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

    // Rolling in-memory window for the sparklines: the prototype keeps a short
    // recent series so the trend line is locally normalised rather than 0..100.
    val history = remember { DeviceMetricsHistory() }
    LaunchedEffect(metrics) {
        metrics?.let { history.record(it) }
    }

    SectionBlock(
        title = stringResource(R.string.device_metrics_section),
        action = {
            metricsAgeLabel(ageSeconds)?.let { age ->
                Text(
                    text = age,
                    style = AAText.numeric,
                    color = colors.faint,
                    maxLines = 1,
                )
            }
        },
    ) {
        when {
            metrics != null -> {
                // DESIGN.md §5.2: compact two-column cockpit of metric cards with
                // large mono readouts, local-domain sparklines and thin health bars.
                // Ring gauges are explicitly avoided.
                val cpuPercent = metrics.cpu?.percent
                val memPercent = metrics.memory?.percent
                val batteryPercent = metrics.battery?.percent
                val tempCelsius = metrics.temperature?.cpuCelsius ?: metrics.temperature?.celsius

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    AAMetricCard(
                        label = stringResource(R.string.device_metrics_cpu),
                        value = DeviceMetricsFormat.percent(cpuPercent) ?: "—",
                        detail = metrics.cpu?.cores?.let { stringResource(R.string.device_metrics_cores, it) },
                        fraction = cpuPercent?.let { (it / 100.0).toFloat() },
                        samples = history.cpu,
                        severity = AAMetricSeverityRules.cpu(cpuPercent),
                        modifier = Modifier.weight(1f),
                    )
                    AAMetricCard(
                        label = stringResource(R.string.device_metrics_memory),
                        value = DeviceMetricsFormat.percent(memPercent) ?: "—",
                        detail = DeviceMetricsFormat.memoryUsage(
                            metrics.memory?.totalBytes,
                            metrics.memory?.usedBytes,
                        ),
                        fraction = memPercent?.let { (it / 100.0).toFloat() },
                        samples = history.memory,
                        severity = AAMetricSeverityRules.memory(memPercent),
                        modifier = Modifier.weight(1f),
                    )
                }
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp),
                ) {
                    AAMetricCard(
                        label = stringResource(R.string.device_metrics_temperature),
                        value = DeviceMetricsFormat.celsius(tempCelsius) ?: "—",
                        detail = DeviceMetricsFormat.celsius(metrics.temperature?.gpuCelsius)
                            ?.let { stringResource(R.string.device_metrics_temperature_gpu, it) },
                        fraction = tempCelsius?.let { (it / 100.0).toFloat() },
                        samples = history.temperature,
                        severity = AAMetricSeverityRules.temperature(tempCelsius),
                        modifier = Modifier.weight(1f),
                    )
                    AAMetricCard(
                        label = stringResource(R.string.device_metrics_battery),
                        value = DeviceMetricsFormat.percent(batteryPercent) ?: "—",
                        detail = when (metrics.battery?.plugged) {
                            true -> stringResource(R.string.device_metrics_battery_charging)
                            false -> stringResource(R.string.device_metrics_battery_on_battery)
                            null -> null
                        },
                        fraction = batteryPercent?.let { (it / 100.0).toFloat() },
                        samples = history.battery,
                        severity = AAMetricSeverityRules.battery(batteryPercent, metrics.battery?.plugged),
                        modifier = Modifier.weight(1f),
                    )
                }
                metrics.fans?.let { fans ->
                    AAMetricCard(
                        label = stringResource(R.string.device_metrics_fans),
                        value = DeviceMetricsFormat.rpm(fans.rpm ?: fans.perFanRpm.maxOrNull()) ?: "—",
                        samples = history.fans,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
                if (metrics.isEmpty) {
                    EmptyText(stringResource(R.string.device_metrics_unavailable))
                }
            }
            state.error != null -> {
                Text(
                    text = metricsErrorText(state.errorStatus, state.error.orEmpty()),
                    color = colors.errorText,
                    fontSize = 12.5.sp,
                    fontWeight = FontWeight.SemiBold,
                    lineHeight = 17.sp,
                    modifier = Modifier.padding(vertical = 8.dp),
                )
            }
            !online -> EmptyText(stringResource(R.string.device_metrics_offline))
            else -> LoadingRow()
        }
    }

    if (metrics != null && state.error != null) {
        // The rows stay usable; the stale age above is what tells the user the poll is failing.
        Text(
            text = stringResource(R.string.device_metrics_stale),
            color = colors.muted,
            fontSize = 11.5.sp,
            fontWeight = FontWeight.Medium,
            lineHeight = 15.sp,
        )
    }
}

@Composable
private fun metricsErrorText(status: Int?, message: String): String {
    return when (status) {
        409 -> stringResource(R.string.device_metrics_offline)
        501 -> stringResource(R.string.device_metrics_unsupported)
        502 -> stringResource(R.string.device_metrics_invalid_payload)
        401 -> stringResource(R.string.device_metrics_sign_in_again)
        else -> message.ifBlank { stringResource(R.string.device_metrics_load_failed) }
    }
}

@Composable
private fun metricsAgeLabel(seconds: Long?): String? {
    if (seconds == null) return null
    return when {
        seconds < 60L -> stringResource(R.string.device_metrics_age_seconds, seconds)
        seconds < 3_600L -> stringResource(R.string.device_metrics_age_minutes, seconds / 60L)
        else -> stringResource(R.string.device_metrics_age_hours, seconds / 3_600L)
    }
}






/** One metric: label on the left, the reading and its detail on the right. */

@Composable
private fun LoadingRow() {
    val colors = LocalAAColors.current

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 44.dp)
            .padding(vertical = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        CircularProgressIndicator(
            color = colors.faint,
            strokeWidth = 2.dp,
            modifier = Modifier.size(14.dp),
        )
        Text(
            text = stringResource(R.string.device_metrics_loading),
            color = colors.muted,
            fontSize = 12.5.sp,
            fontWeight = FontWeight.Medium,
        )
    }
}

private fun String?.toInstantMillis(): Long? {
    if (this.isNullOrBlank()) return null
    return runCatching { Instant.parse(this).toEpochMilli() }.getOrNull()
}
