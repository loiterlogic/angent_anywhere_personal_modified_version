package com.agentsanywhere.app.ui.screens.home

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.model.AgentSession
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.valentinilk.shimmer.shimmer

/**
 * Loading placeholder for the home list. Kept after the project-tree rewrite
 * because the skeleton still matches the new row rhythm.
 */
@Composable
internal fun HomeLoadingState() {
    val colors = LocalAAColors.current
    val baseColor = if (colors.isDark) Color(0xFF1E1E22) else Color(0xFFEDEBE6)

    LazyColumn(
        modifier = Modifier
            .fillMaxSize()
            .shimmer()
            .padding(top = 12.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
        contentPadding = PaddingValues(bottom = 96.dp),
    ) {
        item(key = "loading-label") {
            SkeletonLine(
                modifier = Modifier
                    .padding(horizontal = 16.dp)
                    .width(84.dp)
                    .height(16.dp),
                baseColor = baseColor,
                shape = CircleShape,
            )
        }
        items(6, key = { "loading-session-$it" }) { index ->
            SessionRowSkeleton(
                index = index,
                baseColor = baseColor,
                modifier = Modifier.padding(horizontal = 16.dp),
            )
        }
    }
}

@Composable
private fun SessionRowSkeleton(
    index: Int,
    baseColor: Color,
    modifier: Modifier = Modifier,
) {
    val widthFraction = when (index % 3) {
        0 -> 0.72f
        1 -> 0.86f
        else -> 0.6f
    }
    androidx.compose.foundation.layout.Column(
        modifier = modifier,
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        SkeletonLine(
            modifier = Modifier.fillMaxSize().height(14.dp),
            baseColor = baseColor,
            shape = RoundedCornerShape(6.dp),
            widthFraction = widthFraction,
        )
        SkeletonLine(
            modifier = Modifier.height(11.dp),
            baseColor = baseColor,
            shape = RoundedCornerShape(6.dp),
            widthFraction = widthFraction * 0.8f,
        )
    }
}

@Composable
private fun SkeletonLine(
    modifier: Modifier = Modifier,
    baseColor: Color,
    shape: androidx.compose.ui.graphics.Shape,
    widthFraction: Float = 1f,
) {
    androidx.compose.foundation.layout.Box(
        modifier = modifier
            .then(if (widthFraction < 1f) Modifier.fillMaxWidth(widthFraction) else Modifier)
            .clip(shape)
            .background(baseColor),
    )
}

/**
 * Human-readable context line for a session action sheet: device first, then the
 * project (falling back to the working directory, then the workspace label).
 */
internal fun AgentSession.sidebarContextLabel(projectName: String?, deviceName: String?): String {
    val projectLabel = projectName?.takeIf { it.isNotBlank() }
        ?: cwd?.split('/', '\\')?.lastOrNull { it.isNotBlank() }
        ?: workspaceLabel
    val deviceLabel = deviceName?.takeIf { it.isNotBlank() } ?: this.deviceName
    return listOf(deviceLabel, projectLabel).filter { it.isNotBlank() }.joinToString(" · ")
}
