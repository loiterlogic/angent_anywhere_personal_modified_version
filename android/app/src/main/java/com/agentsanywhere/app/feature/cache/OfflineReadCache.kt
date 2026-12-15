package com.agentsanywhere.app.feature.cache

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import com.agentsanywhere.app.api.normalizeServerOrigin
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import java.io.DataInputStream
import java.io.File
import java.io.FileOutputStream
import java.net.URI
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.KeyStore
import java.security.MessageDigest
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** A disposable read cache, never the source of truth for drafts, mutations or permissions. */
interface OfflineReadStore {
    suspend fun read(scope: String, key: String): ByteArray?
    suspend fun write(scope: String, key: String, bytes: ByteArray)
    suspend fun remove(scope: String, key: String)
    suspend fun clearScope(scope: String)
}

internal fun offlineAccountScope(serverUrl: String, userId: String): String? {
    if (userId.isBlank()) return null
    val origin = normalizeServerOrigin(serverUrl)?.let(::URI) ?: return null
    val defaultPort = if (origin.scheme == "https") 443 else 80
    val canonical = if (origin.port == defaultPort) {
        URI(origin.scheme, null, origin.host, -1, null, null, null).toString()
    } else origin.toString()
    return cacheDigest("$canonical\u0000$userId")
}

internal class OfflineReadCache internal constructor(
    private val directory: File,
    private val namespace: String,
    private val maxEntries: Int,
    private val maxEntryBytes: Int,
    private val maxTotalBytes: Long,
    private val ttlMillis: Long,
    private val keyProvider: () -> SecretKey,
    private val clock: () -> Long = System::currentTimeMillis,
) : OfflineReadStore {
    constructor(
        context: Context,
        namespace: String,
        maxEntries: Int,
        maxEntryBytes: Int,
        maxTotalBytes: Long,
        ttlMillis: Long,
    ) : this(
        directory = File(context.noBackupFilesDir, "offline-reads/${cacheDigest(namespace)}"),
        namespace = namespace,
        maxEntries = maxEntries,
        maxEntryBytes = maxEntryBytes,
        maxTotalBytes = maxTotalBytes,
        ttlMillis = ttlMillis,
        keyProvider = { deviceCacheKey("aa.offline-read.${cacheDigest(namespace)}") },
    )

    private val maxFileBytes = maxEntryBytes.toLong() + IV_BYTES + TAG_BITS / 8

    init {
        require(maxEntries > 0 && maxEntryBytes > 0 && maxTotalBytes > 0 && ttlMillis > 0)
    }

    override suspend fun read(scope: String, key: String): ByteArray? = disk {
        val file = entry(scope, key)
        if (!file.isFile) return@disk null
        try {
            val length = file.length()
            if (expired(file, clock()) || length !in (IV_BYTES + TAG_BITS / 8L)..maxFileBytes) {
                file.delete()
                return@disk null
            }
            // Do not allocate an unbounded array even if cache storage is corrupt.
            val sealed = ByteArray(length.toInt())
            DataInputStream(file.inputStream()).use { it.readFully(sealed) }
            cipher(Cipher.DECRYPT_MODE, scope, key, sealed.copyOfRange(0, IV_BYTES))
                .doFinal(sealed, IV_BYTES, sealed.size - IV_BYTES)
        } catch (_: Exception) {
            // App restore, a missing key or a corrupt cache is a miss.
            file.delete()
            null
        }
    }

    override suspend fun write(scope: String, key: String, bytes: ByteArray) {
        if (bytes.size > maxEntryBytes || bytes.size.toLong() + IV_BYTES + TAG_BITS / 8 > maxTotalBytes) return
        disk {
            val file = entry(scope, key)
            val parent = checkNotNull(file.parentFile)
            if (!parent.isDirectory && !parent.mkdirs()) return@disk
            val cipher = cipher(Cipher.ENCRYPT_MODE, scope, key)
            check(cipher.iv.size == IV_BYTES)
            val sealed = cipher.doFinal(bytes)
            currentCoroutineContext().ensureActive()
            // One scratch file per namespace: an interrupted process writes at most one orphan.
            val scratch = File(directory, ".inflight")
            try {
                FileOutputStream(scratch).use { output ->
                    output.write(cipher.iv)
                    output.write(sealed)
                    output.fd.sync()
                }
                val now = clock()
                check(scratch.setLastModified(now))
                currentCoroutineContext().ensureActive()
                Files.move(scratch.toPath(), file.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
                prune(now, keep = file)
            } finally {
                scratch.delete()
            }
        }
    }

    override suspend fun remove(scope: String, key: String) {
        disk { entry(scope, key).delete() }
    }

    override suspend fun clearScope(scope: String) {
        disk {
            File(directory, ".inflight").delete()
            val parent = scopeDirectory(scope)
            parent.listFiles()?.forEach { if (it.isFile) it.delete() }
            parent.delete()
        }
    }

    private fun prune(now: Long, keep: File) {
        val entries = directory.listFiles().orEmpty().asSequence().filter { it.isDirectory }
            .flatMap { owner -> owner.listFiles().orEmpty().asSequence() }
            .filter { it.isFile && it.name.matches(entryName) }
            .sortedWith(compareByDescending<File> { it == keep }.thenByDescending(File::lastModified))
        var count = 0
        var bytes = 0L
        for (file in entries) {
            val length = file.length()
            if (expired(file, now) || length > maxFileBytes || count >= maxEntries || length > maxTotalBytes - bytes) {
                file.delete()
            } else {
                count++
                bytes += length
            }
        }
        directory.listFiles()?.forEach { if (it.isDirectory) it.delete() }
    }

    private fun expired(file: File, now: Long): Boolean {
        val modified = file.lastModified()
        return modified <= 0L || modified > now || now - modified >= ttlMillis
    }

    // Scope/key never become path components; authenticated encryption also rejects swapped files.
    private fun scopeDirectory(scope: String) = File(directory, cacheDigest(scope))
    private fun entry(scope: String, key: String) = File(scopeDirectory(scope), "${cacheDigest(key)}.bin")

    private fun cipher(mode: Int, scope: String, key: String, iv: ByteArray? = null): Cipher =
        Cipher.getInstance("AES/GCM/NoPadding").apply {
            if (iv == null) init(mode, keyProvider()) else init(mode, keyProvider(), GCMParameterSpec(TAG_BITS, iv))
            updateAAD("aa-offline-v1:${cacheDigest(namespace)}:${cacheDigest(scope)}:${cacheDigest(key)}".toByteArray(Charsets.UTF_8))
        }

    private suspend fun <T> disk(action: suspend () -> T): T? = withContext(Dispatchers.IO) {
        // Serialize storage operations even when an account/controller is being replaced.
        diskMutex.withLock {
            try {
                action()
            } catch (cancellation: CancellationException) {
                throw cancellation
            } catch (_: Exception) {
                null
            }
        }
    }

    private companion object {
        const val IV_BYTES = 12
        const val TAG_BITS = 128
        val entryName = Regex("[0-9a-f]{64}\\.bin")
        val diskMutex = Mutex()
    }
}

private fun cacheDigest(value: String): String =
    MessageDigest.getInstance("SHA-256").digest(value.toByteArray(Charsets.UTF_8))
        .joinToString("") { "%02x".format(it.toInt() and 0xff) }

private fun deviceCacheKey(alias: String): SecretKey {
    val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
    (store.getKey(alias, null) as? SecretKey)?.let { return it }
    return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
        init(KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build())
        generateKey()
    }
}
