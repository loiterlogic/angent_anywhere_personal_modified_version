package com.agentary.app.api

import org.json.JSONArray
import org.json.JSONObject

/** Read-only view of the desktop gateway config (`GET /api/v2/gateway/config`). */
internal data class GatewayAccount(
    val id: String,
    val nickname: String,
    val region: String?,
    val disabled: Boolean,
    val coolUntil: Long?,
    val cooling: Boolean,
)

internal data class GatewayProvider(
    val channel: String,
    val enabledModels: List<String>,
    val catalogFetchedAt: Long?,
    val accounts: List<GatewayAccount>,
)

internal data class GatewayConfigView(
    val port: Int,
    val providers: List<GatewayProvider>,
)

internal class GatewayApi(private val client: ApiClient) {
    fun config(origin: String, token: String): GatewayConfigView {
        val body = client.getJson(origin, "/gateway/config", token)
        return body.parseGatewayConfig()
    }
}

private fun JSONObject.parseGatewayConfig(): GatewayConfigView {
    val providersObject = optJSONObject("providers") ?: JSONObject()
    val providers = providersObject.keys().asSequence().map { channel ->
        val provider = providersObject.optJSONObject(channel) ?: JSONObject()
        GatewayProvider(
            channel = channel,
            enabledModels = provider.optJSONArray("enabledModels").stringList(),
            catalogFetchedAt = provider.optLongOrNull("catalogFetchedAt"),
            accounts = provider.optJSONArray("accounts").objectList().map { account ->
                GatewayAccount(
                    id = account.optString("id"),
                    nickname = account.optString("nickname"),
                    region = account.optString("region").takeIf { it.isNotBlank() },
                    disabled = account.optBoolean("disabled", false),
                    coolUntil = account.optLongOrNull("coolUntil"),
                    cooling = account.optBoolean("cooling", false),
                )
            },
        )
    }.toList()
    return GatewayConfigView(port = optInt("port", 18832), providers = providers)
}

private fun JSONArray?.stringList(): List<String> =
    if (this == null) emptyList() else (0 until length()).mapNotNull { index ->
        optString(index).takeIf { it.isNotBlank() }
    }

private fun JSONArray?.objectList(): List<JSONObject> =
    if (this == null) emptyList() else (0 until length()).mapNotNull { optJSONObject(it) }

private fun JSONObject.optLongOrNull(key: String): Long? =
    if (!has(key) || isNull(key)) null else optLong(key)
