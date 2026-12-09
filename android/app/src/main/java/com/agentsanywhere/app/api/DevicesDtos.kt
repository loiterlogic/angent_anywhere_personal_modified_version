package com.agentsanywhere.app.api

import com.agentsanywhere.app.model.ModelConnectionCapability
import com.agentsanywhere.app.model.ModelConnectionStatus
import com.agentsanywhere.app.model.SecretFieldState

data class RemoteDevice(
    val id: String,
    val name: String,
    val deviceOs: String?,
    val status: String,
    val lastSeenAt: String?,
    val createdAt: String?,
    val updatedAt: String?,
    /** "cli", "desktop" and so on; null when the Server does not say. */
    val connectorKind: String? = null,
)

/** Behaviour switches the user chose for one device; see docs/api/device-settings.md. */
data class RemoteDeviceSettings(
    val connectorId: String,
    val confirmQuitOnShutdown: Boolean,
    /** Whether a change reached the online Connector; null for reads. */
    val delivered: Boolean?,
    val serverTime: String?,
)

data class RemoteDeviceCredential(
    val device: RemoteDevice,
    val deviceToken: String,
    val tokenPrefix: String?,
)

/**
 * One health sample from a working device; see docs/api/device-metrics.md.
 * Every section and every field inside it is optional: a desktop tower has no
 * battery, many machines expose no readable fan node, and a container may
 * report nothing at all. Render only what is present, never a fake zero.
 */
data class RemoteDeviceMetrics(
    val connectorId: String,
    /** When the Connector sampled the values (ISO 8601, UTC); prefer it over the receive time. */
    val capturedAt: String?,
    val cpu: RemoteDeviceCpuMetrics?,
    val memory: RemoteDeviceMemoryMetrics?,
    val battery: RemoteDeviceBatteryMetrics?,
    val temperature: RemoteDeviceTemperatureMetrics?,
    val fans: RemoteDeviceFanMetrics?,
    /** "linux", "darwin" or "win32"; null when the Server does not say. */
    val platformSystem: String?,
    val serverTime: String?,
) {
    /** True when the Connector could not read a single section. */
    val isEmpty: Boolean
        get() = cpu == null && memory == null && battery == null && temperature == null && fans == null
}

data class RemoteDeviceCpuMetrics(
    val percent: Double?,
    val cores: Int?,
)

data class RemoteDeviceMemoryMetrics(
    val totalBytes: Long?,
    val usedBytes: Long?,
    val percent: Double?,
)

data class RemoteDeviceBatteryMetrics(
    val percent: Double?,
    val plugged: Boolean?,
    /** Null while charging or full; never render it as 0. */
    val secondsRemaining: Int?,
)

data class RemoteDeviceTemperatureMetrics(
    /** Main figure for the card, the CPU sensor when there is one. */
    val celsius: Double?,
    val cpuCelsius: Double?,
    /** Null on machines without a discrete GPU. */
    val gpuCelsius: Double?,
)

data class RemoteDeviceFanMetrics(
    /** Highest current fan speed. */
    val rpm: Int?,
    val perFanRpm: List<Int> = emptyList(),
)

/** Host power state of a working device; see docs/api/device-power.md. */
data class RemoteDevicePowerState(
    val connectorId: String,
    /** "linux", "darwin" or "win32"; null when the Server does not say. */
    val platform: String?,
    val supportsInhibit: Boolean,
    val supportsDisplayOff: Boolean,
    val supportsProfile: Boolean,
    /** True while the Connector holds a sleep inhibit for this phone's work. */
    val inhibited: Boolean,
    val inhibitSince: String?,
    val profile: String?,
    val availableProfiles: List<String> = emptyList(),
)

data class RemoteDeviceRuntimeList(
    val connectorId: String,
    val runtimes: List<RemoteDeviceRuntime>,
    val serverTime: String?,
)

data class RemoteDeviceRuntime(
    val connectorId: String,
    val runtimeId: String,
    val runtimeType: String,
    val displayName: String,
    val typeDisplayName: String? = null,
    val present: Boolean,
    val configured: Boolean,
    val active: Boolean,
    val status: RemoteDeviceRuntimeStatus,
    val discovery: Map<String, Any?>,
    val metadata: Map<String, Any?> = emptyMap(),
    val schema: Map<String, Any?>?,
    val uiSchema: Map<String, Any?>,
    val defaults: Map<String, Any?> = emptyMap(),
    val config: Map<String, Any?>?,
    val error: Map<String, Any?>?,
    /** Step inside a non-error status (e.g. syncing while starting). Informational only. */
    val phase: Map<String, Any?>? = null,
    val lastDiscoveredAt: String?,
    val updatedAt: String?,
    /** "experimental", "beta" or "stable"; null when the Server does not say. */
    val maturity: String? = null,
    val modelConnection: ModelConnectionCapability? = null,
    val modelConnectionStatus: ModelConnectionStatus? = null,
    /** Write-only values left out of [config], by path such as `modelGateway.apiKey`. */
    val secretFields: Map<String, SecretFieldState> = emptyMap(),
    /** "model-config" when the model configuration created this instance. */
    val managedBy: String? = null,
) {
    val name: String
        get() = displayName
}

data class RemoteRuntimeTypeList(
    val connectorId: String,
    val runtimeTypes: List<RemoteRuntimeType>,
)

/** A runtime type a Connector supports; instances of it are [RemoteDeviceRuntime]s. */
data class RemoteRuntimeType(
    val connectorId: String,
    val runtimeType: String,
    val displayName: String,
    val description: String?,
    val present: Boolean,
    val available: Boolean,
    val reason: String?,
    val recommended: Boolean,
    val recommendationRank: Int?,
    val schema: Map<String, Any?>?,
    val uiSchema: Map<String, Any?>,
    val defaults: Map<String, Any?>,
    /** "single" or "multiple". */
    val instancePolicy: String,
    val maxInstances: Int?,
)

enum class RemoteDeviceRuntimeStatus(val wireValue: String) {
    Stopped("stopped"),
    Discovering("discovering"),
    Available("available"),
    Unavailable("unavailable"),
    Validating("validating"),
    Starting("starting"),
    Running("running"),
    Stopping("stopping"),
    Error("error"),
    Unknown("unknown"),
    ;

    companion object {
        fun fromWireValue(value: String): RemoteDeviceRuntimeStatus {
            return entries.firstOrNull { it.wireValue == value } ?: Unknown
        }
    }
}
