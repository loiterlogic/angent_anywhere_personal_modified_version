package com.agentary.app.feature.sessiondetail

import com.agentary.app.api.RemoteTimelineItem
import com.agentary.app.api.SessionsApi
import com.agentary.app.feature.sessions.SessionLabels
import com.agentary.app.feature.sessions.toAgentSession
import org.json.JSONArray
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

/**
 * P4 display contract tests: shared tool envelope for the three runtimes,
 * thinking default-collapsed projection, in-place plan updates, notice
 * `context` readers, usage parsing/countdown/levels and the Agy form golden
 * round trip (`contracts/v3/fixtures/agy-form-notice-golden.json`).
 */
class SessionDisplayContractTest {
    private fun item(
        id: String,
        orderSeq: Int,
        type: String,
        content: JSONObject,
        status: String = "done",
        role: String? = "assistant",
        revision: Int = 1,
        updatedSeq: Int = orderSeq,
        source: JSONObject = JSONObject(),
    ) = RemoteTimelineItem(
        id = id,
        sessionId = "session-1",
        type = type,
        status = status,
        role = role,
        text = content.optString("text"),
        content = content,
        source = source,
        orderSeq = orderSeq,
        revision = revision,
        updatedSeq = updatedSeq,
        createdAt = "2026-01-01T00:00:00Z",
        updatedAt = null,
        contentHash = "",
    )

    private fun project(vararg items: RemoteTimelineItem): List<TimelineMessage> =
        mergeRemoteTimelineItems(emptyList(), emptyList(), items.toList(), replace = true).messages

    // --- tool envelope ------------------------------------------------------

    @Test
    fun commandToolFromEachRuntimeUsesTheSameEnvelope() {
        // Claude Bash, Codex commandExecution and Agy execute all land on the
        // shared `content.kind = "command"` shape.
        val fixtures = listOf(
            JSONObject()
                .put("kind", "command").put("name", "Bash").put("toolKind", "Bash")
                .put("command", "npm test").put("target", "npm test")
                .put("input", JSONObject().put("command", "npm test"))
                .put("output", "ok\n").put("exitCode", 0).put("status", "done"),
            JSONObject()
                .put("kind", "command").put("name", "commandExecution").put("toolKind", "execute")
                .put("command", JSONObject().put("command", listOf("npm", "test")))
                .put("target", "npm test")
                .put("output", "ok\n").put("exitCode", 0).put("status", "done"),
            JSONObject()
                .put("kind", "command").put("name", "run_command").put("toolKind", "execute")
                .put("command", "npm test").put("target", "npm test")
                .put("output", "ok\n").put("exitCode", 0).put("status", "done"),
        )
        fixtures.forEachIndexed { index, content ->
            val message = project(item("t$index", 1, "tool", content)).single()
            assertEquals("fixture $index kind", TimelineMessageKind.Command, message.kind)
            assertEquals("fixture $index command", "npm test", message.command)
            assertTrue("fixture $index output", message.output.contains("ok"))
            assertEquals("fixture $index status", "done", message.status)
        }
    }

    @Test
    fun nonzeroExitCodeMarksCommandFailed() {
        val content = JSONObject()
            .put("kind", "command").put("command", "false").put("output", "boom")
            .put("exitCode", 2).put("status", "done")
        val message = project(item("t", 1, "tool", content)).single()
        assertEquals("failed", message.status)
        assertTrue(message.output.contains("exit code 2"))
    }

    @Test
    fun fileChangeToolCarriesDiffAndPaths() {
        val content = JSONObject()
            .put("kind", "file_change")
            .put(
                "changes",
                JSONArray().put(
                    JSONObject().put("path", "src/a.kt").put("kind", "update")
                        .put("diff", "@@ -1 +1 @@\n-old\n+new\n"),
                ),
            )
        val message = project(item("f1", 1, "tool", content)).single()
        assertEquals(TimelineMessageKind.FileChange, message.kind)
        assertEquals("src/a.kt", message.fileChanges.single().path)
        assertEquals("modify", message.fileChanges.single().action)
        assertTrue(message.fileChanges.single().diff.contains("+new"))
    }

