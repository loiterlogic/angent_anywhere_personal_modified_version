package com.agentary.app.feature.outbox

import kotlinx.coroutines.Dispatchers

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
    fun enqueueDeduplicatesByScopeAndIdempotencyKey() = runOutboxTest {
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
    fun claimLeasePreventsDoubleDispatchAndRecoversAfterExpiry() = runOutboxTest {
        val store = store()
        try {
            store.enqueue("account-a", "session-1", OutboxKind.Message, "client-1", payload(), createdAt = 1_000L)
            val first = store.claimDue("account-a", now = 1_000L, leaseMillis = 100L, limit = 2)
            assertEquals(1, first.size)
            assertEquals(1_100L, first.single().leaseUntil)
            assertTrue(store.claimDue("account-a", now = 1_050L, leaseMillis = 100L).isEmpty())
            val recovered = store.claimDue("account-a", now = 1_200L, leaseMillis = 100L)
            assertEquals(1, recovered.size)
            store.complete(recovered.single().id, recovered.single().leaseToken!!)
            assertTrue(store.pending("account-a").isEmpty())
            assertEquals(0, store.counts("account-a").pending)
        } finally {
            store.close()
        }
    }

    @Test
    fun retryBackoffAndPermanentFailure() = runOutboxTest {
        val store = store()
        try {
            store.enqueue("account-a", "session-1", OutboxKind.Message, "client-1", payload(), createdAt = 0L)
            val first = store.claimDue("account-a", now = 0L).single()
            store.fail(first.id, first.leaseToken!!, retryable = true, error = "offline", at = 1_000L)
            var pending = store.pending("account-a").single()
            assertEquals(1, pending.attempts)
            assertEquals(3_000L, pending.nextAttemptAt)
            assertTrue(store.claimDue("account-a", now = 2_999L).isEmpty())

            val second = store.claimDue("account-a", now = 3_000L).single()
            store.fail(second.id, second.leaseToken!!, retryable = true, error = "offline", at = 3_000L)
            pending = store.pending("account-a").single()
            assertEquals(2, pending.attempts)
            assertEquals(7_000L, pending.nextAttemptAt)

            val third = store.claimDue("account-a", now = 7_000L).single()
            store.fail(third.id, third.leaseToken!!, retryable = false, error = "rejected", at = 7_000L)
            assertTrue(store.pending("account-a").isEmpty())
            assertEquals(OutboxCounts(pending = 0, failed = 1), store.counts("account-a"))
            assertEquals("rejected", store.find("account-a", OutboxKind.Message, "client-1")?.lastError)
        } finally {
            store.close()
        }
    }

    @Test
    fun staleLeaseTokenCannotCompleteRenewReleaseOrFailAnAction() = runOutboxTest {
        val store = store()
        try {
            store.enqueue("account-a", "session-1", OutboxKind.Message, "client-1", payload(), createdAt = 1_000L)
            val old = store.claimDue("account-a", now = 1_000L, leaseMillis = 100L).single()
            val new = store.claimDue("account-a", now = 1_200L, leaseMillis = 100L).single()
            assertTrue(old.leaseToken != new.leaseToken)
            assertFalse(store.complete(old.id, old.leaseToken!!))
            assertFalse(store.renew(old.id, old.leaseToken!!, now = 1_250L, leaseMillis = 100L))
            store.fail(old.id, old.leaseToken!!, retryable = false, error = "old", at = 1_250L)
            val stillPending = store.pending("account-a").single()
            assertEquals(OutboxKind.Message, stillPending.kind)
            assertEquals(0, stillPending.attempts)
            assertEquals(1_300L, stillPending.leaseUntil)
            store.release(old.id, old.leaseToken!!)
            assertEquals(1_300L, store.pending("account-a").single().leaseUntil)
            assertTrue(store.complete(new.id, new.leaseToken!!))
            assertTrue(store.pending("account-a").isEmpty())
        } finally {
            store.close()
        }
    }

    @Test
    fun renewalExtendsLeaseOnlyForCurrentHolder() = runOutboxTest {
        val store = store()
        try {
            store.enqueue("account-a", "session-1", OutboxKind.Message, "client-1", payload(), createdAt = 1_000L)
            val claimed = store.claimDue("account-a", now = 1_000L, leaseMillis = 100L).single()
            assertTrue(store.renew(claimed.id, claimed.leaseToken!!, now = 1_050L, leaseMillis = 100L))
            assertTrue(store.claimDue("account-a", now = 1_120L).isEmpty())
            assertFalse(store.renew(claimed.id, "wrong", now = 1_150L, leaseMillis = 100L))
            assertTrue(store.renew(claimed.id, claimed.leaseToken!!, now = 1_150L, leaseMillis = 100L))
            assertTrue(store.complete(claimed.id, claimed.leaseToken!!))
        } finally {
            store.close()
        }
    }

    @Test
    fun messageCannotOvertakeAnEarlierPendingMessageInTheSameSession() = runOutboxTest {
        val store = store()
        try {
            store.enqueue("account-a", "session-1", OutboxKind.Message, "client-1", payload("first"), createdAt = 1_000L)
            store.enqueue("account-a", "session-1", OutboxKind.Message, "client-2", payload("second"), createdAt = 1_001L)
            store.enqueue("account-a", "session-2", OutboxKind.Message, "client-3", payload("other"), createdAt = 1_002L)
            val claimed = store.claimDue("account-a", now = 1_010L, leaseMillis = 100L, limit = 8)
            assertEquals(setOf("client-1", "client-3"), claimed.map { it.idempotencyKey }.toSet())
            // Only the head of session-1 and session-2's message are due.
            assertTrue(store.claimDue("account-a", now = 1_011L, limit = 8).isEmpty())
            val first = claimed.single { it.idempotencyKey == "client-1" }
            store.fail(first.id, first.leaseToken!!, retryable = true, error = "offline", at = 1_010L)
            // session-1's first message is backing off; its second must wait too.
            assertTrue(store.claimDue("account-a", now = 1_025L, limit = 8).isEmpty())
            val dueAt = store.nextDueAt("account-a", now = 1_025L)!!
            val next = store.claimDue("account-a", now = dueAt, limit = 8)
            val retriedFirst = next.single { it.idempotencyKey == "client-1" }
            assertTrue(next.none { it.idempotencyKey == "client-2" })
            store.complete(retriedFirst.id, retriedFirst.leaseToken!!)
            val after = store.claimDue("account-a", now = dueAt, limit = 8)
            assertTrue(after.any { it.idempotencyKey == "client-2" })
        } finally {
            store.close()
        }
    }

    @Test
    fun expiredInterruptIsNeverClaimedButMessagesRemain() = runOutboxTest {
        val store = store()
        try {
            store.enqueue("account-a", "session-1", OutboxKind.Interrupt, "interrupt:s:run-a",
                OutboxPayloads.interrupt("run-a"), createdAt = 1_000L, expiresAt = 1_050L)
            store.enqueue("account-a", "session-1", OutboxKind.Message, "client-1", payload("hello"), createdAt = 1_000L)
            val claimed = store.claimDue("account-a", now = 1_050L)
            assertEquals(listOf(OutboxKind.Message), claimed.map { it.kind })
            store.complete(claimed.single().id, claimed.single().leaseToken!!)
            assertTrue(store.claimDue("account-a", now = 1_200L).isEmpty())
            assertEquals(0, store.counts("account-a").pending)
        } finally {
            store.close()
        }
    }

    @Test
    fun revokeSessionDeletesPendingAndRejectsLateEnqueueAcrossRestart() = runOutboxTest {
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
    fun clearScopeIsIsolatedAndPendingRowsSurviveReopen() = runOutboxTest {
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

    @Test
    fun legacySqliteOutboxIsImportedOnceIntoRoom() = runOutboxTest {
        val legacyName = "legacy-outbox-${UUID.randomUUID()}.db"
        val context = RuntimeEnvironment.getApplication()
        val path = context.getDatabasePath(legacyName)
        path.parentFile?.mkdirs()
        val legacy = android.database.sqlite.SQLiteDatabase.openOrCreateDatabase(path, null)
        legacy.execSQL(
            "CREATE TABLE outbox_actions (id TEXT PRIMARY KEY NOT NULL, scope TEXT NOT NULL, " +
                "session_id TEXT NOT NULL, kind TEXT NOT NULL, idempotency_key TEXT NOT NULL, " +
                "payload TEXT NOT NULL, state TEXT NOT NULL, attempts INTEGER NOT NULL DEFAULT 0, " +
                "next_attempt_at INTEGER NOT NULL, lease_until INTEGER NOT NULL DEFAULT 0, " +
                "created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, last_error TEXT, " +
                "UNIQUE(scope, kind, idempotency_key))",
        )
        legacy.execSQL("CREATE INDEX outbox_due ON outbox_actions(scope, state, next_attempt_at)")
        legacy.execSQL(
            "CREATE TABLE outbox_revoked (scope TEXT NOT NULL, session_id TEXT NOT NULL, " +
                "revoked_at INTEGER NOT NULL, PRIMARY KEY(scope, session_id))",
        )
        legacy.execSQL(
            "INSERT INTO outbox_actions VALUES ('legacy-1','account-a','session-1','message'," +
                "'client-legacy','{\"content\":\"pending\"}','pending',2,1000,0,500,600,NULL)",
        )
        legacy.close()
        try {
            val store = OutboxStore(
                context = context,
                name = legacyName,
                now = { 2_000L },
                idFactory = { "new-id" },
            )
            try {
                val pending = store.pending("account-a")
                assertEquals(1, pending.size)
                assertEquals("legacy-1", pending[0].id)
                assertEquals("pending", org.json.JSONObject(pending[0].payload).getString("content"))
                assertEquals(OutboxKind.Message, pending[0].kind)
                assertEquals(2, pending[0].attempts)
                assertEquals(500L, pending[0].createdAt)
                assertEquals(1, store.counts("account-a").pending)
            } finally {
                store.close()
            }
        } finally {
            context.deleteDatabase(legacyName)
        }
    }
}
