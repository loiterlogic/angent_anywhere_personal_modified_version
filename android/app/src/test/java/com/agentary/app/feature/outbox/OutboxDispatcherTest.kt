package com.agentary.app.feature.outbox

import kotlinx.coroutines.Dispatchers

import android.content.Context
import com.agentary.app.api.ApiException
import com.agentary.app.api.RemoteRpcResponse
import com.agentary.app.feature.auth.AuthSessionReader
import com.agentary.app.feature.cache.offlineAccountScope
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
class OutboxDispatcherTest {
    private lateinit var context: Context
    private val databaseName = "outbox-dispatcher-test-${UUID.randomUUID()}.db"
    private var now = 10_000L
    private var idSequence = 0
    private lateinit var store: OutboxStore
    private lateinit var auth: FakeAuth
    private lateinit var transport: FakeTransport
    private val scope = offlineAccountScope("https://example.test", "user-1")!!

    @Before
    fun setUp() {
        context = RuntimeEnvironment.getApplication()
        context.deleteDatabase(databaseName)
        store = OutboxStore(context, databaseName, now = { now }, idFactory = { "action-${++idSequence}" })
        auth = FakeAuth()
        transport = FakeTransport()
    }

    @After
    fun tearDown() {
        store.close()
        context.deleteDatabase(databaseName)
    }

    private fun dispatcher() = OutboxDispatcher(store, transport, auth, clock = { now }, leaseMillis = 100L)

    @Test
    fun messageFlushUsesStableIdempotencyKeyAndCompletes() = runOutboxTest {
        val action = store.enqueue(
            scope, "session-1", OutboxKind.Message, "client-1",
            OutboxPayloads.message(
                content = "hello",
                clientMessageId = "client-1",
                delivery = "send",
                queue = null,
                attachments = listOf(OutboxAttachment("file-1", "a.txt", "text/plain", 4, "sha")),
            ),
        )!!
        val summary = kotlinx.coroutines.runBlocking(Dispatchers.IO) { dispatcher().flush(scope) }
        assertEquals(OutboxFlushSummary(completed = 1), summary)
        assertEquals(1, transport.messages.size)
        val sent = transport.messages.single()
        assertEquals("hello", sent.content)
        assertEquals("client-1", sent.clientMessageId)
        assertEquals(listOf("file-1"), sent.attachments.map(OutboxAttachment::fileId))
        assertNull(store.find(scope, OutboxKind.Message, action.idempotencyKey))
        assertEquals(OutboxCounts(0, 0), store.counts(scope))
    }

    @Test
    fun transientFailureKeepsTheSameActionAndRetriesAfterBackoff() = runOutboxTest {
        store.enqueue(
            scope, "session-1", OutboxKind.Message, "client-1",
            OutboxPayloads.message("hello", "client-1", "send", null, emptyList()),
        )
        transport.failure = ApiException("offline")
        val first = kotlinx.coroutines.runBlocking(Dispatchers.IO) { dispatcher().flush(scope) }
        assertEquals(1, first.retried)
        val pending = store.pending(scope).single()
        assertEquals(1, pending.attempts)
        assertEquals(now + OutboxStore.retryDelayMillis(1), pending.nextAttemptAt)
        val early = kotlinx.coroutines.runBlocking(Dispatchers.IO) { dispatcher().flush(scope) }
        assertEquals(OutboxFlushSummary(), early)
        assertEquals(1, transport.messages.size)

        now = pending.nextAttemptAt
        transport.failure = null
        val second = kotlinx.coroutines.runBlocking(Dispatchers.IO) { dispatcher().flush(scope) }
        assertEquals(1, second.completed)
        assertEquals(2, transport.messages.size)
        assertEquals("client-1", transport.messages.last().clientMessageId)
        assertTrue(store.pending(scope).isEmpty())
    }

    @Test
    fun rejectedRequestIsMarkedFailedInsteadOfRetriedForever() = runOutboxTest {
        store.enqueue(
            scope, "session-1", OutboxKind.Message, "client-1",
            OutboxPayloads.message("hello", "client-1", "send", null, emptyList()),
        )
        transport.failure = ApiException("rejected", statusCode = 422)
        val summary = kotlinx.coroutines.runBlocking(Dispatchers.IO) { dispatcher().flush(scope) }
        assertEquals(1, summary.failed)
        assertEquals(OutboxCounts(pending = 0, failed = 1), store.counts(scope))
        val retry = kotlinx.coroutines.runBlocking(Dispatchers.IO) { dispatcher().flush(scope) }
        assertEquals(OutboxFlushSummary(), retry)
        assertEquals(1, transport.messages.size)
    }

    @Test
    fun signedOutSessionStopsWithoutClaimingActions() = runOutboxTest {
        store.enqueue(
            scope, "session-1", OutboxKind.Message, "client-1",
            OutboxPayloads.message("hello", "client-1", "send", null, emptyList()),
        )
        auth.token = ""
        val summary = kotlinx.coroutines.runBlocking(Dispatchers.IO) { dispatcher().flush(scope) }
        assertEquals(OutboxFlushSummary(stopped = true), summary)
        assertTrue(store.pending(scope).single().leaseUntil == 0L)
        assertTrue(transport.messages.isEmpty())
    }

