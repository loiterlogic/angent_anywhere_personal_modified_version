package com.agentary.app.feature.sessiondetail

import com.agentary.app.api.RemoteTimelineItem
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SessionTimelineProjectionFastPathTest {
    private fun item(
        id: String,
        orderSeq: Int,
        revision: Int = 1,
        updatedSeq: Int = orderSeq,
        type: String = "message",
        role: String = "assistant",
        text: String = "text-$id",
        status: String = "done",
        content: JSONObject = JSONObject(),
        source: JSONObject = JSONObject(),
        contentHash: String = "",
    ) = RemoteTimelineItem(
        id = id,
        sessionId = "session-1",
        type = type,
        status = status,
        role = role,
        text = text,
        content = content,
        source = source,
        orderSeq = orderSeq,
        revision = revision,
        updatedSeq = updatedSeq,
        createdAt = "",
        updatedAt = null,
        contentHash = contentHash,
    )

    @Test
    fun newSingleItemInsertsAtSortedPosition() {
        val a = item("a", 1)
        val c = item("c", 3)
        val first = mergeRemoteTimelineItems(emptyList(), emptyList(), listOf(a, c), replace = true)
        val next = mergeRemoteTimelineItems(first.orderingItems, first.messages, listOf(item("b", 2)), replace = false)

        assertEquals(listOf("a", "b", "c"), next.messages.map { it.id })
        assertEquals(listOf("a", "b", "c"), next.orderingItems.sortedBy { it.orderSeq }.map { it.id })
    }

    @Test
    fun singleItemUpdateReplacesRowInPlace() {
        val first = mergeRemoteTimelineItems(
            emptyList(),
            emptyList(),
            listOf(item("a", 1), item("b", 2)),
            replace = true,
        )
        val next = mergeRemoteTimelineItems(
            first.orderingItems,
            first.messages,
            listOf(item("a", 1, revision = 2, updatedSeq = 5, text = "updated")),
            replace = false,
        )

        assertEquals(listOf("a", "b"), next.messages.map { it.id })
        assertEquals("updated", next.messages.first().text)
        assertEquals(5, next.messages.first().updatedSeq)
        assertEquals(2, next.orderingItems.first { it.id == "a" }.revision)
        assertEquals(listOf("a", "b"), next.orderingItems.map { it.id })
    }

    @Test
    fun singleToolItemUpdateUsesTheFastPath() {
        val command = JSONObject().put("kind", "command").put("command", "ls")
        val first = mergeRemoteTimelineItems(
            emptyList(),
            emptyList(),
            listOf(item("t1", 1, type = "tool", content = command, status = "running")),
            replace = true,
        )
        val next = mergeRemoteTimelineItems(
            first.orderingItems,
            first.messages,
            listOf(item("t1", 1, type = "tool", content = command.put("output", "file.txt"), status = "done", revision = 2, updatedSeq = 4)),
            replace = false,
        )

        assertEquals(listOf("t1"), next.messages.map { it.id })
        assertEquals("done", next.messages.single().status)
        assertEquals("file.txt", next.messages.single().output)
    }

    @Test
    fun newItemWithMissingOrderSeqGetsTheNextSequence() {
        val first = mergeRemoteTimelineItems(
            emptyList(),
            emptyList(),
            listOf(item("a", 1), item("b", 2)),
            replace = true,
        )
        val next = mergeRemoteTimelineItems(
            first.orderingItems,
            first.messages,
            listOf(item("c", orderSeq = -1)),
            replace = false,
        )
        assertEquals(3, next.orderingItems.first { it.id == "c" }.orderSeq)
        assertEquals(listOf("a", "b", "c"), next.messages.map { it.id })
    }

    @Test
    fun completedDshAssistantDuplicateTakesTheFullReconciliationPath() {
        val dsh = JSONObject().put("runtime", "dsh")
        val activity = item(
            "d1", 1, contentHash = "hash-1",
            source = JSONObject(dsh.toString()).put("itemType", "assistant_activity"),
        )
        val completed = item(
            "d2", 2, revision = 2, updatedSeq = 2, contentHash = "hash-1",
            source = JSONObject(dsh.toString()).put("itemType", "message"),
        )
        val first = mergeRemoteTimelineItems(emptyList(), emptyList(), listOf(activity), replace = true)
        val next = mergeRemoteTimelineItems(first.orderingItems, first.messages, listOf(completed), replace = false)

        assertEquals(listOf("d2"), next.messages.map { it.id })
    }

    @Test
    fun optimisticRowsMergeIntoAlreadyOrderedRealRows() {
        val r1 = TimelineMessage(id = "r1", author = MessageAuthor.Agent, text = "one", orderSeq = 1, updatedSeq = 1)
        val r2 = TimelineMessage(id = "r2", author = MessageAuthor.Agent, text = "two", orderSeq = 3, updatedSeq = 3)
        val optimistic = TimelineMessage(
            id = "opt-1", author = MessageAuthor.User, text = "mine",
            orderSeq = 2, updatedSeq = 2, clientMessageId = "opt-1", optimistic = true,
        )
        val merged = mergeOptimisticTimelineMessages(listOf(r1, r2), listOf(optimistic), emptyList(), emptyList())

        assertEquals(listOf("r1", "opt-1", "r2"), merged.messages.map { it.id })
        assertEquals(listOf("opt-1"), merged.pending.map { it.id })

        val accepted = TimelineMessage(
            id = "srv-1", sourceItemId = "srv-1", author = MessageAuthor.User, text = "mine",
            orderSeq = 2, updatedSeq = 2, clientMessageId = "opt-1",
        )
        val confirmed = mergeOptimisticTimelineMessages(
            listOf(r1, accepted, r2),
            listOf(optimistic),
            emptyList(),
            emptyList(),
        )
        assertTrue(confirmed.pending.isEmpty())
        assertEquals(listOf("r1", "srv-1", "r2"), confirmed.messages.map { it.id })
    }
}
