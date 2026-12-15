package com.agentsanywhere.app.feature.tasks

import com.agentsanywhere.app.api.RemoteTask
import com.agentsanywhere.app.api.TasksApi
import com.agentsanywhere.app.feature.auth.AuthSessionReader
import com.agentsanywhere.app.feature.sessions.NewSessionCreateDraft
import com.agentsanywhere.app.feature.sessions.NewSessionCreateOutcome
import com.agentsanywhere.app.feature.sessions.NewSessionSelections
import com.agentsanywhere.app.feature.sessions.SessionsController
import com.agentsanywhere.app.model.AgentDevice
import com.agentsanywhere.app.model.AgentProject
import com.agentsanywhere.app.model.AgentSession
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.util.UUID

data class TasksState(
    val tasks: List<RemoteTask> = emptyList(),
    val loading: Boolean = false,
    val errorMessage: String? = null,
    val busyTaskId: String? = null,
)

class TasksController(
    private val api: TasksApi,
    private val store: AuthSessionReader,
    private val sessionsController: SessionsController,
) {
    suspend fun load(): Result<List<RemoteTask>> = withContext(Dispatchers.IO) {
        runCatching {
            val serverUrl = store.readServerUrl()
            val token = store.readAccessToken()
            check(serverUrl.isNotBlank() && token.isNotBlank()) { "请先登录。" }
            api.list(serverUrl, token).tasks
        }
    }

    suspend fun create(
        connectorId: String,
        projectId: String,
        runtime: String,
        runtimeId: String,
        title: String,
        prompt: String,
        priority: String = "normal",
    ): Result<RemoteTask> = withContext(Dispatchers.IO) {
        runCatching {
            val serverUrl = store.readServerUrl()
            val token = store.readAccessToken()
            check(serverUrl.isNotBlank() && token.isNotBlank()) { "请先登录。" }
            api.create(serverUrl, token, connectorId, projectId, runtime, runtimeId, title, prompt, priority).task
        }
    }

    suspend fun setState(taskId: String, state: String): Result<RemoteTask> = withContext(Dispatchers.IO) {
        runCatching {
            val serverUrl = store.readServerUrl()
            val token = store.readAccessToken()
            api.patch(serverUrl, token, taskId, state = state).task
        }
    }

    suspend fun delete(taskId: String): Result<Unit> = withContext(Dispatchers.IO) {
        runCatching {
            val serverUrl = store.readServerUrl()
            val token = store.readAccessToken()
            api.delete(serverUrl, token, taskId)
            Unit
        }
    }

    /**
     * Starts a task as a real session and links it back to the task.
     *
     * Preparation is best-effort: runtimes that need a catalog get one, and
     * older runtimes that create directly keep working. The server task row is
     * written first by the caller, so a failure here leaves a visible task the
     * user can retry instead of a silently lost prompt.
     */
    suspend fun start(
        task: RemoteTask,
        project: AgentProject,
        devices: List<AgentDevice>,
        knownSessionIds: Set<String>,
    ): Result<AgentSession> = withContext(Dispatchers.IO) {
        runCatching {
            val prepared = sessionsController
                .prepareRuntimeWorkspace(task.connectorId, task.runtimeId, task.projectId)
                .getOrNull()
            val draft = NewSessionCreateDraft(
                connectorId = task.connectorId,
                runtime = task.runtime,
                title = task.title,
                cwd = project.workspacePath,
                content = task.prompt,
                selections = NewSessionSelections(model = prepared?.defaultModelId),
                attachments = emptyList(),
                clientMessageId = UUID.randomUUID().toString(),
                knownSessionIds = knownSessionIds,
                runtimeId = task.runtimeId,
                runtimeType = task.runtime,
                projectId = task.projectId,
                preparedWorkspace = prepared,
            )
            when (val outcome = sessionsController.createAndStartSession(draft, devices, listOf(project))) {
                is NewSessionCreateOutcome.Created -> {
                    val serverUrl = store.readServerUrl()
                    val token = store.readAccessToken()
                    api.linkSession(serverUrl, token, task.id, outcome.session.id)
                    outcome.session
                }
                is NewSessionCreateOutcome.Failed -> throw outcome.error
            }
        }
    }
}
