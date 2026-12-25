package com.agentary.app.ui.screens.devices

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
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
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.feature.devices.DevicePowerController
import com.agentary.app.feature.devices.DeviceSettingsState
import com.agentary.app.model.AgentDevice
import com.agentary.app.ui.designsystem.AABottomSheet
import com.agentary.app.ui.designsystem.AABottomSheetItem
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.AATextField
import com.agentary.app.ui.designsystem.LocalAAColors
import com.composables.icons.lucide.AppWindow
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Pencil
import com.composables.icons.lucide.Trash2
import kotlinx.coroutines.launch

@Composable
internal fun DeviceActionsSheet(
    device: AgentDevice,
    onDismiss: () -> Unit,
    onRenameDevice: suspend (String, String) -> Result<AgentDevice>,
    onDeleteDevice: () -> Unit,
    onOpenApps: (() -> Unit)? = null,
    online: Boolean = false,
    powerAvailable: Boolean = false,
    powerController: DevicePowerController? = null,
    settingsState: DeviceSettingsState? = null,
    onConfirmQuitOnShutdownChange: (Boolean) -> Unit = {},
    onRetryDeviceSettings: (() -> Unit)? = null,
) {
    val context = LocalContext.current
    val focusRequester = remember { FocusRequester() }
    val scope = rememberCoroutineScope()
    var renaming by remember(device.id) { mutableStateOf(false) }
    var draftName by remember(device.id, device.name) { mutableStateOf(device.name) }
    var renameBusy by remember { mutableStateOf(false) }
    var renameError by remember { mutableStateOf<String?>(null) }

    fun submitRename() {
        val next = draftName.trim()
        if (renameBusy) return
        if (next.isBlank() || next == device.name) {
            draftName = device.name
            renaming = false
            renameError = null
            return
        }
        renameBusy = true
        renameError = null
        scope.launch {
            onRenameDevice(device.id, next)
                .onSuccess { onDismiss() }
                .onFailure { error -> renameError = error.message ?: context.getString(R.string.device_actions_rename_failed) }
            renameBusy = false
        }
    }

    LaunchedEffect(renaming) {
        if (renaming) focusRequester.requestFocus()
    }

    AABottomSheet(
        title = if (renaming) stringResource(R.string.device_actions_rename_device) else device.name,
        onDismissRequest = onDismiss,
        dismissEnabled = !renameBusy,
    ) {
        Column(
            modifier = Modifier.fillMaxWidth(),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            if (renaming) {
                AATextField(
                    value = draftName,
                    onValueChange = {
                        draftName = it
                        renameError = null
                    },
                    modifier = Modifier.fillMaxWidth(),
                    enabled = !renameBusy,
                    singleLine = true,
                    isError = renameError != null,
                    supportingText = renameError,
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { submitRename() }),
                    fieldModifier = Modifier.focusRequester(focusRequester),
                )
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(top = 8.dp),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    SheetTextButton(
                        label = stringResource(R.string.common_cancel),
                        enabled = !renameBusy,
                        primary = false,
                        onClick = {
                            draftName = device.name
                            renaming = false
                            renameError = null
                        },
                    )
                    SheetTextButton(
                        label = if (renameBusy) stringResource(R.string.common_saving) else stringResource(R.string.common_save),
                        enabled = !renameBusy,
                        primary = true,
                        onClick = { submitRename() },
                    )
                }
            } else {
                if (device.online && onOpenApps != null) {
                    AABottomSheetItem(icon = Lucide.AppWindow, text = stringResource(R.string.device_actions_open_apps), onClick = onOpenApps)
                }
                powerController?.let { controller ->
                    SheetSectionLabel(stringResource(R.string.device_power_section))
                    DevicePowerSection(
                        online = online,
                        available = powerAvailable,
                        controller = controller,
                    )
                }
                settingsState?.let { state ->
                    SheetSectionLabel(stringResource(R.string.device_detail_settings_section))
                    DeviceSettingsSection(
                        state = state,
                        onConfirmQuitOnShutdownChange = onConfirmQuitOnShutdownChange,
                        onRetry = { onRetryDeviceSettings?.invoke() },
                    )
                }
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(vertical = 4.dp),
                ) {
                    DetailDivider()
                }
                AABottomSheetItem(icon = Lucide.Pencil, text = stringResource(R.string.device_actions_rename), onClick = { renaming = true })
                AABottomSheetItem(icon = Lucide.Trash2, text = stringResource(R.string.common_delete), danger = true, onClick = onDeleteDevice)
            }
        }
    }
}

@Composable
private fun SheetSectionLabel(text: String) {
    Text(
        text = text,
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = 4.dp, top = 8.dp, bottom = 2.dp),
        color = LocalAAColors.current.muted,
        style = AAText.label,
        maxLines = 1,
    )
}
