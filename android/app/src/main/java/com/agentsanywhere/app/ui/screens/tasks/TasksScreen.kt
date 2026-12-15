package com.agentsanywhere.app.ui.screens.tasks

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.RemoteTask
import com.agentsanywhere.app.feature.sessions.SessionsState
import com.agentsanywhere.app.feature.tasks.TasksController
import com.agentsanywhere.app.feature.tasks.TasksState
import com.agentsanywhere.app.model.AgentProject
import com.agentsanywhere.app.model.AgentSession
import com.agentsanywhere.app.model.SessionStatus
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AAIconButton
import com.agentsanywhere.app.ui.designsystem.AARadius
import com.agentsanywhere.app.ui.designsystem.AASpace
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AATextField
import com.agentsanywhere.app.ui.designsystem.AABottomSheet
import com.agentsanywhere.app.ui.designsystem.BackIconButton
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Plus
import kotlinx.coroutines.launch

/**
 * Task list: one card per unit of work, independent of how many sessions a
 * retry produced. The linked session is still the execution detail; this screen
 * is the shape the user actually plans in.
 */
@Composable
internal fun TasksScreen(
    controller: TasksController,
    sessionsState: SessionsState,
    onBack: () -> Unit,
    onOpenSession: (AgentSession) -> Unit,
    onSessionCreated: (AgentSession) -> Unit,
) {
    val colors = LocalAAColors.current
    val scope = rememberCoroutineScope()
    var state by remember { mutableStateOf(TasksState(loading = true)) }
    var showCreate by remember { mutableStateOf(false) }
    var actionError by remember { mutableStateOf<String?>(null) }

    suspend fun refresh() {
        state = state.copy(loading = true, errorMessage = null)
        controller.load()
            .onSuccess { state = state.copy(tasks = it, loading = false) }
            .onFailure { state = state.copy(loading = false, errorMessage = it.message ?: "加载任务失败") }
    }

    LaunchedEffect(controller) { refresh() }

    val sessionsById = remember(sessionsState.sessions, sessionsState.archivedSessions) {
        (sessionsState.sessions + sessionsState.archivedSessions).associateBy(AgentSession::id)
    }
    val projectsById = remember(sessionsState.projects) { sessionsState.projects.associateBy(AgentProject::id) }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(colors.canvas)
            .windowInsetsPadding(WindowInsets.statusBars)
            .padding(horizontal = AASpace.Page),
        verticalArrangement = Arrangement.spacedBy(AASpace.Sm),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().heightIn(min = 54.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AASpace.Sm),
        ) {
            BackIconButton(onClick = onBack)
            Text(
                text = stringResource(R.string.tasks_title),
                modifier = Modifier.weight(1f),
                style = AAText.pageTitle,
                color = colors.ink,
            )
            AAIconButton(
                icon = Lucide.Plus,
                contentDescription = stringResource(R.string.tasks_new),
                onClick = { showCreate = true },
                tint = colors.ink,
            )
        }
        actionError?.let {
            Text(text = it, style = AAText.secondary, color = colors.signalDanger)
        }
        when {
            state.loading && state.tasks.isEmpty() -> Text(
                text = stringResource(R.string.tasks_loading),
                style = AAText.secondary,
                color = colors.muted,
            )
            state.errorMessage != null && state.tasks.isEmpty() -> Text(
                text = state.errorMessage.orEmpty(),
                style = AAText.secondary,
                color = colors.signalDanger,
            )
            state.tasks.isEmpty() -> Text(
                text = stringResource(R.string.tasks_empty),
                style = AAText.secondary,
                color = colors.muted,
            )
            else -> LazyColumn(
                modifier = Modifier.fillMaxSize(),
                verticalArrangement = Arrangement.spacedBy(AASpace.Sm),
                contentPadding = androidx.compose.foundation.layout.PaddingValues(bottom = 90.dp),
            ) {
                items(state.tasks, key = RemoteTask::id) { task ->
                    TaskCard(
                        task = task,
                        sessions = task.sessionIds.mapNotNull(sessionsById::get),
                        projectName = task.projectName.ifBlank { projectsById[task.projectId]?.name.orEmpty() },
                        busy = state.busyTaskId == task.id,
                        onOpen = {
                            val session = task.sessionIds.asReversed().firstNotNullOfOrNull(sessionsById::get)
                            if (session != null) onOpenSession(session) else {
                                scope.launch {
                                    actionError = null
                                    state = state.copy(busyTaskId = task.id)
                                    val project = projectsById[task.projectId]
                                    if (project == null) {
                                        actionError = "找不到任务所属项目，请刷新后重试。"
                                    } else {
                                        controller.start(task, project, sessionsState.devices, sessionsById.keys)
                                            .onSuccess { created ->
                                                onSessionCreated(created)
                                                refresh()
                                            }
                                            .onFailure { actionError = it.message ?: "启动任务失败" }
                                    }
                                    state = state.copy(busyTaskId = null)
                                }
                            }
                        },
                        onStart = {
                            scope.launch {
                                actionError = null
                                state = state.copy(busyTaskId = task.id)
                                val project = projectsById[task.projectId]
                                if (project == null) {
                                    actionError = "找不到任务所属项目，请刷新后重试。"
                                } else {
                                    controller.start(task, project, sessionsState.devices, sessionsById.keys)
                                        .onSuccess { created ->
                                            onSessionCreated(created)
                                            refresh()
                                        }
                                        .onFailure { actionError = it.message ?: "启动任务失败" }
                                }
                                state = state.copy(busyTaskId = null)
                            }
                        },
                        onToggleDone = {
                            scope.launch {
                                state = state.copy(busyTaskId = task.id)
                                controller.setState(task.id, if (task.state == "done") "open" else "done")
                                    .onSuccess { updated ->
                                        state = state.copy(
                                            tasks = state.tasks.map { if (it.id == updated.id) updated else it },
                                            busyTaskId = null,
                                        )
                                    }
                                    .onFailure {
                                        actionError = it.message ?: "更新任务失败"
                                        state = state.copy(busyTaskId = null)
                                    }
                            }
                        },
                    )
                }
            }
        }
    }

    if (showCreate) {
        TaskCreateSheet(
            projects = sessionsState.projects,
            sessions = sessionsState.sessions,
            onDismiss = { showCreate = false },
            onCreate = { project, runtime, title, prompt ->
                scope.launch {
                    state = state.copy(loading = true)
                    controller.create(
                        connectorId = project.connectorId,
                        projectId = project.id,
                        runtime = runtime,
                        runtimeId = runtime,
                        title = title,
                        prompt = prompt,
                    ).onSuccess { task ->
                        showCreate = false
                        state = state.copy(tasks = listOf(task) + state.tasks, loading = false)
                    }.onFailure {
                        actionError = it.message ?: "创建任务失败"
                        state = state.copy(loading = false)
                    }
                }
            },
        )
    }
}

