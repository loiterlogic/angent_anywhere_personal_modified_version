package com.agentsanywhere.app.feature.outbox

import android.content.Context
import com.agentsanywhere.app.api.ApiException
import com.agentsanywhere.app.api.RemoteRpcResponse
import com.agentsanywhere.app.feature.auth.AuthSessionReader
import org.junit.After
import org.junit.Assert.assertEquals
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
    fun messageFlushUsesStableIdempotencyKeyAndCompletes() {
        val action = store.enqueue(
            "scope-a", "session-1", OutboxKind.Message, "client-1",
            OutboxPayloads.message(
                content = "hello",
                clientMessageId = "client-1",
                delivery = "send",
                queue = null,
                attachments = listOf(OutboxAttachment("file-1", "a.txt", "text/plain", 4, "sha")),
            ),
        )!!
        val summary = kotlinx.coroutines.runBlocking { dispatcher().flush("scope-a") }
        assertEquals(OutboxFlushSummary(completed = 1), summary)
        assertEquals(1, transport.messages.size)
        val sent = transport.messages.single()
        assertEquals("hello", sent.content)
        assertEquals("client-1", sent.clientMessageId)
        assertEquals(listOf("file-1"), sent.attachments.map(OutboxAttachment::fileId))
        assertNull(store.find("scope-a", OutboxKind.Message, action.idempotencyKey))
        assertEquals(OutboxCounts(0, 0), store.counts("scope-a"))
    }

    @Test
    fun transientFailureKeepsTheSameActionAndRetriesAfterBackoff() {
        store.enqueue(
            "scope-a", "session-1", OutboxKind.Message, "client-1",
            OutboxPayloads.message("hello", "client-1", "send", null, emptyList()),
        )
        transport.failure = ApiException("offline")
        val first = kotlinx.coroutines.runBlocking { dispatcher().flush("scope-a") }
        assertEquals(1, first.retried)
        val pending = store.pending("scope-a").single()
        assertEquals(1, pending.attempts)
        assertEquals(now + OutboxStore.retryDelayMillis(1), pending.nextAttemptAt)
        val early = kotlinx.coroutines.runBlocking { dispatcher().flush("scope-a") }
        assertEquals(OutboxFlushSummary(), early)
        assertEquals(1, transport.messages.size)

        now = pending.nextAttemptAt
        transport.failure = null
        val second = kotlinx.coroutines.runBlocking { dispatcher().flush("scope-a") }
        assertEquals(1, second.completed)
        assertEquals(2, transport.messages.size)
        assertEquals("client-1", transport.messages.last().clientMessageId)
        assertTrue(store.pending("scope-a").isEmpty())
    }

    @Test
    fun rejectedRequestIsMarkedFailedInsteadOfRetriedForever() {
        store.enqueue(
            "scope-a", "session-1", OutboxKind.Message, "client-1",
            OutboxPayloads.message("hello", "client-1", "send", null, emptyList()),
        )
        transport.failure = ApiException("rejected", statusCode = 422)
        val summary = kotlinx.coroutines.runBlocking { dispatcher().flush("scope-a") }
        assertEquals(1, summary.failed)
        assertEquals(OutboxCounts(pending = 0, failed = 1), store.counts("scope-a"))
        val retry = kotlinx.coroutines.runBlocking { dispatcher().flush("scope-a") }
        assertEquals(OutboxFlushSummary(), retry)
        assertEquals(1, transport.messages.size)
    }

    @Test
    fun signedOutSessionStopsWithoutClaimingActions() {
        store.enqueue(
            "scope-a", "session-1", OutboxKind.Message, "client-1",
            OutboxPayloads.message("hello", "client-1", "send", null, emptyList()),
        )
        auth.token = ""
        val summary = kotlinx.coroutines.runBlocking { dispatcher().flush("scope-a") }
        assertEquals(OutboxFlushSummary(stopped = true), summary)
        assertTrue(store.pending("scope-a").single().leaseUntil == 0L)
        assertTrue(transport.messages.isEmpty())
    }

    @Test
    fun noticeResponseUsesSharedKeyAndIsNotDeliveredTwice() {
        val key = noticeResponseKey("notice-1", "approve")
        store.enqueue(
            "scope-a", "session-1", OutboxKind.NoticeResponse, key,
            OutboxPayloads.noticeResponse("notice-1", "approve", mapOf("always" to true)),
        )
        // A duplicate tap returns the existing row rather than creating a second action.
        store.enqueue(
            "scope-a", "session-1", OutboxKind.NoticeResponse, key,
            OutboxPayloads.noticeResponse("notice-1", "approve", mapOf("always" to true)),
        )
        assertEquals(1, store.counts("scope-a").pending)
        val summary = kotlinx.coroutines.runBlocking { dispatcher().flush("scope-a") }
        assertEquals(1, summary.completed)
        assertEquals(1, transport.notices.size)
        assertEquals("notice-1", transport.notices.single().noticeId)
        assertEquals("approve", transport.notices.single().actionId)
        assertEquals(mapOf("always" to true), transport.notices.single().input)
        // The page's direct response shares the same idempotency key and clears any leftover.
        assertTrue(store.completeByKey("scope-a", OutboxKind.NoticeResponse, key) == false)
    }

    @Test
    fun revokedSessionIsDroppedBeforeTransport() {
        store.enqueue(
            "scope-a", "session-1", OutboxKind.Message, "client-1",
            OutboxPayloads.message("hello", "client-1", "send", null, emptyList()),
        )
        store.revokeSession("scope-a", "session-1")
        val summary = kotlinx.coroutines.runBlocking { dispatcher().flush("scope-a") }
        assertEquals(OutboxFlushSummary(), summary)
        assertTrue(transport.messages.isEmpty())
        assertNull(store.find("scope-a", OutboxKind.Message, "client-1"))
    }

    private class FakeAuth : AuthSessionReader {
        var serverUrl = "https://example.test"
        var token = "token"
        override fun readServerUrl(): String = serverUrl
        override fun readAccessToken(): String = token
        override fun readUserId(): String = "user-1"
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
        val notices = mutableListOf<SentNotice>()
        var failure: Exception? = null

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
            failure?.let { throw it }
            return RemoteRpcResponse(ok = true, errorCode = null, errorMessage = null)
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
