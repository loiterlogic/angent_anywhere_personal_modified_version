package com.agentsanywhere.app.ui.screens.devices

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.material3.*
import androidx.compose.runtime.*
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.focus.onFocusChanged
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AAIconButton
import com.agentsanywhere.app.ui.designsystem.AASurfaceCard
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.Check
import com.composables.icons.lucide.Copy
import com.composables.icons.lucide.Lucide
import kotlinx.coroutines.delay

@Composable
internal fun pairingBorder(): Color = LocalAAColors.current.border

@Composable
internal fun PairingStepHeading(title: String, description: String) {
    val colors = LocalAAColors.current
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(title, color = colors.ink, style = AAText.display, modifier = Modifier.semantics { heading() })
        PairingBodyText(description)
    }
}

@Composable
internal fun PairingBodyText(text: String) {
    Text(text, color = LocalAAColors.current.muted, style = AAText.readingCompact)
}

@Composable
internal fun PairingChoiceCard(icon: ImageVector, title: String, description: String, onClick: () -> Unit) {
    val colors = LocalAAColors.current
    AASurfaceCard(
        modifier = Modifier.fillMaxWidth().noRippleClickable(onClick = onClick),
        color = colors.raisedSurface,
        borderColor = pairingBorder(),
    ) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Icon(icon, null, tint = colors.inkSoft, modifier = Modifier.size(20.dp))
                Text(title, color = colors.ink, style = AAText.pageTitle)
            }
            PairingBodyText(description)
        }
    }
}

@Composable
internal fun PairingInstructionCard(title: String, description: String) {
    val colors = LocalAAColors.current
    AASurfaceCard(
        modifier = Modifier.fillMaxWidth(),
        color = colors.raisedSurface,
        borderColor = pairingBorder(),
    ) {
        Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(title, color = colors.ink, style = AAText.pageTitle)
            PairingBodyText(description)
        }
    }
}

@Composable
internal fun PairingActionButton(
    label: String,
    onClick: () -> Unit,
    enabled: Boolean = true,
    loading: Boolean = false,
    secondary: Boolean = false,
    icon: ImageVector? = null,
) {
    AAButton(
        label = label,
        onClick = onClick,
        modifier = Modifier.fillMaxWidth(),
        style = if (secondary) AAButtonStyle.Secondary else AAButtonStyle.Primary,
        enabled = enabled,
        loading = loading,
        icon = icon,
    )
}

@Composable
internal fun PairingCodeBlock(code: String, onCopyError: () -> Unit) {
    val colors = LocalAAColors.current
    val clipboard = LocalClipboardManager.current
    var copied by remember(code) { mutableStateOf(false) }
    LaunchedEffect(copied) { if (copied) { delay(2_000); copied = false } }
    AASurfaceCard(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(12.dp),
        color = colors.subtle.copy(alpha = 0.45f),
        borderColor = pairingBorder(),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            SelectionContainer(Modifier.weight(1f).horizontalScroll(rememberScrollState()).padding(14.dp)) {
                Text(code, color = colors.ink, style = AAText.code, softWrap = false)
            }
            AAIconButton(
                icon = if (copied) Lucide.Check else Lucide.Copy,
                contentDescription = stringResource(if (copied) R.string.common_copied else R.string.device_pairing_copy_command),
                onClick = {
                    runCatching { clipboard.setText(AnnotatedString(code)) }
                        .onSuccess { copied = true }.onFailure { onCopyError() }
                },
                size = 44.dp,
                iconSize = 20.dp,
                tint = colors.muted,
            )
        }
    }
}

@Composable
internal fun PairingNameInput(value: String, enabled: Boolean, onChange: (String) -> Unit, onSubmit: () -> Unit) {
    val colors = LocalAAColors.current
    val focusRequester = remember { FocusRequester() }
    var focused by remember { mutableStateOf(false) }
    val label = stringResource(R.string.device_pairing_name_label)
    LaunchedEffect(Unit) { focusRequester.requestFocus() }
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(label, color = colors.inkSoft, style = AAText.secondary)
        BasicTextField(
            value = value, onValueChange = onChange, enabled = enabled, singleLine = true,
            modifier = Modifier.fillMaxWidth().height(54.dp).focusRequester(focusRequester)
                .onFocusChanged { focused = it.isFocused }.semantics { contentDescription = label }
                .background(colors.raisedSurface, RoundedCornerShape(16.dp))
                .border(1.dp, if (focused) colors.inkSoft else pairingBorder(), RoundedCornerShape(16.dp))
                .padding(horizontal = 16.dp),
            textStyle = AAText.body.copy(color = colors.ink),
            cursorBrush = SolidColor(colors.ink),
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
            keyboardActions = KeyboardActions(onDone = { onSubmit() }),
            decorationBox = { inner ->
                Box(Modifier.fillMaxSize(), contentAlignment = Alignment.CenterStart) {
                    if (value.isEmpty()) Text(stringResource(R.string.device_pairing_name_placeholder), color = colors.faint, style = AAText.body)
                    inner()
                }
            },
        )
    }
}

@Composable
internal fun PairingCodeInput(value: String, enabled: Boolean, onChange: (String) -> Unit, onSubmit: () -> Unit) {
    val colors = LocalAAColors.current
    var focused by remember { mutableStateOf(false) }
    val label = stringResource(R.string.device_pairing_code_label)
    Column(verticalArrangement = Arrangement.spacedBy(10.dp)) {
        Text(label, color = colors.inkSoft, style = AAText.secondary)
        BasicTextField(
            value = value, onValueChange = { onChange(it.filter { digit -> digit in '0'..'9' }.take(6)) },
            enabled = enabled, singleLine = true,
            modifier = Modifier.fillMaxWidth().onFocusChanged { focused = it.isFocused }.semantics { contentDescription = label },
            textStyle = AAText.body.copy(color = Color.Transparent), cursorBrush = SolidColor(Color.Transparent),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.NumberPassword, imeAction = ImeAction.Done),
            keyboardActions = KeyboardActions(onDone = { if (value.length == 6) onSubmit() }),
            decorationBox = { inner ->
                Box {
                    Row(Modifier.alpha(if (enabled) 1f else 0.45f), horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        repeat(6) { index ->
                            val active = focused && index == value.length.coerceAtMost(5)
                            Box(Modifier.weight(1f).height(54.dp)
                                .background(colors.raisedSurface, RoundedCornerShape(12.dp))
                                .border(1.dp, if (active) colors.inkSoft else pairingBorder(), RoundedCornerShape(12.dp)),
                                contentAlignment = Alignment.Center) {
                                Text(value.getOrNull(index)?.toString().orEmpty(), color = colors.ink,
                                    style = AAText.metricValue, textAlign = TextAlign.Center)
                                if (active && value.length < 6) Box(Modifier.width(1.dp).height(22.dp).background(colors.ink))
                            }
                        }
                    }
                    Box(Modifier.matchParentSize().alpha(0f), contentAlignment = Alignment.CenterStart) { inner() }
                }
            },
        )
    }
}

@Composable
internal fun PairingWaitingIndicator(label: String) {
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
        CircularProgressIndicator(Modifier.size(16.dp), strokeWidth = 2.dp, color = LocalAAColors.current.ink)
        PairingBodyText(label)
    }
}
