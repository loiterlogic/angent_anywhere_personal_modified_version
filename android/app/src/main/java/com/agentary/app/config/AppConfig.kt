package com.agentary.app.config

import com.agentary.app.BuildConfig
import com.agentary.app.api.normalizeServerOrigin

object AppConfig {
    // Debug builds can override the backend in android/local.properties.
    val OFFICIAL_SERVER_URL: String = BuildConfig.OFFICIAL_SERVER_URL
    // 自托管改造：不再指向官方站点，避免把官方版本装回来覆盖本地改动。
    const val DESKTOP_DOWNLOAD_URL = ""
    fun isOfficialServer(serverUrl: String): Boolean {
        val officialOrigin = normalizeServerOrigin(OFFICIAL_SERVER_URL) ?: return false
        return normalizeServerOrigin(serverUrl) == officialOrigin
    }
}
