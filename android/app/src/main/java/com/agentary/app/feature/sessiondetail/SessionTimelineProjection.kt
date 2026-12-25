package com.agentary.app.feature.sessiondetail

import com.agentary.app.feature.files.MAX_WORKSPACE_IMAGES_PER_MESSAGE
import com.agentary.app.feature.files.isImageFilePath

import com.agentary.app.api.RemoteTimelineItem
import org.json.JSONArray
import org.json.JSONObject

private fun JSONObject.toTimelineAttachmentOrNull(): TimelineAttachment? {
    val fileId = text("fileId")?.takeIf { it.isNotBlank() } ?: return null
    return TimelineAttachment(
        fileId = fileId,
        name = text("name") ?: fileId,
        mediaType = text("mediaType").orEmpty(),
        size = optLong("size", 0L),
        sha256 = text("sha256"),
    )
}

private fun RemoteTimelineItem.toTimelineMessages(): List<TimelineMessage> {
    val messages = when (type) {
        "message" -> listOfNotNull(toMessageOrNull())
        "tool" -> toToolMessages()
        "artifact" -> toArtifactMessages()
        "marker" -> listOf(toMarkerMessage())
        "system" -> listOf(toSystemMessage())
        else -> listOf(toDiagnosticMessage())
    }
    return messages.map { it.copy(createdAt = createdAt, sourceRole = role) }
}

internal fun mergeRemoteTimelineItems(
    currentOrdering: List<TimelineOrderingItem>,
    currentMessages: List<TimelineMessage>,
    incoming: List<RemoteTimelineItem>,
    replace: Boolean,
): TimelineProjection {
    val latestIncoming = latestTimelineItemsById(incoming)
    if (!replace && latestIncoming.size == 1) {
        mergeSingleTimelineItem(currentOrdering, currentMessages, latestIncoming.single())?.let { return it }
    }
    val normalizedIncoming = normalizeTimelineOrderingItems(currentOrdering, latestIncoming)
    val orderingItems = if (replace) {
        normalizedIncoming
    } else {
        mergeTimelineOrderingItems(currentOrdering, normalizedIncoming)
    }
    val normalizedOrderById = orderingItems.associateBy { it.id }
    val incomingMessages = latestIncoming.flatMap { item ->
        val orderSeq = normalizedOrderById[item.id]?.orderSeq ?: item.orderSeq
        item.toTimelineMessages().map { it.copy(orderSeq = orderSeq) }
    }
    val messages = if (replace) {
        val previewAwareIncoming = incomingMessages.map { incomingMessage ->
            val previousVersions = currentMessages.filter { previousMessage ->
                previousMessage.sourceItemId == incomingMessage.sourceItemId ||
                    incomingMessage.clientMessageId?.let { it == previousMessage.clientMessageId } == true
            }
            incomingMessage.inheritLocalAttachmentPreviews(previousVersions)
        }
        reconcileDshAssistantActivity(sortTimelineMessages(previewAwareIncoming, orderingItems))
    } else {
        mergeTimelineMessages(currentMessages, incomingMessages, orderingItems)
    }
    return TimelineProjection(orderingItems, messages)
}

/**
 * Fast path for one live timeline item: replaces a single row in place or
 * inserts a new row at its sorted position instead of regrouping, reindexing
 * and sorting the whole timeline. DSH assistant projections still take the
 * full path because a completed row can supersede earlier rows.
 */
private fun mergeSingleTimelineItem(
    ordering: List<TimelineOrderingItem>,
    messages: List<TimelineMessage>,
    item: RemoteTimelineItem,
): TimelineProjection? {
    val dshAssistant = item.type == "message" && item.role == "assistant" &&
        item.source.text("runtime") == "dsh"
    if (dshAssistant) return null
    val orderIndex = ordering.indexOfLast { it.id == item.id }
    val rowIndex = messages.indexOfLast { it.sourceItemId == item.id }
    if (rowIndex >= 0 && messages.indexOfFirst { it.sourceItemId == item.id } != rowIndex) return null
    if (orderIndex < 0 && rowIndex >= 0) return null
    if (rowIndex < 0) {
        // Unknown ordering entry with no row: let the full merge decide.
        if (orderIndex >= 0) return null
        return insertNewTimelineItem(ordering, messages, item)
    }
    if (orderIndex < 0) return null
    val old = messages[rowIndex]
    if (old.optimistic) return null
    val oldOrder = ordering[orderIndex]
    if (old.revision != oldOrder.revision || old.updatedSeq != oldOrder.updatedSeq) return null
    if (old.sourceRuntime == "dsh" || old.sourceReplacedBy != null) return null
    val orderSeq = item.orderSeq.takeIf { it.hasOrderSeq() } ?: oldOrder.orderSeq
    if (orderSeq != oldOrder.orderSeq || orderSeq != old.orderSeq) return null
    if (item.revision <= old.revision && item.updatedSeq < old.updatedSeq) {
        return TimelineProjection(ordering, messages)
    }
    // Equal-order neighbours need the full updatedSeq/id tie breaker.
    if (messages.getOrNull(rowIndex - 1)?.orderSeq == orderSeq ||
        messages.getOrNull(rowIndex + 1)?.orderSeq == orderSeq
    ) return null
    val converted = item.toTimelineMessages()
    if (converted.size != 1) return null
    val next = converted.single().copy(orderSeq = orderSeq)
    if (next.id != old.id || next.sourceRuntime == "dsh" || next.sourceReplacedBy != null) return null
    val nextMessages = messages.toMutableList()
    nextMessages[rowIndex] = next.inheritLocalAttachmentPreviews(listOf(old))
    val nextOrdering = ordering.toMutableList()
    nextOrdering[orderIndex] = oldOrder.copy(revision = item.revision, updatedSeq = item.updatedSeq)
    return TimelineProjection(nextOrdering, nextMessages)
}

