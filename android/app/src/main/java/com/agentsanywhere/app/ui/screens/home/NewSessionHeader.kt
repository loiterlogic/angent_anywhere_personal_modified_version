package com.agentsanywhere.app.ui.screens.home

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.ui.designsystem.AAIconButton
import com.agentsanywhere.app.ui.designsystem.AASpace
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.BackIconButton
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.composables.icons.lucide.Check
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Pencil

@Composable
internal fun NewSessionHeader(
    title: String,
    editing: Boolean,
    darkMode: Boolean,
    focusRequester: FocusRequester,
    onTitleChange: (String) -> Unit,
    onSubmitTitle: () -> Unit,
    onClose: () -> Unit,
    onEditToggle: () -> Unit,
    editable: Boolean = true,
) {
    val colors = LocalAAColors.current
    var titleField by remember { mutableStateOf(title.textFieldValueAtEnd()) }

    LaunchedEffect(editing) {
        if (editing) {
            titleField = title.textFieldValueAtEnd()
        }
    }

    LaunchedEffect(title, editing) {
        if (!editing && titleField.text != title) {
            titleField = title.textFieldValueAtEnd()
        }
    }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(58.dp)
            .padding(horizontal = AASpace.Page),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BackIconButton(onClick = onClose)
        if (editing) {
            Column(
                modifier = Modifier.width(210.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(3.dp),
            ) {
                BasicTextField(
                    value = titleField,
                    onValueChange = {
                        titleField = it
                        onTitleChange(it.text)
                    },
                    singleLine = true,
                    modifier = Modifier
                        .fillMaxWidth()
                        .focusRequester(focusRequester),
                    textStyle = AAText.pageTitle.copy(
                        color = colors.ink,
                        textAlign = TextAlign.Center,
                    ),
                    cursorBrush = SolidColor(colors.ink),
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Done),
                    keyboardActions = KeyboardActions(onDone = { onSubmitTitle() }),
                    decorationBox = { inner ->
                        Box(contentAlignment = Alignment.Center) {
                            inner()
                        }
                    },
                )
                Box(
                    modifier = Modifier
                        .width(142.dp)
                        .height(1.5.dp)
                        .clip(CircleShape)
                        .background(colors.borderStrong),
                )
            }
        } else {
            Text(
                text = title,
                style = AAText.pageTitle,
                color = colors.ink,
                textAlign = TextAlign.Center,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier
                    .weight(1f)
                    .padding(horizontal = 16.dp),
            )
        }
        if (editable) {
            AAIconButton(
                icon = if (editing) Lucide.Check else Lucide.Pencil,
                contentDescription = if (editing) stringResource(R.string.common_done) else null,
                onClick = onEditToggle,
                size = AASpace.Touch,
                iconSize = 20.dp,
                tint = if (editing) colors.ink else colors.inkSoft,
                background = colors.subtle,
                border = colors.border,
            )
        } else {
            Box(Modifier.size(AASpace.Touch))
        }
    }
}

private fun String.textFieldValueAtEnd(): TextFieldValue {
    return TextFieldValue(text = this, selection = TextRange(length))
}
