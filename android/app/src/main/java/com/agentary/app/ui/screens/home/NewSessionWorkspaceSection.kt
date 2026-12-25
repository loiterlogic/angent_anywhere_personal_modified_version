package com.agentary.app.ui.screens.home

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListState
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.feature.sessions.recentWorkspacePaths
import com.agentary.app.feature.sessions.workspacePathKey
import com.agentary.app.feature.sessions.workspaceProject
import com.agentary.app.feature.sessions.workspaceProjectName
import com.agentary.app.model.AgentProject
import com.agentary.app.model.AgentSession
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.Check
import com.composables.icons.lucide.Folder
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Plus

internal data class WorkspaceChoice(val path: String, val projectId: String? = null)

@Composable
internal fun WorkspaceSection(
    path: String,
    connectorId: String?,
    deviceOs: String?,
    homePath: String?,
    projectMode: Boolean,
    projects: List<AgentProject>,
    sessions: List<AgentSession>,
    listState: LazyListState,
    canCreateProject: Boolean,
    onSelect: (WorkspaceChoice) -> Unit,
    onCreate: () -> Unit,
    onBrowse: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalAAColors.current
    val available = projects.filter { it.connectorId == connectorId }
    val homeProject = workspaceProject(available, connectorId.orEmpty(), homePath.orEmpty(), deviceOs)
    val recent = remember(projectMode, connectorId, deviceOs, homePath, sessions, projects) {
        if (projectMode) emptyList() else recentWorkspacePaths(connectorId, deviceOs, homePath, sessions, projects)
    }
    Column(modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(
            text = stringResource(if (projectMode) R.string.home_projects else R.string.new_session_workspace),
            modifier = Modifier.padding(horizontal = 4.dp),
            style = AAText.label,
            color = colors.muted,
        )
        LazyColumn(
            state = listState,
            modifier = Modifier.fillMaxWidth().weight(1f),
            contentPadding = PaddingValues(bottom = 8.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            item(key = if (projectMode) "create-project" else "browse") {
                WorkspaceActionRow(
                    title = stringResource(if (projectMode) R.string.new_session_create_project else R.string.workspace_browse),
                    icon = Lucide.Plus,
                    enabled = if (projectMode) canCreateProject else connectorId != null,
                    raised = true,
                    onClick = if (projectMode) onCreate else onBrowse,
                )
            }
            if (!projectMode || homeProject == null) item(key = "home") {
                WorkspaceOptionRow(stringResource(R.string.workspace_home), homePath.orEmpty(), homePath != null && workspacePathKey(path, deviceOs) == workspacePathKey(homePath, deviceOs), enabled = !homePath.isNullOrBlank()) {
                    onSelect(WorkspaceChoice(homePath.orEmpty(), homeProject?.id))
                }
            }
            if (projectMode) {
                items(available, key = { "project:${it.id}" }) { project ->
                    WorkspaceOptionRow(project.name, project.workspacePath, workspacePathKey(path, deviceOs) == workspacePathKey(project.workspacePath, deviceOs)) {
                        onSelect(WorkspaceChoice(project.workspacePath, project.id))
                    }
                }
                if (available.isEmpty()) item {
                    Text(
                        stringResource(R.string.new_session_no_projects_short),
                        modifier = Modifier.padding(horizontal = 4.dp, vertical = 12.dp),
                        style = AAText.secondary,
                        color = colors.muted,
                    )
                }
            } else {
                items(recent, key = { "directory:${workspacePathKey(it, deviceOs)}" }) { directory ->
                    WorkspaceOptionRow(workspaceProjectName(directory), directory, workspacePathKey(path, deviceOs) == workspacePathKey(directory, deviceOs)) { onSelect(WorkspaceChoice(directory)) }
                }
            }
        }
    }
}

@Composable
private fun WorkspaceOptionRow(title: String, path: String, selected: Boolean, enabled: Boolean = true, onClick: () -> Unit) {
    val colors = LocalAAColors.current
    val shape = RoundedCornerShape(10.dp)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(if (selected) colors.raisedSurface else Color.Transparent)
            .then(if (selected) Modifier.border(1.dp, colors.border, shape) else Modifier)
            .noRippleClickable(enabled = enabled, onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(Lucide.Folder, null, tint = colors.muted, modifier = Modifier.size(18.dp))
        Column(Modifier.weight(1f).padding(horizontal = 10.dp), verticalArrangement = Arrangement.spacedBy(1.dp)) {
            Text(title, style = AAText.body, color = colors.ink, fontWeight = FontWeight.Medium, maxLines = 1, overflow = TextOverflow.Ellipsis)
            WorkspaceMarqueeText(
                text = path.ifBlank { stringResource(R.string.workspace_resolving_home) },
                selected = selected,
                style = AAText.caption.copy(color = colors.muted),
            )
        }
        if (selected) Icon(Lucide.Check, stringResource(R.string.workspace_selected), tint = colors.accent, modifier = Modifier.size(18.dp))
    }
}

@Composable
private fun WorkspaceActionRow(title: String, icon: ImageVector, enabled: Boolean, raised: Boolean = false, onClick: () -> Unit) {
    val colors = LocalAAColors.current
    val tint = colors.ink.copy(alpha = if (enabled) 0.86f else 0.4f)
    val shape = RoundedCornerShape(10.dp)
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = if (raised) 4.dp else 0.dp)
            .clip(shape)
            .background(if (raised) colors.raisedSurface else Color.Transparent)
            .then(if (raised) Modifier.border(1.dp, colors.border, shape) else Modifier)
            .noRippleClickable(enabled = enabled, onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 12.dp),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Icon(icon, contentDescription = null, tint = if (raised) colors.muted else tint, modifier = Modifier.size(18.dp))
        Text(title, style = AAText.body, color = tint, fontWeight = FontWeight.Medium)
    }
}