private fun insertNewTimelineItem(
    ordering: List<TimelineOrderingItem>,
    messages: List<TimelineMessage>,
    item: RemoteTimelineItem,
): TimelineProjection? {
    val converted = item.toTimelineMessages()
    if (converted.isEmpty()) return TimelineProjection(ordering, messages)
    if (converted.size != 1) return null
    val orderSeq = if (item.orderSeq.hasOrderSeq()) {
        item.orderSeq
    } else {
        maxOf(
            ordering.maxOfOrNull { it.orderSeq } ?: 0,
            messages.maxOfOrNull { it.orderSeq } ?: 0,
        ) + 1
    }
    val message = converted.single().copy(orderSeq = orderSeq)
    val orderingItem = TimelineOrderingItem(
        id = item.id,
        orderSeq = orderSeq,
        revision = item.revision,
        updatedSeq = item.updatedSeq,
    )
    val comparator = timelineMessageComparator(ordering)
    var low = 0
    var high = messages.size
    while (low < high) {
        val mid = (low + high) ushr 1
        if (comparator.compare(messages[mid], message) <= 0) low = mid + 1 else high = mid
    }
    val nextMessages = ArrayList<TimelineMessage>(messages.size + 1)
    nextMessages.addAll(messages.subList(0, low))
    nextMessages.add(message)
    nextMessages.addAll(messages.subList(low, messages.size))
    return TimelineProjection(ordering + orderingItem, nextMessages)
}

private fun timelineMessageComparator(ordering: List<TimelineOrderingItem>): Comparator<TimelineMessage> {
    val orderingById = ordering.associateBy { it.id }
    return Comparator { left, right ->
        val leftOrder = orderingById[left.sourceItemId]?.orderSeq ?: left.orderSeq
        val rightOrder = orderingById[right.sourceItemId]?.orderSeq ?: right.orderSeq
        compareValues(leftOrder, rightOrder).takeIf { it != 0 }
            ?: compareValues(left.updatedSeq, right.updatedSeq).takeIf { it != 0 }
            ?: left.id.compareTo(right.id)
    }
}

private fun latestTimelineItemsById(incoming: List<RemoteTimelineItem>): List<RemoteTimelineItem> {
    val byId = linkedMapOf<String, RemoteTimelineItem>()
    incoming.forEach { observed ->
        val existing = byId[observed.id]
        if (existing == null || observed.revision > existing.revision ||
            observed.updatedSeq >= existing.updatedSeq
        ) {
            byId[observed.id] = observed
        }
    }
    return byId.values.toList()
}

private fun RemoteTimelineItem.toToolMessages(): List<TimelineMessage> {
    // Shared tool envelope (aa-contract display.rs): content.kind is the
    // normalized renderer category (tool/command/file_change/web_search/mcp/
    // agent_call); content.toolKind keeps the provider's own category (ACP
    // execute/read/edit, Claude tool_kind …). Both Claude, Codex and
    // Antigravity emit this shape.
    return when (content.text("kind")) {
        "command" -> listOf(toCommandMessage())
        "file_change" -> toFileChangeMessages()
        "agent_call" -> listOf(toAgentCallMessage())
        "web_search" -> {
            val query = content.text("query")
                ?: content.text("target")
                ?: content.optJSONObject("input")?.firstText("query", "url", "command")
            listOf(
                toToolCallMessage(title = content.text("name") ?: "web_search", subtitle = query.orEmpty())
                    .copy(kind = TimelineMessageKind.ToolCall, contentKind = "web_search"),
            )
        }
        "mcp" -> {
            val input = content.optJSONObject("input")
            listOf(
                toToolCallMessage(
                    title = "${content.text("server") ?: input?.text("server") ?: "mcp"} / ${
                        content.text("tool") ?: input?.text("tool") ?: "tool"
                    }",
                    subtitle = content.text("target").orEmpty(),
                ).copy(contentKind = "mcp"),
            )
        }
        "tool", "tool_call", "tool_result", "permission", "input_request" -> listOf(
            toToolCallMessage(
                title = content.text("name") ?: content.text("tool") ?: shortToolTitle(),
                subtitle = content.text("target") ?: content.toolTargetText().orEmpty(),
            ),
        )
        else -> listOf(
            toToolCallMessage(title = shortToolTitle(), subtitle = content.toolTargetText().orEmpty()),
        )
    }
}