    @Test
    fun noticeResponseUsesSharedKeyAndIsNotDeliveredTwice() = runOutboxTest {
        val key = noticeResponseKey("notice-1", "approve")
        store.enqueue(
            scope, "session-1", OutboxKind.NoticeResponse, key,
            OutboxPayloads.noticeResponse("notice-1", "approve", mapOf("always" to true)),
        )
        // A duplicate tap returns the existing row rather than creating a second action.
        store.enqueue(
            scope, "session-1", OutboxKind.NoticeResponse, key,
            OutboxPayloads.noticeResponse("notice-1", "approve", mapOf("always" to true)),
        )
        assertEquals(1, store.counts(scope).pending)
        val summary = kotlinx.coroutines.runBlocking(Dispatchers.IO) { dispatcher().flush(scope) }
        assertEquals(1, summary.completed)
        assertEquals(1, transport.notices.size)
        assertEquals("notice-1", transport.notices.single().noticeId)
        assertEquals("approve", transport.notices.single().actionId)
        assertEquals(mapOf("always" to true), transport.notices.single().input)
        // The page's direct response shares the same idempotency key and clears any leftover.
        assertTrue(store.completeByKey(scope, OutboxKind.NoticeResponse, key) == false)
    }

    @Test
    fun revokedSessionIsDroppedBeforeTransport() = runOutboxTest {
        store.enqueue(
            scope, "session-1", OutboxKind.Message, "client-1",
            OutboxPayloads.message("hello", "client-1", "send", null, emptyList()),
        )
        store.revokeSession(scope, "session-1")
        val summary = kotlinx.coroutines.runBlocking(Dispatchers.IO) { dispatcher().flush(scope) }
        assertEquals(OutboxFlushSummary(), summary)
        assertTrue(transport.messages.isEmpty())
        assertNull(store.find(scope, OutboxKind.Message, "client-1"))
    }

    @Test
    fun flushHonorsBatchLimitAndLeavesRemainingDueRowsForTheNextRun() = runOutboxTest {
        store.enqueue(
            scope, "session-1", OutboxKind.Message, "client-1",
            OutboxPayloads.message("one", "client-1", "send", null, emptyList()),
        )
        store.enqueue(
            scope, "session-2", OutboxKind.Message, "client-2",
            OutboxPayloads.message("two", "client-2", "send", null, emptyList()),
        )
        val first = kotlinx.coroutines.runBlocking(Dispatchers.IO) { dispatcher().flush(scope, limit = 1) }
        assertEquals(1, first.completed)
        assertEquals(1, transport.messages.size)
        assertEquals(1, store.pending(scope).size)
        assertEquals(now, store.nextDueAt(scope))
        val second = kotlinx.coroutines.runBlocking(Dispatchers.IO) { dispatcher().flush(scope, limit = 20) }
        assertEquals(1, second.completed)
        assertTrue(store.pending(scope).isEmpty())
    }

    @Test
    fun authSessionChangeDuringSendDoesNotWriteBackOrSendWithNewAccount() = runOutboxTest {
        store.enqueue(
            scope, "session-1", OutboxKind.Message, "client-1",
            OutboxPayloads.message("hello", "client-1", "send", null, emptyList()),
        )
        transport.onSend = {
            auth.userId = "user-2"
            auth.token = "token-2"
        }
        val summary = kotlinx.coroutines.runBlocking(Dispatchers.IO) { dispatcher().flush(scope) }
        assertEquals(0, summary.completed)
        assertEquals(1, store.pending(scope).size)
        assertEquals(1, transport.messages.size)
        assertEquals("token", transport.tokens.single())
        // The old account's row survives; flushing the new account cannot take it.
        val otherScope = offlineAccountScope(auth.serverUrl, auth.userId)!!
        val blocked = kotlinx.coroutines.runBlocking(Dispatchers.IO) { dispatcher().flush(otherScope) }
        assertEquals(OutboxFlushSummary(), blocked)
        assertEquals(1, transport.messages.size)
    }

    @Test
    fun loginSwitchBeforeClaimStopsTheBatchWithoutSending() = runOutboxTest {
        store.enqueue(
            scope, "session-1", OutboxKind.Message, "client-1",
            OutboxPayloads.message("hello", "client-1", "send", null, emptyList()),
        )
        auth.userId = "user-2"
        val summary = kotlinx.coroutines.runBlocking(Dispatchers.IO) { dispatcher().flush(scope) }
        assertEquals(OutboxFlushSummary(stopped = true), summary)
        assertTrue(transport.messages.isEmpty())
        assertEquals(1, store.pending(scope).size)
    }

    @Test
    fun interruptCarriesExpectedRunIdAndExpiresAfterTtl() = runOutboxTest {
        val now = 10_000L
        store.enqueue(
            scope, "session-1", OutboxKind.Interrupt, "interrupt:session-1:run-a",
            OutboxPayloads.interrupt("run-a"), expiresAt = now + 60_000L,
        )
        val summary = kotlinx.coroutines.runBlocking(Dispatchers.IO) { dispatcher().flush(scope) }
        assertEquals(1, summary.completed)
        assertEquals(listOf("session-1" to "run-a"), transport.interrupts)
        assertEquals(0, store.counts(scope).pending)
    }

