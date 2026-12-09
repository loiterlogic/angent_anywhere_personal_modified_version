package com.agentsanywhere.app.model

/**
 * Model connections: a gateway address, a write-only key and models, written to
 * runtimes that declare a [ModelConnectionCapability]. Wire values stay strings so
 * a newer Server can add values without breaking older clients.
 */
data class ModelConnectionCapability(
    val maturity: String?,
    val configField: String,
    val modelsField: String?,
    val protocols: List<String>,
    val modes: List<ModelConnectionMode>,
    val modeField: String?,
    val scope: String,
    val catalogAuto: Boolean,
    val catalogManual: Boolean,
    val apply: String,
)

data class ModelConnectionMode(
    val id: String,
    val supported: Boolean,
    val reason: String?,
)

data class ModelConnectionStatus(
    val state: String,
    val protocol: String?,
    val scope: String?,
    val mode: String?,
    val reason: String?,
    val externalOwner: String?,
)

/** A write-only config value: whether one is saved and a short hint to recognize it. */
data class SecretFieldState(
    val set: Boolean,
    val hint: String?,
)
