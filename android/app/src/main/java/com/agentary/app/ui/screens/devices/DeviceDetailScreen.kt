package com.agentary.app.ui.screens.devices

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.feature.devices.DeviceAgentOperations
import com.agentary.app.feature.devices.DeviceAppsOperations
import com.agentary.app.feature.devices.DeviceDataCache
import com.agentary.app.feature.devices.DeviceMetricsController
import com.agentary.app.feature.devices.DeviceMetricsOperations
import com.agentary.app.feature.devices.DevicePowerController
import com.agentary.app.feature.devices.DevicePowerOperations
import com.agentary.app.feature.devices.DeviceRuntime
import com.agentary.app.feature.devices.DeviceSettingsOperations
import com.agentary.app.feature.devices.DeviceSettingsState
import com.agentary.app.feature.devices.deviceDetailState
import com.agentary.app.feature.devices.hasDeviceSettings
import com.agentary.app.feature.sessions.SessionsState
import com.agentary.app.model.AgentDevice
import com.agentary.app.navigation.AppDestination
import com.agentary.app.ui.designsystem.AASpace
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.AAToastHost
import com.agentary.app.ui.designsystem.AAToastVisuals
import com.agentary.app.ui.designsystem.AuthErrorNotice
import com.agentary.app.ui.designsystem.BackIconButton
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.ScreenScaffold
import com.agentary.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.ChevronLeft
import com.composables.icons.lucide.Ellipsis
import com.composables.icons.lucide.Lucide
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.collect
import kotlinx.coroutines.launch

