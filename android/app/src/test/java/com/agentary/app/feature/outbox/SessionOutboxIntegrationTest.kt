package com.agentary.app.feature.outbox

import android.content.Context
import com.agentary.app.api.ApiClient
import com.agentary.app.api.SessionsApi
import com.agentary.app.api.UploadFilePart
import com.agentary.app.feature.auth.AuthSessionReader
import com.agentary.app.feature.cache.offlineAccountScope
import com.agentary.app.feature.sessiondetail.SessionDetailController
import com.agentary.app.feature.sessions.SessionLabels
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.json.JSONObject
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
class SessionOutboxIntegrationTest {
    private val testLabels = SessionLabels { id, _ -> id.toString() }
    private lateinit var context: Context
    private val databaseName = "session-outbox-it-${UUID.randomUUID()}.db"
    private lateinit var store: OutboxStore

    @Before
    fun setUp() {
        context = RuntimeEnvironment.getApplication()
        context.deleteDatabase(databaseName)
        store = OutboxStore(context, databaseName)
    }

    @After
    fun tearDown() {
        store.close()
        context.deleteDatabase(databaseName)
    }

    @Test
    fun offlineSendIsPersistedAndRetriedWithTheSameClientMessageId() = runBlocking(Dispatchers.IO) {
        MockWebServer().use { server ->
            server.start()
            val origin = "http://127.0.0.1:${server.port}"
            val auth = object : AuthSessionReader {
                override fun readServerUrl(): String = origin
                override fun readAccessToken(): String = "token"
                override fun readUserId(): String = "owner"
            }
            val controller = SessionDetailController(
                labels = testLabels,
                sessionsApi = SessionsApi(ApiClient()),
                sessionStore = auth,
                outboxStore = store,
            )
            try {
                server.enqueue(MockResponse().setResponseCode(503).setBody("""{"detail":"unavailable"}"""))
                val first = controller.sendMessage("session-1", "offline text", "client-1").getOrThrow()
                assertTrue(first.outboxQueued)
                val pending = store.pending(offlineAccountScope(origin, "owner")!!, "session-1").single()
                assertEquals("client-1", pending.idempotencyKey)
                assertEquals("offline text", JSONObject(pending.payload).getString("content"))

                server.enqueue(MockResponse().setHeader("Content-Type", "application/json").setBody("""{"ok":true,"result":{}}"""))
                val dispatcher = OutboxDispatcher(
                    store,
                    SessionsOutboxTransport(SessionsApi(ApiClient())),
                    auth,
                )
                val summary = dispatcher.flushCurrentAccount()
                assertEquals(1, summary!!.completed)
                val retried = JSONObject(server.takeRequest().body.readUtf8())
                assertEquals("client-1", retried.getString("clientMessageId"))
                assertEquals("offline text", retried.getString("content"))
                assertTrue(store.pending(offlineAccountScope(origin, "owner")!!, "session-1").isEmpty())
            } finally {
                controller.dispose()
            }
        }
    }

    @Test
    fun pendingOutboxMessageIsRestoredIntoAnOpenedTimeline() = runBlocking(Dispatchers.IO) {
        MockWebServer().use { server ->
            server.start()
            val origin = "http://127.0.0.1:${server.port}"
            val scope = offlineAccountScope(origin, "owner")!!
            store.enqueue(
                scope, "session-1", OutboxKind.Message, "client-restored",
                OutboxPayloads.message("queued earlier", "client-restored", "send", null, emptyList()),
            )
            server.enqueue(
                MockResponse().setHeader("Content-Type", "application/json").setBody(
                    """{"session":{"id":"session-1","connectorId":"c","runtime":"codex","connectorStatus":"online"},""" +
                        """"timeline":{"items":[],"nextSeq":4,"hasMore":false},"notices":[],"eventCursor":"seq:4"}""",
                ),
            )
            val controller = SessionDetailController(
                labels = testLabels,
                sessionsApi = SessionsApi(ApiClient()),
                sessionStore = object : AuthSessionReader {
                    override fun readServerUrl(): String = origin
                    override fun readAccessToken(): String = "token"
                    override fun readUserId(): String = "owner"
                },
                outboxStore = store,
            )
            try {
                val loaded = controller.loadInitialSnapshot("session-1", emptyList()).getOrThrow()
                val restored = loaded.messages.single { it.optimistic }
                assertEquals("client-restored", restored.clientMessageId)
                assertEquals("queued earlier", restored.text)
                assertEquals(5, restored.orderSeq)
            } finally {
                controller.dispose()
            }
        }
    }

