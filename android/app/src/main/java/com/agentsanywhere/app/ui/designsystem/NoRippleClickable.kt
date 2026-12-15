package com.agentsanywhere.app.ui.designsystem

import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsFocusedAsState
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.semantics.Role

/**
 * Click without a Material ripple, but with a quiet pressed / focused wash so the
 * tap is never silent. The wash is drawn over the element's content, which keeps
 * it inside any `clip` that precedes this modifier.
 *
 * New code should prefer `AAIconButton`, `AAButton`, `AAChip` or `AAListRow`,
 * which add the press scale on top of this.
 */
fun Modifier.noRippleClickable(
    enabled: Boolean = true,
    interactionSource: MutableInteractionSource? = null,
    role: Role? = null,
    onClick: () -> Unit,
): Modifier = composed {
    val source = interactionSource ?: remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val focused by source.collectIsFocusedAsState()
    val colors = LocalAAColors.current
    val wash by animateFloatAsState(
        targetValue = when {
            !enabled -> 0f
            pressed -> 1f
            focused -> 0.5f
            else -> 0f
        },
        animationSpec = aaSpec(AAMotion.snappy()),
        label = "aa-press-wash",
    )
    clickable(
        enabled = enabled,
        role = role,
        interactionSource = source,
        indication = null,
        onClick = onClick,
    ).drawWithContent {
        drawContent()
        if (wash > 0f) drawRect(colors.ink.copy(alpha = 0.08f * wash))
    }
}

/** Same wash for rows that already use long press (session rows, file rows). */
fun Modifier.noRippleCombinedClickable(
    enabled: Boolean = true,
    interactionSource: MutableInteractionSource? = null,
    onLongClick: (() -> Unit)? = null,
    onClick: () -> Unit,
): Modifier = composed {
    val source = interactionSource ?: remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    val colors = LocalAAColors.current
    val wash by animateFloatAsState(
        targetValue = if (pressed && enabled) 1f else 0f,
        animationSpec = aaSpec(AAMotion.snappy()),
        label = "aa-press-wash",
    )
    combinedClickable(
        enabled = enabled,
        interactionSource = source,
        indication = null,
        onLongClick = onLongClick,
        onClick = onClick,
    ).drawWithContent {
        drawContent()
        if (wash > 0f) drawRect(colors.ink.copy(alpha = 0.08f * wash))
    }
}
