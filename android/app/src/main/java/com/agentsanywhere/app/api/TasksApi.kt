package com.agentsanywhere.app.api

import org.json.JSONObject

class TasksApi(private val client: ApiClient = ApiClient()) {
    fun list(serverUrl: String, token: String): RemoteTaskListResponse =
        client.getJson(serverUrl, "/tasks", token).toTaskListResponse()

    fun create(
        serverUrl: String,
        token: String,
        connectorId: String,
        projectId: String,
        runtime: String,
        runtimeId: String,
        title: String,
        prompt: String,
        priority: String = "normal",
    ): RemoteTaskResponse {
        val body = JSONObject()
            .put("connectorId", connectorId)
            .put("projectId", projectId)
            .put("runtime", runtime)
            .put("runtimeId", runtimeId)
            .put("title", title)
            .put("prompt", prompt)
            .put("priority", priority)
        return client.postJson(serverUrl, "/tasks", body, token).toTaskResponse()
    }

    fun patch(
        serverUrl: String,
        token: String,
        taskId: String,
        title: String? = null,
        priority: String? = null,
        state: String? = null,
    ): RemoteTaskResponse {
        val body = JSONObject()
        title?.let { body.put("title", it) }
        priority?.let { body.put("priority", it) }
        state?.let { body.put("state", it) }
        return client.patchJson(serverUrl, "/tasks/${taskId.urlEncode()}", body, token).toTaskResponse()
    }

    fun delete(serverUrl: String, token: String, taskId: String): JSONObject =
        client.deleteJson(serverUrl, "/tasks/${taskId.urlEncode()}", token)

    fun linkSession(serverUrl: String, token: String, taskId: String, sessionId: String): RemoteTaskResponse {
        val body = JSONObject().put("sessionId", sessionId)
        return client.postJson(serverUrl, "/tasks/${taskId.urlEncode()}/sessions", body, token).toTaskResponse()
    }
}