private fun RemoteTimelineItem.toMessageOrNull(): TimelineMessage? {
    if (content.text("kind") == "thinking") {
        return toThinkingMessage()
    }
    if (content.text("kind") == "reasoning") {
        return toReasoningMessage()
    }
    val nestedContent = content.optJSONObject("content")
    val attachments = (
        content.records("attachments") + nestedContent?.records("attachments").orEmpty()
    ).mapNotNull { it.toTimelineAttachmentOrNull() }
        .distinctBy { it.fileId }
    val messageText = text
        .ifBlank { content.platformMessageText().orEmpty() }
        .stripInjectedAttachmentMentions()
    if (messageText.isBlank() && attachments.isEmpty()) {
        if (role == "assistant") return null
        return toDiagnosticMessage()
    }
    val author = when (role) {
        "user" -> MessageAuthor.User
        "assistant" -> MessageAuthor.Agent
        else -> MessageAuthor.Tool
    }
    return TimelineMessage(
        id = id,
        sourceItemId = id,
        author = author,
        text = messageText,
        attachments = attachments,
        status = status,
        type = type,
        badge = status.statusLabel(),
        orderSeq = orderSeq,
        revision = revision,
        updatedSeq = updatedSeq,
        clientMessageId = source.text("clientMessageId"),
        contentHash = contentHash,
        sourceRuntime = source.text("runtime"),
        sourceItemType = source.text("itemType"),
        sourceReplacedBy = source.text("replacedBy"),
    )
}

private fun JSONObject.platformMessageText(): String? {
    firstText("text", "message", "description", "rawText")?.let { return it }
    return when (val nested = opt("content")) {
        is String -> nested.takeIf(String::isNotBlank)
        is JSONObject -> nested.firstText("text", "message", "description", "rawText")
        is JSONArray -> buildList {
            repeat(nested.length()) { index ->
                when (val part = nested.opt(index)) {
                    is String -> part.takeIf(String::isNotBlank)?.let(::add)
                    is JSONObject -> part.firstText("text", "message", "description", "rawText")?.let(::add)
                }
            }
        }.takeIf(List<String>::isNotEmpty)?.joinToString("\n")
        else -> null
    }
}

private fun RemoteTimelineItem.toThinkingMessage(): TimelineMessage {
    val body = content.text("text") ?: content.text("rawText").orEmpty()
    return TimelineMessage(
        id = id,
        sourceItemId = id,
        author = MessageAuthor.Agent,
        text = body,
        status = status,
        type = type,
        kind = TimelineMessageKind.Reasoning,
        title = if (status in setOf("pending", "running")) "Thinking…" else "Thinking",
        contentKind = "thinking",
        reasoningSegments = listOf(body).filter(String::isNotBlank),
        rawContent = content.toString(2),
        badge = status.statusLabel(),
        orderSeq = orderSeq,
        revision = revision,
        updatedSeq = updatedSeq,
        clientMessageId = source.text("clientMessageId"),
        sourceRuntime = source.text("runtime"),
    )
}

private fun RemoteTimelineItem.toReasoningMessage(): TimelineMessage {
    val summaries = content.records("summaries").mapNotNull { it.text("text") }
    val rawText = content.text("rawText") ?: content.text("text")
    val segments = if (summaries.isNotEmpty()) summaries else listOfNotNull(rawText)
    val body = segments.joinToString("\n\n")
    return TimelineMessage(
        id = id,
        sourceItemId = id,
        author = MessageAuthor.Agent,
        text = body,
        status = status,
        type = type,
        kind = TimelineMessageKind.Reasoning,
        title = if (status in setOf("pending", "running")) "Reasoning…" else "Reasoning",
        contentKind = "reasoning",
        reasoningSegments = segments,
        rawContent = content.toString(2),
        badge = status.statusLabel(),
        orderSeq = orderSeq,
        revision = revision,
        updatedSeq = updatedSeq,
        clientMessageId = source.text("clientMessageId"),
        sourceRuntime = source.text("runtime"),
    )
}

private fun RemoteTimelineItem.toSystemMessage(): TimelineMessage {
    val kind = content.text("kind") ?: "system"
    if (kind == "reasoning") {
        return toReasoningMessage()
    }
    if (kind == "plan") return toPlanMessage()
    if (kind == "compact") return toCompactMessage()
    val message = content.firstText("message", "text", "rawText") ?: kind
    return TimelineMessage(
        id = id,
        sourceItemId = id,
        author = MessageAuthor.Tool,
        text = message,
        status = status,
        type = type,
        kind = if (kind == "error" || status == "failed") TimelineMessageKind.Error else TimelineMessageKind.System,
        title = kind,
        contentKind = kind,
        rawContent = content.toString(2),
        badge = status.statusLabel(),
        orderSeq = orderSeq,
        revision = revision,
        updatedSeq = updatedSeq,
        clientMessageId = source.text("clientMessageId"),
    )
}

private fun RemoteTimelineItem.toArtifactMessages(): List<TimelineMessage> {
    val kind = content.text("kind") ?: "artifact"
    if (kind == "file_change") return toFileChangeMessages()
    if (kind == "diff") return emptyList()
    val path = content.firstText("path", "filePath", "file", "uri")
    val title = path?.substringAfterLast('/')?.ifBlank { null } ?: kind
    return listOf(
        TimelineMessage(
            id = id,
            sourceItemId = id,
            author = MessageAuthor.Tool,
            text = title,
            status = status,
            type = type,
            kind = TimelineMessageKind.Artifact,
            title = kind.replaceFirstChar { it.uppercase() },
            subtitle = title,
            contentKind = kind,
            badge = status.statusLabel(),
            detail = path.orEmpty(),
            body = content.text("description") ?: content.text("text").orEmpty(),
            workspaceImages = listOfNotNull(path).filter(::isImageFilePath),
            rawContent = content.toString(2),
            orderSeq = orderSeq,
            revision = revision,
            updatedSeq = updatedSeq,
            clientMessageId = source.text("clientMessageId"),
        ),
    )
}

