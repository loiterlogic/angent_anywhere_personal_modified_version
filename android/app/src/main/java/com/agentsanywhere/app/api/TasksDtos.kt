package com.agentsanywhere.app.api

import org.json.JSONObject

data class RemoteTask(
    val id: String,
    val connectorId: String,
    val projectId: String,
    val projectName: String,
    val deviceName: String,
    val runtime: String,
    val runtimeId: String,
    val title: String,
    val prompt: String,
    val priority: String,
    val state: String,
    val sessionIds: List<String>,
    val createdAt: String,
    val updatedAt: String,
)

data class RemoteTaskResponse(val task: RemoteTask, val serverTime: String?)
data class RemoteTaskListResponse(val tasks: List<RemoteTask>, val serverTime: String?)

internal fun JSONObject.toRemoteTask(): RemoteTask = RemoteTask(
    id = getString("id"),
    connectorId = getString("connectorId"),
    projectId = getString("projectId"),
    projectName = optString("projectName"),
    deviceName = optString("deviceName"),
    runtime = getString("runtime"),
    runtimeId = optString("runtimeId", getString("runtime")),
    title = getString("title"),
    prompt = getString("prompt"),
    priority = optString("priority", "normal"),
    state = optString("state", "open"),
    sessionIds = optJSONArray("sessionIds")?.let { array ->
        List(array.length()) { index -> array.getString(index) }
    }.orEmpty(),
    createdAt = getString("createdAt"),
    updatedAt = getString("updatedAt"),
)

internal fun JSONObject.toTaskResponse(): RemoteTaskResponse = RemoteTaskResponse(
    task = getJSONObject("task").toRemoteTask(),
    serverTime = optNullableString("serverTime"),
)

internal fun JSONObject.toTaskListResponse(): RemoteTaskListResponse = RemoteTaskListResponse(
    tasks = optJSONArray("tasks")?.let { array ->
        List(array.length()) { index -> array.getJSONObject(index).toRemoteTask() }
    }.orEmpty(),
    serverTime = optNullableString("serverTime"),
)
