package com.agentsanywhere.app.ui.screens.auth

import android.content.res.Configuration
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.navigation.AppDestination
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AATextField
import com.agentsanywhere.app.ui.designsystem.AAWordmark
import com.agentsanywhere.app.ui.designsystem.AgentsAnywhereTheme
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.ScreenScaffold
import com.composables.icons.lucide.KeyRound
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.QrCode

@Composable
fun LoginMethodsScreen(navigate: (AppDestination) -> Unit) {
    val colors = LocalAAColors.current

    ScreenScaffold {
        Column(
            modifier = Modifier
                .fillMaxSize()
                .padding(horizontal = 32.dp)
                .padding(top = 104.dp, bottom = 30.dp),
            verticalArrangement = Arrangement.spacedBy(30.dp),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth(),
                verticalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                Text(
                    text = stringResource(R.string.auth_continue_to),
                    color = colors.ink,
                    style = AAText.display,
                )
                AAWordmark(color = colors.ink, fontSize = 42.sp, lineHeight = 44.sp)
                Text(
                    text = stringResource(R.string.auth_choose_login),
                    color = colors.muted,
                    style = AAText.body,
                )
            }

            Column(verticalArrangement = Arrangement.spacedBy(24.dp)) {
                LoginMethodButton(
                    label = stringResource(R.string.auth_continue_qr),
                    icon = Lucide.QrCode,
                    primary = true,
                    onClick = { navigate(AppDestination.QrLogin) },
                )
                LoginMethodButton(
                    label = stringResource(R.string.auth_password_login),
                    icon = Lucide.KeyRound,
                    primary = false,
                    onClick = { navigate(AppDestination.ServerSetup) },
                )
            }
        }
    }
}

@Composable
internal fun LoginMethodButton(
    label: String,
    primary: Boolean,
    icon: ImageVector? = null,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    AAButton(
        label = label,
        onClick = onClick,
        modifier = Modifier.fillMaxWidth(),
        style = if (primary) AAButtonStyle.Primary else AAButtonStyle.Secondary,
        enabled = enabled,
        icon = icon,
        height = 56.dp,
    )
}

@Composable
internal fun AuthInputRow(
    value: String,
    onValueChange: (String) -> Unit,
    placeholder: String,
    icon: ImageVector,
    isPassword: Boolean = false,
    enabled: Boolean = true,
    onSubmit: (() -> Unit)? = null,
) {
    val colors = LocalAAColors.current
    AATextField(
        value = value,
        onValueChange = onValueChange,
        modifier = Modifier.fillMaxWidth(),
        placeholder = placeholder,
        enabled = enabled,
        singleLine = true,
        keyboardOptions = if (onSubmit == null) KeyboardOptions.Default else KeyboardOptions(
            keyboardType = KeyboardType.Uri,
            imeAction = ImeAction.Go,
        ),
        keyboardActions = KeyboardActions(onGo = { if (enabled) onSubmit?.invoke() }),
        visualTransformation = if (isPassword) PasswordVisualTransformation() else VisualTransformation.None,
        trailing = {
            Icon(
                imageVector = icon,
                contentDescription = null,
                tint = colors.onRaisedSurface,
                modifier = Modifier.size(20.dp),
            )
        },
    )
}

@Preview(showBackground = true, widthDp = 390, heightDp = 844)
@Composable
private fun LoginMethodsLightPreview() {
    AgentsAnywhereTheme { LoginMethodsScreen(navigate = {}) }
}

@Preview(showBackground = true, widthDp = 390, heightDp = 844, uiMode = Configuration.UI_MODE_NIGHT_YES)
@Composable
private fun LoginMethodsDarkPreview() {
    AgentsAnywhereTheme { LoginMethodsScreen(navigate = {}) }
}
