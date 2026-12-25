package com.agentary.app.ui.screens.devices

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
import com.agentary.app.R
import com.agentary.app.feature.devices.DeviceMetricsController
import com.agentary.app.feature.devices.DeviceMetricsFormat
import com.agentary.app.ui.designsystem.AAMetricCard
import com.agentary.app.ui.designsystem.AAMetricSeverityRules
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.LocalAAColors
import java.time.Instant
import kotlinx.coroutines.delay

/**
 * Live health of the working device. The Connector samples on demand, so the
 * cards poll only while the page is on screen; every field is optional, and a
 * missing value is left out rather than shown as zero.
 */
@Composable
internal fun DeviceMetricsSection(
    connectorId: String,
    online: Boolean,
    controller: DeviceMetricsController,
    visible: Boolean,
) {
    val colors = LocalAAColors.current
    val state = controller.state

    LaunchedEffect(controller, online, visible) {
        if (online && visible) controller.start(this, connectorId) else controller.stop()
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
    LaunchedEffect(metrics?.capturedAt, state.lastUpdatedAt, visible) {
        while (visible) {
            delay(1_000)
            nowMillis = System.currentTimeMillis()
        }
    }
    val ageSeconds = DeviceMetricsFormat.ageSeconds(
        capturedAtMillis = capturedAtMillis ?: state.lastUpdatedAt,
        nowMillis = nowMillis,
    )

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
                if (metrics.isEmpty) {
                    EmptyText(stringResource(R.string.device_metrics_unavailable_short))
                } else {
                    val memPercent = metrics.memory?.percent
                    val batteryPercent = metrics.battery?.percent
                    val tempCelsius = metrics.temperature?.cpuCelsius ?: metrics.temperature?.celsius

                    Column(
                        modifier = Modifier.fillMaxWidth(),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                    ) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(10.dp),
                        ) {
                            AAMetricCard(
                                label = stringResource(R.string.device_metrics_fan),
                                value = DeviceMetricsFormat.rpm(metrics.fans?.rpm) ?: "—",
                                modifier = Modifier.weight(1f),
                            )
                            AAMetricCard(
                                label = stringResource(R.string.device_metrics_memory),
                                value = DeviceMetricsFormat.percent(memPercent) ?: "—",
                                detail = DeviceMetricsFormat.memoryUsage(
                                    metrics.memory?.totalBytes,
                                    metrics.memory?.usedBytes,
                                ),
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
                                severity = AAMetricSeverityRules.battery(batteryPercent, metrics.battery?.plugged),
                                modifier = Modifier.weight(1f),
                            )
                        }
                    }
                }
            }
            state.error != null -> {
                Text(
                    text = metricsErrorText(state.errorStatus, state.error.orEmpty()),
                    color = colors.errorText,
                    style = AAText.body.copy(fontWeight = FontWeight.SemiBold),
                    modifier = Modifier.padding(vertical = 8.dp),
                )
            }
            !online -> EmptyText(stringResource(R.string.device_metrics_offline_short))
            else -> LoadingRow()
        }
    }
}

@Composable
private fun metricsErrorText(status: Int?, message: String): String {
    return when (status) {
        409 -> stringResource(R.string.device_metrics_offline_short)
        501 -> stringResource(R.string.device_metrics_unsupported_short)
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
            text = stringResource(R.string.device_loading_short),
            color = colors.muted,
            style = AAText.body.copy(fontWeight = FontWeight.Medium),
        )
    }
}

private fun String?.toInstantMillis(): Long? {
    if (this.isNullOrBlank()) return null
    return runCatching { Instant.parse(this).toEpochMilli() }.getOrNull()
}
