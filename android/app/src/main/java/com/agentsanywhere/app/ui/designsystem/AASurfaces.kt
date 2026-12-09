package com.agentsanywhere.app.ui.designsystem

import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * Semantic surface primitives mirroring the CSS classes in `src/index.css`
 * (DESIGN.md §5.1). Screens should compose these instead of hard-coding
 * backgrounds and hairlines.
 */

/** `.aa-surface-card` — single elevation level, hairline border, no glow. */
@Composable
fun AASurfaceCard(
    modifier: Modifier = Modifier,
    shape: Shape = RoundedCornerShape(16.dp),
    color: Color = LocalAAColors.current.surface,
    borderColor: Color = LocalAAColors.current.border,
    content: @Composable () -> Unit,
) {
    val colors = LocalAAColors.current
    Box(
        modifier = modifier
            .shadow(
                elevation = if (colors.isDark) 0.dp else 1.dp,
                shape = shape,
                ambientColor = colors.appShadow,
                spotColor = colors.appShadow,
            )
            .clip(shape)
            .background(color)
            .border(1.dp, borderColor, shape),
    ) {
        content()
    }
}





/**
 * Underline tab row (DESIGN.md §5.1.2): active item gets a 2dp indicator that
 * animates with a spring, not a heavy pill segment control.
 */
@Composable
fun AAUnderlineTabs(
    labels: List<String>,
    selectedIndex: Int,
    onSelect: (Int) -> Unit,
    modifier: Modifier = Modifier,
    contentDescription: String? = null,
) {
    val colors = LocalAAColors.current
    Row(
        modifier = modifier
            .semantics { if (contentDescription != null) role = Role.Tab }
            .heightIn(min = 44.dp),
        horizontalArrangement = Arrangement.spacedBy(20.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        labels.forEachIndexed { index, label ->
            val selected = index == selectedIndex
            Box(
                modifier = Modifier
                    .heightIn(min = 44.dp)
                    .semantics { this.selected = selected }
                    .noRippleClickable { onSelect(index) },
                contentAlignment = Alignment.Center,
            ) {
                androidx.compose.foundation.layout.Column(
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.Center,
                    modifier = Modifier.heightIn(min = 44.dp),
                ) {
                    Text(
                        text = label,
                        style = AAText.body.copy(fontWeight = FontWeight.Medium),
                        color = if (selected) colors.ink else colors.muted,
                    )
                    Box(
                        modifier = Modifier
                            .padding(top = 5.dp)
                            .height(1.5.dp)
                            .width(if (selected) 18.dp else 0.dp)
                            .clip(RoundedCornerShape(1.dp))
                            .background(colors.ink),
                    )
                }
            }
        }
    }
}

/** Status dot: 6dp circle, semantic color only (DESIGN.md §2.4). */
@Composable
fun AAStatusDot(
    color: Color,
    modifier: Modifier = Modifier,
    size: Dp = 6.dp,
) {
    Box(
        modifier = modifier
            .size(size)
            .clip(androidx.compose.foundation.shape.CircleShape)
            .background(color),
    )
}



