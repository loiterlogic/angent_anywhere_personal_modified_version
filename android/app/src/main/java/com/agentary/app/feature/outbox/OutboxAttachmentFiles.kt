package com.agentary.app.feature.outbox

import com.agentary.app.api.UploadFilePart
import java.io.File
import java.util.UUID

/**
 * App-private storage for attachment bytes waiting in the Outbox. Pending
 * uploads live in files next to the Room database instead of Base64 columns,
 * so large attachments no longer inflate SQLite rows or heap usage.
 */
class OutboxAttachmentFiles(
    private val directory: File,
) {
    fun save(part: UploadFilePart): String? {
        return runCatching {
            if (!directory.exists() && !directory.mkdirs()) {
                error("could not create outbox attachment directory")
            }
            val target = File(directory, "att_${UUID.randomUUID()}.bin")
            val temporary = File(directory, ".${target.name}.part")
            try {
                part.open().use { input ->
                    temporary.outputStream().use { output ->
                        input.copyTo(output, DEFAULT_BUFFER_SIZE)
                    }
                }
                if (temporary.length() == 0L) {
                    error("attachment is empty")
                }
                if (!temporary.renameTo(target)) {
                    error("could not publish outbox attachment")
                }
                target.absolutePath
            } catch (error: Exception) {
                temporary.delete()
                target.delete()
                throw error
            }
        }.getOrNull()
    }

    fun delete(path: String?) {
        if (path.isNullOrBlank()) return
        runCatching { File(path).delete() }
    }
}
