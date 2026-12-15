package com.agentsanywhere.app.ui.screens.profile

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.agentsanywhere.app.R
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AAConfirmDialog
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AATextField
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import kotlinx.coroutines.launch

@Composable
internal fun ChangePasswordDialog(
    onDismiss: () -> Unit,
    onSave: suspend (String) -> Unit,
) {
    var password by remember { mutableStateOf("") }
    var confirm by remember { mutableStateOf("") }
    var saving by remember { mutableStateOf(false) }
    val scope = rememberCoroutineScope()
    val canSave = password.length >= 8 && password == confirm && !saving
    ProfileDialog(title = stringResource(R.string.profile_change_password), onDismiss = onDismiss) {
        ProfileTextField(password = true, value = password, placeholder = stringResource(R.string.profile_new_password), onValueChange = { password = it })
        ProfileTextField(password = true, value = confirm, placeholder = stringResource(R.string.profile_confirm_password), onValueChange = { confirm = it })
        if (password.isNotEmpty() && password.length < 8) {
            ProfileDialogHint(stringResource(R.string.profile_password_min_length))
        } else if (confirm.isNotEmpty() && password != confirm) {
            ProfileDialogHint(stringResource(R.string.auth_passwords_do_not_match))
        }
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ProfileDialogButton(label = stringResource(R.string.common_cancel), modifier = Modifier.weight(1f), onClick = onDismiss)
            ProfileDialogButton(
                label = if (saving) stringResource(R.string.common_saving) else stringResource(R.string.common_save),
                primary = true,
                enabled = canSave,
                modifier = Modifier.weight(1f),
                onClick = {
                    if (!canSave) return@ProfileDialogButton
                    scope.launch {
                        saving = true
                        onSave(password)
                        saving = false
                    }
                },
            )
        }
    }
}

@Composable
internal fun ConfirmSignOutDialog(onDismiss: () -> Unit, onConfirm: () -> Unit) {
    AAConfirmDialog(
        title = stringResource(R.string.profile_sign_out_title),
        body = stringResource(R.string.profile_sign_out_body),
        confirmLabel = stringResource(R.string.profile_sign_out),
        dismissLabel = stringResource(R.string.common_cancel),
        onDismiss = onDismiss,
        onConfirm = onConfirm,
        danger = true,
    )
}

@Composable
internal fun ProfileDialog(
    title: String,
    onDismiss: () -> Unit,
    content: @Composable ColumnScope.() -> Unit,
) {
    val colors = LocalAAColors.current
    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Column(
            modifier = Modifier
                .padding(horizontal = 22.dp)
                .fillMaxWidth()
                .clip(RoundedCornerShape(16.dp))
                .background(colors.dialogSurface)
                .border(1.dp, colors.border, RoundedCornerShape(16.dp))
                .padding(18.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Text(
                text = title,
                color = colors.ink,
                style = AAText.pageTitle,
            )
            content()
        }
    }
}

@Composable
internal fun ProfileTextField(
    value: String,
    placeholder: String,
    password: Boolean = false,
    keyboardType: KeyboardType = KeyboardType.Text,
    onValueChange: (String) -> Unit,
) {
    AATextField(
        value = value,
        onValueChange = onValueChange,
        modifier = Modifier.fillMaxWidth(),
        placeholder = placeholder,
        singleLine = true,
        keyboardOptions = KeyboardOptions(keyboardType = keyboardType),
        visualTransformation = if (password) PasswordVisualTransformation() else VisualTransformation.None,
    )
}

@Composable
internal fun ProfileDialogHint(text: String) {
    Text(
        text = text,
        color = LocalAAColors.current.errorText,
        style = AAText.caption,
    )
}

@Composable
internal fun ProfileDialogButton(
    label: String,
    primary: Boolean = false,
    enabled: Boolean = true,
    modifier: Modifier = Modifier,
    /** Shows a spinner before the label while the action runs. */
    loading: Boolean = false,
    onClick: () -> Unit,
) {
    AAButton(
        label = label,
        onClick = onClick,
        modifier = modifier,
        style = if (primary) AAButtonStyle.Primary else AAButtonStyle.Secondary,
        enabled = enabled,
        loading = loading,
        height = 46.dp,
    )
}
