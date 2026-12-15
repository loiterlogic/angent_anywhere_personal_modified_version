package com.agentsanywhere.app.ui.screens.sessiondetail

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.ui.designsystem.AAIconButton
import com.agentsanywhere.app.ui.designsystem.AASpace
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.BackIconButton
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.composables.icons.lucide.FolderOpen
import com.composables.icons.lucide.Volume2
import com.composables.icons.lucide.Lucide

/**
 * DESIGN.md §5.1.1: 54dp header, 12dp inset, 44dp icon targets, title centred,
 * hairline bottom border. On a wide layout the pane sits beside the list, so
 * there is no back button; the slot stays to keep the title centred.
 */
@Composable
internal fun SessionDetailHeader(
    title: String,
    onBack: () -> Unit,
    onFilesClick: () -> Unit,
    modifier: Modifier = Modifier,
    showBack: Boolean = true,
    onSpeak: (() -> Unit)? = null,
    /** Opens the parent conversation when this session is itself a subagent. */
    onOpenParent: (() -> Unit)? = null,
) {
    val colors = LocalAAColors.current
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 54.dp)
            .background(colors.canvas)
            .drawBehind {
                drawLine(
                    color = colors.border,
                    start = Offset(0f, size.height),
                    end = Offset(size.width, size.height),
                    strokeWidth = 1.dp.toPx(),
                )
            }
            .padding(horizontal = AASpace.Header),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (showBack) {
            BackIconButton(onClick = onBack)
        } else {
            Box(Modifier.padding(horizontal = AASpace.Touch / 2))
        }
        Text(
            text = title,
            modifier = Modifier.weight(1f),
            style = AAText.pageTitle,
            color = colors.ink,
            textAlign = TextAlign.Center,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (onOpenParent != null) {
            androidx.compose.material3.TextButton(onClick = onOpenParent) {
                Text(
                    text = stringResource(R.string.session_parent_conversation),
                    style = AAText.label,
                    color = colors.ink,
                    maxLines = 1,
                )
            }
        }
        if (onSpeak != null) {
            AAIconButton(
                icon = Lucide.Volume2,
                contentDescription = stringResource(R.string.session_speak_latest),
                onClick = onSpeak,
                tint = colors.ink,
            )
        }
        AAIconButton(
            icon = Lucide.FolderOpen,
            contentDescription = stringResource(R.string.session_open_project_files),
            onClick = onFilesClick,
            tint = colors.ink,
        )
    }
}
