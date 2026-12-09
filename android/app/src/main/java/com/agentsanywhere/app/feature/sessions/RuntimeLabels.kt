package com.agentsanywhere.app.feature.sessions

import com.agentsanywhere.app.model.runtimeTypeLabel

fun String.runtimeLabel(): String {
    return runtimeTypeLabel()
}

enum class RuntimeMaturityBadge { Beta, Experimental }

/** Stable runtimes show no badge; the others say how far along they are. */
fun runtimeMaturityBadge(maturity: String?): RuntimeMaturityBadge? = when (maturity) {
    "beta" -> RuntimeMaturityBadge.Beta
    "experimental" -> RuntimeMaturityBadge.Experimental
    else -> null
}
