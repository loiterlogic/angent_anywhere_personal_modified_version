package com.agentsanywhere.app.ui.designsystem

import android.animation.ValueAnimator
import androidx.compose.animation.core.AnimationSpec
import androidx.compose.animation.core.CubicBezierEasing
import androidx.compose.animation.core.FiniteAnimationSpec
import androidx.compose.animation.core.SpringSpec
import androidx.compose.animation.core.TweenSpec
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.snap
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.graphics.graphicsLayer

/**
 * Motion constants from DESIGN.md §6, in one place so every screen uses the same
 * physics.
 *
 * DESIGN.md states Framer Motion's `stiffness / damping / mass`. Compose 1.8
 * springs have no mass, so each constant is converted once here:
 * `stiffness' = stiffness / mass` and `dampingRatio = damping / (2 · sqrt(stiffness · mass))`.
 * The natural frequency and the damping ratio are preserved.
 */
object AAMotion {
    /** Tab indicator, pill indicator, dialogs, toasts, micro-interactions. 500 / 36 / 0.72 */
    fun <T> snappy(visibilityThreshold: T? = null): SpringSpec<T> =
        spring(dampingRatio = 0.95f, stiffness = 694f, visibilityThreshold = visibilityThreshold)

    /** Page-level push / pop. 390 / 34 / 0.85 */
    fun <T> navigation(visibilityThreshold: T? = null): SpringSpec<T> =
        spring(dampingRatio = 0.93f, stiffness = 459f, visibilityThreshold = visibilityThreshold)

    /** Bottom sheet slide in / out. 420 / 36 / 0.8 */
    fun <T> sheet(visibilityThreshold: T? = null): SpringSpec<T> =
        spring(dampingRatio = 0.98f, stiffness = 525f, visibilityThreshold = visibilityThreshold)

    /** Project and tool-output accordion: 240ms, ease [0.16, 1, 0.3, 1]. */
    fun <T> accordion(): TweenSpec<T> =
        tween(durationMillis = 240, easing = CubicBezierEasing(0.16f, 1f, 0.3f, 1f))

    /** Content swap that must not move: period switch, skeleton to content. */
    fun <T> fade(): TweenSpec<T> = tween(durationMillis = 180)

    /** Chart draw-in. */
    fun <T> draw(): TweenSpec<T> =
        tween(durationMillis = 420, easing = CubicBezierEasing(0.16f, 1f, 0.3f, 1f))

    const val PressIcon = 0.92f
    const val PressCard = 0.97f
}

/** True when the system has animations turned off; every motion must degrade to a snap. */
@Composable
fun rememberReducedMotion(): Boolean = remember { !ValueAnimator.areAnimatorsEnabled() }

/** [normal] unless the user asked for reduced motion, in which case the change is instant. */
@Composable
fun <T> aaSpec(normal: FiniteAnimationSpec<T>): FiniteAnimationSpec<T> =
    if (rememberReducedMotion()) snap() else normal

/**
 * Press scale for elements that own their whole visual. Apply it as the outermost
 * modifier so background, border and content scale together.
 */
fun Modifier.aaPressScale(
    interactionSource: MutableInteractionSource,
    pressedScale: Float = AAMotion.PressCard,
    enabled: Boolean = true,
): Modifier = composed {
    val pressed by interactionSource.collectIsPressedAsState()
    val scale by animateFloatAsState(
        targetValue = if (pressed && enabled) pressedScale else 1f,
        animationSpec = aaSpec(AAMotion.snappy()),
        label = "aa-press-scale",
    )
    graphicsLayer {
        scaleX = scale
        scaleY = scale
    }
}
