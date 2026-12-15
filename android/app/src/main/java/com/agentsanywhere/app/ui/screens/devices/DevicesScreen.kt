package com.agentsanywhere.app.ui.screens.devices

import androidx.activity.compose.BackHandler
import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.Image
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.pulltorefresh.PullToRefreshDefaults
import androidx.compose.material3.pulltorefresh.rememberPullToRefreshState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.feature.devices.DeviceAgentPreviews
import com.agentsanywhere.app.feature.devices.DeviceAgentPreviewState
import com.agentsanywhere.app.feature.devices.DeviceRuntimeList
import com.agentsanywhere.app.feature.devices.DeviceRuntime
import com.agentsanywhere.app.feature.devices.onlineAgentCount
import com.agentsanywhere.app.feature.sessions.SessionsState
import com.agentsanywhere.app.model.AgentDevice
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AAMotion
import com.agentsanywhere.app.ui.designsystem.AASkeleton
import com.agentsanywhere.app.ui.designsystem.AASpace
import com.agentsanywhere.app.ui.designsystem.AASurfaceCard
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AuthErrorNotice
import com.agentsanywhere.app.ui.designsystem.BackIconButton
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.aaSpec
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import com.agentsanywhere.app.ui.screens.common.AppEmptyState
import com.composables.icons.lucide.ChevronRight
import com.composables.icons.lucide.Circle
import com.composables.icons.lucide.CircleCheck
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Plus
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun DevicesScreen(
    state: SessionsState,
    isRefreshing: Boolean,
    onRefresh: () -> Unit,
    onOpenDevice: (AgentDevice) -> Unit,
    onBack: (() -> Unit)? = null,
    agentPreviews: DeviceAgentPreviews,
    onAddDevice: () -> Unit,
) {
    val colors = LocalAAColors.current
    val darkMode = colors.isDark
    val devices = remember(state.devices) { state.devices.sortedForDevicesPage() }
    val refreshState = rememberPullToRefreshState()
    val refreshIndicatorContainer = colors.subtle
    val refreshIndicatorColor = colors.muted
    if (onBack != null) {
        BackHandler(onBack = onBack)
    }

    Box(
        modifier = Modifier
            .fillMaxSize()
            .background(colors.canvas),
    ) {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .windowInsetsPadding(WindowInsets.statusBars)
        ) {
            DevicesHeader(onBack = onBack)

            PullToRefreshBox(
                isRefreshing = isRefreshing,
                state = refreshState,
                onRefresh = onRefresh,
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f),
                indicator = {
                    PullToRefreshDefaults.Indicator(
                        modifier = Modifier.align(Alignment.TopCenter),
                        isRefreshing = isRefreshing,
                        state = refreshState,
                        containerColor = refreshIndicatorContainer,
                        color = refreshIndicatorColor,
                    )
                },
            ) {
                when {
                    state.isLoading && !state.hasLoaded && state.devices.isEmpty() -> DevicesLoadingList()
                    else -> LazyColumn(
                        modifier = Modifier
                            .fillMaxSize()
                            .padding(horizontal = AASpace.Page),
                        verticalArrangement = Arrangement.spacedBy(10.dp),
                        contentPadding = PaddingValues(top = 8.dp, bottom = 28.dp),
                    ) {
                        item("add-device") {
                            AddDeviceRow(onClick = onAddDevice)
                        }
                        if (devices.isEmpty()) {
                            item("empty") {
                                DevicesEmptyState(message = state.errorMessage, onRetry = onRefresh)
                            }
                        } else {
                            items(devices, key = { it.id }) { device ->
                                DeviceRow(
                                    device = device,
                                    agentPreview = agentPreviews.byDeviceId[device.id],
                                    darkMode = darkMode,
                                    onClick = { onOpenDevice(device) },
                                )
                            }
                        }
                    }
                }
            }
        }
    }

}

