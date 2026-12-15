package com.agentsanywhere.app.ui.screens.home

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AASpace
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.ArrowRight
import com.composables.icons.lucide.Lucide

@Composable
internal fun SmallPill(
    darkMode: Boolean,
    onClick: () -> Unit,
    enabled: Boolean = true,
    content: @Composable RowScope.() -> Unit,
) {
    val colors = LocalAAColors.current
    Row(
        modifier = Modifier
            .height(AASpace.Touch)
            .clip(CircleShape)
            .background(colors.subtle)
            .border(1.dp, colors.border, CircleShape)
            .noRippleClickable(enabled = enabled, onClick = onClick)
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(5.dp),
        content = content,
    )
}

@Composable
internal fun CircleMiniButton(
    darkMode: Boolean,
    enabled: Boolean = true,
    onClick: () -> Unit,
    content: @Composable () -> Unit,
) {
    val colors = LocalAAColors.current
    Box(
        modifier = Modifier
            .size(AASpace.Touch)
            .clip(CircleShape)
            .background(colors.subtle)
            .border(1.dp, colors.border, CircleShape)
            .noRippleClickable {
                if (enabled) onClick()
            },
        contentAlignment = Alignment.Center,
    ) {
        content()
    }
}

@Composable
internal fun StartChatButton(
    label: String,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    AAButton(
        label = label,
        onClick = onClick,
        modifier = Modifier.fillMaxWidth(),
        enabled = enabled,
        icon = Lucide.ArrowRight,
        height = 48.dp,
    )
}
