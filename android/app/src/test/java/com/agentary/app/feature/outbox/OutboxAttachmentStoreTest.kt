package com.agentary.app.feature.outbox

import com.agentary.app.api.ApiClient
import com.agentary.app.api.SessionsApi
import com.agentary.app.api.UploadFilePart
import kotlinx.coroutines.runBlocking
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.nio.file.Files

class OutboxAttachmentStoreTest {
    @Test
    fun pendingAttachmentsSaveToFilesAndRoundTripThroughPayload() {
        val directory = Files.createTempDirectory("outbox-attachments-test").toFile()
        try {
            val files = OutboxAttachmentFiles(directory)
            val part = UploadFilePart("report.txt", "text/plain", "payload bytes".toByteArray())
            val savedPath = files.save(part)
            assertNotNull(savedPath)
            val saved = File(savedPath!!)
            assertTrue(saved.isFile)
            assertEquals("payload bytes", saved.readText())

            val attachment = OutboxAttachment(
                fileId = "",
                name = "report.txt",
                mediaType = "text/plain",
                size = saved.length(),
                localPath = savedPath,
            )
            val payload = OutboxPayloads.message(
                content = "with file",
                clientMessageId = "cm-1",
                delivery = "send",
                queue = null,
                attachments = listOf(attachment),
            )
            val payloadJson = JSONObject(payload)
            val stored = payloadJson.getJSONArray("attachments").getJSONObject(0)
            assertEquals(savedPath, stored.getString("localPath"))
            assertTrue(stored.isNull("dataBase64"))
            assertFalse(payload.contains("cGF5bG9hZCBieXRlcw=="))

            val parsed = OutboxPayloads.parseAttachments(payload).single()
            assertEquals(savedPath, parsed.localPath)
            assertEquals("report.txt", parsed.name)

            files.delete(savedPath)
            assertFalse(saved.exists())
        } finally {
            directory.deleteRecursively()
        }
    }

    @Test
    fun pendingUploadsMatchingByIndexNotFileName() = runBlocking {
        val directory = Files.createTempDirectory("outbox-upload-test").toFile()
        val server = MockWebServer()
        server.enqueue(
            MockResponse().setResponseCode(200)
                .setHeader("Content-Type", "application/json")
                .setBody(
                    """{"attachments":[
                      {"fileId":"file_first","name":"same.txt","mediaType":"text/plain","size":1,"sha256":"aa"},
                      {"fileId":"file_second","name":"same.txt","mediaType":"text/plain","size":2,"sha256":"bb"}
                    ]}""",
                ),
        )
        server.start()
        try {
            val first = File(directory, "first.bin").apply { writeText("a") }
            val second = File(directory, "second.bin").apply { writeText("bb") }
            val transport = SessionsOutboxTransport(SessionsApi(ApiClient()))
            val uploaded = transport.uploadPendingAttachments(
                serverUrl = server.url("/").toString().trimEnd('/'),
                token = "token",
                sessionId = "sess_1",
                attachments = listOf(
                    OutboxAttachment("", "same.txt", "text/plain", 1, localPath = first.absolutePath),
                    OutboxAttachment("", "same.txt", "text/plain", 2, localPath = second.absolutePath),
                ),
            )
            assertEquals(listOf("file_first", "file_second"), uploaded.map { it.fileId })
            val request = server.takeRequest()
            assertEquals("/api/v2/sessions/sess_1/attachments", request.path)
            val body = request.body.readUtf8()
            assertEquals(2, Regex("filename=\"same.txt\"").findAll(body).count())
        } finally {
            server.shutdown()
            directory.deleteRecursively()
        }
    }
}
