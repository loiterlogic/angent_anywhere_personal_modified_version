package com.agentsanywhere.app.api

import com.agentsanywhere.app.model.ModelConnectionCapability
import com.agentsanywhere.app.model.ModelConnectionMode
import com.agentsanywhere.app.model.ModelConnectionStatus
import com.agentsanywhere.app.model.SecretFieldState
import org.json.JSONObject

internal fun JSONObject.toModelConnectionCapability(): ModelConnectionCapability? {
    val configField = optNullableString("configField") ?: return null
    val catalog = optJSONObject("catalog")
    return ModelConnectionCapability(
        maturity = optNullableString("maturity"),
        configField = configField,
        modelsField = optNullableString("modelsField"),
        protocols = optJSONArray("protocols").toStringList(),
        modes = optJSONArray("modes").toObjectList {
            ModelConnectionMode(
                id = optString("id"),
                supported = optBoolean("supported", false),
                reason = optNullableString("reason"),
            )
        }.filter { it.id.isNotBlank() },
        modeField = optNullableString("modeField"),
        scope = optString("scope", "instance").ifBlank { "instance" },
        catalogAuto = catalog?.optBoolean("auto", false) ?: false,
        catalogManual = catalog?.optBoolean("manual", false) ?: false,
        apply = optString("apply", "restart").ifBlank { "restart" },
    )
}

internal fun JSONObject.toModelConnectionStatus(): ModelConnectionStatus? {
    val state = optNullableString("state") ?: return null
    return ModelConnectionStatus(
        state = state,
        protocol = optNullableString("protocol"),
        scope = optNullableString("scope"),
        mode = optNullableString("mode"),
        reason = optNullableString("reason"),
        externalOwner = optNullableString("externalOwner"),
    )
}

internal fun JSONObject?.toSecretFields(): Map<String, SecretFieldState> {
    if (this == null) return emptyMap()
    return keys().asSequence().mapNotNull { path ->
        val field = optJSONObject(path) ?: return@mapNotNull null
        path to SecretFieldState(
            set = field.optBoolean("set", false),
            hint = field.optNullableString("hint"),
        )
    }.toMap()
}
