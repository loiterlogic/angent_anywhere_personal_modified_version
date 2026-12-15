package com.agentsanywhere.app.ui.screens.profile

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.ui.designsystem.AAAppearanceMode
import com.agentsanywhere.app.ui.designsystem.AADropdownMenu
import com.agentsanywhere.app.ui.designsystem.AADropdownMenuItem
import com.agentsanywhere.app.ui.designsystem.AAListRow
import com.agentsanywhere.app.ui.designsystem.AASurfaceCard
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AgentsAnywhereColors
import com.agentsanywhere.app.ui.designsystem.BackIconButton
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.composables.icons.lucide.ChevronRight
import com.composables.icons.lucide.Circle
import com.composables.icons.lucide.LogOut
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Moon
import com.composables.icons.lucide.Sun

@Composable
internal fun ProfileHeader(
    title: String? = null,
    onClose: () -> Unit,
) {
    val colors = LocalAAColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(64.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BackIconButton(onClick = onClose)
        Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.Center) {
            Text(
                text = title ?: stringResource(R.string.profile_settings),
                color = colors.ink,
                style = AAText.pageTitle,
                maxLines = 1,
            )
        }
        Spacer(modifier = Modifier.width(44.dp))
    }
}

@Composable
internal fun ProfileCard(content: @Composable ColumnScope.() -> Unit) {
    AASurfaceCard(modifier = Modifier.fillMaxWidth()) {
        Column(modifier = Modifier.fillMaxWidth(), content = content)
    }
}

@Composable
internal fun ProfileRow(
    icon: ImageVector,
    title: String,
    subtitle: String? = null,
    trailing: String? = null,
    trailingTag: String? = null,
    trailingIcon: ImageVector? = null,
    enabled: Boolean = true,
    showChevron: Boolean = true,
    onClick: (() -> Unit)? = null,
) {
    val colors = LocalAAColors.current
    val alpha = if (enabled) 1f else 0.5f
    val trailingContent: (@Composable RowScope.() -> Unit)? = if (
        trailing == null && trailingTag == null && trailingIcon == null && !showChevron
    ) {
        null
    } else {
        {
            if (trailing != null) {
                Text(
                    text = trailing,
                    color = colors.muted.copy(alpha = alpha),
                    style = AAText.secondary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            if (trailingTag != null) {
                Text(
                    text = trailingTag,
                    modifier = Modifier
                        .clip(CircleShape)
                        .background(colors.errorSurface.copy(alpha = alpha))
                        .border(1.dp, colors.errorBorder.copy(alpha = alpha), CircleShape)
                        .padding(horizontal = 10.dp, vertical = 4.dp),
                    color = colors.errorText.copy(alpha = alpha),
                    style = AAText.caption,
                    maxLines = 1,
                )
            }
            if (trailingIcon != null) {
                Icon(
                    trailingIcon,
                    contentDescription = null,
                    tint = colors.faint.copy(alpha = alpha),
                    modifier = Modifier.size(20.dp),
                )
            }
            if (showChevron) {
                Icon(Lucide.ChevronRight, contentDescription = null, tint = colors.faint.copy(alpha = alpha), modifier = Modifier.size(20.dp))
            }
        }
    }
    if (onClick == null) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(if (subtitle == null) 56.dp else 62.dp)
                .padding(start = 12.dp, end = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(11.dp),
        ) {
            SettingIcon(icon = icon, alpha = alpha)
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                Text(
                    text = title,
                    color = colors.ink.copy(alpha = alpha),
                    style = AAText.body,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                if (subtitle != null) {
                    Text(
                        text = subtitle,
                        color = colors.muted.copy(alpha = alpha),
                        style = AAText.caption,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            if (trailingContent != null) trailingContent()
        }
        return
    }
    AAListRow(
        title = title,
        onClick = onClick,
        modifier = Modifier.fillMaxWidth(),
        subtitle = subtitle,
        leadingIcon = icon,
        trailing = trailingContent,
        enabled = enabled,
        minHeight = if (subtitle == null) 56.dp else 62.dp,
    )
}

@Composable
internal fun AppearancePopup(
    open: Boolean,
    selectedMode: String,
    onSelect: (String) -> Unit,
    onDismiss: () -> Unit,
) {
    ProfileDropdown(open, onDismiss) {
        AADropdownMenuItem(
            text = stringResource(R.string.profile_follow_system),
            icon = Lucide.Circle,
            selected = selectedMode == AAAppearanceMode.System,
            onClick = { onSelect(AAAppearanceMode.System); onDismiss() },
        )
        AADropdownMenuItem(
            text = stringResource(R.string.profile_light),
            icon = Lucide.Sun,
            selected = selectedMode == AAAppearanceMode.Light,
            onClick = { onSelect(AAAppearanceMode.Light); onDismiss() },
        )
        AADropdownMenuItem(
            text = stringResource(R.string.profile_dark),
            icon = Lucide.Moon,
            selected = selectedMode == AAAppearanceMode.Dark,
            onClick = { onSelect(AAAppearanceMode.Dark); onDismiss() },
        )
    }
}

@Composable
private fun ProfileDropdown(
    open: Boolean,
    onDismiss: () -> Unit,
    content: @Composable ColumnScope.() -> Unit,
) {
    Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.TopEnd) {
        Box(Modifier.width(1.dp)) {
            AADropdownMenu(expanded = open, onDismissRequest = onDismiss, content = content)
        }
    }
}

@Composable
internal fun SettingIcon(icon: ImageVector, alpha: Float = 1f, tint: Color? = null) {
    val colors = LocalAAColors.current
    val iconTint = tint ?: colors.inkSoft
    Box(
        modifier = Modifier.size(34.dp),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = iconTint.copy(alpha = alpha),
            modifier = Modifier.size(20.dp),
        )
    }
}

@Composable
internal fun ProfileDivider(start: Dp = 57.dp, end: Dp = 12.dp) {
    val colors = LocalAAColors.current
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = start, end = end)
            .height(1.dp)
            .background(profileDividerColor(colors)),
    )
}

@Composable
internal fun SignOutCard(onClick: () -> Unit) {
    AASurfaceCard(modifier = Modifier.fillMaxWidth()) {
        AAListRow(
            title = stringResource(R.string.profile_sign_out),
            onClick = onClick,
            modifier = Modifier.fillMaxWidth(),
            leadingIcon = Lucide.LogOut,
            danger = true,
            minHeight = 56.dp,
        )
    }
}

internal fun profilePageBackground(colors: AgentsAnywhereColors): Color = colors.canvas

private fun profileDividerColor(colors: AgentsAnywhereColors): Color = colors.border