    @Test
    fun acpToolKindStaysInToolKindWhileContentKindIsNormalized() {
        val content = JSONObject()
            .put("kind", "tool").put("toolKind", "read").put("name", "read_file")
            .put("target", "/tmp/x").put("status", "done")
        val message = project(item("t1", 1, "tool", content)).single()
        assertEquals(TimelineMessageKind.ToolCall, message.kind)
        assertEquals("tool", message.contentKind)
        assertEquals("read_file", message.title)
        assertEquals("/tmp/x", message.subtitle)
    }

    // --- thinking -----------------------------------------------------------

    @Test
    fun thinkingAndReasoningProjectToReasoningWithTextIntact() {
        val thinking = project(
            item("th", 1, "message", JSONObject().put("kind", "thinking").put("text", "step one"), status = "running"),
        ).single()
        assertEquals(TimelineMessageKind.Reasoning, thinking.kind)
        assertEquals("step one", thinking.text)
        assertEquals(listOf("step one"), thinking.reasoningSegments)
        assertTrue(thinking.title.startsWith("Thinking"))

        val reasoning = project(
            item(
                "rs", 2, "message",
                JSONObject().put("kind", "reasoning")
                    .put("summaries", JSONArray().put(JSONObject().put("text", "first")).put(JSONObject().put("text", "second")))
                    .put("rawText", "first\nsecond"),
                status = "done",
            ),
        ).single()
        assertEquals(TimelineMessageKind.Reasoning, reasoning.kind)
        assertEquals(listOf("first", "second"), reasoning.reasoningSegments)
        assertEquals("first\n\nsecond", reasoning.text)
    }

    // --- plan ---------------------------------------------------------------

    @Test
    fun planItemProjectsStepsAndUpdatesInPlace() {
        val first = item(
            "plan_abc", 3, "system",
            JSONObject()
                .put("kind", "plan").put("planId", "plan")
                .put(
                    "steps",
                    JSONArray()
                        .put(JSONObject().put("id", "s1").put("title", "Read code").put("status", "completed"))
                        .put(JSONObject().put("id", "s2").put("title", "Write fix").put("status", "in_progress"))
                        .put(JSONObject().put("id", "s3").put("title", "Test").put("status", "pending")),
                ),
            status = "running",
        )
        val firstProjection = mergeRemoteTimelineItems(emptyList(), emptyList(), listOf(first), replace = true)
        val plan = firstProjection.messages.single()
        assertEquals(TimelineMessageKind.Plan, plan.kind)
        assertEquals("plan", plan.planId)
        assertEquals(listOf("completed", "in_progress", "pending"), plan.planSteps.map { it.status })
        assertEquals("Plan 1/3", plan.title)

        // Same item id, new revision/status: replaces the row, no duplicate.
        val second = item(
            "plan_abc", 3, "system",
            JSONObject()
                .put("kind", "plan").put("planId", "plan")
                .put(
                    "steps",
                    JSONArray()
                        .put(JSONObject().put("id", "s1").put("title", "Read code").put("status", "completed"))
                        .put(JSONObject().put("id", "s2").put("title", "Write fix").put("status", "completed"))
                        .put(JSONObject().put("id", "s3").put("title", "Test").put("status", "in_progress")),
                ),
            status = "running", revision = 2, updatedSeq = 4,
        )
        val secondProjection = mergeRemoteTimelineItems(
            firstProjection.orderingItems, firstProjection.messages, listOf(second), replace = false,
        )
        assertEquals(1, secondProjection.messages.size)
        assertEquals("plan_abc", secondProjection.messages.single().id)
        assertEquals("Plan 2/3", secondProjection.messages.single().title)
        assertEquals("in_progress", secondProjection.messages.single().planSteps.last().status)
        assertEquals(4, secondProjection.messages.single().updatedSeq)
    }

