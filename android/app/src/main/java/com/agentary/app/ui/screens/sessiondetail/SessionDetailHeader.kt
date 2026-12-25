package com.agentary.app.ui.screens.sessiondetail

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentary.app.R
import com.agentary.app.ui.designsystem.AADropdownMenu
import com.agentary.app.ui.designsystem.AAIconButton
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.AAFont
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.ChevronLeft
import com.composables.icons.lucide.Ellipsis
import com.composables.icons.lucide.FolderOpen
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.MessageSquare
import com.composables.icons.lucide.Volume2

/** Height of the compact session header; the transcript and subagent row clear it. */
internal val SessionDetailHeaderHeight = 48.dp

/**
 * Minimal 48dp session header: back, one-line title (<=17sp) and a single
 * "more" icon button. Project files, read-aloud and parent session live in
 * that menu and appear only when they are available.
 */
@Composable
internal fun SessionDetailHeader(
    title: String,
    onBack: () -> Unit,
    onFilesClick: (() -> Unit)? = null,
    modifier: Modifier = Modifier,
    showBack: Boolean = true,
    onSpeak: (() -> Unit)? = null,
    /** Opens the parent conversation when this session is itself a subagent. */
    onOpenParent: (() -> Unit)? = null,
) {
    val colors = LocalAAColors.current
    var menuOpen by remember { mutableStateOf(false) }
    val hasMenu = onFilesClick != null || onSpeak != null || onOpenParent != null
    Row(
        modifier = modifier
            .fillMaxWidth()
            .height(SessionDetailHeaderHeight)
            .background(colors.canvas)
            .drawBehind {
                drawLine(
                    color = colors.border,
                    start = Offset(0f, size.height),
                    end = Offset(size.width, size.height),
                    strokeWidth = 0.5.dp.toPx(),
                )
            }
            .padding(horizontal = 6.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (showBack) {
            AAIconButton(
                icon = Lucide.ChevronLeft,
                contentDescription = stringResource(R.string.common_back),
                onClick = onBack,
                tint = colors.ink,
            )
        } else {
            Spacer(Modifier.size(44.dp))
        }
        Text(
            text = title,
            modifier = Modifier.weight(1f).padding(horizontal = 2.dp),
            style = AAText.cardTitle.copy(
                fontFamily = AAFont.Sans,
                fontSize = 16.sp,
                lineHeight = 22.sp,
                fontWeight = FontWeight.SemiBold,
            ),
            color = colors.ink,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (hasMenu) {
            Box {
                AAIconButton(
                    icon = Lucide.Ellipsis,
                    contentDescription = stringResource(R.string.session_more_actions),
                    onClick = { menuOpen = true },
                    tint = colors.ink,
                )
                AADropdownMenu(
                    expanded = menuOpen,
                    onDismissRequest = { menuOpen = false },
                    width = 220.dp,
                    maxHeight = 240.dp,
                ) {
                    if (onFilesClick != null) {
                        SessionHeaderMenuItem(
                            icon = Lucide.FolderOpen,
                            label = stringResource(R.string.session_open_project_files),
                        ) {
                            menuOpen = false
                            onFilesClick()
                        }
                    }
                    if (onSpeak != null) {
                        SessionHeaderMenuItem(
                            icon = Lucide.Volume2,
                            label = stringResource(R.string.session_speak_latest),
                        ) {
                            menuOpen = false
                            onSpeak()
                        }
                    }
                    if (onOpenParent != null) {
                        SessionHeaderMenuItem(
                            icon = Lucide.MessageSquare,
                            label = stringResource(R.string.session_parent_conversation),
                        ) {
                            menuOpen = false
                            onOpenParent()
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun SessionHeaderMenuItem(
    icon: ImageVector,
    label: String,
    onClick: () -> Unit,
) {
    val colors = LocalAAColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 44.dp)
            .noRippleClickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = 14.dp, vertical = 10.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = colors.inkSoft,
            modifier = Modifier.size(16.dp),
        )
        Text(
            text = label,
            color = colors.ink,
            style = AAText.body.copy(fontWeight = FontWeight.Medium),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}