private fun RemoteTimelineItem.toMarkerMessage(): TimelineMessage {
    val kind = content.text("kind") ?: "system"
    if (kind == "compact") return toCompactMessage()
    if (kind == "plan") return toPlanMessage()
    val label = content.firstText("label", "title", "text", "message") ?: kind
    return baseInformationalMessage(
        kind = if (kind == "error" || status == "failed") TimelineMessageKind.Error else TimelineMessageKind.Marker,
        title = kind,
        text = label,
    )
}

private fun RemoteTimelineItem.toCompactMessage(): TimelineMessage {
    val compactState = content.text("state")
    val active = compactState in setOf("started", "running", "inProgress") || status in setOf("pending", "running")
    val failed = compactState == "failed" || status == "failed"
    return baseInformationalMessage(
        kind = if (failed) TimelineMessageKind.Error else TimelineMessageKind.Marker,
        title = "compact",
        text = when {
            failed -> "Conversation compaction failed"
            active -> "Compacting conversation"
            else -> "Conversation compacted"
        },
    )
}

private fun RemoteTimelineItem.toPlanMessage(): TimelineMessage {
    val steps = content.records("steps").mapIndexed { index, step ->
        TimelinePlanStep(
            id = step.text("id") ?: "step-${index + 1}",
            title = step.firstText("title", "content", "step").orEmpty(),
            status = when (step.text("status")?.lowercase()) {
                "completed", "complete", "done" -> "completed"
                "in_progress", "inprogress", "in-progress", "running", "active" -> "in_progress"
                else -> "pending"
            },
        )
    }
    val completed = steps.count { it.status == "completed" }
    return TimelineMessage(
        id = id,
        sourceItemId = id,
        author = MessageAuthor.Tool,
        text = steps.joinToString("\n") { "${it.status} ${it.title}" },
        status = status,
        type = type,
        kind = TimelineMessageKind.Plan,
        title = "Plan $completed/${steps.size}",
        contentKind = "plan",
        planId = content.text("planId").orEmpty(),
        planSteps = steps,
        badge = status.statusLabel(),
        rawContent = content.toString(2),
        orderSeq = orderSeq,
        revision = revision,
        updatedSeq = updatedSeq,
        clientMessageId = source.text("clientMessageId"),
        sourceRuntime = source.text("runtime"),
    )
}

private fun RemoteTimelineItem.toDiagnosticMessage(): TimelineMessage {
    val contentKind = content.text("kind") ?: "unknown"
    return baseInformationalMessage(
        kind = TimelineMessageKind.Diagnostic,
        title = "Unknown timeline item",
        text = "${type.ifBlank { "unknown" }} / $contentKind · ${id.take(48)} · ${status.ifBlank { "unknown" }}",
    )
}

private fun RemoteTimelineItem.baseInformationalMessage(
    kind: TimelineMessageKind,
    title: String,
    text: String,
): TimelineMessage {
    return TimelineMessage(
        id = id,
        sourceItemId = id,
        author = MessageAuthor.Tool,
        text = text,
        status = status,
        type = type,
        kind = kind,
        title = title,
        contentKind = content.text("kind").orEmpty(),
        rawContent = content.toString(2),
        badge = status.statusLabel(),
        orderSeq = orderSeq,
        revision = revision,
        updatedSeq = updatedSeq,
        clientMessageId = source.text("clientMessageId"),
    )
}

private fun RemoteTimelineItem.toCommandMessage(): TimelineMessage {
    val input = content.optJSONObject("input")
    val command = content.opt("command").commandText()
        .ifBlank { input?.opt("command").commandText() }
        .ifBlank { input?.opt("cmd").commandText() }
        .ifBlank { content.text("target").orEmpty() }
    val description = content.text("description") ?: command
    val output = content.firstText("output", "outputPreview", "outputText").orEmpty()
    val error = content.opt("error").diagnosticSummary()
    val exitCode = content.opt("exitCode")?.takeIf { it != JSONObject.NULL }?.toString()
    val exit = exitCode?.let { "exit code $it" }.orEmpty()
    val toolStatus = content.text("status")?.takeIf { it.isNotBlank() } ?: status
    val failedExit = content.optInt("exitCode", 0) != 0
    return TimelineMessage(
        id = id,
        sourceItemId = id,
        author = MessageAuthor.Tool,
        text = description.ifBlank { "command" },
        status = if (failedExit && toolStatus == "done") "failed" else toolStatus,
        type = type,
        kind = TimelineMessageKind.Command,
        title = "Ran",
        subtitle = description.ifBlank { command.ifBlank { "command" } },
        contentKind = "command",
        badge = (if (failedExit && toolStatus == "done") "failed" else toolStatus).statusLabel(),
        detail = command,
        body = listOf(output, error, exit).filter { it.isNotBlank() }.joinToString("\n"),
        command = command,
        output = listOf(output, error, exit).filter { it.isNotBlank() }.joinToString("\n"),
        toolError = error,
        rawContent = content.toString(2),
        workspaceImages = workspaceImagePaths(),
        orderSeq = orderSeq,
        revision = revision,
        updatedSeq = updatedSeq,
        clientMessageId = source.text("clientMessageId"),
    )
}

