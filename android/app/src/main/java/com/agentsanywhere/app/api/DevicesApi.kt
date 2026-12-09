package com.agentsanywhere.app.api

import org.json.JSONObject

class DevicesApi(
    private val client: ApiClient = ApiClient(),
) {
    fun listDevices(
        serverUrl: String,
        authorizationToken: String,
    ): List<RemoteDevice> {
        return client.getJson(
            serverUrl = serverUrl,
            path = "/connectors",
            authorizationToken = authorizationToken,
        ).optJSONArray("connectors").toObjectList { toRemoteDevice() }
    }

    fun getDevice(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
    ): RemoteDevice {
        return client.getJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}",
            authorizationToken = authorizationToken,
        ).getJSONObject("connector").toRemoteDevice()
    }

    fun createDevice(
        serverUrl: String,
        authorizationToken: String,
        name: String,
    ): RemoteDeviceCredential {
        val response = client.postJson(
            serverUrl = serverUrl,
            path = "/connectors",
            body = JSONObject().put("name", name),
            authorizationToken = authorizationToken,
        )
        return RemoteDeviceCredential(
            device = response.getJSONObject("connector").toRemoteDevice(),
            deviceToken = response.getString("connectorToken"),
            tokenPrefix = response.optNullableString("tokenPrefix"),
        )
    }

    fun updateDevice(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
        name: String,
    ): RemoteDevice {
        return client.patchJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}",
            body = JSONObject().put("name", name),
            authorizationToken = authorizationToken,
        ).getJSONObject("connector").toRemoteDevice()
    }

    fun deleteDevice(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
    ) {
        client.deleteJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}",
            authorizationToken = authorizationToken,
        )
    }

    fun revokeDevice(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
    ): RemoteDeviceCredential {
        val response = client.postJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/revoke",
            body = JSONObject(),
            authorizationToken = authorizationToken,
        )
        return RemoteDeviceCredential(
            device = response.getJSONObject("connector").toRemoteDevice(),
            deviceToken = response.getString("connectorToken"),
            tokenPrefix = response.optNullableString("tokenPrefix"),
        )
    }

    fun getDeviceSettings(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
    ): RemoteDeviceSettings {
        return client.getJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/device-settings",
            authorizationToken = authorizationToken,
        ).toRemoteDeviceSettings(deviceId)
    }

    /** Saves the given switches only; the Server keeps the others. */
    fun updateDeviceSettings(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
        confirmQuitOnShutdown: Boolean,
    ): RemoteDeviceSettings {
        return client.patchJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/device-settings",
            body = JSONObject().put("confirmQuitOnShutdown", confirmQuitOnShutdown),
            authorizationToken = authorizationToken,
        ).toRemoteDeviceSettings(deviceId)
    }

    /** One health sample; the device page polls it while it is open. See docs/api/device-metrics.md. */
    fun getDeviceMetrics(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
    ): RemoteDeviceMetrics {
        return client.getJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/metrics",
            authorizationToken = authorizationToken,
        ).toRemoteDeviceMetrics(deviceId)
    }

    /** Current power state; the device page reads it when it opens. */
    fun getDevicePower(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
    ): RemoteDevicePowerState {
        return client.getJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/power",
            authorizationToken = authorizationToken,
        ).toRemoteDevicePowerState(deviceId)
    }

    /** Acquires or releases the sleep inhibit on the working device. */
    fun setDeviceSleepInhibit(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
        active: Boolean,
    ): RemoteDevicePowerState {
        return client.postJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/power/inhibit",
            body = JSONObject().put("active", active),
            authorizationToken = authorizationToken,
        ).toRemoteDevicePowerState(deviceId)
    }

    /** Blanks the working device's display; any local input brings it back. */
    fun turnOffDeviceDisplay(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
    ): RemoteDevicePowerState {
        return client.postJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/power/display",
            authorizationToken = authorizationToken,
        ).toRemoteDevicePowerState(deviceId)
    }

    /** Sets the power profile; [profile] is one of the Server's allowlisted names. */
    fun setDevicePowerProfile(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
        profile: String,
    ): RemoteDevicePowerState {
        return client.postJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/power/profile",
            body = JSONObject().put("profile", profile),
            authorizationToken = authorizationToken,
        ).toRemoteDevicePowerState(deviceId)
    }

    fun listDeviceRuntimes(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
    ): RemoteDeviceRuntimeList {
        return client.getJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/runtimes",
            authorizationToken = authorizationToken,
        ).toRemoteDeviceRuntimeList(deviceId)
    }

    fun discoverDeviceRuntimes(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
    ): RemoteDeviceRuntimeList {
        return client.postJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/runtimes/discover",
            authorizationToken = authorizationToken,
        ).toRemoteDeviceRuntimeList(deviceId)
    }

    fun listDeviceRuntimeTypes(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
    ): RemoteRuntimeTypeList {
        return client.getJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/runtime-types",
            authorizationToken = authorizationToken,
        ).toRemoteRuntimeTypeList(deviceId)
    }

    /** Asks the Connector to report its runtime types again, e.g. after installing an Agent. */
    fun discoverDeviceRuntimeTypes(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
    ): RemoteRuntimeTypeList {
        return client.postJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/runtime-types/discover",
            authorizationToken = authorizationToken,
        ).toRemoteRuntimeTypeList(deviceId)
    }

    fun createDeviceRuntime(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
        runtimeType: String,
        name: String,
        config: Map<String, Any?>,
        active: Boolean,
    ): RemoteDeviceRuntime {
        val body = JSONObject()
            .put("runtimeType", runtimeType)
            .put("name", name)
            .put("config", config.toJsonObject())
            .put("active", active)
        return client.postJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/runtimes",
            body = body,
            authorizationToken = authorizationToken,
        ).toRemoteDeviceRuntime(deviceId)
    }

    fun renameDeviceRuntime(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
        runtimeId: String,
        name: String,
    ): RemoteDeviceRuntime {
        return client.patchJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/runtimes/${runtimeId.urlEncode()}",
            body = JSONObject().put("name", name),
            authorizationToken = authorizationToken,
        ).toRemoteDeviceRuntime(deviceId)
    }

    fun putDeviceRuntimeConfig(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
        runtimeId: String,
        config: Map<String, Any?>,
    ): RemoteDeviceRuntime {
        return client.putJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/runtimes/${runtimeId.urlEncode()}/config",
            body = JSONObject().put("config", config.toJsonObject()),
            authorizationToken = authorizationToken,
        ).toRemoteDeviceRuntime(deviceId)
    }

    fun setDeviceRuntimeActive(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
        runtimeId: String,
        active: Boolean,
    ): RemoteDeviceRuntime {
        return client.putJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/runtimes/${runtimeId.urlEncode()}/active",
            body = JSONObject().put("active", active),
            authorizationToken = authorizationToken,
        ).toRemoteDeviceRuntime(deviceId)
    }

    fun deleteDeviceRuntimeConfig(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
        runtimeId: String,
    ): RemoteDeviceRuntime {
        return client.deleteJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/runtimes/${runtimeId.urlEncode()}/config",
            authorizationToken = authorizationToken,
        ).toRemoteDeviceRuntime(deviceId)
    }

    fun getDeviceRuntimeCapabilities(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
        runtimeId: String,
    ): RemoteRuntimeCapabilities {
        return client.getJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/runtimes/${runtimeId.urlEncode()}/capabilities",
            authorizationToken = authorizationToken,
        ).toRemoteRuntimeCapabilities(deviceId)
    }

    fun getDeviceRuntimeModelCatalog(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
        runtimeId: String,
    ): RemoteRuntimeModelCatalogResponse {
        return client.getJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/runtimes/${runtimeId.urlEncode()}/catalogs/model",
            authorizationToken = authorizationToken,
        ).toRemoteRuntimeModelCatalogResponse(runtimeId)
    }

    fun getDeviceRuntimePermissionCatalog(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
        runtimeId: String,
    ): RemoteRuntimePermissionCatalogResponse {
        return client.getJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/runtimes/${runtimeId.urlEncode()}/catalogs/permission",
            authorizationToken = authorizationToken,
        ).toRemoteRuntimePermissionCatalogResponse(runtimeId)
    }

    fun claimPairing(
        serverUrl: String,
        authorizationToken: String,
        code: String,
        name: String,
        deviceId: String,
        deviceToken: String,
    ): RemoteDevice {
        val body = JSONObject().apply {
            put("code", code)
            put("name", name)
            put("serverUrl", serverUrl)
            put("connectorId", deviceId)
            put("connectorToken", deviceToken)
        }
        return client.postJson(
            serverUrl = serverUrl,
            path = "/pairing/claim",
            body = body,
            authorizationToken = authorizationToken,
        ).getJSONObject("connector").toRemoteDevice()
    }

    internal fun parseDevice(value: JSONObject): RemoteDevice = value.toRemoteDevice()

    internal fun parseDeviceSettings(value: JSONObject, fallbackConnectorId: String): RemoteDeviceSettings =
        value.toRemoteDeviceSettings(fallbackConnectorId)

    internal fun parseDeviceMetrics(value: JSONObject, fallbackConnectorId: String): RemoteDeviceMetrics =
        value.toRemoteDeviceMetrics(fallbackConnectorId)

    /** One runtime from the dashboard snapshot, or null when its identity is not valid. */
    internal fun parseDeviceRuntime(value: JSONObject): RemoteDeviceRuntime? {
        val connectorId = value.optString("connectorId")
        if (connectorId.isBlank()) return null
        return value.toRemoteDeviceRuntime(connectorId).takeIf { runtime ->
            runtime.runtimeType.isValidRuntimeType() &&
                runtime.runtimeId.isValidRuntimeInstanceId(runtime.runtimeType)
        }
    }

    private fun JSONObject.toRemoteDevice(): RemoteDevice {
        return RemoteDevice(
            id = getString("id"),
            name = optString("name", "Device").ifBlank { "Device" },
            deviceOs = optNullableString("deviceOs"),
            status = optString("status", "offline"),
            lastSeenAt = optNullableString("lastSeenAt"),
            createdAt = optNullableString("createdAt"),
            updatedAt = optNullableString("updatedAt"),
            connectorKind = optNullableString("connectorKind"),
        )
    }

    private fun JSONObject.toRemoteDeviceSettings(fallbackConnectorId: String): RemoteDeviceSettings {
        val settings = optJSONObject("settings")
        return RemoteDeviceSettings(
            connectorId = optString("connectorId", fallbackConnectorId).ifBlank { fallbackConnectorId },
            confirmQuitOnShutdown = settings?.optNullableBoolean("confirmQuitOnShutdown") ?: false,
            delivered = optNullableBoolean("delivered"),
            serverTime = optNullableString("serverTime"),
        )
    }

    internal fun parseRuntimeTypeList(value: JSONObject, fallbackConnectorId: String): RemoteRuntimeTypeList =
        value.toRemoteRuntimeTypeList(fallbackConnectorId)

    private fun JSONObject.toRemoteDevicePowerState(fallbackConnectorId: String): RemoteDevicePowerState {
        val supported = optJSONObject("supported")
        return RemoteDevicePowerState(
            connectorId = optString("connectorId", fallbackConnectorId).ifBlank { fallbackConnectorId },
            platform = optNullableString("platform"),
            supportsInhibit = supported?.optNullableBoolean("inhibit") == true,
            supportsDisplayOff = supported?.optNullableBoolean("displayOff") == true,
            supportsProfile = supported?.optNullableBoolean("profile") == true,
            inhibited = optNullableBoolean("inhibited") == true,
            inhibitSince = optNullableString("inhibitSince"),
            profile = optNullableString("profile"),
            availableProfiles = optJSONArray("availableProfiles").toStringList(),
        )
    }

    private fun JSONObject.toRemoteDeviceMetrics(fallbackConnectorId: String): RemoteDeviceMetrics {
        return RemoteDeviceMetrics(
            connectorId = optString("connectorId", fallbackConnectorId).ifBlank { fallbackConnectorId },
            capturedAt = optNullableString("capturedAt"),
            cpu = optJSONObject("cpu")?.let { cpu ->
                RemoteDeviceCpuMetrics(
                    percent = cpu.optNullableDouble("percent"),
                    cores = cpu.optNullableInt("cores"),
                )
            },
            memory = optJSONObject("memory")?.let { memory ->
                RemoteDeviceMemoryMetrics(
                    totalBytes = memory.optNullableLong("totalBytes"),
                    usedBytes = memory.optNullableLong("usedBytes"),
                    percent = memory.optNullableDouble("percent"),
                )
            },
            battery = optJSONObject("battery")?.let { battery ->
                RemoteDeviceBatteryMetrics(
                    percent = battery.optNullableDouble("percent"),
                    plugged = battery.optNullableBoolean("plugged"),
                    secondsRemaining = battery.optNullableInt("secondsRemaining"),
                )
            },
            temperature = optJSONObject("temperature")?.let { temperature ->
                RemoteDeviceTemperatureMetrics(
                    celsius = temperature.optNullableDouble("celsius"),
                    cpuCelsius = temperature.optNullableDouble("cpuCelsius"),
                    gpuCelsius = temperature.optNullableDouble("gpuCelsius"),
                )
            },
            fans = optJSONObject("fans")?.let { fans ->
                RemoteDeviceFanMetrics(
                    rpm = fans.optNullableInt("rpm"),
                    perFanRpm = fans.optJSONArray("perFanRpm").toIntList(),
                )
            },
            platformSystem = optJSONObject("platform")?.optNullableString("system"),
            serverTime = optNullableString("serverTime"),
        )
    }

    private fun JSONObject.toRemoteRuntimeTypeList(
        fallbackConnectorId: String,
    ): RemoteRuntimeTypeList {
        val connectorId = optString("connectorId", fallbackConnectorId).ifBlank { fallbackConnectorId }
        return RemoteRuntimeTypeList(
            connectorId = connectorId,
            runtimeTypes = optJSONArray("runtimeTypes")
                .toObjectList { toRemoteRuntimeType(connectorId) }
                .filter { it.runtimeType.isValidRuntimeType() },
        )
    }

    private fun JSONObject.toRemoteRuntimeType(connectorId: String): RemoteRuntimeType {
        val runtimeType = optString("runtimeType")
        // The same schema also travels inside the type's config schema descriptor.
        val descriptor = optJSONObject("configSchema")
        return RemoteRuntimeType(
            connectorId = connectorId,
            runtimeType = runtimeType,
            displayName = optNullableString("displayName") ?: runtimeType,
            description = optNullableString("description"),
            present = optBoolean("present", false),
            available = optBoolean("available", true),
            reason = optNullableString("reason"),
            recommended = optBoolean("recommended", false),
            recommendationRank = optNullableInt("recommendationRank"),
            schema = (optJSONObject("schema") ?: descriptor?.optJSONObject("schema"))?.toMap(),
            uiSchema = (optJSONObject("uiSchema") ?: descriptor?.optJSONObject("uiSchema")).toMap(),
            defaults = (optJSONObject("defaults") ?: descriptor?.optJSONObject("defaults")).toMap(),
            instancePolicy = optString("instancePolicy", "single").ifBlank { "single" },
            maxInstances = optNullableInt("maxInstances"),
        )
    }

    private fun JSONObject.toRemoteDeviceRuntimeList(
        fallbackConnectorId: String,
    ): RemoteDeviceRuntimeList {
        val connectorId = optString("connectorId", fallbackConnectorId).ifBlank { fallbackConnectorId }
        return RemoteDeviceRuntimeList(
            connectorId = connectorId,
            runtimes = optJSONArray("runtimes")
                .toObjectList { toRemoteDeviceRuntime(connectorId) }
                .filter { runtime ->
                    runtime.runtimeType.isValidRuntimeType() &&
                        runtime.runtimeId.isValidRuntimeInstanceId(runtime.runtimeType)
                },
            serverTime = optNullableString("serverTime"),
        )
    }

    private fun JSONObject.toRemoteDeviceRuntime(
        fallbackConnectorId: String,
    ): RemoteDeviceRuntime {
        val legacyRuntime = optNullableString("runtime")
        val runtimeId = optNullableString("runtimeId") ?: legacyRuntime.orEmpty()
        val reportedRuntimeType = optNullableString("runtimeType")
        val runtimeType = legacyRuntime ?: when {
            runtimeId.isValidRuntimeType() -> runtimeId
            else -> reportedRuntimeType.orEmpty()
        }
        val displayName = optNullableString("displayName")
            ?: optNullableString("name")
            ?: runtimeType
        return RemoteDeviceRuntime(
            connectorId = optString("connectorId", fallbackConnectorId).ifBlank { fallbackConnectorId },
            runtimeId = runtimeId,
            runtimeType = runtimeType,
            displayName = displayName,
            typeDisplayName = optNullableString("typeDisplayName"),
            present = optBoolean("present", false),
            configured = optBoolean("configured", false),
            active = optBoolean("active", false),
            status = RemoteDeviceRuntimeStatus.fromWireValue(optString("status", "unknown")),
            discovery = optJSONObject("discovery").toMap(),
            metadata = optJSONObject("metadata").toMap(),
            schema = optJSONObject("schema")?.toMap(),
            uiSchema = optJSONObject("uiSchema").toMap(),
            defaults = optJSONObject("defaults").toMap(),
            config = optJSONObject("config")?.toMap(),
            error = optJSONObject("error")?.toMap(),
            phase = optJSONObject("phase")?.toMap(),
            lastDiscoveredAt = optNullableString("lastDiscoveredAt"),
            updatedAt = optNullableString("updatedAt"),
            maturity = optNullableString("maturity"),
            modelConnection = optJSONObject("modelConnection")?.toModelConnectionCapability(),
            modelConnectionStatus = optJSONObject("modelConnectionStatus")?.toModelConnectionStatus(),
            secretFields = optJSONObject("secretFields").toSecretFields(),
            managedBy = optNullableString("managedBy"),
        )
    }

    private fun JSONObject.toRemoteRuntimeCapabilities(
        fallbackConnectorId: String,
    ): RemoteRuntimeCapabilities {
        val capabilitySet = optJSONObject("capabilitySet")
        return RemoteRuntimeCapabilities(
            connectorId = optString("connectorId", fallbackConnectorId).ifBlank { fallbackConnectorId },
            capabilitySet = RemoteRuntimeCapabilitySet(
                revision = capabilitySet?.optLong("revision", 0L) ?: 0L,
                capabilities = capabilitySet
                    ?.optJSONArray("capabilities")
                    .toObjectList { toRemoteRuntimeCapability() },
            ),
            serverTime = optNullableString("serverTime"),
        )
    }

    private fun JSONObject.toRemoteRuntimeCapability(): RemoteRuntimeCapability {
        return RemoteRuntimeCapability(
            capabilityId = optString("capabilityId", ""),
            version = optString("version", "1").ifBlank { "1" },
            scope = optString("scope", "runtime").ifBlank { "runtime" },
            runtime = optNullableString("runtime"),
            sessionId = optNullableString("sessionId"),
            supported = optBoolean("supported", true),
            available = optBoolean("available", true),
            allowed = optBoolean("allowed", true),
            unavailableReason = optNullableString("unavailableReason"),
            parameters = optJSONObject("parameters").toMap(),
            metadata = optJSONObject("metadata").toMap(),
            runtimeId = optNullableString("runtimeId"),
            runtimeType = optNullableString("runtimeType") ?: optNullableString("runtime"),
        )
    }

    private fun JSONObject.toRemoteRuntimeModelCatalogResponse(
        fallbackRuntimeId: String,
    ): RemoteRuntimeModelCatalogResponse {
        val catalog = optJSONObject("catalog") ?: JSONObject()
        return RemoteRuntimeModelCatalogResponse(
            catalog = catalog.parseRemoteRuntimeModelCatalog(fallbackRuntimeId),
            serverTime = optNullableString("serverTime"),
        )
    }

    private fun JSONObject.toRemoteRuntimePermissionCatalogResponse(
        fallbackRuntimeId: String,
    ): RemoteRuntimePermissionCatalogResponse {
        val catalog = optJSONObject("catalog") ?: JSONObject()
        return RemoteRuntimePermissionCatalogResponse(
            catalog = catalog.parseRemoteRuntimePermissionCatalog(fallbackRuntimeId),
            serverTime = optNullableString("serverTime"),
        )
    }
}
