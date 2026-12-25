package com.agentary.app.ui.screens.devices

import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import com.agentary.app.R
import com.agentary.app.feature.devices.DeviceRuntime
import com.agentary.app.ui.designsystem.AAConfirmDialog

internal sealed interface DeviceConfirmAction {
    data object DeleteDevice : DeviceConfirmAction
    data class DeleteRuntimeConfig(val runtime: DeviceRuntime) : DeviceConfirmAction
}

@Composable
internal fun DeviceConfirmDialog(
    action: DeviceConfirmAction,
    busy: Boolean,
    errorMessage: String?,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    val title: String
    val body: String
    val confirmLabel: String
    val danger: Boolean

    when (action) {
        DeviceConfirmAction.DeleteDevice -> {
            danger = true
            title = stringResource(R.string.device_confirm_delete_device_title)
            body = stringResource(R.string.device_confirm_delete_device_body)
            confirmLabel = when {
                busy -> stringResource(R.string.device_confirm_deleting)
                errorMessage != null -> stringResource(R.string.device_confirm_retry_delete)
                else -> stringResource(R.string.common_delete)
            }
        }
        is DeviceConfirmAction.DeleteRuntimeConfig -> {
            danger = true
            val label = action.runtime.labels.primary
            title = stringResource(R.string.device_confirm_delete_runtime_config_title, label)
            body = stringResource(
                if (action.runtime.active) {
                    R.string.device_confirm_delete_active_runtime_config_body
                } else {
                    R.string.device_confirm_delete_runtime_config_body
                },
                label,
            )
            confirmLabel = when {
                busy -> stringResource(R.string.device_confirm_deleting)
                errorMessage != null -> stringResource(R.string.device_confirm_retry_delete)
                else -> stringResource(R.string.device_confirm_delete_runtime_config)
            }
        }
    }

    DeviceConfirmDialog(
        title = title,
        body = body,
        confirmLabel = confirmLabel,
        danger = danger,
        busy = busy,
        errorMessage = errorMessage,
        onDismiss = onDismiss,
        onConfirm = onConfirm,
    )
}

/** Thin wrapper over the shared [AAConfirmDialog] so every confirm looks the same. */
@Composable
internal fun DeviceConfirmDialog(
    title: String,
    body: String,
    confirmLabel: String,
    dismissLabel: String = stringResource(R.string.common_cancel),
    danger: Boolean = false,
    busy: Boolean = false,
    errorMessage: String? = null,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
    /** Back or an outside tap; defaults to the dismiss button's action. */
    onDismissRequest: () -> Unit = onDismiss,
) {
    AAConfirmDialog(
        title = title,
        body = body,
        confirmLabel = confirmLabel,
        dismissLabel = dismissLabel,
        danger = danger,
        busy = busy,
        errorMessage = errorMessage,
        onDismiss = onDismiss,
        onConfirm = onConfirm,
        onDismissRequest = onDismissRequest,
    )
}