    @Test
    fun planStatusAliasesNormalize() {
        val plan = project(
            item(
                "p", 1, "system",
                JSONObject().put("kind", "plan").put("planId", "plan")
                    .put(
                        "steps",
                        JSONArray()
                            .put(JSONObject().put("id", "a").put("title", "A").put("status", "done"))
                            .put(JSONObject().put("id", "b").put("title", "B").put("status", "running"))
                            .put(JSONObject().put("id", "c").put("title", "C").put("status", "weird")),
                    ),
            ),
        ).single()
        assertEquals(listOf("completed", "in_progress", "pending"), plan.planSteps.map { it.status })
    }

    // --- notices ------------------------------------------------------------

    private fun notice(json: JSONObject): RuntimeNotice {
        val parsed = SessionsApi().parseRuntimeNotices(
            JSONObject().put("notices", JSONArray().put(json)).put("serverTime", "2026-01-01T00:00:00Z"),
        ).notices.single()
        return mergeRuntimeNotices(emptyList(), listOf(parsed), replace = true).single()
    }

    @Test
    fun approvalNoticeExposesCodexFieldsAndLegacyFallback() {
        val approval = notice(
            JSONObject()
                .put("noticeId", "n1").put("type", "interaction").put("sessionId", "s1")
                .put("title", "Run command").put("status", "open").put("interactionType", "approval")
                .put("responseRequired", true).put("revision", 1)
                .put(
                    "context",
                    JSONObject()
                        .put("kind", "command")
                        .put("command", "git status").put("args", JSONArray().put("status").put("--short"))
                        .put("cwd", "/repo").put("reason", "inspect tree")
                        .put("securityWarning", JSONObject().put("title", "Warn").put("message", "writes files"))
                        .put(
                            "diffSummary",
                            JSONObject().put("filesChanged", 1).put("additions", 3).put("deletions", 1)
                                .put(
                                    "files",
                                    JSONArray().put(
                                        JSONObject().put("path", "a.kt").put("kind", "update")
                                            .put("additions", 3).put("deletions", 1),
                                    ),
                                ),
                        )
                        .put("diff", "@@ -1 +1 @@\n-a\n+b\n"),
                ),
        )
        assertEquals("approval", approval.resolvedKind())
        assertEquals("git status", approval.approvalCommand())
        assertEquals(listOf("status", "--short"), approval.approvalArgs())
        assertEquals("/repo", approval.approvalCwd())
        assertEquals("inspect tree", approval.approvalReason())
        assertEquals("Warn — writes files", approval.securityWarningText())
        val summary = approval.approvalDiffSummary()!!
        assertEquals(1, summary.filesChanged)
        assertEquals(3, summary.additions)
        assertEquals("a.kt", summary.files.single().path)
        assertTrue(approval.approvalDiff()!!.contains("+b"))

        // Historical row without top-level kind: interactionType still wins.
        val legacy = notice(
            JSONObject()
                .put("noticeId", "n2").put("type", "interaction").put("sessionId", "s1")
                .put("title", "Approve").put("status", "open").put("interactionType", "approval")
                .put("context", JSONObject().put("kind", "command")),
        )
        assertEquals("approval", legacy.resolvedKind())
    }

