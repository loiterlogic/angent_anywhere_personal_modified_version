package com.agentsanywhere.app.api

import java.math.BigDecimal
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class SearchApiTest {
    @Test
    fun parsesAllThreeResultGroups() {
        val results = JSONObject(
            """{"query":"deploy","sessions":[{"id":"s1","title":"Deploy plan","runtime":"codex",
                "runtimeId":"codex-1","status":"running","updatedSeq":42,"updatedAt":"2026-12-01T08:00:00Z",
                "connectorName":"MacBook"}],"messages":[{"sessionId":"s1","itemId":"m1","role":"assistant",
                "orderSeq":7,"updatedSeq":43,"sessionTitle":"Deploy plan","runtime":"codex","snippet":"run deploy.sh"}],
                "tasks":[{"id":"t1","title":"Deploy task","snippet":"prompt","state":"open","priority":"high",
                "updatedAt":"2026-12-01T09:00:00Z"}],"serverTime":"2026-12-01T10:00:00Z"}""",
        ).parseSearchResults()

        assertEquals("deploy", results.query)
        assertFalse(results.isEmpty)
        val session = results.sessions.single()
        assertEquals("s1", session.id)
        assertEquals("Deploy plan", session.title)
        assertEquals("codex-1", session.runtimeId)
        assertEquals(42L, session.updatedSeq)
        assertEquals("MacBook", session.connectorName)
        val message = results.messages.single()
        assertEquals("m1", message.itemId)
        assertEquals("run deploy.sh", message.snippet)
        assertEquals(7, message.orderSeq)
        val task = results.tasks.single()
        assertEquals("Deploy task", task.title)
        assertEquals("open", task.state)
        assertEquals("high", task.priority)
    }

    @Test
    fun missingGroupsAndFieldsUseEmptyDefaults() {
        val results = JSONObject("""{"query":"x"}""").parseSearchResults()
        assertTrue(results.isEmpty)
        assertTrue(results.sessions.isEmpty())
        assertTrue(results.messages.isEmpty())
        assertTrue(results.tasks.isEmpty())
        assertNull(JSONObject("""{"sessions":[{"id":"s1"}]}""").parseSearchResults().sessions.single().title)
    }

    @Test
    fun entriesWithoutIdsAreSkipped() {
        val results = JSONObject(
            """{"sessions":[{"title":"no id"},{"id":"s1"}],"messages":[{"snippet":"no session"}],
                "tasks":[{"title":"no id"}]}""",
        ).parseSearchResults()
        assertEquals(listOf("s1"), results.sessions.map { it.id })
        assertTrue(results.messages.isEmpty())
        assertTrue(results.tasks.isEmpty())
    }

    @Test
    fun searchPathEncodesQueryAndKeepsLimits() {
        assertEquals(
            "/search?q=a%20b%26c&limit=20&types=sessions%2Cmessages%2Ctasks",
            searchPath("  a b&c "),
        )
        assertEquals("/search?q=x&limit=5&types=tasks", searchPath("x", limit = 5, types = "tasks"))
    }
}

class UsageBudgetDtosTest {
    @Test
    fun parsesBudgetState() {
        val state = JSONObject(
            """{"budget":{"period":"week","limitCny":"100","thresholds":[80,100],"enabled":true,
                "updatedAt":"2026-12-01T08:00:00Z"},"spentCny":"62.5","percent":62.5,
                "periodKey":"2026-11-25","thresholdReached":0,"notify":false,"serverTime":"2026-12-01T10:00:00Z"}""",
        ).parseUsageBudgetState()

        assertTrue(state.hasBudget)
        val budget = state.budget!!
        assertEquals(UsageBudgetPeriod.Week, budget.period)
        assertEquals(BigDecimal("100"), budget.limitCny)
        assertEquals(listOf(80, 100), budget.thresholds)
        assertTrue(budget.enabled)
        assertEquals(BigDecimal("62.5"), state.spentCny)
        assertEquals(62.5, state.percent, 0.0)
        assertEquals("2026-11-25", state.periodKey)
        assertEquals(0, state.thresholdReached)
        assertFalse(state.reachedThreshold)
        assertEquals(0.625f, state.ratio, 0.0001f)
    }

    @Test
    fun missingBudgetParsesAsUnset() {
        val state = JSONObject("""{"budget":null,"spentCny":"0","percent":0,"notify":false}""").parseUsageBudgetState()
        assertFalse(state.hasBudget)
        assertFalse(state.reachedThreshold)
        assertEquals(0f, state.ratio, 0.0f)
    }

    @Test
    fun ratioStaysWithinZeroAndOne() {
        val over = JSONObject(
            """{"budget":{"period":"month","limitCny":"10","thresholds":[100],"enabled":true},
                "spentCny":"20","percent":200,"thresholdReached":100}""",
        ).parseUsageBudgetState()
        assertEquals(1f, over.ratio, 0.0f)
        assertTrue(over.reachedThreshold)
        val negative = JSONObject("""{"budget":null,"percent":-5}""").parseUsageBudgetState()
        assertEquals(0f, negative.ratio, 0.0f)
    }

    @Test
    fun budgetSerializesToThePutPayload() {
        val json = UsageBudget(UsageBudgetPeriod.Day, BigDecimal("12.50"), listOf(50, 80), enabled = false).toJson()
        assertEquals("day", json.getString("period"))
        assertEquals(12.5, json.getDouble("limitCny"), 0.0)
        assertEquals(listOf(50, 80), json.getJSONArray("thresholds").let { array ->
            List(array.length()) { array.getInt(it) }
        })
        assertFalse(json.getBoolean("enabled"))
        assertEquals(4, json.length())
    }

    @Test
    fun limitValidationMatchesTheServerRange() {
        assertEquals(BigDecimal("12.5"), parseUsageBudgetLimit(" ¥12.5 "))
        assertEquals(BigDecimal("1.99"), parseUsageBudgetLimit("1,99"))
        assertNull(parseUsageBudgetLimit(""))
        assertNull(parseUsageBudgetLimit("0"))
        assertNull(parseUsageBudgetLimit("-3"))
        assertNull(parseUsageBudgetLimit("abc"))
        assertNull(parseUsageBudgetLimit("1000000000.01"))
        assertEquals(BigDecimal("1000000000"), parseUsageBudgetLimit("1000000000"))
    }

    @Test
    fun thresholdsParseWholePercentagesAndRejectBadInput() {
        assertEquals(listOf(30, 80, 100), parseUsageBudgetThresholds("100, 80 30"))
        assertEquals(listOf(80, 100), parseUsageBudgetThresholds("80，100"))
        assertNull(parseUsageBudgetThresholds(""))
        assertNull(parseUsageBudgetThresholds("80, abc"))
        assertNull(parseUsageBudgetThresholds("0"))
        assertNull(parseUsageBudgetThresholds("1001"))
        assertNull(parseUsageBudgetThresholds("80.5"))
        assertNull(parseUsageBudgetThresholds((1..11).joinToString(",")))
    }
}