private fun RemoteTimelineItem.toAgentCallMessage(): TimelineMessage {
    val action = content.text("action").toAgentCallAction()
    val description = content.firstText("description", "title").orEmpty()
    val inputSummary = content.opt("input").diagnosticSummary()
    val outputSummary = content.opt("output").diagnosticSummary()
    val errorSummary = content.opt("error").diagnosticSummary()
    return TimelineMessage(
        id = id,
        sourceItemId = id,
        author = MessageAuthor.Tool,
        text = description.ifBlank { action.wireValue() },
        status = status,
        type = type,
        kind = TimelineMessageKind.AgentCall,
        title = description,
        contentKind = "agent_call",
        badge = status.statusLabel(),
        input = inputSummary,
        output = outputSummary,
        toolError = errorSummary,
        agentCall = TimelineAgentCall(
            action = action,
            description = description,
            parentItemId = content.text("parentItemId"),
        ),
        rawContent = content.toString(2),
        orderSeq = orderSeq,
        revision = revision,
        updatedSeq = updatedSeq,
        clientMessageId = source.text("clientMessageId"),
    )
}

private fun RemoteTimelineItem.toFileChangeMessages(): List<TimelineMessage> {
    val changes = content.records("changes")
    val projectedChanges = (changes.ifEmpty { listOf(JSONObject()) }).map { change ->
        TimelineFileChange(
            action = change.fileChangeAction(),
            path = change.firstText("path", "filePath", "file", "uri").orEmpty(),
            diff = change.text("diff").orEmpty(),
        )
    }
    val first = projectedChanges.first()
    val filename = first.path.substringAfterLast('/').ifBlank { first.path.ifBlank { "files" } }
    val toolStatus = content.text("status")?.takeIf { it.isNotBlank() } ?: status
    return listOf(
        TimelineMessage(
            id = id,
            sourceItemId = id,
            author = MessageAuthor.Tool,
            text = "${first.action} $filename",
            status = toolStatus,
            type = type,
            kind = TimelineMessageKind.FileChange,
            title = first.action,
            subtitle = filename,
            contentKind = "file_change",
            badge = toolStatus.statusLabel(),
            detail = first.path,
            body = first.diff,
            fileChanges = projectedChanges,
            rawContent = content.toString(2),
            orderSeq = orderSeq,
            revision = revision,
            updatedSeq = updatedSeq,
            clientMessageId = source.text("clientMessageId"),
        ),
    )
}

private fun RemoteTimelineItem.toToolCallMessage(title: String, subtitle: String): TimelineMessage {
    val name = title.ifBlank { "tool" }
    val inputSummary = content.opt("input").diagnosticSummary()
    val outputSummary = content.text("output") ?: content.opt("output").diagnosticSummary()
    val errorSummary = content.text("error") ?: content.opt("error").diagnosticSummary()
    val toolStatus = content.text("status")?.takeIf { it.isNotBlank() } ?: status
    val exitCode = content.opt("exitCode")?.takeIf { it != JSONObject.NULL }?.toString()
    val failedExit = content.optInt("exitCode", 0) != 0
    val effectiveStatus = if (failedExit && toolStatus == "done") "failed" else toolStatus
    return TimelineMessage(
        id = id,
        sourceItemId = id,
        author = MessageAuthor.Tool,
        text = name,
        status = effectiveStatus,
        type = type,
        kind = TimelineMessageKind.ToolCall,
        title = name,
        subtitle = subtitle,
        contentKind = content.text("kind").orEmpty(),
        badge = effectiveStatus.statusLabel(),
        detail = content.text("target") ?: inputSummary,
        body = listOfNotNull(
            outputSummary.takeIf(String::isNotBlank),
            errorSummary.takeIf(String::isNotBlank),
            exitCode?.let { "exit code $it" },
        ).joinToString("\n"),
        input = inputSummary,
        output = outputSummary,
        toolError = errorSummary,
        rawContent = content.toString(2),
        workspaceImages = workspaceImagePaths(),
        orderSeq = orderSeq,
        revision = revision,
        updatedSeq = updatedSeq,
        clientMessageId = source.text("clientMessageId"),
    )
}

private val WorkspaceImageFileRegex = Regex(
    """<(?:file|capture_file)>\s*([^<\n]+?\.(?:png|jpe?g|webp|gif|bmp|heic|heif))\s*</(?:file|capture_file)>""",
    RegexOption.IGNORE_CASE,
)

private fun RemoteTimelineItem.workspaceImagePaths(): List<String> {
    val result = linkedSetOf<String>()
    content.optJSONObject("dshResultMeta")
        ?.optString("path")
        ?.trim()
        ?.takeIf(::isImageFilePath)
        ?.let(result::add)
    val output = content.opt("output")?.toString().orEmpty()
    WorkspaceImageFileRegex.findAll(output).forEach { match ->
        match.groupValues.getOrNull(1)?.trim()?.takeIf(::isImageFilePath)?.let(result::add)
    }
    return result.take(MAX_WORKSPACE_IMAGES_PER_MESSAGE).toList()
}

