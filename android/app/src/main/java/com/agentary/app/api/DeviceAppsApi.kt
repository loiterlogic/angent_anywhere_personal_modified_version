package com.agentary.app.api

import org.json.JSONObject

/** A launchable desktop app on a work device (docs/api/device-apps.md). */
data class RemoteDeviceApp(
    val appId: String,
    val name: String,
    val icon: String?,
    val running: Boolean,
)

/** Result of remotely launching a desktop app on a work device. */
data class RemoteDeviceAppLaunch(
    val appId: String,
    val launched: Boolean,
    val alreadyRunning: Boolean,
    /** Set for FlClash: whether the system proxy was switched on. */
    val proxyEnabled: Boolean = false,
)

/** Result of remotely stopping a desktop app on a work device. */
data class RemoteDeviceAppStop(
    val appId: String,
    val stopped: Boolean,
    val wasRunning: Boolean,
)

/** 设备端可启动/关闭的应用白名单（rust/aa-connector/src/local.rs MANAGED_APPS）。 */
internal val MANAGED_APP_IDS: Set<String> = setOf(
    "awesun",
    "flclash",
    "chatgpt",
    "antigravity",
    "com.anthropic.claude",
    "dsh-desktop-next",
)

class DeviceAppsApi(
    private val client: ApiClient = ApiClient(),
) {
    fun listApps(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
    ): List<RemoteDeviceApp> {
        val response = client.getJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/apps",
            authorizationToken = authorizationToken,
        )
        return parseApps(response)
    }

    internal fun parseApps(response: JSONObject): List<RemoteDeviceApp> {
        val apps = response.optJSONArray("apps") ?: return emptyList()
        return buildList {
            for (index in 0 until apps.length()) {
                val app = apps.optJSONObject(index) ?: continue
                val appId = app.optString("appId").takeIf { it.isNotEmpty() } ?: continue
                // 与 Connector 端 MANAGED_APPS 白名单保持一致（大小写不敏感）；
                // 服务端/旧版 Connector 可能仍返回全量桌面条目，未受管的应用点了必然失败。
                if (appId.trim().lowercase() !in MANAGED_APP_IDS) continue
                add(
                    RemoteDeviceApp(
                        appId = appId,
                        name = app.optString("name").takeIf { it.isNotEmpty() } ?: appId,
                        icon = app.optString("icon").takeIf { it.isNotEmpty() && it != "null" },
                        running = app.optBoolean("running", false),
                    )
                )
            }
        }
    }

    fun launchApp(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
        appId: String,
    ): RemoteDeviceAppLaunch {
        val response = client.postJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/apps/${appId.urlEncode()}/launch",
            body = JSONObject(),
            authorizationToken = authorizationToken,
        )
        return parseLaunch(response, fallbackAppId = appId)
    }

    internal fun parseLaunch(response: JSONObject, fallbackAppId: String): RemoteDeviceAppLaunch {
        return RemoteDeviceAppLaunch(
            appId = response.optString("appId").takeIf { it.isNotEmpty() } ?: fallbackAppId,
            launched = response.optBoolean("launched", false),
            alreadyRunning = response.optBoolean("alreadyRunning", false),
            proxyEnabled = response.optJSONObject("proxy")?.optBoolean("enabled", false) ?: false,
        )
    }

    fun stopApp(
        serverUrl: String,
        authorizationToken: String,
        deviceId: String,
        appId: String,
    ): RemoteDeviceAppStop {
        val response = client.postJson(
            serverUrl = serverUrl,
            path = "/connectors/${deviceId.urlEncode()}/apps/${appId.urlEncode()}/stop",
            body = JSONObject(),
            authorizationToken = authorizationToken,
        )
        return parseStop(response, fallbackAppId = appId)
    }

    internal fun parseStop(response: JSONObject, fallbackAppId: String): RemoteDeviceAppStop {
        return RemoteDeviceAppStop(
            appId = response.optString("appId").takeIf { it.isNotEmpty() } ?: fallbackAppId,
            stopped = response.optBoolean("stopped", false),
            wasRunning = response.optBoolean("wasRunning", false),
        )
    }
}