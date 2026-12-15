package com.agentsanywhere.app.ui.designsystem

import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.compositeOver
import androidx.compose.ui.graphics.lerp

/**
 * Loading placeholder that breathes between `subtle` and a slightly stronger
 * tint. With reduced motion it stays still.
 */
@Composable
fun AASkeleton(
    modifier: Modifier = Modifier,
    shape: Shape = AARadius.Control,
) {
    val colors = LocalAAColors.current
    val reduced = rememberReducedMotion()
    val transition = rememberInfiniteTransition(label = "aa-skeleton")
    val pulse by transition.animateFloat(
        initialValue = 0f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(tween(durationMillis = 1200), RepeatMode.Reverse),
        label = "aa-skeleton-pulse",
    )
    val base = colors.subtle
    val highlight = colors.ink.copy(alpha = 0.06f).compositeOver(base)
    Box(
        modifier = modifier
            .clip(shape)
            .background(if (reduced) base else lerp(base, highlight, pulse)),
    )
}