private fun RemoteTimelineItem.shortToolTitle(): String {
    return content.text("toolName")
        ?: content.text("name")
        ?: content.text("tool")
        ?: content.text("title")
        ?: content.text("function")
        ?: content.text("kind")
        ?: "tool"
}

private fun JSONObject.toolTargetText(): String? {
    val input = optJSONObject("input")
    firstText("path", "filePath", "file", "uri", "query", "url")?.let { return it }
    input?.firstText(
        "file_path",
        "filePath",
        "notebook_path",
        "notebookPath",
        "path",
        "file",
        "uri",
        "query",
        "url",
    )?.let { return it }
    opt("command").commandText().takeIf(String::isNotBlank)?.let { return it }
    input?.opt("command").commandText().takeIf(String::isNotBlank)?.let { return it }
    input?.opt("cmd").commandText().takeIf(String::isNotBlank)?.let { return it }
    return null
}

internal fun String.statusLabel(): String {
    return when (this) {
        "pending" -> "Pending"
        "running" -> "Running"
        "waiting_approval" -> "Approval"
        "done" -> "Done"
        "failed" -> "Failed"
        "cancelled" -> "Cancelled"
        "interrupted" -> "Stopped"
        else -> replace('_', ' ').replaceFirstChar { it.uppercase() }
    }
}

private fun JSONObject.text(name: String): String? {
    if (!has(name) || isNull(name)) return null
    return when (val value = opt(name)) {
        is String -> value.takeIf { it.isNotBlank() }
        is Number, is Boolean -> value.toString()
        else -> null
    }
}

private fun JSONObject.records(name: String): List<JSONObject> {
    val array = optJSONArray(name) ?: return emptyList()
    return List(array.length()) { index -> array.optJSONObject(index) }.filterNotNull()
}

private fun JSONObject.firstText(vararg names: String): String? {
    return names.firstNotNullOfOrNull { name -> text(name) }
}

private fun JSONObject.fileChangeAction(): String {
    val kind = optJSONObject("kind")
    val nestedKind = kind?.text("type") ?: text("kind")
    val type = (nestedKind ?: firstText("action", "type", "status")).orEmpty().lowercase()
    return when (type) {
        "add", "added", "create", "created" -> "add"
        "delete", "deleted", "remove", "removed" -> "delete"
        "rename", "renamed", "move", "moved" -> "rename"
        "update" -> if (kind?.firstText("move_path", "movePath") != null) "rename" else "modify"
        "modify", "modified", "change", "changed", "edit", "edited" -> "modify"
        else -> "change"
    }
}

private fun String?.toAgentCallAction(): TimelineAgentCallAction {
    return when (this) {
        "invoke" -> TimelineAgentCallAction.Invoke
        "spawn" -> TimelineAgentCallAction.Spawn
        "send_input" -> TimelineAgentCallAction.SendInput
        "resume" -> TimelineAgentCallAction.Resume
        "wait" -> TimelineAgentCallAction.Wait
        "close" -> TimelineAgentCallAction.Close
        else -> TimelineAgentCallAction.Unknown
    }
}

private fun TimelineAgentCallAction.wireValue(): String {
    return when (this) {
        TimelineAgentCallAction.Invoke -> "invoke"
        TimelineAgentCallAction.Spawn -> "spawn"
        TimelineAgentCallAction.SendInput -> "send_input"
        TimelineAgentCallAction.Resume -> "resume"
        TimelineAgentCallAction.Wait -> "wait"
        TimelineAgentCallAction.Close -> "close"
        TimelineAgentCallAction.Unknown -> "agent_call"
    }
}

private fun Any?.commandText(): String {
    return when (this) {
        is String -> this
        is JSONArray -> List(length()) { index -> opt(index).toString() }.joinToString(" ")
        else -> ""
    }
}

private fun Any?.diagnosticSummary(maxChars: Int = 512): String {
    val raw = when (this) {
        null, JSONObject.NULL -> ""
        is String -> this
        is Number, is Boolean -> toString()
        is JSONObject -> keys().asSequence().toList().sorted().joinToString(", ") { key ->
            val value = opt(key)
            "$key=${when (value) {
                is String -> value
                is Number, is Boolean -> value.toString()
                is JSONArray -> "[${value.length()} items]"
                is JSONObject -> "{${value.length()} fields}"
                else -> "null"
            }}"
        }
        is JSONArray -> "[${length()} items]"
        else -> toString()
    }
    return raw.replace(Regex("(?i)(token|secret|password|authorization)=([^,\\s]+)"), "$1=[redacted]")
        .take(maxChars)
}

private fun String.stripInjectedAttachmentMentions(): String {
    val markers = listOf(
        "\n\n[Attached file: ",
        "\n\n[Failed to load attachment ",
        "\n\n[Attachments dropped ",
    )
    val cut = markers
        .map { marker -> indexOf(marker) }
        .filter { it >= 0 }
        .minOrNull() ?: length
    return take(cut).trimEnd()
}