@Composable
internal fun rememberDeviceAgentPreviews(
    devices: List<AgentDevice>,
    isRefreshing: Boolean,
    refreshKey: Long,
    onListDeviceRuntimes: suspend (String) -> Result<DeviceRuntimeList>,
    dashboardInventory: Map<String, List<DeviceRuntime>>? = null,
    enabled: Boolean = true,
    refreshDeviceKeys: Map<String, Long> = emptyMap(),
): DeviceAgentPreviews {
    val onlineDeviceIds = remember(devices) { devices.filter(AgentDevice::online).map(AgentDevice::id).distinct() }
    val previews = mutableMapOf<String, DeviceAgentPreviewState>()
    for (deviceId in onlineDeviceIds) {
        key(deviceId) {
            val dashboardRuntimes = dashboardInventory?.get(deviceId)
            val deviceRefreshKey = refreshDeviceKeys[deviceId] ?: 0L
            var preview by remember { mutableStateOf<DeviceAgentPreviewState>(DeviceAgentPreviewState.Loading) }
            var applied by remember { mutableStateOf<Pair<Long, Long>?>(null) }
            var observedDashboard by remember { mutableStateOf<List<DeviceRuntime>?>(null) }
            val requested = refreshKey to deviceRefreshKey
            LaunchedEffect(enabled, isRefreshing, requested, dashboardRuntimes) {
                val freshSnapshot = dashboardRuntimes != null && dashboardRuntimes != observedDashboard
                observedDashboard = dashboardRuntimes
                if (dashboardRuntimes != null && freshSnapshot && (applied == requested || requested == (0L to 0L))) {
                    preview = DeviceAgentPreviewState.Loaded(dashboardRuntimes.onlineAgentCount())
                    applied = requested
                    return@LaunchedEffect
                }
                if (!enabled || isRefreshing || (dashboardRuntimes != null && applied == requested)) return@LaunchedEffect
                val result = try {
                    onListDeviceRuntimes(deviceId)
                } catch (error: CancellationException) {
                    throw error
                } catch (error: Exception) {
                    Result.failure(error)
                }
                currentCoroutineContext().ensureActive()
                result.onSuccess { preview = DeviceAgentPreviewState.Loaded(it.runtimes.onlineAgentCount()) }
                    .onFailure { if (preview !is DeviceAgentPreviewState.Loaded) preview = DeviceAgentPreviewState.Unavailable }
                applied = requested
            }
            previews[deviceId] = if (preview == DeviceAgentPreviewState.Loading && dashboardRuntimes != null) {
                DeviceAgentPreviewState.Loaded(dashboardRuntimes.onlineAgentCount())
            } else preview
        }
    }
    return DeviceAgentPreviews(byDeviceId = previews)
}

@Composable
private fun DevicesEmptyState(message: String?, onRetry: (() -> Unit)? = null) {
    if (message != null && onRetry != null) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(top = AASpace.Xxl),
            verticalArrangement = Arrangement.spacedBy(AASpace.Md),
        ) {
            AuthErrorNotice(message = message)
            AAButton(
                label = stringResource(R.string.common_retry),
                onClick = onRetry,
                modifier = Modifier.fillMaxWidth(),
                style = AAButtonStyle.Secondary,
                height = AASpace.Touch,
            )
        }
        return
    }
    AppEmptyState(
        message = message ?: stringResource(R.string.devices_empty),
        modifier = Modifier
            .fillMaxWidth()
            .height(360.dp),
    )
}

@Composable
private fun DevicesHeader(onBack: (() -> Unit)?) {
    val colors = LocalAAColors.current

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(64.dp)
            .padding(horizontal = AASpace.Header),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (onBack != null) {
            BackIconButton(onClick = onBack)
            Spacer(Modifier.width(AASpace.Md))
        }
        Text(
            text = stringResource(R.string.devices_title),
            color = colors.ink,
            style = AAText.pageTitle,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun AddDeviceRow(onClick: () -> Unit) {
    val colors = LocalAAColors.current
    val title = colors.inkSoft
    val meta = colors.faint
    val haptic = LocalHapticFeedback.current

    AASurfaceCard(
        modifier = Modifier
            .fillMaxWidth()
            .noRippleClickable {
                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                onClick()
            },
        color = colors.raisedSurface,
        borderColor = colors.border,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(60.dp)
                .padding(start = 12.dp, end = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(42.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(colors.well),
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Lucide.Plus,
                    contentDescription = null,
                    tint = title,
                    modifier = Modifier.size(22.dp),
                )
            }
            Spacer(Modifier.width(11.dp))
            Text(
                text = stringResource(R.string.devices_add_new),
                modifier = Modifier.weight(1f),
                color = title,
                style = AAText.cardTitle,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Icon(
                imageVector = Lucide.ChevronRight,
                contentDescription = null,
                tint = meta,
                modifier = Modifier.size(20.dp),
            )
        }
    }
}

@Composable
internal fun DeviceRow(
    device: AgentDevice,
    agentPreview: DeviceAgentPreviewState?,
    darkMode: Boolean,
    onClick: () -> Unit,
) {
    val colors = LocalAAColors.current
    val title = colors.inkSoft
    val offlineTitle = colors.muted
    val meta = colors.muted
    val chevron = colors.faint
    val haptic = LocalHapticFeedback.current

    AASurfaceCard(
        modifier = Modifier
            .fillMaxWidth()
            .noRippleClickable {
                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                onClick()
            },
        color = colors.raisedSurface,
        borderColor = colors.border,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(60.dp)
                .padding(start = 12.dp, end = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            DeviceIcon(device = device, darkMode = darkMode)
            Spacer(Modifier.width(11.dp))
            Column(
                modifier = Modifier.weight(1f),
                verticalArrangement = Arrangement.Center,
            ) {
                Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Text(
                        text = device.name,
                        modifier = Modifier.weight(1f, fill = false),
                        color = if (device.online) title else offlineTitle,
                        style = AAText.cardTitle,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                    DeviceStatusLabel(online = device.online)
                }
                Text(
                    text = deviceAgentPreviewLabel(device, agentPreview),
                    modifier = Modifier.fillMaxWidth(),
                    color = meta,
                    style = AAText.secondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Icon(
                imageVector = Lucide.ChevronRight,
                contentDescription = null,
                tint = chevron,
                modifier = Modifier.size(20.dp),
            )
        }
    }
}

@Composable
private fun DeviceStatusLabel(online: Boolean) {
    val colors = LocalAAColors.current
    val statusColor by animateColorAsState(
        targetValue = if (online) colors.signalLive else colors.muted,
        animationSpec = aaSpec(AAMotion.fade()),
        label = "device-status-color",
    )

    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Icon(
            imageVector = if (online) Lucide.CircleCheck else Lucide.Circle,
            contentDescription = null,
            tint = if (online) statusColor else statusColor.copy(alpha = 0.4f),
            modifier = Modifier.size(16.dp),
        )
        Text(
            text = stringResource(if (online) R.string.devices_online else R.string.devices_offline),
            color = statusColor,
            style = AAText.caption,
            maxLines = 1,
        )
    }
}

@Composable
private fun DeviceIcon(device: AgentDevice, darkMode: Boolean) {
    Image(
        painter = painterResource(deviceIconRes(device = device, darkMode = darkMode)),
        contentDescription = null,
        modifier = Modifier.size(42.dp),
    )
}

@Composable
private fun DevicesLoadingList() {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = AASpace.Page),
        verticalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        repeat(4) {
            LoadingRow()
        }
    }
}

@Composable
private fun LoadingRow() {
    val colors = LocalAAColors.current

    AASurfaceCard(
        modifier = Modifier.fillMaxWidth(),
        color = colors.raisedSurface,
        borderColor = colors.border,
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(60.dp)
                .padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            AASkeleton(modifier = Modifier.size(42.dp), shape = RoundedCornerShape(12.dp))
            Spacer(Modifier.width(11.dp))
            Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
                AASkeleton(modifier = Modifier.size(width = 116.dp, height = 15.dp), shape = CircleShape)
                AASkeleton(modifier = Modifier.size(width = 82.dp, height = 11.dp), shape = CircleShape)
            }
        }
    }
}

