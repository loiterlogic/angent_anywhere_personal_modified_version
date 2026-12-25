package com.agentary.app.ui.screens.devices

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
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
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.CircularProgressIndicator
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
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.feature.devices.DeviceAgentPreviewState
import com.agentary.app.feature.devices.DeviceAgentPreviews
import com.agentary.app.feature.devices.DeviceRuntime
import com.agentary.app.feature.devices.DeviceRuntimeList
import com.agentary.app.feature.devices.onlineAgentCount
import com.agentary.app.feature.sessions.SessionsState
import com.agentary.app.model.AgentDevice
import com.agentary.app.ui.designsystem.AAButton
import com.agentary.app.ui.designsystem.AAButtonStyle
import com.agentary.app.ui.designsystem.AAIconButton
import com.agentary.app.ui.designsystem.AASpace
import com.agentary.app.ui.designsystem.AAStatusDot
import com.agentary.app.ui.designsystem.AASurfaceCard
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.AuthErrorNotice
import com.agentary.app.ui.designsystem.BackIconButton
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.noRippleClickable
import com.agentary.app.ui.screens.common.AppEmptyState
import com.composables.icons.lucide.ChevronRight
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Menu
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
    onOpenNavigation: (() -> Unit)? = null,
    agentPreviews: DeviceAgentPreviews,
) {
    val colors = LocalAAColors.current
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
            DevicesHeader(onBack = onBack, onOpenNavigation = onOpenNavigation)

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
                        contentPadding = PaddingValues(top = 4.dp, bottom = 28.dp),
                    ) {
                        if (devices.isEmpty()) {
                            item("empty") {
                                DevicesEmptyState(message = state.errorMessage, onRetry = onRefresh)
                            }
                        } else {
                            item("devices") {
                                AASurfaceCard(
                                    modifier = Modifier.fillMaxWidth(),
                                ) {
                                    Column(
                                        modifier = Modifier
                                            .fillMaxWidth()
                                            .padding(horizontal = 12.dp, vertical = 2.dp),
                                    ) {
                                        devices.forEachIndexed { index, device ->
                                            DeviceRow(
                                                device = device,
                                                agentPreview = agentPreviews.byDeviceId[device.id],
                                                onClick = { onOpenDevice(device) },
                                            )
                                            if (index != devices.lastIndex) DetailDivider()
                                        }
                                    }
                                }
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
        message = stringResource(R.string.devices_empty_short),
        buttonLabel = stringResource(R.string.device_refresh_short),
        onButtonClick = onRetry,
        modifier = Modifier
            .fillMaxWidth()
            .height(360.dp),
    )
}

@Composable
private fun DevicesHeader(onBack: (() -> Unit)?, onOpenNavigation: (() -> Unit)?) {
    val colors = LocalAAColors.current

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(54.dp)
            .padding(horizontal = AASpace.Header),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (onOpenNavigation != null) {
            AAIconButton(
                icon = Lucide.Menu,
                contentDescription = stringResource(R.string.nav_open),
                onClick = onOpenNavigation,
                tint = colors.ink,
            )
            Spacer(Modifier.width(6.dp))
        } else if (onBack != null) {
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
internal fun DeviceRow(
    device: AgentDevice,
    agentPreview: DeviceAgentPreviewState?,
    onClick: () -> Unit,
) {
    val colors = LocalAAColors.current
    val haptic = LocalHapticFeedback.current

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 56.dp)
            .noRippleClickable {
                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                onClick()
            }
            .padding(horizontal = 4.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            Text(
                text = device.name,
                color = if (device.online) colors.ink else colors.muted,
                style = AAText.rowTitle,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                DeviceStatusLabel(online = device.online)
                if (device.online) {
                    Text(
                        text = "·",
                        color = colors.faint,
                        style = AAText.caption,
                        maxLines = 1,
                    )
                    Text(
                        text = agentPreviewLabel(agentPreview),
                        color = colors.muted,
                        style = AAText.caption,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
        Icon(
            imageVector = Lucide.ChevronRight,
            contentDescription = null,
            tint = colors.faint,
            modifier = Modifier.size(18.dp),
        )
    }
}

@Composable
private fun DeviceStatusLabel(online: Boolean) {
    val colors = LocalAAColors.current

    Row(
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        AAStatusDot(
            color = if (online) colors.signalLive else colors.faint,
            size = 6.dp,
        )
        Text(
            text = stringResource(if (online) R.string.devices_online else R.string.devices_offline),
            color = if (online) colors.signalLive else colors.muted,
            style = AAText.caption,
            maxLines = 1,
        )
    }
}

@Composable
private fun DevicesLoadingList() {
    val colors = LocalAAColors.current

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = AASpace.Page, vertical = AASpace.Xxl),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp, Alignment.CenterHorizontally),
    ) {
        CircularProgressIndicator(
            color = colors.muted,
            strokeWidth = 2.dp,
            modifier = Modifier.size(16.dp),
        )
        Text(
            text = stringResource(R.string.device_loading_short),
            color = colors.muted,
            style = AAText.secondary,
        )
    }
}

@Composable
private fun agentPreviewLabel(preview: DeviceAgentPreviewState?): String {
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