@Composable
private fun TaskCard(
    task: RemoteTask,
    sessions: List<AgentSession>,
    projectName: String,
    busy: Boolean,
    onOpen: () -> Unit,
    onStart: () -> Unit,
    onToggleDone: () -> Unit,
) {
    val colors = LocalAAColors.current
    val waiting = sessions.any { it.status == SessionStatus.WaitingApproval }
    val running = sessions.any { it.status == SessionStatus.Running || it.status == SessionStatus.Waiting || it.status == SessionStatus.Pending }
    val failed = sessions.lastOrNull()?.status == SessionStatus.Error || sessions.lastOrNull()?.status == SessionStatus.Blocked
    val label = when {
        task.state == "done" -> stringResource(R.string.tasks_status_done)
        task.state == "archived" -> stringResource(R.string.tasks_status_archived)
        waiting -> stringResource(R.string.tasks_status_waiting)
        running -> stringResource(R.string.tasks_status_running)
        failed -> stringResource(R.string.tasks_status_failed)
        else -> stringResource(R.string.tasks_status_open)
    }
    val accent = when {
        waiting -> colors.signalWarm
        failed -> colors.signalDanger
        running -> colors.signalLive
        task.state == "done" -> colors.faint
        else -> colors.muted
    }
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(colors.raisedSurface, AARadius.Card)
            .border(1.dp, colors.border, AARadius.Card)
            .clickable(onClick = onOpen)
            .padding(AASpace.Lg),
        verticalArrangement = Arrangement.spacedBy(AASpace.Sm),
    ) {
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(AASpace.Sm)) {
            Box(Modifier.size(8.dp).background(accent, CircleShape))
            Text(
                text = task.title,
                modifier = Modifier.weight(1f),
                style = AAText.cardTitle,
                color = colors.ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(text = label, style = AAText.secondary, color = accent)
        }
        Text(
            text = listOfNotNull(
                projectName.takeIf { it.isNotBlank() },
                task.deviceName.takeIf { it.isNotBlank() },
                task.runtime,
                "${task.sessionIds.size} 个会话",
            ).joinToString(" · "),
            style = AAText.secondary,
            color = colors.muted,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        task.prompt.takeIf { it.isNotBlank() }?.let {
            Text(
                text = it,
                style = AAText.secondary,
                color = colors.inkSoft,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Row(horizontalArrangement = Arrangement.spacedBy(AASpace.Sm), verticalAlignment = Alignment.CenterVertically) {
            if (task.sessionIds.isEmpty() || failed) {
                AAButton(
                    label = stringResource(if (task.sessionIds.isEmpty()) R.string.tasks_start else R.string.tasks_retry),
                    onClick = onStart,
                    enabled = !busy,
                    style = AAButtonStyle.Primary,
                )
            }
            if (task.state != "archived") {
                AAButton(
                    label = stringResource(if (task.state == "done") R.string.tasks_reopen else R.string.tasks_mark_done),
                    onClick = onToggleDone,
                    enabled = !busy,
                    style = AAButtonStyle.Secondary,
                )
            }
        }
    }
}

@Composable
private fun TaskCreateSheet(
    projects: List<AgentProject>,
    sessions: List<AgentSession>,
    onDismiss: () -> Unit,
    onCreate: (AgentProject, String, String, String) -> Unit,
) {
    val colors = LocalAAColors.current
    var selectedProject by remember { mutableStateOf(projects.firstOrNull()) }
    var runtime by remember { mutableStateOf("") }
    var title by remember { mutableStateOf("") }
    var prompt by remember { mutableStateOf("") }
    val runtimes = remember(selectedProject, sessions) {
        sessions.filter { it.projectId == selectedProject?.id }.map { it.runtime }.distinct()
    }
    LaunchedEffect(selectedProject, runtimes) {
        if (runtime.isBlank() || runtime !in runtimes) runtime = runtimes.firstOrNull() ?: "codex"
    }
    // AABottomSheetContent already owns a verticalScroll column; nesting another one
    // here makes the inner scroll measured with infinite height and it throws.
    AABottomSheet(title = stringResource(R.string.tasks_new), onDismissRequest = onDismiss) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = AASpace.Xl)
                .padding(bottom = AASpace.Xl),
            verticalArrangement = Arrangement.spacedBy(AASpace.Md),
        ) {
            Text(text = stringResource(R.string.tasks_project), style = AAText.label, color = colors.muted)
            projects.take(12).forEach { project ->
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(
                            if (project.id == selectedProject?.id) colors.subtle else colors.raisedSurface,
                            AARadius.Control,
                        )
                        .clickable { selectedProject = project }
                        .padding(AASpace.Md),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(project.name, style = AAText.cardTitle, color = colors.ink, modifier = Modifier.weight(1f))
                    if (project.id == selectedProject?.id) Text("✓", color = colors.ink)
                }
            }
            if (runtimes.isNotEmpty()) {
                Text(text = stringResource(R.string.tasks_runtime), style = AAText.label, color = colors.muted)
                Row(horizontalArrangement = Arrangement.spacedBy(AASpace.Sm)) {
                    runtimes.forEach { item ->
                        Text(
                            text = item,
                            modifier = Modifier
                                .background(
                                    if (item == runtime) colors.ink else colors.subtle,
                                    AARadius.Capsule,
                                )
                                .clickable { runtime = item }
                                .padding(horizontal = 12.dp, vertical = 7.dp),
                            style = AAText.secondary,
                            color = if (item == runtime) colors.canvas else colors.ink,
                        )
                    }
                }
            }
            AATextField(
                value = title,
                onValueChange = { title = it },
                label = stringResource(R.string.tasks_title_label),
                placeholder = stringResource(R.string.tasks_title_placeholder),
            )
            AATextField(
                value = prompt,
                onValueChange = { prompt = it },
                label = stringResource(R.string.tasks_prompt_label),
                placeholder = stringResource(R.string.tasks_prompt_placeholder),
                singleLine = false,
            )
            AAButton(
                label = stringResource(R.string.tasks_create),
                onClick = {
                    val project = selectedProject ?: return@AAButton
                    if (title.isNotBlank() && prompt.isNotBlank() && runtime.isNotBlank()) {
                        onCreate(project, runtime, title.trim(), prompt.trim())
                    }
                },
                enabled = selectedProject != null && title.isNotBlank() && prompt.isNotBlank() && runtime.isNotBlank(),
                style = AAButtonStyle.Primary,
                modifier = Modifier.fillMaxWidth(),
            )
        }
    }
}
