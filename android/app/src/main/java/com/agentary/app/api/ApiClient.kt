package com.agentary.app.api

import org.json.JSONArray
import org.json.JSONObject
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.FormBody
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody
import okhttp3.RequestBody.Companion.asRequestBody
import okhttp3.RequestBody.Companion.toRequestBody
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.net.HttpURLConnection
import java.net.URL
import java.util.concurrent.TimeUnit
import org.json.JSONException

class ApiClient(
    private val onUnauthorized: (accessToken: String) -> Unit = {},
    private val refreshAccessToken: (serverUrl: String, accessToken: String) -> String? = { _, _ -> null },
) {
    fun requireHtmlDocument(
        serverUrl: String,
        path: String = "/",
    ) {
        try {
            val origin = requireNotNull(normalizeServerOrigin(serverUrl)) {
                "Server URL must be an HTTP(S) origin."
            }
            val normalizedPath = if (path.startsWith('/')) path else "/$path"
            val request = Request.Builder()
                .url("$origin$normalizedPath")
                .header("Accept", "text/html")
                .header("ngrok-skip-browser-warning", "true")
                .get()
                .build()

            JSON_HTTP_CLIENT.newCall(request).execute().use { response ->
                val contentType = response.header("Content-Type").orEmpty()
                if (!response.isSuccessful || !contentType.contains("text/html", ignoreCase = true)) {
                    throw ApiException(
                        message = "The web login is unavailable at $origin. Check the server's web login deployment.",
                        statusCode = response.code,
                    )
                }
            }
        } catch (exc: ApiException) {
            throw exc
        } catch (exc: IllegalArgumentException) {
            throw ApiException("The server URL is invalid.", cause = exc)
        } catch (exc: IOException) {
            throw ApiException("Could not reach the server. Check the URL and network.", cause = exc)
        }
    }

    fun getJson(
        serverUrl: String,
        path: String,
        authorizationToken: String? = null,
    ): JSONObject {
        return requestJson(
            serverUrl = serverUrl,
            path = path,
            method = "GET",
            bodyText = null,
            authorizationToken = authorizationToken,
        )
    }

    fun postJson(
        serverUrl: String,
        path: String,
        body: JSONObject,
        authorizationToken: String? = null,
        readTimeoutSeconds: Long? = null,
        headers: Map<String, String> = emptyMap(),
    ): JSONObject {
        return requestJson(
            serverUrl = serverUrl,
            path = path,
            method = "POST",
            bodyText = body.toString(),
            authorizationToken = authorizationToken,
            readTimeoutSeconds = readTimeoutSeconds,
            headers = headers,
        )
    }

    internal fun postJsonFile(
        serverUrl: String,
        path: String,
        body: File,
        authorizationToken: String,
    ): JSONObject = requestJson(
        serverUrl = serverUrl,
        path = path,
        method = "POST",
        bodyText = null,
        authorizationToken = authorizationToken,
        readTimeoutSeconds = 180,
        requestBody = body.asRequestBody(JSON_MEDIA_TYPE),
    )

    fun postForm(
        serverUrl: String,
        path: String,
        fields: Map<String, String>,
    ): JSONObject {
        val body = FormBody.Builder().apply {
            fields.forEach { (name, value) -> add(name, value) }
        }.build()
        return requestJson(
            serverUrl = serverUrl,
            path = path,
            method = "POST",
            bodyText = null,
            authorizationToken = null,
            requestBody = body,
        )
    }

    fun postJson(
        serverUrl: String,
        path: String,
        body: JSONArray,
        authorizationToken: String? = null,
    ): JSONObject {
        return requestJson(
            serverUrl = serverUrl,
            path = path,
            method = "POST",
            bodyText = body.toString(),
            authorizationToken = authorizationToken,
        )
    }

    fun postJson(
        serverUrl: String,
        path: String,
        authorizationToken: String? = null,
    ): JSONObject {
        return requestJson(
            serverUrl = serverUrl,
            path = path,
            method = "POST",
            bodyText = null,
            authorizationToken = authorizationToken,
        )
    }

    fun patchJson(
        serverUrl: String,
        path: String,
        body: JSONObject,
        authorizationToken: String? = null,
    ): JSONObject {
        return requestJson(
            serverUrl = serverUrl,
            path = path,
            method = "PATCH",
            bodyText = body.toString(),
            authorizationToken = authorizationToken,
        )
    }

    fun putJson(
        serverUrl: String,
        path: String,
        body: JSONObject,
        authorizationToken: String? = null,
    ): JSONObject {
        return requestJson(
            serverUrl = serverUrl,
            path = path,
            method = "PUT",
            bodyText = body.toString(),
            authorizationToken = authorizationToken,
        )
    }

    fun deleteJson(
        serverUrl: String,
        path: String,
        authorizationToken: String? = null,
    ): JSONObject {
        return requestJson(
            serverUrl = serverUrl,
            path = path,
            method = "DELETE",
            bodyText = null,
            authorizationToken = authorizationToken,
        )
    }

    fun postMultipart(
        serverUrl: String,
        path: String,
        files: List<UploadFilePart>,
        authorizationToken: String? = null,
    ): JSONObject {
        if (files.isEmpty()) {
            throw ApiException("No files were selected for upload.", statusCode = 422)
        }
        if (files.size > MULTIPART_FILE_LIMIT) {
            throw ApiException(
                "At most $MULTIPART_FILE_LIMIT files can be uploaded at once.",
                statusCode = 422,
                errorCode = "attachment_limit",
            )
        }
        files.forEach { file ->
            if ((file.declaredSize ?: 0L) > MAX_UPLOAD_FILE_BYTES) {
                throw ApiException(
                    "file '${file.name}' exceeds ${MAX_UPLOAD_FILE_BYTES / (1024 * 1024)} MB",
                    statusCode = 413,
                    errorCode = "attachment_too_large",
                )
            }
        }
        return withTokenRefresh(serverUrl, authorizationToken) { token ->
            postMultipartOnce(serverUrl, path, files, token)
        }
    }

    private fun postMultipartOnce(
        serverUrl: String,
        path: String,
        files: List<UploadFilePart>,
        authorizationToken: String?,
    ): JSONObject {
        return try {
            val endpoint = URL(apiUrl(serverUrl, path))
            val boundary = "AA-${System.currentTimeMillis()}"
            val connection = (endpoint.openConnection() as HttpURLConnection).apply {
                requestMethod = "POST"
                connectTimeout = 10_000
                readTimeout = 120_000
                doOutput = true
                setChunkedStreamingMode(MULTIPART_CHUNK_BYTES)
                setRequestProperty("Accept", "application/json")
                setRequestProperty("Content-Type", "multipart/form-data; boundary=$boundary")
                setRequestProperty("ngrok-skip-browser-warning", "true")
                if (!authorizationToken.isNullOrBlank()) {
                    setRequestProperty("Authorization", "Bearer $authorizationToken")
                }
            }
            try {
                connection.outputStream.use { output ->
                    files.forEach { file ->
                        output.write("--$boundary\r\n".toByteArray(Charsets.UTF_8))
                        output.write(
                            "Content-Disposition: form-data; name=\"files\"; filename=\"${file.name.httpQuoted()}\"\r\n"
                                .toByteArray(Charsets.UTF_8),
                        )
                        output.write("Content-Type: ${file.mediaType.ifBlank { "application/octet-stream" }}\r\n\r\n".toByteArray(Charsets.UTF_8))
                        val digest = java.security.MessageDigest.getInstance("SHA-256")
                        var total = 0L
                        file.open().use { input ->
                            val buffer = ByteArray(MULTIPART_CHUNK_BYTES)
                            while (true) {
                                val read = input.read(buffer)
                                if (read < 0) break
                                if (read == 0) continue
                                total += read
                                if (total > MAX_UPLOAD_FILE_BYTES) {
                                    throw ApiException(
                                        "file '${file.name}' exceeds ${MAX_UPLOAD_FILE_BYTES / (1024 * 1024)} MB",
                                        statusCode = 413,
                                        errorCode = "attachment_too_large",
                                    )
                                }
                                digest.update(buffer, 0, read)
                                output.write(buffer, 0, read)
                            }
                        }
                        if (total == 0L) {
                            throw ApiException(
                                "file '${file.name}' is empty",
                                statusCode = 422,
                                errorCode = "attachment_empty",
                            )
                        }
                        file.uploadedSize = total
                        file.uploadedSha256 = digest.digest().joinToString("") { "%02x".format(it) }
                        output.write("\r\n".toByteArray(Charsets.UTF_8))
                    }
                    output.write("--$boundary--\r\n".toByteArray(Charsets.UTF_8))
                }
                val responseCode = connection.responseCode
                val responseText = readResponseText(connection, responseCode)
                if (responseCode !in 200..299) {
                    throw ApiException(
                        message = parseErrorMessage(responseText) ?: defaultErrorMessage(responseCode),
                        statusCode = responseCode,
                        errorCode = parseErrorCode(responseText),
                    )
                }
                if (responseText.isBlank()) JSONObject() else JSONObject(responseText)
            } finally {
                connection.disconnect()
            }
        } catch (exc: ApiException) {
            throw exc
        } catch (exc: IOException) {
            throw ApiException("Could not reach the server. Check the URL and network.", cause = exc)
        }
    }

    private fun requestJson(
        serverUrl: String,
        path: String,
        method: String,
        bodyText: String?,
        authorizationToken: String?,
        readTimeoutSeconds: Long? = null,
        requestBody: RequestBody? = null,
        headers: Map<String, String> = emptyMap(),
    ): JSONObject {
        return withTokenRefresh(serverUrl, authorizationToken) { token ->
            requestJsonOnce(serverUrl, path, method, bodyText, token, readTimeoutSeconds, requestBody, headers)
        }
    }

    private fun requestJsonOnce(
        serverUrl: String,
        path: String,
        method: String,
        bodyText: String?,
        authorizationToken: String?,
        readTimeoutSeconds: Long?,
        requestBody: RequestBody?,
        headers: Map<String, String> = emptyMap(),
    ): JSONObject {
        return try {
            val resolvedRequestBody = requestBody ?: when {
                bodyText != null -> bodyText.toRequestBody(JSON_MEDIA_TYPE)
                method == "POST" || method == "PUT" || method == "PATCH" -> EMPTY_JSON_BODY
                else -> null
            }
            val httpClient = if (readTimeoutSeconds == null) {
                JSON_HTTP_CLIENT
            } else {
                JSON_HTTP_CLIENT.newBuilder()
                    .readTimeout(readTimeoutSeconds, TimeUnit.SECONDS)
                    .build()
            }

            val url = apiUrl(serverUrl, path)
            val request = Request.Builder()
                .url(url)
                .header("Accept", "application/json")
                .header("ngrok-skip-browser-warning", "true")
                .method(method, resolvedRequestBody)
                .apply {
                    if (!authorizationToken.isNullOrBlank()) {
                        header("Authorization", "Bearer $authorizationToken")
                    }
                    headers.forEach { (name, value) -> header(name, value) }
                }
                .build()

            httpClient.newCall(request).execute().use { response ->
                val responseText = response.body?.string().orEmpty()
                if (!response.isSuccessful) {
                    throw ApiException(
                        message = parseErrorMessage(responseText) ?: defaultErrorMessage(response.code),
                        statusCode = response.code,
                        errorCode = parseErrorCode(responseText),
                    )
                }
                return parseJsonResponse(responseText)
            }
        } catch (exc: ApiException) {
            throw exc
        } catch (exc: IllegalArgumentException) {
            throw ApiException("The server URL is invalid.", cause = exc)
        } catch (exc: IOException) {
            throw ApiException("Could not reach the server. Check the URL and network.", cause = exc)
        }
    }

    /**
     * Streams a GET response to [consume]. A 401 refreshes the access token and
     * calls [consume] again from the start, so it must not keep partial state
     * between attempts.
     */
    fun <T> downloadStream(
        serverUrl: String,
        url: String,
        authorizationToken: String? = null,
        consume: (InputStream) -> T,
    ): T = downloadStream(serverUrl, url, authorizationToken, null, consume)

    internal fun <T> downloadStream(
        serverUrl: String,
        url: String,
        authorizationToken: String?,
        acceptedContentType: String?,
        consume: (InputStream) -> T,
    ): T = withTokenRefresh(serverUrl, authorizationToken) { token ->
        downloadStreamOnce(url, token, acceptedContentType, consume)
    }

    private fun <T> downloadStreamOnce(
        url: String,
        authorizationToken: String?,
        acceptedContentType: String?,
        consume: (InputStream) -> T,
    ): T {
        return try {
            val request = Request.Builder()
                .url(url)
                .header("ngrok-skip-browser-warning", "true")
                .get()
                .apply {
                    if (!authorizationToken.isNullOrBlank()) {
                        header("Authorization", "Bearer $authorizationToken")
                    }
                }
                .build()
            DOWNLOAD_HTTP_CLIENT.newCall(request).execute().use { response ->
                if (!response.isSuccessful) {
                    val responseText = response.body?.string().orEmpty()
                    throw ApiException(
                        message = parseErrorMessage(responseText) ?: defaultErrorMessage(response.code),
                        statusCode = response.code,
                        errorCode = parseErrorCode(responseText),
                    )
                }
                val body = response.body ?: throw ApiException("The server returned an empty file.", response.code)
                val actualContentType = response.header("Content-Type")?.substringBefore(';')?.trim()
                if (acceptedContentType != null && !acceptedContentType.equals(actualContentType, ignoreCase = true)) {
                    throw ApiException("Unexpected file content type.", response.code)
                }
                body.byteStream().use(consume)
            }
        } catch (exc: ApiException) {
            throw exc
        } catch (exc: IllegalArgumentException) {
            throw ApiException("The server URL is invalid.", cause = exc)
        } catch (exc: IOException) {
            throw ApiException("Could not reach the server. Check the URL and network.", cause = exc)
        }
    }

    private fun <T> withTokenRefresh(
        serverUrl: String,
        authorizationToken: String?,
        request: (String?) -> T,
    ): T {
        try {
            return request(authorizationToken)
        } catch (exc: ApiException) {
            if (!shouldNotifyUnauthorized(exc.statusCode ?: 0, authorizationToken)) throw exc
            val refreshedToken = refreshAccessToken(serverUrl, authorizationToken.orEmpty())
            if (refreshedToken.isNullOrBlank()) {
                notifyUnauthorized(401, authorizationToken)
                throw exc
            }
            try {
                return request(refreshedToken)
            } catch (retry: ApiException) {
                notifyUnauthorized(retry.statusCode ?: 0, refreshedToken)
                throw retry
            }
        }
    }

    internal fun notifyUnauthorized(statusCode: Int, authorizationToken: String?) {
        if (!shouldNotifyUnauthorized(statusCode, authorizationToken)) return
        runCatching { onUnauthorized(authorizationToken.orEmpty()) }
    }

    private companion object {
        val JSON_MEDIA_TYPE = "application/json; charset=utf-8".toMediaType()
        val EMPTY_JSON_BODY = ByteArray(0).toRequestBody(JSON_MEDIA_TYPE)
        // The session screen fires several parallel reads (snapshot, live
        // domains, realtime recovery) plus a WebSocket on the same host; the
        // OkHttp default of 5 per host queued the snapshot behind them.
        val JSON_DISPATCHER = okhttp3.Dispatcher().apply {
            maxRequests = 64
            maxRequestsPerHost = 16
        }
        val JSON_HTTP_CLIENT: OkHttpClient = OkHttpClient.Builder()
            .dispatcher(JSON_DISPATCHER)
            .connectTimeout(10, TimeUnit.SECONDS)
            .readTimeout(15, TimeUnit.SECONDS)
            .build()
        val DOWNLOAD_HTTP_CLIENT: OkHttpClient = JSON_HTTP_CLIENT.newBuilder()
            .readTimeout(60, TimeUnit.SECONDS)
            .build()
    }

    private fun readResponseText(connection: HttpURLConnection, responseCode: Int): String {
        val stream = if (responseCode in 200..299) {
            connection.inputStream
        } else {
            connection.errorStream
        }
        return stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
    }

    private fun parseErrorCode(responseText: String): String? = runCatching {
        val body = JSONObject(responseText)
        (body.optJSONObject("detail") ?: body).optString("code").takeIf(String::isNotBlank)
    }.getOrNull()

    private fun parseErrorMessage(responseText: String): String? {
        return runCatching {
            val detail = JSONObject(responseText).opt("detail")
            when (detail) {
                is String -> detail.takeIf { it.isNotBlank() }
                is JSONObject -> detail.optString("message")
                    .ifBlank { detail.optString("code") }
                    .takeIf { it.isNotBlank() }
                is JSONArray -> detail.optJSONObject(0)
                    ?.optString("msg")
                    ?.takeIf { it.isNotBlank() }
                else -> detail?.toString()?.takeIf { it.isNotBlank() }
            }
        }.getOrNull()
    }

    private fun parseJsonResponse(responseText: String): JSONObject {
        if (responseText.isBlank()) return JSONObject()
        return try {
            JSONObject(responseText)
        } catch (exc: JSONException) {
            throw ApiException("The server returned an invalid response.", cause = exc)
        }
    }

    private fun defaultErrorMessage(statusCode: Int): String {
        return when (statusCode) {
            401 -> "Unauthorized request."
            404 -> "Endpoint was not found on this server."
            else -> "Request failed with status $statusCode."
        }
    }

    private fun String.httpQuoted(): String {
        return replace("\\", "\\\\").replace("\"", "\\\"").replace("\r", "").replace("\n", "")
    }

    private fun String.isJsonContentType(): Boolean {
        return contains("application/json", ignoreCase = true) ||
            contains("+json", ignoreCase = true)
    }
}

