package com.agentary.app.config

import com.agentary.app.BuildConfig

object AppConfig {
    // Local build configuration fixes the server address; runtime changes are only
    // for one-off migrations (new machine / reinstall / moving the server).
    val DEFAULT_SERVER_URL: String = BuildConfig.OFFICIAL_SERVER_URL
    // 自托管改造：不再指向官方站点，避免把官方版本装回来覆盖本地改动。
    const val DESKTOP_DOWNLOAD_URL = ""
}
