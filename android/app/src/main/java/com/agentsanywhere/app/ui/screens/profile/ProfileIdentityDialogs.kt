package com.agentsanywhere.app.ui.screens.profile

import android.util.Patterns
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.AuthMeResponse
import kotlinx.coroutines.launch

@Composable
internal fun NicknameDialog(
    displayName: String,
    onDismiss: () -> Unit,
    onSave: suspend (String) -> Result<AuthMeResponse>,
) {
    var draft by remember { mutableStateOf(displayName) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val fallbackError = stringResource(R.string.profile_update_failed)
    val canSave = draft.trim().length in 1..64 && !busy
    ProfileDialog(title = stringResource(R.string.profile_edit_nickname), onDismiss = { if (!busy) onDismiss() }) {
        ProfileTextField(value = draft, placeholder = stringResource(R.string.profile_nickname), onValueChange = {
            if (!busy) {
                draft = it
                error = null
            }
        })
        error?.let { ProfileDialogHint(it) }
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ProfileDialogButton(label = stringResource(R.string.common_cancel), enabled = !busy, modifier = Modifier.weight(1f), onClick = onDismiss)
            ProfileDialogButton(
                label = stringResource(if (busy) R.string.common_saving else R.string.common_save),
                primary = true,
                enabled = canSave,
                modifier = Modifier.weight(1f),
                onClick = {
                    scope.launch {
                        busy = true
                        try {
                            onSave(draft.trim()).onFailure { error = it.message ?: fallbackError }
                        } finally {
                            busy = false
                        }
                    }
                },
            )
        }
    }
}

@Composable
internal fun EmailBindingDialog(
    currentEmail: String,
    onDismiss: () -> Unit,
    onSave: suspend (String, String?) -> Result<AuthMeResponse>,
) {
    var email by remember { mutableStateOf(currentEmail) }
    var busy by remember { mutableStateOf(false) }
    var error by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val fallbackError = stringResource(R.string.profile_update_failed)
    val validEmail = Patterns.EMAIL_ADDRESS.matcher(email.trim()).matches()
    val canSave = validEmail && !busy

    ProfileDialog(title = stringResource(R.string.profile_bind_email), onDismiss = { if (!busy) onDismiss() }) {
        ProfileTextField(value = email, placeholder = stringResource(R.string.profile_email), onValueChange = {
            if (!busy) {
                email = it
                error = null
            }
        })
        error?.let { ProfileDialogHint(it) }
        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            ProfileDialogButton(label = stringResource(R.string.common_cancel), enabled = !busy, modifier = Modifier.weight(1f), onClick = onDismiss)
            ProfileDialogButton(
                label = stringResource(if (busy) R.string.common_saving else R.string.common_save),
                primary = true,
                enabled = canSave,
                modifier = Modifier.weight(1f),
                onClick = {
                    scope.launch {
                        busy = true
                        error = null
                        try {
                            onSave(email.trim(), null).onFailure { error = it.message ?: fallbackError }
                        } finally {
                            busy = false
                        }
                    }
                },
            )
        }
    }
}