    @Test
    fun transientAttachmentFailureStoresFileReferenceInsteadOfBase64() = runBlocking(Dispatchers.IO) {
        MockWebServer().use { server ->
            server.start()
            val origin = "http://127.0.0.1:${server.port}"
            val attachmentDir = java.io.File(context.cacheDir, "outbox-it-${UUID.randomUUID()}").apply { mkdirs() }
            val attachmentFiles = OutboxAttachmentFiles(attachmentDir)
            val controller = SessionDetailController(
                labels = testLabels,
                sessionsApi = SessionsApi(ApiClient()),
                sessionStore = object : AuthSessionReader {
                    override fun readServerUrl(): String = origin
                    override fun readAccessToken(): String = "token"
                    override fun readUserId(): String = "owner"
                },
                outboxStore = store,
                outboxAttachmentFiles = attachmentFiles,
            )
            try {
                server.enqueue(MockResponse().setResponseCode(503).setBody("""{"detail":"unavailable"}"""))
                val attachment = UploadFilePart("big.txt", "text/plain", ByteArray(1024) { 1 })
                val result = controller.sendMessage(
                    sessionId = "session-1",
                    content = "with file",
                    clientMessageId = "client-files",
                    attachments = listOf(attachment),
                ).getOrThrow()
                assertTrue(result.outboxQueued)
                val pending = store.pending(offlineAccountScope(origin, "owner")!!, "session-1").single()
                val attachmentJson = JSONObject(pending.payload)
                    .getJSONArray("attachments")
                    .getJSONObject(0)
                val localPath = attachmentJson.optString("localPath")
                assertTrue(localPath.isNotBlank())
                val saved = java.io.File(localPath)
                assertTrue(saved.isFile)
                assertEquals(1024L, saved.length())
                assertTrue(attachmentJson.isNull("dataBase64"))
                assertTrue(!pending.payload.contains("AQEBAQ"))
            } finally {
                controller.dispose()
                attachmentDir.deleteRecursively()
            }
        }
    }

    @Test
    fun pageNoticeResponseClearsTheSameKeyQueuedByANotification() = runBlocking(Dispatchers.IO) {
        MockWebServer().use { server ->
            server.start()
            val origin = "http://127.0.0.1:${server.port}"
            val scope = offlineAccountScope(origin, "owner")!!
            val key = noticeResponseKey("notice-1", "approve")
            store.enqueue(
                scope, "session-1", OutboxKind.NoticeResponse, key,
                OutboxPayloads.noticeResponse("notice-1", "approve"),
            )
            assertNotNull(store.find(scope, OutboxKind.NoticeResponse, key))
            server.enqueue(MockResponse().setHeader("Content-Type", "application/json").setBody("""{"ok":true,"result":{}}"""))
            val controller = SessionDetailController(
                labels = testLabels,
                sessionsApi = SessionsApi(ApiClient()),
                sessionStore = object : AuthSessionReader {
                    override fun readServerUrl(): String = origin
                    override fun readAccessToken(): String = "token"
                    override fun readUserId(): String = "owner"
                },
                outboxStore = store,
            )
            try {
                controller.respondNotice("session-1", "notice-1", "approve", null).getOrThrow()
                assertNull(store.find(scope, OutboxKind.NoticeResponse, key))
            } finally {
                controller.dispose()
            }
        }
    }
}
