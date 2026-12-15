package com.agentsanywhere.app.ui.screens.home

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.feature.sessions.RuntimeWorkflowCoordinator
import com.agentsanywhere.app.ui.designsystem.AABottomSheet
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AAChip
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AATextField
import com.agentsanywhere.app.ui.designsystem.AuthErrorNotice
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import kotlinx.coroutines.launch
import org.json.JSONObject

@Composable
fun RuntimeWorkflowDialog(coordinator: RuntimeWorkflowCoordinator, onOpenAccepted: suspend () -> Unit) {
    val operation by coordinator.operation.collectAsState()
    val failure by coordinator.error.collectAsState()
    val context = androidx.compose.ui.platform.LocalContext.current
    val error = failure?.let { com.agentsanywhere.app.ui.designsystem.runtimeOperationErrorMessage(context, it, R.string.new_session_create_failed) }
    val binding by coordinator.binding.collectAsState()
    val scope = rememberCoroutineScope()
    var pending by remember(operation?.optString("id")) { mutableStateOf(false) }
    val value = operation ?: return
    LaunchedEffect(value.optString("id")) { while (true) { kotlinx.coroutines.delay(1500); coordinator.refresh() } }
    val state = value.getJSONObject("state")
    val requests = state.optJSONArray("interactions")
    val openRequests = (0 until (requests?.length() ?: 0)).map { requests!!.getJSONObject(it) }
        .filter { it.optString("status") == "open" }
    val hasQuestions = openRequests.isNotEmpty()
    val accepted = state.optBoolean("messageAccepted")
    LaunchedEffect(value.optString("id"), accepted) {
        if (accepted && !binding) onOpenAccepted()
    }
    val runtimeFailure = state.optJSONObject("failure")?.let { failure ->
        com.agentsanywhere.app.ui.designsystem.runtimeErrorText(context, failure.optString("code").takeIf(String::isNotBlank), failure.optString("message").takeIf(String::isNotBlank))
    }
    val stopped = state.optString("phase") in setOf("failed", "rejected", "cancelled", "expired", "outcome_unknown")
    if (!hasQuestions && error == null && runtimeFailure == null && !stopped) return
    AABottomSheet(
        title = openRequests.firstOrNull()?.getString("title") ?: stringResource(R.string.new_session_create_failed),
        // The workflow decides when it may close; gestures and the close button stay off.
        onDismissRequest = {},
        dismissEnabled = false,
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
            if (error != null || runtimeFailure != null) {
                AuthErrorNotice(message = error ?: runtimeFailure.orEmpty())
            }
            for (i in 0 until (requests?.length() ?: 0)) {
                val request = requests!!.getJSONObject(i)
                if (request.optString("status") == "open") key(request.getString("interactionId"), request.getString("ownerGeneration")) {
                    RuntimeWorkflowInput(request, pending) { action, input -> scope.launch { pending = true; try { coordinator.respond(request, action, input) } finally { pending = false } } }
                }
            }
            if (state.optBoolean("messageAccepted")) {
                AAButton(
                    label = if (binding) stringResource(R.string.planning_binding) else stringResource(R.string.planning_open_created),
                    onClick = {
                        scope.launch { pending = true; try { onOpenAccepted() } finally { pending = false } }
                    },
                    modifier = Modifier.fillMaxWidth(),
                    enabled = !pending && !binding,
                )
            }
            if (state.optBoolean("canCancel") || state.optBoolean("canCancelInitialization")) {
                AAButton(
                    label = stringResource(R.string.planning_cancel),
                    onClick = { scope.launch { coordinator.cancel() } },
                    modifier = Modifier.fillMaxWidth(),
                    style = AAButtonStyle.Secondary,
                    enabled = !pending,
                )
            }
            if (state.optString("phase") in setOf("failed", "rejected", "cancelled", "expired", "outcome_unknown")) {
                AAButton(
                    label = stringResource(R.string.common_close),
                    onClick = { coordinator.dismiss() },
                    modifier = Modifier.fillMaxWidth(),
                    style = AAButtonStyle.Secondary,
                )
            } else if (state.optBoolean("messageAccepted")) {
                AAButton(
                    label = stringResource(R.string.planning_open_later),
                    onClick = { coordinator.dismiss() },
                    modifier = Modifier.fillMaxWidth(),
                    style = AAButtonStyle.Ghost,
                    enabled = !binding && !pending,
                )
            }
        }
    }
}

@Composable
internal fun RuntimeWorkflowInput(request: JSONObject, pending: Boolean, respond: (String, JSONObject?) -> Unit) {
    val colors = LocalAAColors.current
    val kind = request.getString("kind")
    val metadata = request.optJSONObject("metadata") ?: JSONObject()
    var text by remember { mutableStateOf(metadata.optString("initialValue")) }
    var selected by remember { mutableStateOf("") }
    var confirmed by remember { mutableStateOf(false) }
    val formSchema = metadata.optJSONObject("formSchema") ?: JSONObject()
    val formValues = remember(request.optString("interactionId")) { mutableStateMapOf<String, Any>().apply { putAll(com.agentsanywhere.app.feature.sessions.AgentForm.defaults(formSchema)) } }
    Text(request.getString("title"), style = AAText.cardTitle, color = colors.ink)
    if (request.has("message")) Text(request.optString("message"), style = AAText.body, color = colors.inkSoft)
    when (kind) {
        "form" -> StructuredAgentFields(formSchema, formValues, !pending) { key, value -> if (value == null) formValues.remove(key) else formValues[key] = value }
        "input", "editor" -> AATextField(
            value = text,
            onValueChange = { text = it },
            enabled = !pending,
            singleLine = kind == "input",
            modifier = Modifier.fillMaxWidth(),
        )
        "confirm" -> AgentCheckRow(
            label = request.getString("title"),
            checked = confirmed,
            enabled = !pending,
            onCheckedChange = { confirmed = it },
            modifier = Modifier.padding(top = 4.dp),
        )
        "select" -> {
            val options = metadata.optJSONArray("options")
            for (i in 0 until (options?.length() ?: 0)) {
                val option = options!!.getJSONObject(i)
                val optionId = option.getString("id")
                AAChip(
                    label = option.getString("label"),
                    onClick = { selected = optionId },
                    selected = selected == optionId,
                    enabled = !pending,
                )
            }
        }
    }
    val actions = request.getJSONArray("actions")
    for (i in 0 until actions.length()) {
        val action = actions.getJSONObject(i)
        AAButton(
            label = action.getString("label"),
            onClick = {
                val input = if (kind == "form" && action.getString("actionId") == "accept") JSONObject().put("kind", "form").put("values", JSONObject(formValues.toMap())) else if (action.getString("actionId") == "submit") JSONObject().put("kind", kind).put("status", "submitted").apply {
                    when (kind) { "input", "editor" -> put("text", text); "select" -> put("optionId", selected); "confirm" -> put("value", confirmed) }
                } else null
                respond(action.getString("actionId"), input)
            },
            modifier = Modifier.fillMaxWidth(),
            style = if (i == 0) AAButtonStyle.Primary else AAButtonStyle.Secondary,
            enabled = !pending && !(kind == "form" && action.getString("actionId") == "accept" && !com.agentsanywhere.app.feature.sessions.AgentForm.valid(formSchema, formValues)) && !(kind == "select" && action.getString("actionId") == "submit" && selected.isEmpty()),
        )
    }
}
