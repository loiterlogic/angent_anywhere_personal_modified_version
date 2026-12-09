package com.agentsanywhere.app

import android.content.Context
import android.content.Intent
import android.content.res.Configuration
import android.net.Uri
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.viewModels
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import coil3.ImageLoader
import coil3.SingletonImageLoader
import coil3.disk.DiskCache
import coil3.memory.MemoryCache
import com.agentsanywhere.app.app.AgentsAnywhereApp
import com.agentsanywhere.app.feature.auth.WebLoginViewModel
import com.agentsanywhere.app.feature.notifications.SessionNotifier
import com.agentsanywhere.app.ui.designsystem.AAAppearanceMode
import com.agentsanywhere.app.ui.designsystem.AgentsAnywhereTheme
import java.io.File
import java.util.Locale
import okio.Path.Companion.toOkioPath

class MainActivity : ComponentActivity() {
    private val oauthCallbackUri = mutableStateOf<Uri?>(null)
    private val notificationSessionId = mutableStateOf<String?>(null)
    private val webLoginViewModel by viewModels<WebLoginViewModel>()
    private var appearanceMode by mutableStateOf(AAAppearanceMode.System)

    override fun attachBaseContext(newBase: Context) {
        // This single-user app is Chinese-only; every build opens in zh-CN.
        val config = Configuration(newBase.resources.configuration)
        config.setLocale(Locale.forLanguageTag("zh-CN"))
        super.attachBaseContext(newBase.createConfigurationContext(config))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        SingletonImageLoader.setSafe { context ->
            ImageLoader.Builder(context)
                .memoryCache {
                    MemoryCache.Builder()
                        .maxSizePercent(context, 0.25)
                        .build()
                }
                .diskCache {
                    DiskCache.Builder()
                        .directory(File(context.cacheDir, "attachment-images").toOkioPath())
                        .maxSizeBytes(100L * 1024L * 1024L)
                        .build()
                }
                .build()
        }
        val preferences = getSharedPreferences(UI_PREFERENCES_NAME, MODE_PRIVATE)
        appearanceMode = preferences.getString(KEY_APPEARANCE_MODE, AAAppearanceMode.System)
            ?: AAAppearanceMode.System
        oauthCallbackUri.value = intent?.data
        notificationSessionId.value = intent?.getStringExtra(SessionNotifier.EXTRA_SESSION_ID)
        setContent {
            AgentsAnywhereTheme(appearanceMode = appearanceMode) {
                AgentsAnywhereApp(
                    appearanceMode = appearanceMode,
                    onAppearanceModeChange = { mode ->
                        appearanceMode = mode
                        preferences.edit().putString(KEY_APPEARANCE_MODE, mode).apply()
                    },
                    oauthCallbackUri = oauthCallbackUri.value,
                    onOAuthCallbackConsumed = { oauthCallbackUri.value = null },
                    pendingNotificationSessionId = notificationSessionId.value,
                    onNotificationSessionConsumed = { notificationSessionId.value = null },
                    webLoginViewModel = webLoginViewModel,
                )
            }
        }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        oauthCallbackUri.value = intent.data
        // A second notification tap while the activity is already alive.
        notificationSessionId.value = intent.getStringExtra(SessionNotifier.EXTRA_SESSION_ID)
    }

    companion object {
        private const val UI_PREFERENCES_NAME = "agents_anywhere_ui"
        private const val KEY_APPEARANCE_MODE = "appearance_mode"
    }
}