@Composable
fun DeviceDetailScreen(
    navigate: (AppDestination) -> Unit,
    state: SessionsState,
    selectedDeviceId: String?,
    backDestination: AppDestination = AppDestination.Devices,
    onRenameDevice: suspend (String, String) -> Result<AgentDevice>,
    onDeleteDevice: suspend (String) -> Result<Unit>,
    agentOperations: DeviceAgentOperations,
    deviceSettings: DeviceSettingsOperations,
    appsOperations: DeviceAppsOperations? = null,
    metricsOperations: DeviceMetricsOperations,
    powerOperations: DevicePowerOperations,
    appVisible: Boolean = true,
    dashboardRuntimes: List<DeviceRuntime>? = null,
    deviceDataCache: DeviceDataCache? = null,
) {
    val context = LocalContext.current
    val detail = remember(state, selectedDeviceId) { state.deviceDetailState(selectedDeviceId) }
    val scope = rememberCoroutineScope()
    val snackbarHostState = remember { SnackbarHostState() }
    var confirmAction by remember { mutableStateOf<DeviceConfirmAction?>(null) }
    var actionBusy by remember { mutableStateOf(false) }
    var actionError by remember { mutableStateOf<String?>(null) }
    var actionsSheetOpen by remember { mutableStateOf(false) }
    var appsSheetOpen by remember { mutableStateOf(false) }
    val listState = rememberLazyListState()
    var visibleSections by remember(selectedDeviceId) { mutableStateOf(emptySet<Any>()) }
    LaunchedEffect(listState, selectedDeviceId) {
        snapshotFlow { listState.layoutInfo.visibleItemsInfo.map { it.key }.toSet() }
            .collect { visibleSections = it }
    }
    val agentsVisible = appVisible && "agents" in visibleSections
    val metricsVisible = appVisible && "device-metrics" in visibleSections
    val agentsController = detail.device?.let { device ->
        rememberDeviceAgentsController(
            device.id, device.online, agentOperations,
            visible = agentsVisible,
            dashboardRuntimes = dashboardRuntimes,
            cache = deviceDataCache,
        )
    }
    val metricsController = remember(detail.device?.id, metricsOperations, deviceDataCache) {
        DeviceMetricsController(
            metricsOperations,
            cache = deviceDataCache,
            initialConnectorId = detail.device?.id,
        )
    }
    val powerController = detail.device?.let { device ->
        remember(device.id, powerOperations) { DevicePowerController(device.id, powerOperations.bindCurrentPowerSession()) }
    }
    val actionsLivePower = actionsSheetOpen && detail.device?.online == true
    LaunchedEffect(powerController, actionsLivePower) {
        powerController?.setAvailable(actionsLivePower)
        if (actionsLivePower) powerController?.refresh()
    }
    val settingsDeviceId = detail.device?.takeIf { it.hasDeviceSettings }?.id
    var deviceSettingsState by remember(settingsDeviceId, deviceSettings, deviceDataCache) {
        mutableStateOf(
            settingsDeviceId
                ?.let { id -> deviceDataCache?.settings(id) }
                ?.let { DeviceSettingsState(settings = it) }
                ?: DeviceSettingsState(),
        )
    }

    fun showToast(message: String, isError: Boolean = false) {
        scope.launch {
            snackbarHostState.currentSnackbarData?.dismiss()
            snackbarHostState.showSnackbar(AAToastVisuals(message = message, isError = isError))
        }
    }

    suspend fun loadDeviceSettings(connectorId: String, quiet: Boolean = false) {
        if (deviceSettingsState.loading || deviceSettingsState.saving) return
        if (!quiet || deviceSettingsState.settings == null) {
            deviceSettingsState = deviceSettingsState.loadStarted()
        }
        try {
            val result = deviceSettings.getDeviceSettings(connectorId)
            currentCoroutineContext().ensureActive()
            result.onSuccess {
                deviceSettingsState = deviceSettingsState.loaded(it)
                deviceDataCache?.putSettings(connectorId, it.settings)
            }.onFailure { deviceSettingsState = deviceSettingsState.loadFailed() }
        } finally {
            if (deviceSettingsState.loading) deviceSettingsState = deviceSettingsState.copy(loading = false)
        }
    }

    LaunchedEffect(settingsDeviceId, deviceSettings, deviceDataCache, actionsSheetOpen) {
        if (actionsSheetOpen && !deviceSettingsState.loadFailed) {
            settingsDeviceId?.let { loadDeviceSettings(it, quiet = deviceSettingsState.settings != null) }
        }
    }

    fun setConfirmQuitOnShutdown(connectorId: String, value: Boolean) {
        if (!actionsSheetOpen || !deviceSettingsState.canEdit) return
        val previous = deviceSettingsState.settings
        deviceSettingsState = deviceSettingsState.saveStarted(value)
        scope.launch {
            deviceSettings.updateDeviceSettings(connectorId, value)
                .onSuccess { result ->
                    deviceSettingsState = deviceSettingsState.saved(result)
                    connectorId.let { deviceDataCache?.putSettings(it, result.settings) }
                    if (result.delivered == false) {
                        showToast(context.getString(R.string.device_settings_saved_offline))
                    }
                }
                .onFailure { error ->
                    deviceSettingsState = deviceSettingsState.saveFailed(previous)
                    showToast(error.message ?: context.getString(R.string.device_settings_save_failed), isError = true)
                }
        }
    }

    fun confirmCurrentAction() {
        val action = confirmAction ?: return
        val device = detail.device ?: return
        if (actionBusy || action !is DeviceConfirmAction.DeleteDevice) return
        actionBusy = true
        actionError = null
        scope.launch {
            onDeleteDevice(device.id)
                .onSuccess {
                    confirmAction = null
                    actionError = null
                }
                .onFailure { error ->
                    actionError = error.message ?: context.getString(R.string.device_detail_delete_failed)
                }
            actionBusy = false
        }
    }

    BackHandler {
        navigate(backDestination)
    }

    ScreenScaffold {
        detail.device?.let { device ->
            DeviceDetailHeader(
                device = device,
                onBack = { navigate(backDestination) },
                onMore = { actionsSheetOpen = true },
                modifier = Modifier.padding(horizontal = AASpace.Page),
            )
        }
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f),
        ) {
            LazyColumn(
                state = listState,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = AASpace.Page),
                contentPadding = PaddingValues(top = if (detail.device == null) 24.dp else 8.dp, bottom = 28.dp),
                verticalArrangement = Arrangement.spacedBy(18.dp),
            ) {
                if (detail.device == null) {
                    item("missing") {
                        MissingDevice(onBack = { navigate(backDestination) })
                    }
                } else {
                    if (actionError != null && confirmAction == null) {
                        item("action-error") {
                            AuthErrorNotice(message = actionError.orEmpty())
                        }
                    }
                    detail.device?.let { device ->
                        item("device-metrics") {
                            key(device.id) {
                                DeviceMetricsSection(device.id, device.online, metricsController, metricsVisible)
                            }
                        }
                    }
                    agentsController?.let { controller ->
                        item("agents") {
                            DeviceAgentsStatusPanel(
                                controller = controller,
                                online = detail.device?.online == true,
                                onMessage = ::showToast,
                                scope = scope,
                            )
                        }
                    }
                }
            }
            AAToastHost(
                hostState = snackbarHostState,
                modifier = Modifier
                    .align(Alignment.TopCenter)
                    .padding(top = 62.dp, start = 22.dp, end = 22.dp),
            )
        }
    }

    confirmAction?.let { action ->
        DeviceConfirmDialog(
            action = action,
            busy = actionBusy,
            errorMessage = actionError,
            onDismiss = {
                if (!actionBusy) {
                    confirmAction = null
                    actionError = null
                }
            },
            onConfirm = { confirmCurrentAction() },
        )
    }

    detail.device?.let { device ->
        if (actionsSheetOpen) {
            DeviceActionsSheet(
                device = device,
                onDismiss = { actionsSheetOpen = false },
                onRenameDevice = onRenameDevice,
                onDeleteDevice = {
                    actionsSheetOpen = false
                    actionError = null
                    confirmAction = DeviceConfirmAction.DeleteDevice
                },
                onOpenApps = appsOperations?.let {
                    {
                        actionsSheetOpen = false
                        appsSheetOpen = true
                    }
                },
                online = device.online,
                powerAvailable = actionsLivePower,
                powerController = powerController,
                settingsState = settingsDeviceId?.let { deviceSettingsState },
                onConfirmQuitOnShutdownChange = { value ->
                    settingsDeviceId?.let { setConfirmQuitOnShutdown(it, value) }
                },
                onRetryDeviceSettings = {
                    settingsDeviceId?.let { id -> if (actionsSheetOpen) scope.launch { loadDeviceSettings(id) } }
                },
            )
        }
    }

    if (appsSheetOpen && detail.device != null && appsOperations != null) {
        DeviceAppsSheet(
            device = detail.device,
            appsOperations = appsOperations,
            onDismiss = { appsSheetOpen = false },
            cache = deviceDataCache,
        )
    }
}