    @Test
    fun usageLimitNoticeParsesResetsAtAndCountdown() {
        val quota = notice(
            JSONObject()
                .put("noticeId", "q1").put("type", "notification").put("sessionId", "s1")
                .put("title", "Claude 用量已达上限").put("status", "open").put("severity", "error")
                .put("kind", "usage_limit")
                .put(
                    "context",
                    JSONObject().put("kind", "usage_limit").put("message", "limit reached")
                        .put("resetsAt", "2026-01-01T05:00:00.000Z"),
                ),
        )
        assertEquals("usage_limit", quota.resolvedKind())
        val resetsAt = quota.resetsAtMillis()!!
        assertEquals(1_767_243_600_000L, resetsAt)
        assertEquals(5 * 3_600_000L, countdownRemainingMillis(resetsAt, resetsAt - 5 * 3_600_000L, 0L))
        // Monotonic elapsed time keeps the remaining value stable across wall-clock jumps.
        assertEquals(3_600_000L, countdownRemainingMillis(resetsAt, resetsAt - 3_600_000L, 0L))
        assertEquals("2d 3h", formatResetCountdown((2 * 24 + 3) * 3_600_000L))
        assertEquals("3h 5m", formatResetCountdown((3 * 60 + 5) * 60_000L))
        assertEquals("5m 3s", formatResetCountdown((5 * 60 + 3) * 1000L))
        assertEquals("3s", formatResetCountdown(2_100L))
        assertEquals("0s", formatResetCountdown(-50L))
        // No resetsAt -> null (card shows the message only).
        assertNull(parseResetsAtMillis(null))
        assertEquals(resetsAt, parseResetsAtMillis(resetsAt / 1000L))
    }

    @Test
    fun compactAuthAndRetryNoticesExposeContextFields() {
        val compact = notice(
            JSONObject()
                .put("noticeId", "c1").put("type", "notification").put("sessionId", "s1")
                .put("title", "compact").put("status", "open").put("kind", "compact")
                .put("context", JSONObject().put("kind", "compact").put("state", "started")),
        )
        assertEquals("compact", compact.resolvedKind())
        assertEquals("started", compact.compactState())

        val auth = notice(
            JSONObject()
                .put("noticeId", "a1").put("type", "notification").put("sessionId", "s1")
                .put("title", "Claude 需要重新登录或检查凭据").put("status", "open").put("kind", "auth_error")
                .put("context", JSONObject().put("kind", "auth_error").put("code", "auth_required")),
        )
        assertEquals("auth_error", auth.resolvedKind())
        assertEquals("auth_required", auth.contextCode())

        val retry = notice(
            JSONObject()
                .put("noticeId", "r1").put("type", "notification").put("sessionId", "s1")
                .put("title", "Retry").put("status", "open").put("kind", "retry")
                .put("context", JSONObject().put("kind", "retry").put("attempt", 2).put("maxRetries", 5)),
        )
        assertEquals("retry", retry.resolvedKind())
        assertEquals(2 to 5, retry.retryAttempt())

        // Notification with only legacy metadata.kind still resolves.
        val legacyNotice = notice(
            JSONObject()
                .put("noticeId", "l1").put("type", "notification").put("sessionId", "s1")
                .put("title", "x").put("status", "open")
                .put("metadata", JSONObject().put("kind", "compact"))
                .put("context", JSONObject()),
        )
        assertEquals("compact", legacyNotice.resolvedKind())
    }

    // --- usage --------------------------------------------------------------

