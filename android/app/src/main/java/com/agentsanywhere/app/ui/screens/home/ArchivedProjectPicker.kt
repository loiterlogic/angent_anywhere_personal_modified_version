package com.agentsanywhere.app.ui.screens.home

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.*
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.Icon
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.model.AgentProject
import com.agentsanywhere.app.ui.designsystem.AAAnchoredDropdownMenu
import com.agentsanywhere.app.ui.designsystem.AADropdownMenuItem
import com.agentsanywhere.app.ui.designsystem.AAListRow
import com.agentsanywhere.app.ui.designsystem.AARadius
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.composables.icons.lucide.*

@Composable
internal fun ArchivedProjectSelector(
    project: AgentProject?,
    expanded: Boolean,
    enabled: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalAAColors.current
    val filterDescription = stringResource(R.string.archive_filter_label)
    val expandedDescription = stringResource(if (expanded) R.string.archive_filter_expanded else R.string.archive_filter_collapsed)
    AAListRow(
        title = project?.name ?: stringResource(R.string.archived_all_projects),
        onClick = onClick,
        modifier = modifier
            .fillMaxWidth()
            .clip(AARadius.Control)
            .background(colors.raisedSurface)
            .border(1.dp, colors.border, AARadius.Control)
            .semantics {
                contentDescription = filterDescription
                stateDescription = expandedDescription
            },
        leadingIcon = Lucide.Folder,
        trailing = {
            Icon(
                imageVector = if (expanded) Lucide.ChevronUp else Lucide.ChevronDown,
                contentDescription = null,
                tint = archiveSecondaryInk(),
                modifier = Modifier.size(18.dp),
            )
        },
        enabled = enabled,
        minHeight = 48.dp,
    )
}

@Composable
internal fun ArchivedProjectPicker(
    projects: List<AgentProject>,
    selectedId: String?,
    anchorBounds: Rect,
    onDismiss: () -> Unit,
    onSelect: (String?) -> Unit,
) {
    val width = with(LocalDensity.current) { anchorBounds.width.toDp() }
    val maxHeight = minOf(328.dp, LocalConfiguration.current.screenHeightDp.dp * 0.5f)
    AAAnchoredDropdownMenu(anchorBounds = anchorBounds, onDismissRequest = onDismiss, width = width, maxHeight = maxHeight) {
        item("all") {
            AADropdownMenuItem(
                text = stringResource(R.string.archived_all_projects),
                icon = Lucide.Folder,
                selected = selectedId == null,
                onClick = { onSelect(null) },
            )
        }
        items(projects, key = { "project:${it.id}" }) { project ->
            AADropdownMenuItem(
                text = project.name,
                icon = Lucide.Folder,
                supportingText = project.workspacePath,
                supportingTextMaxLines = 1,
                selected = selectedId == project.id,
                onClick = { onSelect(project.id) },
            )
        }
    }
}
