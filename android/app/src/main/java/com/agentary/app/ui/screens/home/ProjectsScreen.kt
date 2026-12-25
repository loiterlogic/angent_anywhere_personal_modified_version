package com.agentary.app.ui.screens.home

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.Text
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.material3.pulltorefresh.PullToRefreshDefaults
import androidx.compose.material3.pulltorefresh.rememberPullToRefreshState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.api.ApiException
import com.agentary.app.feature.sessions.SessionsState
import com.agentary.app.feature.sessions.availableProjectName
import com.agentary.app.feature.sessions.sortProjectsByActivity
import com.agentary.app.model.AgentProject
import com.agentary.app.model.AgentSession
import com.agentary.app.ui.designsystem.AAIconButton
import com.agentary.app.ui.designsystem.AASpace
import com.agentary.app.ui.designsystem.AASurfaceCard
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.AAToastHost
import com.agentary.app.ui.designsystem.AAToastVisuals
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.noRippleClickable
import com.agentary.app.ui.screens.common.AppEmptyState
import com.composables.icons.lucide.Ellipsis
import com.composables.icons.lucide.Folder
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Menu
import com.composables.icons.lucide.Plus
import com.composables.icons.lucide.SquarePen
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun ProjectsScreen(
    state: SessionsState,
    isRefreshing: Boolean,
    onRefresh: () -> Unit,
    onOpenNavigation: () -> Unit,
    onCreateProject: () -> Unit,
    onNewSessionInProject: (AgentProject) -> Unit,
    onUpdateProject: suspend (String, String?, Boolean?) -> Result<AgentProject>,
    onDeleteProject: suspend (String) -> Result<Unit>,
    onArchiveProjectSessions: suspend (String) -> Result<List<AgentSession>>,
) {
    val context = LocalContext.current
    val colors = LocalAAColors.current
    val scope = rememberCoroutineScope()
    val snackbarHostState = remember { SnackbarHostState() }
    val refreshState = rememberPullToRefreshState()
    var actionMenu by remember { mutableStateOf<HomeProjectActionMenu?>(null) }
    var editingProject by remember { mutableStateOf<AgentProject?>(null) }
    var projectEditName by remember { mutableStateOf("") }
    var projectEditBusy by remember { mutableStateOf(false) }
    var projectEditError by remember { mutableStateOf<String?>(null) }
    var projectToArchive by remember { mutableStateOf<AgentProject?>(null) }
    var projectArchiveBusy by remember { mutableStateOf(false) }
    var projectToDelete by remember { mutableStateOf<AgentProject?>(null) }
    var projectDeleteBusy by remember { mutableStateOf(false) }

    val projects = remember(state.projects, state.sessions) {
        sortProjectsByActivity(state.projects, state.sessions)
            .sortedWith(compareByDescending<AgentProject> { it.pinned })
    }

    fun showToast(message: String, isError: Boolean = false) {
        scope.launch { snackbarHostState.showSnackbar(AAToastVisuals(message = message, isError = isError)) }
    }

    Scaffold(
        modifier = Modifier.fillMaxSize(),
        containerColor = colors.canvas,
        contentWindowInsets = WindowInsets(0),
    ) { innerPadding ->
        Box(
            modifier = Modifier
                .fillMaxSize()
                .padding(innerPadding)
                .background(colors.canvas),
        ) {
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .windowInsetsPadding(WindowInsets.statusBars),
            ) {
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(54.dp)
                        .padding(horizontal = AASpace.Header),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    AAIconButton(
                        icon = Lucide.Menu,
                        contentDescription = stringResource(R.string.nav_open),
                        onClick = onOpenNavigation,
                        tint = colors.ink,
                    )
                    Text(
                        text = stringResource(R.string.home_projects),
                        modifier = Modifier
                            .weight(1f)
                            .padding(start = 6.dp),
                        color = colors.ink,
                        style = AAText.pageTitle,
                        maxLines = 1,
                    )
                    AAIconButton(
                        icon = Lucide.Plus,
                        contentDescription = stringResource(R.string.new_session_create_project),
                        onClick = onCreateProject,
                        tint = colors.ink,
                    )
                }
                PullToRefreshBox(
                    isRefreshing = isRefreshing,
                    state = refreshState,
                    onRefresh = onRefresh,
                    modifier = Modifier.fillMaxWidth().weight(1f),
                    indicator = {
                        PullToRefreshDefaults.Indicator(
                            modifier = Modifier.align(Alignment.TopCenter),
                            isRefreshing = isRefreshing,
                            state = refreshState,
                            containerColor = colors.subtle,
                            color = colors.muted,
                        )
                    },
                ) {
                    if (projects.isEmpty()) {
                        AppEmptyState(
                            message = stringResource(R.string.home_projects_empty),
                            buttonLabel = stringResource(R.string.new_session_create_project),
                            buttonIcon = Lucide.Plus,
                            onButtonClick = onCreateProject,
                        )
                    } else {
                        LazyColumn(
                            modifier = Modifier.fillMaxSize(),
                            contentPadding = PaddingValues(
                                start = AASpace.Page,
                                end = AASpace.Page,
                                top = 4.dp,
                                bottom = 28.dp,
                            ),
                            verticalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            items(projects, key = { it.id }) { project ->
                                ProjectManagementRow(
                                    project = project,
                                    onNewSession = { onNewSessionInProject(project) },
                                    onMenu = { anchor -> actionMenu = HomeProjectActionMenu(project, anchor, anchorBounds = anchor) },
                                )
                            }
                        }
                    }
                }
            }
            actionMenu?.let { menu ->
                HomeProjectActionOverlay(
                    menu = menu,
                    onDismiss = { actionMenu = null },
                    onEdit = {
                        actionMenu = null
                        projectEditError = null
                        projectEditName = menu.project.name
                        editingProject = menu.project
                    },
                    onTogglePinned = {
                        val project = menu.project
                        actionMenu = null
                        scope.launch {
                            onUpdateProject(project.id, null, !project.pinned)
                                .onSuccess {
                                    showToast(context.getString(if (it.pinned) R.string.home_project_pinned else R.string.home_project_unpinned))
                                }
                                .onFailure { showToast(it.message ?: context.getString(R.string.home_project_update_failed), isError = true) }
                        }
                    },
                    onArchive = {
                        actionMenu = null
                        projectToArchive = menu.project
                    },
                    onDelete = {
                        actionMenu = null
                        projectToDelete = menu.project
                    },
                )
            }
            AAToastHost(
                hostState = snackbarHostState,
                modifier = Modifier
                    .align(Alignment.TopCenter)
                    .padding(top = 62.dp, start = 22.dp, end = 22.dp),
            )
        }
    }

    editingProject?.let { project ->
        HomeProjectEditSheet(
            project = project,
            deviceName = state.devices.firstOrNull { it.id == project.connectorId }?.name ?: project.connectorId,
            name = projectEditName,
            onNameChange = { projectEditName = it; projectEditError = null },
            busy = projectEditBusy,
            errorMessage = projectEditError,
            onDismiss = { if (!projectEditBusy) { editingProject = null; projectEditError = null } },
            onSave = {
                if (!projectEditBusy) {
                    projectEditBusy = true
                    projectEditError = null
                    val name = availableProjectName(projectEditName, state.projects, project.id)
                    projectEditName = name
                    scope.launch {
                        try {
                            onUpdateProject(project.id, name, null)
                                .onSuccess {
                                    editingProject = null
                                    showToast(context.getString(R.string.home_project_updated))
                                }
                                .onFailure { error ->
                                    if (error is CancellationException) throw error
                                    if (error is ApiException && error.errorCode == "project_name_conflict") {
                                        val latest = state.projects
                                        projectEditName = availableProjectName(name, latest, project.id, setOf(name))
                                        projectEditError = context.getString(R.string.project_name_adjusted)
                                    } else {
                                        projectEditError = error.message ?: context.getString(R.string.home_project_update_failed)
                                    }
                                }
                        } finally { projectEditBusy = false }
                    }
                }
            },
        )
    }

    projectToDelete?.let { project ->
        HomeDeleteProjectDialog(
            project = project,
            busy = projectDeleteBusy,
            onDismiss = { if (!projectDeleteBusy) projectToDelete = null },
            onConfirm = {
                if (!projectDeleteBusy) {
                    projectDeleteBusy = true
                    scope.launch {
                        onDeleteProject(project.id)
                            .onSuccess {
                                projectToDelete = null
                                showToast(context.getString(R.string.home_project_deleted))
                            }
                            .onFailure { showToast(it.message ?: context.getString(R.string.home_project_delete_failed), isError = true) }
                        projectDeleteBusy = false
                    }
                }
            },
        )
    }

    projectToArchive?.let { project ->
        HomeArchiveProjectDialog(
            project = project,
            busy = projectArchiveBusy,
            onDismiss = { if (!projectArchiveBusy) projectToArchive = null },
            onConfirm = {
                if (!projectArchiveBusy) {
                    projectArchiveBusy = true
                    scope.launch {
                        onArchiveProjectSessions(project.id)
                            .onSuccess {
                                projectToArchive = null
                                showToast(context.getString(R.string.home_project_archived))
                            }
                            .onFailure { showToast(it.message ?: context.getString(R.string.home_project_archive_failed), isError = true) }
                        projectArchiveBusy = false
                    }
                }
            },
        )
    }
}

