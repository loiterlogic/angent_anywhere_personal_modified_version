package com.agentsanywhere.app.feature.sessiondetail

import android.app.ActivityManager
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.res.Configuration
import com.agentsanywhere.app.feature.cache.HotCachePressure
import com.agentsanywhere.app.feature.cache.SessionHotCachePolicy

internal fun createAndroidSessionCache(context: Context): SessionStateCache {
    val am = context.getSystemService(Context.ACTIVITY_SERVICE) as? ActivityManager
    return SessionStateCache(SessionHotCachePolicy.forHeapClass(am?.memoryClass ?: 0, am?.isLowRamDevice ?: true))
}

/** Android 14+ primarily sends UI_HIDDEN and BACKGROUND; keep older pressure levels supported. */
@Suppress("DEPRECATION")
internal class SessionCacheMemoryCallbacks(private val cache: SessionStateCache) : ComponentCallbacks2 {
    private var pressure = HotCachePressure.Normal

    override fun onTrimMemory(level: Int) {
        val observed = when {
            level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND -> HotCachePressure.Critical
            level >= ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN -> HotCachePressure.Hidden
            level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL -> HotCachePressure.Critical
            level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW -> HotCachePressure.Moderate
            else -> return
        }
        if (observed > pressure) {
            pressure = observed
            cache.applyPressure(pressure)
        }
    }

    override fun onLowMemory() {
        pressure = HotCachePressure.Critical
        cache.applyPressure(pressure)
    }

    fun onForeground() {
        pressure = HotCachePressure.Normal
        cache.applyPressure(pressure)
    }

    override fun onConfigurationChanged(newConfig: Configuration) = Unit
}