    @Test
    fun usageResponseParsesSnapshotAndMissingWindow() {
        val response = SessionsApi().parseRuntimeUsage(
            JSONObject()
                .put("sessionId", "s1")
                .put("serverTime", "2026-01-01T00:00:00Z")
                .put(
                    "usage",
                    JSONObject()
                        .put("inputTokens", 1000).put("cacheCreationInputTokens", 20)
                        .put("cacheReadInputTokens", 3000).put("outputTokens", 400)
                        .put("contextTokens", 45200).put("contextWindow", 200000)
                        .put("model", "claude-sonnet-5-6").put("updatedAt", "2026-01-01T00:00:00Z"),
                ),
        )
        val snapshot = response.usage!!.toSessionUsageSnapshot(response.serverTime)
        assertEquals(45200L, snapshot.contextTokens)
        assertEquals(200000L, snapshot.contextWindow)
        assertEquals("claude-sonnet-5-6", snapshot.model)
        assertEquals(0.226f, snapshot.fraction!!, 0.001f)
        assertEquals(23, contextUsagePercent(snapshot.fraction!!))

        // usage:null (never reported) stays null.
        val empty = SessionsApi().parseRuntimeUsage(
            JSONObject().put("sessionId", "s1").put("usage", JSONObject.NULL).put("serverTime", "t"),
        )
        assertNull(empty.usage)

        // contextWindow absent -> fraction null, tokens still shown.
        val noWindow = SessionsApi().parseRuntimeUsage(
            JSONObject().put("sessionId", "s1").put(
                "usage", JSONObject().put("contextTokens", 850).put("contextWindow", JSONObject.NULL),
            ),
        ).usage!!.toSessionUsageSnapshot("t")
        assertNull(noWindow.fraction)
        assertTrue(noWindow.hasContext)
        assertEquals("850", formatContextTokens(850))
        assertEquals("45.2k", formatContextTokens(45200))
        assertEquals("1.2M", formatContextTokens(1_200_000))
        assertEquals(0, contextUsagePercent(0f))
        assertEquals(100, contextUsagePercent(1.5f))
    }

    @Test
    fun contextUsageLevelThresholds() {
        assertEquals(ContextUsageLevel.Normal, contextUsageLevel(0f))
        assertEquals(ContextUsageLevel.Normal, contextUsageLevel(0.59f))
        assertEquals(ContextUsageLevel.Warning, contextUsageLevel(0.60f))
        assertEquals(ContextUsageLevel.Warning, contextUsageLevel(0.85f))
        assertEquals(ContextUsageLevel.Danger, contextUsageLevel(0.86f))
        assertEquals(ContextUsageLevel.Danger, contextUsageLevel(1f))
    }

    @Test
    fun usageRealtimeEventReducesIntoState() {
        val event = SessionsApi().parseSessionEvent(
            JSONObject()
                .put("protocolVersion", "1.0").put("eventId", "e1").put("sequence", 7).put("cursor", "seq:7")
                .put("type", "runtime.usage.updated").put("sessionId", "session-1")
                .put("emittedAt", "2026-01-01T00:00:05Z")
                .put(
                    "payload",
                    JSONObject()
                        .put("sessionId", "session-1")
                        .put("updatedAt", "2026-01-01T00:00:05Z")
                        .put(
                            "usage",
                            JSONObject().put("contextTokens", 90000).put("contextWindow", 200000)
                                .put("model", "claude-sonnet-5-6"),
                        ),
                ),
        )
        assertEquals(90000L, event.payload.usage!!.contextTokens)
        assertEquals("2026-01-01T00:00:05Z", event.payload.updatedAt)
        val labels = SessionLabels { id, _ -> id.toString() }
        val state = reduceRealtimeEvents(
            labels,
            SessionDetailState(
                meta = SessionMeta(
                    session = SessionsApi().parseSession(
                        JSONObject().put("id", "session-1").put("connectorId", "c").put("runtime", "claude"),
                    ).toAgentSession(labels, emptyMap()),
                ),
                initialized = true,
            ),
            listOf(event),
            emptyList(),
        )
        assertEquals(90000L, state.usage!!.contextTokens)
        assertEquals(200000L, state.usage!!.contextWindow)
        assertEquals("claude-sonnet-5-6", state.usage!!.model)
        assertEquals("2026-01-01T00:00:05Z", state.usage!!.updatedAt)
    }

    // --- form golden round trip --------------------------------------------

    private fun golden(): JSONObject {
        val candidates = listOf(
            java.io.File("contracts/v3/fixtures/agy-form-notice-golden.json"),
            java.io.File("../contracts/v3/fixtures/agy-form-notice-golden.json"),
            java.io.File("../../contracts/v3/fixtures/agy-form-notice-golden.json"),
        )
        val file = candidates.firstOrNull { it.isFile }
            ?: error("missing contracts/v3/fixtures/agy-form-notice-golden.json from ${java.io.File(".").absolutePath}")
        return JSONObject(file.readText())
    }