@Composable
private fun ProjectManagementRow(
    project: AgentProject,
    onNewSession: () -> Unit,
    onMenu: (Rect) -> Unit,
) {
    val colors = LocalAAColors.current
    var menuBounds by remember { mutableStateOf(Rect.Zero) }
    AASurfaceCard(modifier = Modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Icon(
                imageVector = Lucide.Folder,
                contentDescription = null,
                tint = colors.faint,
                modifier = Modifier.size(18.dp),
            )
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(
                    text = project.name,
                    color = colors.ink,
                    style = AAText.rowTitle,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = project.workspacePath,
                    color = colors.muted,
                    style = AAText.caption,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            AAIconButton(
                icon = Lucide.SquarePen,
                contentDescription = stringResource(R.string.home_new_session_in_project, project.name),
                onClick = onNewSession,
                tint = colors.muted,
                size = 40.dp,
                iconSize = 18.dp,
            )
            Box(
                modifier = Modifier
                    .size(44.dp)
                    .onGloballyPositioned { menuBounds = it.boundsInWindow() }
                    .noRippleClickable { onMenu(menuBounds) },
                contentAlignment = Alignment.Center,
            ) {
                Icon(
                    imageVector = Lucide.Ellipsis,
                    contentDescription = stringResource(R.string.home_project_options),
                    tint = colors.muted,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
}
