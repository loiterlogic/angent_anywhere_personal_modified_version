package com.agentary.app.ui.designsystem

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.unit.dp

/**
 * The one text input: 12dp radius, hairline border that strengthens on focus and
 * turns danger-coloured on error, label above (never floating), 48dp tall.
 * `mono` switches to JetBrains Mono for IDs, paths, prices and times.
 */
@Composable
fun AATextField(
    value: String,
    onValueChange: (String) -> Unit,
    modifier: Modifier = Modifier,
    label: String? = null,
    placeholder: String? = null,
    enabled: Boolean = true,
    singleLine: Boolean = true,
    isError: Boolean = false,
    supportingText: String? = null,
    keyboardOptions: KeyboardOptions = KeyboardOptions.Default,
    keyboardActions: KeyboardActions = KeyboardActions.Default,
    visualTransformation: VisualTransformation = VisualTransformation.None,
    trailing: (@Composable () -> Unit)? = null,
    mono: Boolean = false,
    /** Modifier for the inner text field itself (focus requester, IME padding). */
    fieldModifier: Modifier = Modifier,
    interactionSource: MutableInteractionSource = remember { MutableInteractionSource() },
) {
    val colors = LocalAAColors.current
    val focused by interactionSource.collectIsFocusedAsState()
    val borderColor = when {
        isError -> colors.signalDanger
        focused -> colors.accent
        else -> colors.border
    }
    val textStyle = (if (mono) AAText.code else AAText.body).copy(
        color = if (enabled) colors.ink else colors.faint,
    )
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(6.dp)) {
        if (label != null) {
            Text(
                text = label,
                style = AAText.caption,
                color = if (isError) colors.signalDanger else colors.muted,
            )
        }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp)
                .clip(AARadius.Control)
                .background(colors.input)
                .border(if (focused) 1.5.dp else 1.dp, borderColor, AARadius.Control)
                .padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                BasicTextField(
                    value = value,
                    onValueChange = onValueChange,
                    enabled = enabled,
                    singleLine = singleLine,
                    textStyle = textStyle,
                    keyboardOptions = keyboardOptions,
                    keyboardActions = keyboardActions,
                    visualTransformation = visualTransformation,
                    cursorBrush = SolidColor(colors.accent),
                    interactionSource = interactionSource,
                    modifier = fieldModifier.fillMaxWidth(),
                    decorationBox = { inner ->
                        if (value.isEmpty() && placeholder != null) {
                            Text(
                                text = placeholder,
                                style = textStyle.copy(color = colors.faint),
                                maxLines = 1,
                            )
                        }
                        inner()
                    },
                )
            }
            trailing?.invoke()
        }
        supportingText?.takeIf(String::isNotBlank)?.let { hint ->
            Text(
                text = hint,
                style = AAText.caption,
                color = if (isError) colors.signalDanger else colors.muted,
            )
        }
    }
}
