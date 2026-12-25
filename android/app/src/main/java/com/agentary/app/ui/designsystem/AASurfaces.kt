package com.agentary.app.ui.designsystem

import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.Spacer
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
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.role
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/**
 * Semantic surface primitives mirroring the desktop `.ui-panel` / `.card`
 * classes (DESIGN.md §1.3 / §1.6). Screens should compose these instead of
 * hard-coding backgrounds and hairlines.
 */

/** `.aa-surface-card` — ivory surface, 1dp hairline border, soft warm shadow. */
@Composable
fun AASurfaceCard(
    modifier: Modifier = Modifier,
    shape: Shape = RoundedCornerShape(AARadius.Lg),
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
 * `.ui-panel` — 20dp panel for hero cards and empty states. [glow] paints the
 * terracotta radial `--hero-glow` from the top-right corner, clipped by the shape.
 */
@Composable
fun AASurfacePanel(
    modifier: Modifier = Modifier,
    glow: Boolean = false,
    shape: Shape = RoundedCornerShape(AARadius.Panel),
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
        if (glow) {
            Box(
                modifier = Modifier
                    .matchParentSize()
                    .drawBehind {
                        val strength = if (colors.isDark) 0.14f else 0.095f
                        drawRect(
                            brush = Brush.radialGradient(
                                colors = listOf(
                                    colors.accent.copy(alpha = strength),
                                    colors.accent.copy(alpha = strength * 0.25f),
                                    Color.Transparent,
                                ),
                                center = Offset(size.width * 0.92f, size.height * 0.10f),
                                radius = size.maxDimension * 0.78f,
                            ),
                        )
                    },
            )
        }
        content()
    }
}

/** Section title row: 18sp serif title on the left, optional actions on the right. */
@Composable
fun AASectionHeader(
    title: String,
    modifier: Modifier = Modifier,
    trailing: (@Composable RowScope.() -> Unit)? = null,
) {
    Row(
        modifier = modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(
            text = title,
            modifier = Modifier.weight(1f),
            style = AAText.sectionTitle,
            color = LocalAAColors.current.ink,
            maxLines = 1,
        )
        trailing?.invoke(this)
    }
}

/**
 * Underline tab row (DESIGN.md §1.6): active item gets a 2dp terracotta
 * indicator that animates with a spring, not a heavy pill segment control.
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
        horizontalArrangement = Arrangement.spacedBy(if (scrollable) 16.dp else 22.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        labels.forEachIndexed { index, label ->
            val selected = index == selectedIndex
            val indicatorWidth by animateDpAsState(
                targetValue = if (selected) 22.dp else 0.dp,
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
                        style = AAText.body.copy(fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium),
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
                            .background(colors.accent),
                    )
                }
            }
        }
    }
}

/** Status dot: 6dp circle, semantic color only. */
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
