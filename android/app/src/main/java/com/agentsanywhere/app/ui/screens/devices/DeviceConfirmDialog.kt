package com.agentsanywhere.app.ui.screens.devices

import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import com.agentsanywhere.app.R
import com.agentsanywhere.app.feature.devices.DeviceRuntime
import com.agentsanywhere.app.ui.designsystem.AAConfirmDialog

internal sealed interface DeviceConfirmAction {
    data object DeleteDevice : DeviceConfirmAction
    data class RevokeDevice(val deviceName: String) : DeviceConfirmAction
    data class DeleteRuntimeConfig(val runtime: DeviceRuntime) : DeviceConfirmAction
    data class ArchiveAllSessions(
        val deviceName: String,
        val archived: Boolean,
        val scopeLabel: String,
    ) : DeviceConfirmAction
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
        is DeviceConfirmAction.RevokeDevice -> {
            danger = true
            title = stringResource(R.string.device_confirm_revoke_title)
            body = stringResource(R.string.device_confirm_revoke_body, action.deviceName)
            confirmLabel = if (busy) stringResource(R.string.device_confirm_revoking) else stringResource(R.string.common_revoke)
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
        is DeviceConfirmAction.ArchiveAllSessions -> {
            danger = false
            title = stringResource(
                if (action.archived) R.string.device_confirm_archive_all_title else R.string.device_confirm_unarchive_all_title,
                action.scopeLabel,
            )
            body = if (action.archived) {
                stringResource(R.string.device_confirm_archive_all_body, action.deviceName)
            } else {
                stringResource(R.string.device_confirm_unarchive_all_body, action.deviceName)
            }
            confirmLabel = if (busy) {
                stringResource(R.string.common_working)
            } else {
                stringResource(if (action.archived) R.string.device_confirm_archive_all_confirm else R.string.device_confirm_unarchive_all_confirm)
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
