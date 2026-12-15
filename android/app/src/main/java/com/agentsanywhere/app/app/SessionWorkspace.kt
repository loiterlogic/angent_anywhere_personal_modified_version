package com.agentsanywhere.app.app

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.core.snap
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.key
import androidx.compose.runtime.saveable.SaveableStateHolder
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.ui.designsystem.AAIconButton
import com.agentsanywhere.app.ui.designsystem.AAMotion
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.rememberReducedMotion
import com.composables.icons.lucide.ChevronRight
import com.composables.icons.lucide.Lucide

internal fun workspaceSidebarWidth(availableWidthDp: Float): Float? =
    if (availableWidthDp < 600f) null else (availableWidthDp * 0.36f).coerceIn(240f, 320f)

/**
 * Phone: one pane at a time, pushed with the navigation spring.
 * Wide: the list stays as a sidebar beside the detail pane.
 */
@Composable
internal fun SessionWorkspace(
    showDetail: Boolean,
    detailKey: String?,
    stateHolder: SaveableStateHolder,
    sidebarCollapsed: Boolean,
    onSidebarCollapsedChange: (Boolean) -> Unit,
    home: @Composable (compact: Boolean, onCollapse: (() -> Unit)?) -> Unit,
    detail: @Composable (wide: Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalAAColors.current
    BoxWithConstraints(modifier.fillMaxSize()) {
        val sidebarWidth = workspaceSidebarWidth(maxWidth.value)
        val wide = sidebarWidth != null

        if (!wide) {
            val reduced = rememberReducedMotion()
            AnimatedContent(
                targetState = showDetail,
                modifier = Modifier.fillMaxSize(),
                transitionSpec = {
                    val shift = { width: Int -> width / 5 }
                    val slide = if (reduced) snap() else AAMotion.navigation(IntOffset.VisibilityThreshold)
                    val fade = if (reduced) snap() else AAMotion.fade<Float>()
                    if (targetState) {
                        (slideInHorizontally(animationSpec = slide, initialOffsetX = shift) + fadeIn(animationSpec = fade))
                            .togetherWith(
                                slideOutHorizontally(animationSpec = slide, targetOffsetX = { -shift(it) }) +
                                    fadeOut(animationSpec = fade),
                            )
                    } else {
                        (slideInHorizontally(animationSpec = slide, initialOffsetX = { -shift(it) }) + fadeIn(animationSpec = fade))
                            .togetherWith(
                                slideOutHorizontally(animationSpec = slide, targetOffsetX = shift) + fadeOut(animationSpec = fade),
                            )
                    }
                },
                label = "session-workspace-pane",
            ) { detailShown ->
                if (detailShown) {
                    key(detailKey) {
                        stateHolder.SaveableStateProvider(detailKey ?: "session:empty") { detail(false) }
                    }
                } else {
                    stateHolder.SaveableStateProvider("home") { home(false, null) }
                }
            }
            return@BoxWithConstraints
        }

        Row(Modifier.fillMaxSize()) {
            Box(Modifier.width(if (sidebarCollapsed) 48.dp else 0.dp).fillMaxHeight()) {
                if (sidebarCollapsed) {
                    AAIconButton(
                        icon = Lucide.ChevronRight,
                        contentDescription = stringResource(R.string.workspace_expand_sidebar),
                        onClick = { onSidebarCollapsedChange(false) },
                        modifier = Modifier.statusBarsPadding().align(Alignment.TopCenter),
                        tint = colors.ink,
                    )
                }
            }
            Box(Modifier.width(if (sidebarCollapsed) 0.dp else sidebarWidth!!.dp).fillMaxHeight()) {
                if (!sidebarCollapsed) {
                    stateHolder.SaveableStateProvider("home") {
                        home(true) { onSidebarCollapsedChange(true) }
                    }
                }
            }
            // Keep this slot in place: resizing/collapsing must not remount a detail subscription.
            Box(Modifier.weight(1f).fillMaxHeight(), contentAlignment = Alignment.Center) {
                if (showDetail) {
                    key(detailKey) {
                        stateHolder.SaveableStateProvider(detailKey ?: "session:empty") { detail(true) }
                    }
                } else {
                    Text(
                        text = stringResource(R.string.session_open_from_list),
                        color = colors.muted,
                        textAlign = TextAlign.Center,
                        modifier = Modifier.padding(24.dp),
                    )
                }
            }
        }
    }
}