    @Test
    fun expiredInterruptIsDiscardedWithoutTransport() = runOutboxTest {
        store.enqueue(
            scope, "session-1", OutboxKind.Interrupt, "interrupt:session-1:run-a",
            OutboxPayloads.interrupt("run-a"), expiresAt = now + 1L,
        )
        this.now += 5L
        val summary = kotlinx.coroutines.runBlocking(Dispatchers.IO) { dispatcher().flush(scope) }
        assertEquals(OutboxFlushSummary(expired = 1), summary)
        assertTrue(transport.interrupts.isEmpty())
        assertEquals(0, store.counts(scope).pending)
    }

    @Test
    fun runMismatchDiscardsTheStaleStop() = runOutboxTest {
        store.enqueue(
            scope, "session-1", OutboxKind.Interrupt, "interrupt:session-1:run-a",
            OutboxPayloads.interrupt("run-a"), expiresAt = now + 60_000L,
        )
        transport.response = RemoteRpcResponse(
            ok = false, errorCode = "run_mismatch", errorMessage = "changed", resultOk = null,
        )
        val summary = kotlinx.coroutines.runBlocking(Dispatchers.IO) { dispatcher().flush(scope) }
        assertEquals(1, summary.expired)
        assertEquals(0, store.counts(scope).pending + store.counts(scope).failed)
    }

    @Test
    fun leaseIsRenewedWhileATransportCallIsSlow() = kotlinx.coroutines.runBlocking(Dispatchers.IO) {
        val dispatcher = OutboxDispatcher(store, transport, auth, clock = { now }, leaseMillis = 90L)
        store.enqueue(
            scope, "session-1", OutboxKind.Message, "client-1",
            OutboxPayloads.message("hello", "client-1", "send", null, emptyList()),
        )
        transport.onSend = { kotlinx.coroutines.delay(150L) }
        val summary = dispatcher.flush(scope)
        assertEquals(1, summary.completed)
        assertTrue(store.pending(scope).isEmpty())
    }

    private class FakeAuth : AuthSessionReader {
        var serverUrl = "https://example.test"
        var token = "token"
        var userId = "user-1"
        override fun readServerUrl(): String = serverUrl
        override fun readAccessToken(): String = token
        override fun readUserId(): String = userId
    }

    private data class SentMessage(
        val sessionId: String,
        val content: String,
        val clientMessageId: String,
        val attachments: List<OutboxAttachment>,
        val delivery: String,
        val queue: String?,
    )

    private data class SentNotice(
        val sessionId: String,
        val noticeId: String,
        val actionId: String,
        val input: Map<String, Any?>?,
    )

    private class FakeTransport : OutboxTransport {
        val messages = mutableListOf<SentMessage>()
        val tokens = mutableListOf<String>()
        val notices = mutableListOf<SentNotice>()
        val interrupts = mutableListOf<Pair<String, String>>()
        var failure: Exception? = null
        var response: RemoteRpcResponse? = null
        var onSend: suspend () -> Unit = {}

        override suspend fun sendMessage(
            serverUrl: String,
            token: String,
            sessionId: String,
            content: String,
            clientMessageId: String,
            attachments: List<OutboxAttachment>,
            delivery: String,
            queue: String?,
        ): RemoteRpcResponse {
            messages += SentMessage(sessionId, content, clientMessageId, attachments, delivery, queue)
            tokens += token
            onSend()
            failure?.let { throw it }
            return response ?: RemoteRpcResponse(ok = true, errorCode = null, errorMessage = null)
        }

        override suspend fun interruptSession(
            serverUrl: String,
            token: String,
            sessionId: String,
            expectedRunId: String,
        ): RemoteRpcResponse {
            interrupts += sessionId to expectedRunId
            return response ?: RemoteRpcResponse(ok = true, errorCode = null, errorMessage = null)
        }

        override suspend fun respondNotice(
            serverUrl: String,
            token: String,
            sessionId: String,
            noticeId: String,
            actionId: String,
            input: Map<String, Any?>?,
        ): RemoteRpcResponse {
            notices += SentNotice(sessionId, noticeId, actionId, input)
            failure?.let { throw it }
            return RemoteRpcResponse(ok = true, errorCode = null, errorMessage = null)
        }
    }
}

class TransientOutboxFailureTest {
    @Test
    fun conflictIsTerminalWhileInFlightAndUnknownOutcomeRetry() = runOutboxTest {
        assertFalse(ApiException("conflict", 409, null, "idempotency_key_conflict").isTransientOutboxFailure())
        assertTrue(ApiException("busy", 409, null, "message_in_progress").isTransientOutboxFailure())
        assertTrue(ApiException("unknown", 504, null, "outcome_unknown").isTransientOutboxFailure())
        assertTrue(ApiException("server", 500, null, null).isTransientOutboxFailure())
        assertFalse(ApiException("validation", 422, null, null).isTransientOutboxFailure())
    }
}
