package com.agentary.app.api

import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.InputStream
import java.security.MessageDigest

class AttachmentUploadTest {
    private fun sha256(bytes: ByteArray): String =
        MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }

    @Test
    fun streamingMultipartMeasuresBytesAndDigestAndUploadsContent() {
        val server = MockWebServer()
        server.enqueue(
            MockResponse().setResponseCode(200)
                .setHeader("Content-Type", "application/json")
                .setBody("""{"ok":true}"""),
        )
        server.start()
        try {
            val payload = ByteArray(200_000) { index -> (index % 251).toByte() }
            var opens = 0
            val part = UploadFilePart(
                name = "big.bin",
                mediaType = "application/octet-stream",
                declaredSize = payload.size.toLong(),
                opener = {
                    opens += 1
                    payload.inputStream()
                },
            )
            val response = ApiClient().postMultipart(
                serverUrl = server.url("/").toString().trimEnd('/'),
                path = "/upload",
                files = listOf(part),
                authorizationToken = "token",
            )
            assertTrue(response.getBoolean("ok"))
            assertEquals(1, opens)
            assertEquals(payload.size.toLong(), part.uploadedSize)
            assertEquals(sha256(payload), part.uploadedSha256)
            val request = server.takeRequest()
            assertEquals("POST", request.method)
            assertEquals("Bearer token", request.getHeader("Authorization"))
            assertTrue(request.getHeader("Transfer-Encoding") == "chunked")
            val body = request.body.readByteArray()
            assertTrue(body.size >= payload.size)
            val text = String(body, Charsets.ISO_8859_1)
            assertTrue(text.contains("filename=\"big.bin\""))
            assertTrue(text.contains("Content-Type: application/octet-stream"))
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun streamingMultipartEnforcesActualByteLimitWithoutDeclaredSize() {
        val server = MockWebServer()
        server.enqueue(MockResponse().setResponseCode(200).setBody("{}"))
        server.start()
        try {
            val huge = object : InputStream() {
                private var remaining = UploadFilePart.MAX_UPLOAD_FILE_BYTES.toInt() + 64 * 1024

                override fun read(): Int {
                    if (remaining <= 0) return -1
                    remaining -= 1
                    return 0
                }

                override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
                    if (remaining <= 0) return -1
                    val count = minOf(length, remaining, 64 * 1024)
                    java.util.Arrays.fill(buffer, offset, offset + count, 0)
                    remaining -= count
                    return count
                }
            }
            val part = UploadFilePart(
                name = "huge.bin",
                mediaType = "application/octet-stream",
                declaredSize = null,
                opener = { huge },
            )
            val error = runCatching {
                ApiClient().postMultipart(
                    serverUrl = server.url("/").toString().trimEnd('/'),
                    path = "/upload",
                    files = listOf(part),
                )
            }.exceptionOrNull()
            assertTrue("expected ApiException, got $error", error is ApiException)
            assertEquals("attachment_too_large", (error as ApiException).errorCode)
            assertEquals(413, error.statusCode)
            assertEquals(-1L, part.uploadedSize)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun declaredSizeOverLimitFailsBeforeOpeningTheStreamOrConnecting() {
        val server = MockWebServer()
        server.start()
        try {
            var opens = 0
            val part = UploadFilePart(
                name = "too-big.bin",
                mediaType = "application/octet-stream",
                declaredSize = UploadFilePart.MAX_UPLOAD_FILE_BYTES + 1,
                opener = {
                    opens += 1
                    ByteArray(0).inputStream()
                },
            )
            val error = runCatching {
                ApiClient().postMultipart(
                    serverUrl = server.url("/").toString().trimEnd('/'),
                    path = "/upload",
                    files = listOf(part),
                )
            }.exceptionOrNull() as ApiException
            assertEquals("attachment_too_large", error.errorCode)
            assertEquals(0, opens)
            assertEquals(0, server.requestCount)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun multipartRejectsMoreThanSixFilesBeforeNetwork() {
        val server = MockWebServer()
        server.start()
        try {
            val parts = (0..6).map { index ->
                UploadFilePart("f$index.txt", "text/plain", byteArrayOf(1))
            }
            val error = runCatching {
                ApiClient().postMultipart(
                    serverUrl = server.url("/").toString().trimEnd('/'),
                    path = "/upload",
                    files = parts,
                )
            }.exceptionOrNull() as ApiException
            assertEquals("attachment_limit", error.errorCode)
            assertEquals(0, server.requestCount)
        } finally {
            server.shutdown()
        }
    }

    @Test
    fun draftUploadAndCreateRequestUseUploadReferencesInsteadOfBase64() {
        val server = MockWebServer()
        server.enqueue(
            MockResponse().setResponseCode(200)
                .setHeader("Content-Type", "application/json")
                .setBody(
                    """{"uploadId":"up_1","attachments":[{"uploadId":"up_1","fileId":"file_a","name":"note.txt","mediaType":"text/plain","size":5,"sha256":"abc"}]}""",
                ),
        )
        server.enqueue(
            MockResponse().setResponseCode(200)
                .setHeader("Content-Type", "application/json")
                .setBody("""{"session":{"id":"sess_1","connectorId":"conn_1","runtime":"codex","runtimeId":"codex"}}"""),
        )
        server.start()
        try {
            val api = SessionsApi(ApiClient())
            val origin = server.url("/").toString().trimEnd('/')
            val part = UploadFilePart("note.txt", "text/plain", "hello".toByteArray())
            val draft = api.uploadDraftAttachments(origin, "token", listOf(part))
            assertEquals("up_1", draft.uploadId)
            assertEquals("file_a", draft.attachments.single().fileId)

            api.createAndStartSession(
                serverUrl = origin,
                authorizationToken = "token",
                request = RemoteSessionCreateAndStartRequest(
                    connectorId = "conn_1",
                    projectId = "proj_1",
                    runtime = "codex",
                    title = null,
                    cwd = null,
                    content = "",
                    selections = emptyMap(),
                    attachments = listOf(RemoteCreateAttachmentRef("up_1", "file_a")),
                    clientMessageId = "cm-1",
                ),
            )
            val uploadRequest = server.takeRequest()
            assertEquals("/api/v2/attachment-uploads", uploadRequest.path)
            assertEquals("POST", uploadRequest.method)
            val createRequest = server.takeRequest()
            assertEquals("/api/v2/sessions/create-and-start", createRequest.path)
            val createBody = JSONObject(createRequest.body.readUtf8())
            val attachments = createBody.getJSONArray("attachments")
            assertEquals(1, attachments.length())
            val attachment = attachments.getJSONObject(0)
            assertEquals("up_1", attachment.getString("uploadId"))
            assertEquals("file_a", attachment.getString("fileId"))
            assertFalse(attachment.has("contentBase64"))
            assertFalse(createBody.toString().contains("aGVsbG8="))
            assertNotNull(draft.attachments.single().sha256)
            assertEquals(5L, draft.attachments.single().size)
        } finally {
            server.shutdown()
        }
    }
}
