package com.agentsanywhere.app.feature.outbox

import android.content.ContentValues
import android.content.Context
import android.database.Cursor
import android.database.sqlite.SQLiteDatabase
import android.database.sqlite.SQLiteOpenHelper
import java.util.UUID

/**
 * Durable account-scoped outbox for sends and notice responses.
 *
 * The database never stores access tokens or credentials. Rows are keyed by an
 * account scope derived from server origin + user id, so switching accounts or
 * signing out cannot flush another account's pending actions.
 */
class OutboxStore(
    context: Context,
    name: String = DEFAULT_NAME,
    private val now: () -> Long = { System.currentTimeMillis() },
    private val idFactory: () -> String = { UUID.randomUUID().toString() },
) {
    private val helper = Helper(context.applicationContext, name)

    @Synchronized
    fun enqueue(
        scope: String,
        sessionId: String,
        kind: OutboxKind,
        idempotencyKey: String,
        payload: String,
        createdAt: Long = now(),
    ): OutboxAction? {
        require(scope.isNotBlank()) { "scope is required" }
        require(sessionId.isNotBlank()) { "sessionId is required" }
        require(idempotencyKey.isNotBlank()) { "idempotencyKey is required" }
        val db = helper.writableDatabase
        db.beginTransaction()
        try {
            if (isRevokedLocked(db, scope, sessionId)) return null
            findLocked(db, scope, kind, idempotencyKey)?.let {
                db.setTransactionSuccessful()
                return it
            }
            val values = ContentValues().apply {
                put("id", idFactory())
                put("scope", scope)
                put("session_id", sessionId)
                put("kind", kind.wire)
                put("idempotency_key", idempotencyKey)
                put("payload", payload)
                put("state", OutboxState.Pending.wire)
                put("attempts", 0)
                put("next_attempt_at", createdAt)
                put("lease_until", 0L)
                put("created_at", createdAt)
                put("updated_at", createdAt)
            }
            db.insertOrThrow(TABLE_ACTIONS, null, values)
            val created = findLocked(db, scope, kind, idempotencyKey)
                ?: error("Outbox action disappeared after insert.")
            db.setTransactionSuccessful()
            return created
        } finally {
            db.endTransaction()
        }
    }

    /**
     * Atomically leases due pending actions. Two dispatchers cannot claim the
     * same row before the lease expires, even after a process restart.
     */
    @Synchronized
    fun claimDue(
        scope: String,
        now: Long = this.now(),
        leaseMillis: Long = DEFAULT_LEASE_MILLIS,
        limit: Int = 8,
    ): List<OutboxAction> {
        if (limit <= 0) return emptyList()
        val db = helper.writableDatabase
        db.beginTransaction()
        try {
            val ids = ArrayList<String>(limit)
            db.rawQuery(
                "SELECT id FROM $TABLE_ACTIONS WHERE scope=? AND state=? AND next_attempt_at<=? AND lease_until<=? " +
                    "ORDER BY created_at, id LIMIT ?",
                arrayOf(scope, OutboxState.Pending.wire, now.toString(), now.toString(), limit.toString()),
            ).use { cursor ->
                while (cursor.moveToNext()) ids += cursor.getString(0)
            }
            val leased = ArrayList<OutboxAction>(ids.size)
            for (id in ids) {
                val update = ContentValues().apply {
                    put("lease_until", now + leaseMillis)
                    put("updated_at", now)
                }
                db.update(TABLE_ACTIONS, update, "id=?", arrayOf(id))
                findByIdLocked(db, id)?.let(leased::add)
            }
            db.setTransactionSuccessful()
            return leased
        } finally {
            db.endTransaction()
        }
    }

    @Synchronized
    fun complete(id: String) {
        helper.writableDatabase.delete(TABLE_ACTIONS, "id=?", arrayOf(id))
    }

    @Synchronized
    fun completeByKey(scope: String, kind: OutboxKind, idempotencyKey: String): Boolean {
        return helper.writableDatabase.delete(
            TABLE_ACTIONS,
            "scope=? AND kind=? AND idempotency_key=?",
            arrayOf(scope, kind.wire, idempotencyKey),
        ) > 0
    }

    /** Returns an action back to the queue without counting an attempt. */
    @Synchronized
    fun release(id: String) {
        val update = ContentValues().apply {
            put("lease_until", 0L)
            put("updated_at", now())
        }
        helper.writableDatabase.update(TABLE_ACTIONS, update, "id=?", arrayOf(id))
    }

    @Synchronized
    fun fail(id: String, retryable: Boolean, error: String?, at: Long = now()) {
        val db = helper.writableDatabase
        db.beginTransaction()
        try {
            val current = findByIdLocked(db, id) ?: return
            val attempts = current.attempts + 1
            val update = ContentValues().apply {
                put("attempts", attempts)
                put("lease_until", 0L)
                put("updated_at", at)
                put("last_error", error?.take(MAX_ERROR_CHARS))
                if (retryable) {
                    put("state", OutboxState.Pending.wire)
                    put("next_attempt_at", at + retryDelayMillis(attempts))
                } else {
                    put("state", OutboxState.Failed.wire)
                    put("next_attempt_at", at)
                }
            }
            db.update(TABLE_ACTIONS, update, "id=?", arrayOf(id))
            db.setTransactionSuccessful()
        } finally {
            db.endTransaction()
        }
    }

    @Synchronized
    fun pending(scope: String, sessionId: String? = null): List<OutboxAction> {
        val selection = if (sessionId == null) {
            "scope=? AND state=?" to arrayOf(scope, OutboxState.Pending.wire)
        } else {
            "scope=? AND session_id=? AND state=?" to arrayOf(scope, sessionId, OutboxState.Pending.wire)
        }
        return query(selection.first, selection.second)
    }

    @Synchronized
    fun find(scope: String, kind: OutboxKind, idempotencyKey: String): OutboxAction? {
        return findLocked(helper.readableDatabase, scope, kind, idempotencyKey)
    }

    @Synchronized
    fun counts(scope: String): OutboxCounts {
        val counts = mutableMapOf<String, Int>()
        helper.readableDatabase.rawQuery(
            "SELECT state, COUNT(*) FROM $TABLE_ACTIONS WHERE scope=? GROUP BY state",
            arrayOf(scope),
        ).use { cursor ->
            while (cursor.moveToNext()) counts[cursor.getString(0)] = cursor.getInt(1)
        }
        return OutboxCounts(
            pending = counts[OutboxState.Pending.wire] ?: 0,
            failed = counts[OutboxState.Failed.wire] ?: 0,
        )
    }

    @Synchronized
    fun isRevoked(scope: String, sessionId: String): Boolean {
        return isRevokedLocked(helper.readableDatabase, scope, sessionId)
    }

    /**
     * Deletes queued actions for a revoked/deleted session and keeps a
     * tombstone so a late enqueue from an old screen or receiver is rejected.
     */
    @Synchronized
    fun revokeSession(scope: String, sessionId: String, revokedAt: Long = now()) {
        val db = helper.writableDatabase
        db.beginTransaction()
        try {
            db.delete(TABLE_ACTIONS, "scope=? AND session_id=?", arrayOf(scope, sessionId))
            val values = ContentValues().apply {
                put("scope", scope)
                put("session_id", sessionId)
                put("revoked_at", revokedAt)
            }
            db.insertWithOnConflict(TABLE_REVOKED, null, values, SQLiteDatabase.CONFLICT_REPLACE)
            db.execSQL(
                "DELETE FROM $TABLE_REVOKED WHERE scope=? AND rowid NOT IN " +
                    "(SELECT rowid FROM $TABLE_REVOKED WHERE scope=? ORDER BY revoked_at DESC LIMIT ?)",
                arrayOf(scope, scope, MAX_TOMBSTONES.toString()),
            )
            db.setTransactionSuccessful()
        } finally {
            db.endTransaction()
        }
    }

    /** Clears queued work on logout/account switch; tombstones remain bounded per scope. */
    @Synchronized
    fun clearScope(scope: String) {
        helper.writableDatabase.delete(TABLE_ACTIONS, "scope=?", arrayOf(scope))
    }

    @Synchronized
    fun close() {
        helper.close()
    }

    private fun query(selection: String, args: Array<String>): List<OutboxAction> {
        val found = ArrayList<OutboxAction>()
        helper.readableDatabase.query(
            TABLE_ACTIONS,
            COLUMNS,
            selection,
            args,
            null,
            null,
            "created_at, id",
        ).use { cursor ->
            while (cursor.moveToNext()) found += cursor.toAction()
        }
        return found
    }

    private fun findLocked(db: SQLiteDatabase, scope: String, kind: OutboxKind, key: String): OutboxAction? {
        db.query(
            TABLE_ACTIONS,
            COLUMNS,
            "scope=? AND kind=? AND idempotency_key=?",
            arrayOf(scope, kind.wire, key),
            null,
            null,
            null,
            "1",
        ).use { cursor ->
            return if (cursor.moveToFirst()) cursor.toAction() else null
        }
    }

    private fun findByIdLocked(db: SQLiteDatabase, id: String): OutboxAction? {
        db.query(
            TABLE_ACTIONS,
            COLUMNS,
            "id=?",
            arrayOf(id),
            null,
            null,
            null,
            "1",
        ).use { cursor ->
            return if (cursor.moveToFirst()) cursor.toAction() else null
        }
    }

    private fun isRevokedLocked(db: SQLiteDatabase, scope: String, sessionId: String): Boolean {
        db.rawQuery(
            "SELECT 1 FROM $TABLE_REVOKED WHERE scope=? AND session_id=? LIMIT 1",
            arrayOf(scope, sessionId),
        ).use { cursor ->
            return cursor.moveToFirst()
        }
    }

    private fun Cursor.toAction(): OutboxAction {
        val kindWire = getString(getColumnIndexOrThrow("kind"))
        return OutboxAction(
            id = getString(getColumnIndexOrThrow("id")),
            scope = getString(getColumnIndexOrThrow("scope")),
            sessionId = getString(getColumnIndexOrThrow("session_id")),
            kind = OutboxKind.entries.firstOrNull { it.wire == kindWire }
                ?: error("Unknown outbox kind: $kindWire"),
            idempotencyKey = getString(getColumnIndexOrThrow("idempotency_key")),
            payload = getString(getColumnIndexOrThrow("payload")),
            state = OutboxState.entries.firstOrNull { it.wire == getString(getColumnIndexOrThrow("state")) }
                ?: OutboxState.Pending,
            attempts = getInt(getColumnIndexOrThrow("attempts")),
            nextAttemptAt = getLong(getColumnIndexOrThrow("next_attempt_at")),
            leaseUntil = getLong(getColumnIndexOrThrow("lease_until")),
            createdAt = getLong(getColumnIndexOrThrow("created_at")),
            updatedAt = getLong(getColumnIndexOrThrow("updated_at")),
            lastError = getColumnIndexOrThrow("last_error").let { index ->
                if (isNull(index)) null else getString(index)
            },
        )
    }

    private class Helper(context: Context, name: String) :
        SQLiteOpenHelper(context, name, null, SCHEMA_VERSION) {
        override fun onConfigure(db: SQLiteDatabase) {
            super.onConfigure(db)
            db.setForeignKeyConstraintsEnabled(true)
        }

        override fun onCreate(db: SQLiteDatabase) {
            db.execSQL(
                """
                CREATE TABLE $TABLE_ACTIONS (
                    id TEXT PRIMARY KEY NOT NULL,
                    scope TEXT NOT NULL,
                    session_id TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    idempotency_key TEXT NOT NULL,
                    payload TEXT NOT NULL,
                    state TEXT NOT NULL,
                    attempts INTEGER NOT NULL DEFAULT 0,
                    next_attempt_at INTEGER NOT NULL,
                    lease_until INTEGER NOT NULL DEFAULT 0,
                    created_at INTEGER NOT NULL,
                    updated_at INTEGER NOT NULL,
                    last_error TEXT,
                    UNIQUE(scope, kind, idempotency_key)
                )
                """.trimIndent(),
            )
            db.execSQL("CREATE INDEX outbox_due ON $TABLE_ACTIONS(scope, state, next_attempt_at)")
            db.execSQL(
                """
                CREATE TABLE $TABLE_REVOKED (
                    scope TEXT NOT NULL,
                    session_id TEXT NOT NULL,
                    revoked_at INTEGER NOT NULL,
                    PRIMARY KEY(scope, session_id)
                )
                """.trimIndent(),
            )
        }

        override fun onUpgrade(db: SQLiteDatabase, oldVersion: Int, newVersion: Int) = Unit
    }

    companion object {
        const val DEFAULT_NAME = "aa_outbox.db"
        const val DEFAULT_LEASE_MILLIS = 60_000L
        const val MAX_ERROR_CHARS = 500
        const val MAX_TOMBSTONES = 512
        private const val SCHEMA_VERSION = 1
        private const val TABLE_ACTIONS = "outbox_actions"
        private const val TABLE_REVOKED = "outbox_revoked"
        private const val RETRY_BASE_MILLIS = 2_000L
        private const val RETRY_MAX_MILLIS = 5 * 60_000L
        private val COLUMNS = arrayOf(
            "id", "scope", "session_id", "kind", "idempotency_key", "payload", "state", "attempts",
            "next_attempt_at", "lease_until", "created_at", "updated_at", "last_error",
        )

        internal fun retryDelayMillis(attempts: Int): Long {
            val exponent = (attempts.coerceAtLeast(1) - 1).coerceAtMost(10)
            val base = RETRY_BASE_MILLIS shl exponent
            return if (base > RETRY_MAX_MILLIS) RETRY_MAX_MILLIS else base
        }
    }
}