@Composable
private fun deviceAgentPreviewLabel(
    device: AgentDevice,
    preview: DeviceAgentPreviewState?,
): String {
    if (!device.online) return stringResource(R.string.devices_offline)
    return when (preview) {
        is DeviceAgentPreviewState.Loaded -> pluralStringResource(
            R.plurals.devices_agents_online,
            preview.onlineAgentCount,
            preview.onlineAgentCount,
        )
        DeviceAgentPreviewState.Unavailable -> stringResource(R.string.devices_agent_status_unavailable)
        DeviceAgentPreviewState.Loading,
        null,
        -> stringResource(R.string.devices_agent_status_loading)
    }
}

internal fun List<AgentDevice>.sortedForDevicesPage(): List<AgentDevice> {
    return sortedWith(
        compareByDescending<AgentDevice> { it.online }
            .thenBy { it.createdAt.orEmpty() }
            .thenBy { it.name.lowercase() },
    )
}

private fun deviceKind(device: AgentDevice): DeviceKind {
    return when (device.deviceOs?.lowercase()) {
        "macos" -> DeviceKind.Mac
        "windows" -> DeviceKind.Windows
        "linux" -> DeviceKind.Linux
        else -> DeviceKind.Generic
    }
}

private fun deviceIconRes(device: AgentDevice, darkMode: Boolean): Int {
    return when (deviceKind(device)) {
        DeviceKind.Mac -> when {
            darkMode && device.online -> R.drawable.device_icon_dark_macos_online_3x
            darkMode -> R.drawable.device_icon_dark_macos_offline_3x
            device.online -> R.drawable.device_icon_light_macos_online_3x
            else -> R.drawable.device_icon_light_macos_offline_3x
        }
        DeviceKind.Windows -> when {
            darkMode && device.online -> R.drawable.device_icon_dark_windows_online_3x
            darkMode -> R.drawable.device_icon_dark_windows_offline_3x
            device.online -> R.drawable.device_icon_light_windows_online_3x
            else -> R.drawable.device_icon_light_windows_offline_3x
        }
        DeviceKind.Linux,
        DeviceKind.Generic,
        -> when {
            darkMode && device.online -> R.drawable.device_icon_dark_linux_online_3x
            darkMode -> R.drawable.device_icon_dark_linux_offline_3x
            device.online -> R.drawable.device_icon_light_linux_online_3x
            else -> R.drawable.device_icon_light_linux_offline_3x
        }
    }
}

private enum class DeviceKind {
    Mac,
    Windows,
    Linux,
    Generic,
}
