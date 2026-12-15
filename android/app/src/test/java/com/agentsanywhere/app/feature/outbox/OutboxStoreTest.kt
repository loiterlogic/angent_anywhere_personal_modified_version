package com.agentsanywhere.app.feature.outbox

import android.content.Context
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import java.util.UUID

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [28], manifest = Config.NONE)
class OutboxStoreTest {
    private lateinit var context: Context
    private val databaseName = "outbox-store-test-${UUID.randomUUID()}.db"
    private var now = 1_000L
    private var idSequence = 0

    @Before
    fun setUp() {
        context = RuntimeEnvironment.getApplication()
        context.deleteDatabase(databaseName)
    }

    @After
    fun tearDown() {
        context.deleteDatabase(databaseName)
    }

    private fun store() = OutboxStore(
        context = context,
        name = databaseName,
        now = { now },
        idFactory = { "action-${++idSequence}" },
    )

    private fun payload(content: String = "hello") =
        OutboxPayloads.message(content, "client-1", "send", null, emptyList())

    @Test
    fun enqueueDeduplicatesByScopeAndIdempotencyKey() {
        val store = store()
        try {
            val first = store.enqueue("account-a", "session-1", OutboxKind.Message, "client-1", payload())
            val duplicate = store.enqueue("account-a", "session-1", OutboxKind.Message, "client-1", payload("different"))
            val otherScope = store.enqueue("account-b", "session-1", OutboxKind.Message, "client-1", payload())
            assertNotNull(first)
            assertEquals(first!!.id, duplicate!!.id)
            assertEquals("hello", org.json.JSONObject(duplicate.payload).getString("content"))
            assertFalse(first.id == otherScope!!.id)
            assertEquals(1, store.counts("account-a").pending)
            assertEquals(1, store.counts("account-b").pending)
        } finally {
            store.close()
        }
    }

    @Test
    fun claimLeasePreventsDoubleDispatchAndRecoversAfterExpiry() {
        val store = store()
        try {
            store.enqueue("account-a", "session-1", OutboxKind.Message, "client-1", payload(), createdAt = 1_000L)
            val first = store.claimDue("account-a", now = 1_000L, leaseMillis = 100L, limit = 2)
            assertEquals(1, first.size)
            assertEquals(1_100L, first.single().leaseUntil)
            assertTrue(store.claimDue("account-a", now = 1_050L, leaseMillis = 100L).isEmpty())
            val recovered = store.claimDue("account-a", now = 1_200L, leaseMillis = 100L)
            assertEquals(1, recovered.size)
            store.complete(recovered.single().id)
            assertTrue(store.pending("account-a").isEmpty())
            assertEquals(0, store.counts("account-a").pending)
        } finally {
            store.close()
        }
    }

    @Test
    fun retryBackoffAndPermanentFailure() {
        val store = store()
        try {
            val action = store.enqueue("account-a", "session-1", OutboxKind.Message, "client-1", payload(), createdAt = 0L)!!
            store.fail(action.id, retryable = true, error = "offline", at = 1_000L)
            var pending = store.pending("account-a").single()
            assertEquals(1, pending.attempts)
            assertEquals(3_000L, pending.nextAttemptAt)
            assertTrue(store.claimDue("account-a", now = 2_999L).isEmpty())

            store.fail(action.id, retryable = true, error = "offline", at = 3_000L)
            pending = store.pending("account-a").single()
            assertEquals(2, pending.attempts)
            assertEquals(7_000L, pending.nextAttemptAt)

            store.fail(action.id, retryable = false, error = "rejected", at = 7_000L)
            assertTrue(store.pending("account-a").isEmpty())
            assertEquals(OutboxCounts(pending = 0, failed = 1), store.counts("account-a"))
            assertEquals("rejected", store.find("account-a", OutboxKind.Message, "client-1")?.lastError)
        } finally {
            store.close()
        }
    }

    @Test
    fun revokeSessionDeletesPendingAndRejectsLateEnqueueAcrossRestart() {
        val store = store()
        try {
            store.enqueue("account-a", "revoked", OutboxKind.Message, "client-1", payload())
            store.enqueue("account-a", "kept", OutboxKind.Message, "client-2", payload())
            store.revokeSession("account-a", "revoked")
            assertTrue(store.isRevoked("account-a", "revoked"))
            assertEquals(listOf("kept"), store.pending("account-a").map(OutboxAction::sessionId))
            assertNull(store.enqueue("account-a", "revoked", OutboxKind.NoticeResponse, "notice:1:2", payload()))
            assertEquals(1, store.pending("account-a").size)
        } finally {
            store.close()
        }
        val reopened = store()
        try {
            assertTrue(reopened.isRevoked("account-a", "revoked"))
            assertNull(reopened.enqueue("account-a", "revoked", OutboxKind.Message, "client-2", payload()))
        } finally {
            reopened.close()
        }
    }

    @Test
    fun clearScopeIsIsolatedAndPendingRowsSurviveReopen() {
        val store = store()
        try {
            store.enqueue("account-a", "session-a", OutboxKind.Message, "client-a", payload())
            store.enqueue("account-b", "session-b", OutboxKind.Message, "client-b", payload())
        } finally {
            store.close()
        }
        val reopened = store()
        try {
            assertEquals(1, reopened.pending("account-a").size)
            assertEquals(1, reopened.pending("account-b").size)
            reopened.clearScope("account-a")
            assertTrue(reopened.pending("account-a").isEmpty())
            assertEquals(1, reopened.pending("account-b").size)
        } finally {
            reopened.close()
        }
    }
}
