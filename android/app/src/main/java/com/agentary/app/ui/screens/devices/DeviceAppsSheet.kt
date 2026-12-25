package com.agentary.app.ui.screens.devices

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.api.RemoteDeviceApp
import com.agentary.app.feature.devices.DeviceAppsOperations
import com.agentary.app.feature.devices.DeviceDataCache
import com.agentary.app.model.AgentDevice
import com.agentary.app.ui.designsystem.AABottomSheet
import com.agentary.app.ui.designsystem.AABottomSheetItem
import com.agentary.app.ui.designsystem.AAIconButton
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.AAToastHost
import com.agentary.app.ui.designsystem.AAToastVisuals
import com.agentary.app.ui.designsystem.LocalAAColors
import com.composables.icons.lucide.AppWindow
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.X
import kotlinx.coroutines.launch

/**
 * Lists launchable desktop apps on the device and launches one remotely,
 * e.g. opening Antigravity on the computer while away from it.
 */
@Composable
internal fun DeviceAppsSheet(
    device: AgentDevice,
    appsOperations: DeviceAppsOperations,
    onDismiss: () -> Unit,
    cache: DeviceDataCache? = null,
) {
    val context = LocalContext.current
    val colors = LocalAAColors.current
    val scope = rememberCoroutineScope()
    val toastHostState = remember { SnackbarHostState() }
    var apps by remember(device.id, cache) { mutableStateOf(cache?.apps(device.id)) }
    var loadError by remember(device.id) { mutableStateOf<String?>(null) }
    var launchingId by remember(device.id) { mutableStateOf<String?>(null) }
    var stoppingId by remember(device.id) { mutableStateOf<String?>(null) }
    var launchError by remember(device.id) { mutableStateOf<String?>(null) }
    var stopError by remember(device.id) { mutableStateOf<String?>(null) }
    var launchedMessage by remember(device.id) { mutableStateOf<String?>(null) }

    LaunchedEffect(device.id) {
        appsOperations.listDeviceApps(device.id)
            .onSuccess {
                apps = it
                cache?.putApps(device.id, it)
            }
            .onFailure { error ->
                if (apps == null) {
                    loadError = error.message ?: context.getString(R.string.device_apps_load_failed)
                }
            }
    }

    fun launch(app: RemoteDeviceApp) {
        if (launchingId != null) return
        launchingId = app.appId
        launchError = null
        launchedMessage = null
        scope.launch {
            appsOperations.launchDeviceApp(device.id, app.appId)
                .onSuccess { result ->
                    launchedMessage = when {
                        result.proxyEnabled -> context.getString(R.string.device_apps_launched_with_proxy, app.name)
                        result.alreadyRunning -> context.getString(R.string.device_apps_already_running, app.name)
                        else -> context.getString(R.string.device_apps_launched, app.name)
                    }
                    apps = apps?.map {
                        if (it.appId == app.appId) it.copy(running = true) else it
                    }?.also { cache?.putApps(device.id, it) }
                }
                .onFailure { error ->
                    launchError = error.message ?: context.getString(R.string.device_apps_launch_failed)
                }
            launchingId = null
        }
    }

    fun stop(app: RemoteDeviceApp) {
        if (stoppingId != null || launchingId != null) return
        stoppingId = app.appId
        stopError = null
        scope.launch {
            appsOperations.stopDeviceApp(device.id, app.appId)
                .onSuccess {
                    launchedMessage = context.getString(R.string.device_apps_stopped, app.name)
                    apps = apps?.map {
                        if (it.appId == app.appId) it.copy(running = false) else it
                    }?.also { cache?.putApps(device.id, it) }
                }
                .onFailure { error ->
                    stopError = error.message ?: context.getString(R.string.device_apps_stop_failed)
                }
            stoppingId = null
        }
    }

    LaunchedEffect(launchedMessage) {
        launchedMessage?.let { message -> toastHostState.showSnackbar(AAToastVisuals(message = message)) }
    }

    AABottomSheet(
        title = stringResource(R.string.device_apps_title),
        onDismissRequest = onDismiss,
        dismissEnabled = launchingId == null,
    ) {
        Box(modifier = Modifier.fillMaxWidth()) {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                val currentApps = apps
                when {
                    loadError != null -> Text(
                        text = loadError!!,
                        color = colors.errorText,
                        style = AAText.secondary.copy(fontWeight = FontWeight.SemiBold),
                        modifier = Modifier.padding(vertical = 12.dp),
                    )
                    currentApps == null -> Column(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(vertical = 24.dp),
                        horizontalAlignment = Alignment.CenterHorizontally,
                    ) {
                        CircularProgressIndicator(modifier = Modifier.size(16.dp), color = colors.ink, strokeWidth = 2.dp)
                    }
                    currentApps.isEmpty() -> Text(
                        text = stringResource(R.string.device_apps_empty),
                        color = colors.muted,
                        style = AAText.body,
                        modifier = Modifier.padding(vertical = 12.dp),
                    )
                    else -> currentApps.forEach { app ->
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            Box(modifier = Modifier.weight(1f)) {
                                AABottomSheetItem(
                                    icon = Lucide.AppWindow,
                                    text = app.name,
                                    supportingText = if (app.running) {
                                        stringResource(R.string.device_apps_running)
                                    } else {
                                        null
                                    },
                                    enabled = launchingId == null && stoppingId == null,
                                    loading = launchingId == app.appId || stoppingId == app.appId,
                                    onClick = { launch(app) },
                                )
                            }
                            if (app.running) {
                                AAIconButton(
                                    icon = Lucide.X,
                                    contentDescription = stringResource(R.string.device_apps_stop),
                                    onClick = { stop(app) },
                                    enabled = launchingId == null && stoppingId == null,
                                )
                            }
                        }
                    }
                }
                (stopError ?: launchError)?.let { message ->
                    Text(
                        text = message,
                        color = colors.errorText,
                        style = AAText.secondary.copy(fontWeight = FontWeight.SemiBold),
                        modifier = Modifier.padding(top = 4.dp),
                    )
                }
            }
            AAToastHost(hostState = toastHostState, modifier = Modifier.align(Alignment.TopCenter))
        }
    }
}