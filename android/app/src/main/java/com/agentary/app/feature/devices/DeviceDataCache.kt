package com.agentary.app.feature.devices

import com.agentary.app.api.RemoteDeviceApp
import java.util.LinkedHashMap

/**
 * Last-good device reads shared above the navigation host. Re-entering a device
 * screen paints this data immediately and refreshes it in the background instead
 * of falling back to a loading state for the whole page.
 *
 * Every map is an access-ordered LRU with a fixed capacity so a long session
 * with many devices cannot grow these caches without bound.
 */
class DeviceDataCache(maxEntries: Int = DEFAULT_MAX_ENTRIES) {
    private val maxEntries = maxEntries.coerceAtLeast(1)
    private val metricsStates = LinkedHashMap<String, DeviceMetricsState>(16, 0.75f, true)
    private val agentInventories = LinkedHashMap<String, DeviceAgentInventory>(16, 0.75f, true)
    private val deviceSettings = LinkedHashMap<String, DeviceSettings>(16, 0.75f, true)
    private val deviceApps = LinkedHashMap<String, List<RemoteDeviceApp>>(16, 0.75f, true)

    @Synchronized
    fun metrics(connectorId: String): DeviceMetricsState? = metricsStates[connectorId]

    @Synchronized
    fun putMetrics(connectorId: String, state: DeviceMetricsState) {
        metricsStates[connectorId] = state
        trimBounded(metricsStates)
    }

    @Synchronized
    fun agentInventory(connectorId: String): DeviceAgentInventory? = agentInventories[connectorId]

    @Synchronized
    fun putAgentInventory(connectorId: String, inventory: DeviceAgentInventory) {
        agentInventories[connectorId] = inventory
        trimBounded(agentInventories)
    }

    @Synchronized
    fun settings(connectorId: String): DeviceSettings? = deviceSettings[connectorId]

    @Synchronized
    fun putSettings(connectorId: String, settings: DeviceSettings) {
        deviceSettings[connectorId] = settings
        trimBounded(deviceSettings)
    }

    @Synchronized
    fun apps(connectorId: String): List<RemoteDeviceApp>? = deviceApps[connectorId]

    @Synchronized
    fun putApps(connectorId: String, apps: List<RemoteDeviceApp>) {
        deviceApps[connectorId] = apps
        trimBounded(deviceApps)
    }

    private fun <K, V> trimBounded(map: LinkedHashMap<K, V>) {
        while (map.size > maxEntries) {
            val eldest = map.entries.iterator()
            if (!eldest.hasNext()) break
            eldest.next()
            eldest.remove()
        }
    }

    companion object {
        const val DEFAULT_MAX_ENTRIES = 64
    }
}