@Composable
private fun MissingDevice(onBack: () -> Unit) {
    val colors = LocalAAColors.current

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(top = 120.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        BackIconButton(onClick = onBack)
        Spacer(Modifier.height(AASpace.Md))
        Text(
            text = stringResource(R.string.device_detail_not_found),
            color = colors.ink,
            style = AAText.pageTitle,
        )
    }
}

@Composable
private fun DeviceDetailHeader(
    device: AgentDevice,
    onBack: () -> Unit,
    onMore: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalAAColors.current

    Row(
        modifier = modifier
            .fillMaxWidth()
            .height(54.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        RoundIconAction(
            icon = Lucide.ChevronLeft,
            contentDescription = stringResource(R.string.common_back),
            danger = false,
            onClick = onBack,
        )
        Text(
            text = device.name,
            modifier = Modifier.weight(1f),
            color = colors.ink,
            style = AAText.pageTitle,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        RoundIconAction(
            icon = Lucide.Ellipsis,
            contentDescription = stringResource(R.string.device_detail_device_actions),
            danger = false,
            onClick = onMore,
        )
    }
}

@Composable
internal fun SectionBlock(
    title: String,
    action: (@Composable () -> Unit)? = null,
    content: @Composable () -> Unit,
) {
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = AASpace.Touch),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween,
        ) {
            SectionTitle(title)
            action?.invoke()
        }
        content()
    }
}

@Composable
private fun SectionTitle(title: String) {
    Text(
        text = title,
        color = LocalAAColors.current.ink,
        style = AAText.sectionTitle,
        maxLines = 1,
    )
}

@Composable
internal fun EmptyText(text: String) {
    Text(
        text = text,
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = 14.dp),
        color = LocalAAColors.current.muted,
        style = AAText.body,
    )
}

@Composable
internal fun DetailDivider() {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(1.dp)
            .background(LocalAAColors.current.border),
    )
}

@Composable
internal fun SmallActionButton(
    icon: ImageVector,
    label: String,
    danger: Boolean,
    enabled: Boolean = true,
    loading: Boolean = false,
    /** A chosen option, not a warning: filled with the primary action colour. */
    selected: Boolean = false,
    contentDescription: String = label,
    onClick: () -> Unit,
) {
    val colors = LocalAAColors.current
    val surface = when {
        selected -> colors.primaryAction
        danger -> colors.signalDangerSoft
        else -> colors.subtle
    }
    val tint = when {
        selected -> colors.onPrimaryAction
        danger -> colors.signalDanger
        else -> colors.ink
    }

    Row(
        modifier = Modifier
            .heightIn(min = AASpace.Touch)
            .clip(RoundedCornerShape(8.dp))
            .background(surface)
            .semantics { this.contentDescription = contentDescription }
            .noRippleClickable(enabled = enabled, onClick = onClick)
            .padding(horizontal = 11.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.Center,
    ) {
        if (loading) {
            CircularProgressIndicator(
                color = tint,
                strokeWidth = 2.dp,
                modifier = Modifier.size(16.dp),
            )
        } else {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = tint.copy(alpha = if (enabled) 1f else 0.4f),
                modifier = Modifier.size(16.dp),
            )
        }
        Spacer(Modifier.width(5.dp))
        Text(
            text = label,
            color = tint.copy(alpha = if (enabled) 1f else 0.4f),
            style = AAText.body.copy(fontWeight = FontWeight.SemiBold),
            maxLines = 1,
        )
    }
}