/** Timeline positions are zero-based; only a missing position ([MISSING_ORDER_SEQ]) is negative. */
private fun Int.hasOrderSeq(): Boolean = this >= 0

internal data class TimelineProjection(
    val orderingItems: List<TimelineOrderingItem>,
    val messages: List<TimelineMessage>,
)

private fun normalizeTimelineOrderingItems(
    current: List<TimelineOrderingItem>,
    incoming: List<RemoteTimelineItem>,
): List<TimelineOrderingItem> {
    // Nearly every push carries its own orderSeq; skip the index and max scans then.
    val needsExistingOrder = incoming.any { item -> !item.orderSeq.hasOrderSeq() }
    val currentById = if (needsExistingOrder) current.associateBy { it.id } else null
    var maxOrderSeq = if (needsExistingOrder) {
        maxOf(
            current.maxOfOrNull { it.orderSeq.takeIf { value -> value.hasOrderSeq() } ?: 0 } ?: 0,
            incoming.maxOfOrNull { it.orderSeq.takeIf { value -> value.hasOrderSeq() } ?: 0 } ?: 0,
        )
    } else {
        0
    }
    return incoming.map { item ->
        val existingOrder = currentById?.get(item.id)?.orderSeq?.takeIf { it.hasOrderSeq() }
        val normalizedOrder = item.orderSeq.takeIf { it.hasOrderSeq() }
            ?: existingOrder
            ?: (++maxOrderSeq)
        TimelineOrderingItem(
            id = item.id,
            orderSeq = normalizedOrder,
            revision = item.revision,
            updatedSeq = item.updatedSeq,
        )
    }
}

internal fun mergeTimelineOrderingItems(
    current: List<TimelineOrderingItem>,
    incoming: List<TimelineOrderingItem>,
): List<TimelineOrderingItem> {
    val byId = current.associateByTo(linkedMapOf()) { it.id }
    incoming.forEach { observed ->
        val existing = byId[observed.id]
        if (existing == null || observed.revision > existing.revision || observed.updatedSeq >= existing.updatedSeq) {
            byId[observed.id] = observed.copy(
                orderSeq = observed.orderSeq.takeIf { it.hasOrderSeq() }
                    ?: existing?.orderSeq?.takeIf { it.hasOrderSeq() }
                    ?: ((byId.values.maxOfOrNull { it.orderSeq } ?: 0) + 1),
            )
        }
    }
    return byId.values.toList()
}

internal fun sortTimelineMessages(
    messages: List<TimelineMessage>,
    orderingItems: List<TimelineOrderingItem> = emptyList(),
): List<TimelineMessage> {
    val orderingById = orderingItems.associateBy { it.id }
    return messages.sortedWith { left, right ->
        val leftOrder = orderingById[left.sourceItemId]?.orderSeq ?: left.orderSeq
        val rightOrder = orderingById[right.sourceItemId]?.orderSeq ?: right.orderSeq
        compareValues(leftOrder, rightOrder).takeIf { it != 0 }
            ?: compareValues(left.updatedSeq, right.updatedSeq).takeIf { it != 0 }
            ?: left.id.compareTo(right.id)
    }
}

internal fun mergeTimelineMessages(
    current: List<TimelineMessage>,
    incoming: List<TimelineMessage>,
    orderingItems: List<TimelineOrderingItem> = emptyList(),
): List<TimelineMessage> {
    val currentBySource = current.filterNot { it.optimistic }.groupBy { it.sourceItemId }
    val incomingBySource = incoming.filterNot { it.optimistic }.groupBy { it.sourceItemId }
    val sourceIds = currentBySource.keys + incomingBySource.keys
    return sourceIds.flatMap { sourceId ->
        val currentGroup = currentBySource[sourceId].orEmpty()
        val incomingGroup = incomingBySource[sourceId].orEmpty()
        if (incomingGroup.isEmpty()) return@flatMap currentGroup
        if (currentGroup.isEmpty()) return@flatMap incomingGroup
        val currentRevision = currentGroup.maxOf { it.revision }
        val incomingRevision = incomingGroup.maxOf { it.revision }
        val currentUpdatedSeq = currentGroup.maxOf { it.updatedSeq }
        val incomingUpdatedSeq = incomingGroup.maxOf { it.updatedSeq }
        if (incomingRevision > currentRevision || incomingUpdatedSeq >= currentUpdatedSeq) {
            incomingGroup.map { incomingMessage ->
                incomingMessage.inheritLocalAttachmentPreviews(currentGroup)
            }
        } else {
            currentGroup
        }
    }.let { reconcileDshAssistantActivity(sortTimelineMessages(it, orderingItems)) }
}