    private fun draft(json: JSONObject): RuntimeInputRequestDraft = RuntimeInputRequestDraft(
        optionIds = json.optJSONArray("optionIds")?.let { array ->
            (0 until array.length()).map { array.getString(it) }
        }.orEmpty(),
        customText = json.optString("customText"),
        useCustom = json.optBoolean("useCustom", false),
    )

    @Test
    fun agyFormNoticeGoldenRoundTripMatchesConnectorRespond() {
        val fixture = golden()
        val noticeJson = fixture.getJSONObject("notice")
        val parsed = SessionsApi().parseRuntimeNotices(
            JSONObject().put("notices", JSONArray().put(noticeJson)),
        ).notices.single()
        val notice = mergeRuntimeNotices(emptyList(), listOf(parsed), replace = true).single()
        assertEquals("form", notice.resolvedKind())
        assertEquals("form", notice.context["kind"])

        val form = notice.inputRequestForm()
        assertNotNull("inputRequestForm must parse the Agy form notice", form)
        form!!
        assertEquals(listOf("q1", "q2", "q3"), form.questions.map { it.id })
        assertEquals(listOf(true, false, true), form.questions.map { it.required })
        assertEquals(listOf(false, false, true), form.questions.map { it.multiple })
        assertEquals(listOf(false, true, false), form.questions.map { it.allowCustom })
        assertEquals(listOf("red", "blue"), form.questions[0].options.map { it.label })
        assertTrue(form.questions[1].options.isEmpty())
        assertEquals(listOf("ui", "api", "docs"), form.questions[2].options.map { it.label })

        val draftsJson = fixture.getJSONObject("androidDrafts")
        val drafts = form.questions.associate { question ->
            question.id to draft(draftsJson.getJSONObject(question.id))
        }
        assertTrue(form.isComplete(drafts))
        // Required multiple-choice question missing -> incomplete.
        assertFalse(
            form.isComplete(
                drafts + ("q3" to RuntimeInputRequestDraft()),
            ),
        )
        // Single-choice question with two picks -> incomplete.
        assertFalse(
            form.isComplete(
                drafts + ("q1" to RuntimeInputRequestDraft(optionIds = listOf("o1", "o2"))),
            ),
        )

        val payload = JSONObject(form.buildPayload(drafts).toJsonCompatible())
        val expectedPayload = fixture.getJSONObject("expectedPayload")
        assertEquals(
            expectedPayload.getJSONObject("answers").getJSONObject("q1").getJSONArray("optionIds").toString(),
            payload.getJSONObject("answers").getJSONObject("q1").getJSONArray("optionIds").toString(),
        )
        assertEquals(
            expectedPayload.getJSONObject("answers").getJSONObject("q2").getString("customText"),
            payload.getJSONObject("answers").getJSONObject("q2").getString("customText"),
        )
        assertEquals(
            expectedPayload.getJSONObject("answers").getJSONObject("q3").getJSONArray("optionIds").toString(),
            payload.getJSONObject("answers").getJSONObject("q3").getJSONArray("optionIds").toString(),
        )
        // The expectedResult in the fixture is what the Connector's
        // `question_result_for` decodes from this exact payload (asserted by
        // `form_elicitation_question_form_is_recognized` on the Rust side).
        assertEquals(
            JSONObject(fixture.getJSONObject("expectedResult").toString()).getJSONObject("content").getString("color"),
            "blue",
        )
    }

    private fun Map<String, Any?>.toJsonCompatible(): Map<String, Any?> = entries.associate { (key, value) ->
        key to when (value) {
            is Map<*, *> -> value.entries.associate { (k, v) -> k.toString() to (v as? Map<*, *>)?.entries?.associate { it.key.toString() to it.value } }
            else -> value
        }
    }
}
