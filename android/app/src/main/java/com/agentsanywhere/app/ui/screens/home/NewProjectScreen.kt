package com.agentsanywhere.app.ui.screens.home

import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.ui.designsystem.AASpace
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AATextField
import com.agentsanywhere.app.ui.designsystem.AuthErrorNotice
import com.agentsanywhere.app.ui.designsystem.BackIconButton
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.ScreenScaffold

/** Full-page project editor shared by the home shortcut and the new-session picker. */
@Composable
internal fun NewProjectScreen(
    deviceField: NewSessionConfigurationField,
    deviceMenuExpanded: Boolean,
    onToggleDevice: () -> Unit,
    onDismissDevice: () -> Unit,
    onSelectDevice: (String) -> Unit,
    name: String,
    onNameChange: (String) -> Unit,
    creating: Boolean,
    canCreate: Boolean,
    error: String?,
    onBack: () -> Unit,
    onCreate: () -> Unit,
    directoryContent: @Composable ColumnScope.() -> Unit,
) {
    val colors = LocalAAColors.current
    val focus = LocalFocusManager.current
    val keyboard = LocalSoftwareKeyboardController.current
    ScreenScaffold {
        Column(
            Modifier.fillMaxSize().imePadding().pointerInput(focus, keyboard) {
                detectTapGestures(onTap = {
                    focus.clearFocus()
                    keyboard?.hide()
                })
            },
        ) {
            Box(Modifier.fillMaxWidth().height(58.dp).padding(horizontal = AASpace.Page)) {
                Text(
                    text = stringResource(R.string.new_session_create_project),
                    modifier = Modifier.align(Alignment.Center),
                    style = AAText.pageTitle,
                    color = colors.ink,
                )
                BackIconButton(
                    onClick = onBack,
                    modifier = Modifier.align(Alignment.CenterStart),
                    enabled = !creating,
                )
            }
            Column(
                modifier = Modifier.fillMaxWidth().weight(1f).padding(start = AASpace.Page, top = 12.dp, end = AASpace.Page),
                verticalArrangement = Arrangement.spacedBy(18.dp),
            ) {
                NewSessionConfigurationCard(
                    fields = listOf(deviceField),
                    expanded = NewSessionConfigurationKey.Device.takeIf { deviceMenuExpanded },
                    onToggle = { onToggleDevice() },
                    onDismiss = onDismissDevice,
                    onSelect = { _, id -> onSelectDevice(id) },
                )
                Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    Text(
                        stringResource(R.string.new_session_project_name),
                        style = AAText.secondary,
                        color = colors.inkSoft,
                    )
                    AATextField(
                        value = name,
                        onValueChange = onNameChange,
                        modifier = Modifier.fillMaxWidth(),
                        enabled = !creating,
                        singleLine = true,
                        placeholder = stringResource(R.string.new_session_project_name_placeholder),
                        keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                        keyboardActions = KeyboardActions(onDone = {
                            focus.clearFocus()
                            keyboard?.hide()
                        }),
                    )
                }
                directoryContent()
            }
            Column(
                modifier = Modifier.fillMaxWidth().navigationBarsPadding().padding(start = AASpace.Page, end = AASpace.Page, top = 10.dp, bottom = 10.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                error?.let { AuthErrorNotice(message = it) }
                StartChatButton(
                    label = stringResource(if (creating) R.string.new_session_project_creating else R.string.new_session_create_project),
                    enabled = canCreate,
                    onClick = onCreate,
                )
            }
        }
    }
}
