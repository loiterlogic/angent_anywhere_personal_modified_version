package com.agentsanywhere.app.ui.screens.home

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.model.AgentSession
import com.agentsanywhere.app.ui.designsystem.AASkeleton

/**
 * Loading placeholder for the home list. It lives in the same container as the
 * real list, so nothing shifts sideways when the content arrives.
 */
@Composable
internal fun HomeLoadingState() {
    LazyColumn(
        modifier = Modifier
            .fillMaxSize()
            .padding(top = 12.dp),
        verticalArrangement = Arrangement.spacedBy(16.dp),
        contentPadding = PaddingValues(bottom = 112.dp),
    ) {
        item(key = "loading-label") {
            AASkeleton(
                modifier = Modifier.width(84.dp).height(16.dp),
                shape = CircleShape,
            )
        }
        items(6, key = { "loading-session-$it" }) { index ->
            SessionRowSkeleton(index)
        }
    }
}

@Composable
private fun SessionRowSkeleton(index: Int) {
    val widthFraction = when (index % 3) {
        0 -> 0.72f
        1 -> 0.86f
        else -> 0.6f
    }
    Column(
        modifier = Modifier.fillMaxWidth(),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        AASkeleton(modifier = Modifier.fillMaxWidth(widthFraction).height(14.dp))
        AASkeleton(modifier = Modifier.fillMaxWidth(widthFraction * 0.8f).height(11.dp))
    }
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
