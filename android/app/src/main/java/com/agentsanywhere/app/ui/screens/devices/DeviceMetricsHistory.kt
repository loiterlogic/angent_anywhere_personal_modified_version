package com.agentsanywhere.app.ui.screens.devices

import androidx.compose.runtime.mutableStateListOf
import com.agentsanywhere.app.api.RemoteDeviceMetrics

/**
 * A short rolling window of recent telemetry samples, used to draw the trend
 * sparklines on the device cockpit (DESIGN.md §5.2).
 *
 * The prototype normalises each series against its own recent min/max so small
 * movements stay visible. Keeping the window bounded (60 samples ≈ one minute of
 * polling) keeps the composable cheap and avoids unbounded growth on a page that
 * can stay open for hours.
 */
internal class DeviceMetricsHistory(private val capacity: Int = 60) {
    private val cpuSamples = mutableStateListOf<Float>()
    private val memorySamples = mutableStateListOf<Float>()
    private val temperatureSamples = mutableStateListOf<Float>()
    private val batterySamples = mutableStateListOf<Float>()
    private val fanSamples = mutableStateListOf<Float>()

    val cpu: List<Float> get() = cpuSamples
    val memory: List<Float> get() = memorySamples
    val temperature: List<Float> get() = temperatureSamples
    val battery: List<Float> get() = batterySamples
    val fans: List<Float> get() = fanSamples

    fun record(metrics: RemoteDeviceMetrics) {
        push(cpuSamples, metrics.cpu?.percent?.toFloat())
        push(memorySamples, metrics.memory?.percent?.toFloat())
        push(
            temperatureSamples,
            (metrics.temperature?.cpuCelsius ?: metrics.temperature?.celsius)?.toFloat(),
        )
        push(batterySamples, metrics.battery?.percent?.toFloat())
        push(fanSamples, (metrics.fans?.rpm ?: metrics.fans?.perFanRpm?.maxOrNull())?.toFloat())
    }

    private fun push(target: MutableList<Float>, value: Float?) {
        if (value == null || value.isNaN()) return
        target.add(value)
        while (target.size > capacity) {
            target.removeAt(0)
        }
    }
}
