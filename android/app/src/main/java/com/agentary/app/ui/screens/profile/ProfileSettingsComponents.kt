package com.agentary.app.ui.screens.profile

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.ui.designsystem.AAAppearanceMode
import com.agentary.app.ui.designsystem.AADropdownMenu
import com.agentary.app.ui.designsystem.AADropdownMenuItem
import com.agentary.app.ui.designsystem.AASurfaceCard
import com.agentary.app.ui.designsystem.AASwitch
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.AgentaryColors
import com.agentary.app.ui.designsystem.BackIconButton
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.ChevronRight
import com.composables.icons.lucide.Circle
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
            .height(54.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        BackIconButton(onClick = onClose)
        Box(modifier = Modifier.weight(1f), contentAlignment = Alignment.Center) {
            Text(
                text = title ?: stringResource(R.string.profile_settings),
                color = colors.ink,
                style = AAText.sectionTitle,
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
    danger: Boolean = false,
    enabled: Boolean = true,
    showChevron: Boolean = true,
    onClick: (() -> Unit)? = null,
) {
    val colors = LocalAAColors.current
    val alpha = if (enabled) 1f else 0.5f
    val contentColor = if (danger) colors.signalDanger else colors.ink
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(48.dp)
            .then(if (onClick != null) Modifier.noRippleClickable(enabled = enabled, onClick = onClick) else Modifier)
            .padding(start = 10.dp, end = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        SettingIcon(icon = icon, alpha = alpha, tint = if (danger) colors.signalDanger else colors.muted)
        Text(
            text = title,
            modifier = Modifier.weight(1f),
            color = contentColor.copy(alpha = alpha),
            style = AAText.body.copy(fontWeight = FontWeight.Medium),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (onClick != null && showChevron) {
            Icon(
                Lucide.ChevronRight,
                contentDescription = null,
                tint = colors.faint.copy(alpha = alpha),
                modifier = Modifier.size(18.dp),
            )
        }
    }
}

@Composable
internal fun ProfileSwitchRow(
    icon: ImageVector,
    title: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    enabled: Boolean = true,
) {
    val colors = LocalAAColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(48.dp)
            .noRippleClickable(enabled = enabled) { onCheckedChange(!checked) }
            .padding(start = 10.dp, end = 6.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        SettingIcon(icon = icon, tint = colors.muted)
        Text(
            text = title,
            modifier = Modifier.weight(1f),
            color = colors.ink,
            style = AAText.body.copy(fontWeight = FontWeight.Medium),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        AASwitch(
            checked = checked,
            onCheckedChange = onCheckedChange,
            enabled = enabled,
            contentDescription = title,
        )
    }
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
        modifier = Modifier.size(32.dp),
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = iconTint.copy(alpha = alpha),
            modifier = Modifier.size(18.dp),
        )
    }
}

@Composable
internal fun ProfileDivider(start: Dp = 46.dp, end: Dp = 12.dp) {
    val colors = LocalAAColors.current
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = start, end = end)
            .height(1.dp)
            .background(profileDividerColor(colors)),
    )
}

internal fun profilePageBackground(colors: AgentaryColors): Color = colors.canvas

private fun profileDividerColor(colors: AgentaryColors): Color = colors.border
