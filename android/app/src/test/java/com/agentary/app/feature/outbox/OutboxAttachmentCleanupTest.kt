package com.agentary.app.feature.outbox

import android.content.Context
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import java.io.File
import java.nio.file.Files
import java.util.UUID

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [28], manifest = Config.NONE)
class OutboxAttachmentCleanupTest {
    private lateinit var context: Context
    private val databaseName = "outbox-attachment-cleanup-${UUID.randomUUID()}.db"

    @Before
    fun setUp() {
        context = RuntimeEnvironment.getApplication()
        context.deleteDatabase(databaseName)
    }

    @Test
    fun revokingSessionAndClearingScopeDeletePendingAttachmentFiles() = runOutboxTest {
        val filesDir = Files.createTempDirectory("outbox-cleanup-files").toFile()
        val store = OutboxStore(context, databaseName)
        try {
            fun enqueueWithFile(scope: String, sessionId: String, key: String): File {
                val file = File(filesDir, "$key.bin").apply { writeText(key) }
                val attachment = OutboxAttachment(
                    fileId = "",
                    name = "$key.txt",
                    mediaType = "text/plain",
                    size = file.length(),
                    localPath = file.absolutePath,
                )
                val payload = OutboxPayloads.message(
                    content = "msg $key",
                    clientMessageId = key,
                    delivery = "send",
                    queue = null,
                    attachments = listOf(attachment),
                )
                val action = store.enqueue(scope, sessionId, OutboxKind.Message, key, payload)
                assertNotNull(action)
                return file
            }
            val first = enqueueWithFile("account-1", "session-a", "key-a")
            val second = enqueueWithFile("account-1", "session-a", "key-b")
            val otherSession = enqueueWithFile("account-1", "session-b", "key-c")
            val otherScope = enqueueWithFile("account-2", "session-a", "key-d")

            store.revokeSession("account-1", "session-a", 10L)
            assertFalse(first.exists())
            assertFalse(second.exists())
            assertTrue(otherSession.exists())
            assertTrue(otherScope.exists())

            store.clearScope("account-1")
            assertFalse(otherSession.exists())
            assertTrue(otherScope.exists())
        } finally {
            store.close()
            context.deleteDatabase(databaseName)
            filesDir.deleteRecursively()
        }
    }
}