internal fun shouldNotifyUnauthorized(statusCode: Int, authorizationToken: String?): Boolean {
    return statusCode == 401 && !authorizationToken.isNullOrBlank()
}

class UploadFilePart(
    val name: String,
    val mediaType: String,
    val declaredSize: Long? = null,
    private val opener: () -> InputStream,
) {
    constructor(name: String, mediaType: String, bytes: ByteArray) : this(
        name = name,
        mediaType = mediaType,
        declaredSize = bytes.size.toLong(),
        opener = { java.io.ByteArrayInputStream(bytes) },
    )

    /** Actual byte count and SHA-256 measured while streaming this part. */
    @Volatile
    var uploadedSize: Long = -1L
        internal set

    @Volatile
    var uploadedSha256: String? = null
        internal set

    internal fun open(): InputStream = opener()

    companion object {
        const val MULTIPART_FILE_LIMIT = 6
        const val MAX_UPLOAD_FILE_BYTES = 25L * 1024L * 1024L
        private const val MULTIPART_CHUNK_BYTES = 64 * 1024

        fun fromFile(
            file: java.io.File,
            name: String,
            mediaType: String,
        ): UploadFilePart = UploadFilePart(
            name = name,
            mediaType = mediaType,
            declaredSize = file.length(),
            opener = { file.inputStream() },
        )
    }
}

private const val MULTIPART_FILE_LIMIT = UploadFilePart.MULTIPART_FILE_LIMIT
private const val MAX_UPLOAD_FILE_BYTES = UploadFilePart.MAX_UPLOAD_FILE_BYTES
private const val MULTIPART_CHUNK_BYTES = 64 * 1024

class ApiException(
    override val message: String,
    val statusCode: Int? = null,
    cause: Throwable? = null,
    val errorCode: String? = null,
) : Exception(message, cause)
