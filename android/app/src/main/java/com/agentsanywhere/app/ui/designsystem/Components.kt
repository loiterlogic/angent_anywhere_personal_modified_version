package com.agentsanywhere.app.ui.designsystem

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentsanywhere.app.R
import com.composables.icons.lucide.ArrowLeft
import com.composables.icons.lucide.ChevronLeft
import com.composables.icons.lucide.CircleAlert
import com.composables.icons.lucide.Lucide

/** 44dp back button: raised surface, hairline ring, 20dp chevron. */
@Composable
fun BackIconButton(
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val colors = LocalAAColors.current
    AAIconButton(
        icon = Lucide.ChevronLeft,
        contentDescription = stringResource(R.string.common_back),
        onClick = onClick,
        modifier = modifier,
        enabled = enabled,
        size = AASpace.Touch,
        iconSize = 20.dp,
        background = colors.raisedSurface,
        border = colors.border,
    )
}

/** Back affordance with a label, for flows that are not a plain page push. */
@Composable
fun BackPill(label: String, onClick: () -> Unit) {
    val colors = LocalAAColors.current
    Row(
        modifier = Modifier
            .heightIn(min = AASpace.Touch)
            .clip(CircleShape)
            .background(colors.raisedSurface)
            .border(1.dp, colors.border, CircleShape)
            .noRippleClickable(onClick = onClick)
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(7.dp),
    ) {
        Icon(
            imageVector = Lucide.ArrowLeft,
            contentDescription = null,
            tint = colors.onRaisedSurface,
            modifier = Modifier.size(16.dp),
        )
        Text(
            text = label,
            style = AAText.secondary.copy(fontWeight = FontWeight.SemiBold),
            color = colors.onRaisedSurface,
        )
    }
}

/** Inline error: danger tint, hairline border, 12dp radius. */
@Composable
fun AuthErrorNotice(message: String, modifier: Modifier = Modifier) {
    val colors = LocalAAColors.current
    Row(
        modifier = modifier
            .clip(AARadius.Control)
            .background(colors.errorSurface)
            .border(1.dp, colors.errorBorder, AARadius.Control)
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Icon(
            imageVector = Lucide.CircleAlert,
            contentDescription = null,
            modifier = Modifier.size(20.dp),
            tint = colors.errorIcon,
        )
        Text(
            text = message,
            modifier = Modifier.weight(1f),
            style = AAText.body.copy(fontWeight = FontWeight.Medium),
            color = colors.errorText,
        )
    }
}