private fun reconcileDshAssistantActivity(messages: List<TimelineMessage>): List<TimelineMessage> {
    val sourceItemIds = messages.mapTo(mutableSetOf()) { it.sourceItemId }
    val supersededSourceIds = messages.mapNotNullTo(mutableSetOf()) { message ->
        message.sourceReplacedBy
            ?.takeIf { replacementId -> replacementId in sourceItemIds }
            ?.let { message.sourceItemId }
    }

    val nativeByHash = mutableMapOf<String, String>()
    val legacyByHash = mutableMapOf<String, String>()
    messages.forEach { message ->
        if (message.type == "message" && message.author == MessageAuthor.User) {
            nativeByHash.clear()
            legacyByHash.clear()
            return@forEach
        }
        if (!message.isCompletedDshAssistantMessage() || message.contentHash.isBlank()) return@forEach
        val candidate = when {
            message.sourceItemType == "message" -> nativeByHash[message.contentHash]
            message.sourceItemType == null && message.revision == 1 -> legacyByHash[message.contentHash]
            else -> null
        }
        if (candidate != null) supersededSourceIds += candidate
        if (message.sourceItemType == "assistant_activity") nativeByHash[message.contentHash] = message.sourceItemId
        if (message.sourceItemType == null && message.revision > 1) legacyByHash[message.contentHash] = message.sourceItemId
    }

    return if (supersededSourceIds.isEmpty()) {
        messages
    } else {
        messages.filterNot { it.sourceItemId in supersededSourceIds }
    }
}

private fun TimelineMessage.isCompletedDshAssistantMessage(): Boolean =
    type == "message" &&
        author == MessageAuthor.Agent &&
        sourceRuntime == "dsh" &&
        status == "done"

internal data class OptimisticTimelineMerge(
    val messages: List<TimelineMessage>,
    val pending: List<TimelineMessage>,
)

internal fun mergeOptimisticTimelineMessages(
    realMessages: List<TimelineMessage>,
    currentMessages: List<TimelineMessage>,
    storedMessages: List<TimelineMessage>,
    orderingItems: List<TimelineOrderingItem>,
): OptimisticTimelineMerge {
    val real = if (realMessages.any { it.optimistic }) realMessages.filterNot { it.optimistic } else realMessages
    val optimistic = buildList {
        currentMessages.forEach { if (it.optimistic) add(it) }
        storedMessages.forEach { if (it.optimistic) add(it) }
    }.let { if (it.size <= 1) it else it.associateBy(TimelineMessage::id).values.toList() }
    if (optimistic.isEmpty()) {
        // Real rows are already ordered by the caller; nothing local to reconcile.
        return OptimisticTimelineMerge(messages = real, pending = emptyList())
    }
    val optimisticById = optimistic.associateBy(TimelineMessage::id)
    val matched = HashSet<String>(optimistic.size)
    val reconciledReal = ArrayList<TimelineMessage>(real.size)
    for (realMessage in real) {
        val optimisticMessage = if (realMessage.author == MessageAuthor.User) {
            realMessage.clientMessageId?.let(optimisticById::get)
        } else {
            null
        }
        if (optimisticMessage != null) {
            matched += optimisticMessage.id
            reconciledReal += realMessage.inheritLocalAttachmentPreviews(listOf(optimisticMessage))
        } else {
            reconciledReal += realMessage
        }
    }
    val pending = optimistic.filter { it.id !in matched }
    if (pending.isEmpty()) {
        return OptimisticTimelineMerge(messages = reconciledReal, pending = emptyList())
    }
    return OptimisticTimelineMerge(
        messages = insertPendingMessages(reconciledReal, pending, orderingItems),
        pending = pending,
    )
}

/** Merges the usually one or two local rows into the already ordered real list. */
private fun insertPendingMessages(
    sortedReal: List<TimelineMessage>,
    pending: List<TimelineMessage>,
    orderingItems: List<TimelineOrderingItem>,
): List<TimelineMessage> {
    if (pending.isEmpty()) return sortedReal
    val comparator = timelineMessageComparator(orderingItems)
    val orderedPending = pending.sortedWith(comparator)
    val merged = ArrayList<TimelineMessage>(sortedReal.size + orderedPending.size)
    var pendingIndex = 0
    for (message in sortedReal) {
        while (pendingIndex < orderedPending.size &&
            comparator.compare(orderedPending[pendingIndex], message) < 0
        ) {
            merged += orderedPending[pendingIndex++]
        }
        merged += message
    }
    while (pendingIndex < orderedPending.size) merged += orderedPending[pendingIndex++]
    return merged
}

private fun TimelineMessage.inheritLocalAttachmentPreviews(
    previousMessages: List<TimelineMessage>,
): TimelineMessage {
    if (attachments.isEmpty()) return this
    val previousByFileId = previousMessages
        .flatMap(TimelineMessage::attachments)
        .associateBy(TimelineAttachment::fileId)
    if (previousByFileId.isEmpty()) return this
    return copy(
        attachments = attachments.map { attachment ->
            val previousPreview = previousByFileId[attachment.fileId]?.localPreviewUri
            if (attachment.localPreviewUri != null || previousPreview == null) {
                attachment
            } else {
                attachment.copy(localPreviewUri = previousPreview)
            }
        },
    )
}

internal fun TimelineMessage.matchesClientMessage(clientMessageId: String): Boolean =
    author == MessageAuthor.User && this.clientMessageId == clientMessageId

internal fun List<TimelineMessage>.hasPendingOptimisticSend(): Boolean =
    any { it.optimistic && it.status == "pending" }

/** A send this device saw fail. It exists only on this device, so the user may delete it. */
internal val TimelineMessage.isFailedLocalSend: Boolean
    get() = optimistic && author == MessageAuthor.User && status == "failed"
