package com.agentsanywhere.app.ui.designsystem

import androidx.compose.animation.core.animateDpAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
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
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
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
import androidx.compose.animation.core.VisibilityThreshold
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
 *
 * [scrollable] keeps a row that cannot fit its labels on one line reachable by
 * dragging it sideways, and moves the selected tab into view; labels never wrap.
 */
@Composable
fun AAUnderlineTabs(
    labels: List<String>,
    selectedIndex: Int,
    onSelect: (Int) -> Unit,
    modifier: Modifier = Modifier,
    contentDescription: String? = null,
    scrollable: Boolean = false,
) {
    val colors = LocalAAColors.current
    val scrollState = rememberScrollState()
    if (scrollable) {
        LaunchedEffect(selectedIndex, labels.size, scrollState.maxValue) {
            if (scrollState.maxValue > 0) scrollState.animateScrollTo(scrollState.maxValue * selectedIndex / (labels.size - 1).coerceAtLeast(1))
        }
    }
    Row(
        modifier = modifier
            .semantics { if (contentDescription != null) role = Role.Tab }
            .then(if (scrollable) Modifier.horizontalScroll(scrollState) else Modifier)
            .heightIn(min = 44.dp),
        horizontalArrangement = Arrangement.spacedBy(if (scrollable) 16.dp else 20.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        labels.forEachIndexed { index, label ->
            val selected = index == selectedIndex
            val indicatorWidth by animateDpAsState(
                targetValue = if (selected) 18.dp else 0.dp,
                animationSpec = aaSpec(AAMotion.snappy(Dp.VisibilityThreshold)),
                label = "aa-tab-indicator",
            )
            Box(
                modifier = Modifier
                    .heightIn(min = 44.dp)
                    .semantics { this.selected = selected }
                    .noRippleClickable(role = Role.Tab) { onSelect(index) },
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
                        maxLines = 1,
                        softWrap = false,
                    )
                    Box(
                        modifier = Modifier
                            .padding(top = 5.dp)
                            .height(2.dp)
                            .width(indicatorWidth)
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



