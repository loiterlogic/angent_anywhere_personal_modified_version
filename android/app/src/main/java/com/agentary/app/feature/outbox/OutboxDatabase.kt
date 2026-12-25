package com.agentary.app.feature.outbox

import android.content.Context
import android.database.sqlite.SQLiteDatabase
import androidx.room.ColumnInfo
import androidx.room.Dao
import androidx.room.Database
import androidx.room.Entity
import androidx.room.Index
import androidx.room.Insert
import androidx.room.OnConflictStrategy
import androidx.room.PrimaryKey
import androidx.room.Query
import androidx.room.Room
import androidx.room.RoomDatabase
import java.io.File

/**
 * Room schema for the offline outbox.
 *
 * Table and column names match the previous `SQLiteOpenHelper` schema so a
 * legacy `aa_outbox.db` can be imported without losing pending actions.
 */
@Entity(
    tableName = "outbox_actions",
    indices = [
        Index(value = ["scope", "state", "next_attempt_at"], name = "outbox_due"),
        Index(value = ["scope", "kind", "idempotency_key"], unique = true),
    ],
)
data class OutboxActionEntity(
    @PrimaryKey val id: String,
    val scope: String,
    @ColumnInfo(name = "session_id") val sessionId: String,
    val kind: String,
    @ColumnInfo(name = "idempotency_key") val idempotencyKey: String,
    val payload: String,
    val state: String,
    val attempts: Int,
    @ColumnInfo(name = "next_attempt_at") val nextAttemptAt: Long,
    @ColumnInfo(name = "lease_until") val leaseUntil: Long,
    @ColumnInfo(name = "created_at") val createdAt: Long,
    @ColumnInfo(name = "updated_at") val updatedAt: Long,
    @ColumnInfo(name = "last_error") val lastError: String?,
    @ColumnInfo(name = "lease_token") val leaseToken: String? = null,
    @ColumnInfo(name = "expires_at") val expiresAt: Long? = null,
)

@Entity(
    tableName = "outbox_revoked",
    primaryKeys = ["scope", "session_id"],
)
data class OutboxRevokedEntity(
    val scope: String,
    @ColumnInfo(name = "session_id") val sessionId: String,
    @ColumnInfo(name = "revoked_at") val revokedAt: Long,
)

@Dao
interface OutboxDao {
    @Query(
        "SELECT * FROM outbox_actions WHERE scope = :scope AND kind = :kind " +
            "AND idempotency_key = :key LIMIT 1",
    )
    fun findByKey(scope: String, kind: String, key: String): OutboxActionEntity?

    @Query("SELECT * FROM outbox_actions WHERE id = :id LIMIT 1")
    fun findById(id: String): OutboxActionEntity?

    @Query(
        "SELECT a.id FROM outbox_actions a WHERE a.scope = :scope AND a.state = :state " +
            "AND a.next_attempt_at <= :now AND a.lease_until <= :now " +
            "AND (a.expires_at IS NULL OR a.expires_at > :now) " +
            "AND (a.kind != 'message' OR NOT EXISTS (" +
            "SELECT 1 FROM outbox_actions earlier WHERE earlier.scope = a.scope " +
            "AND earlier.session_id = a.session_id AND earlier.kind = 'message' " +
            "AND earlier.state = :state AND (" +
            "earlier.created_at < a.created_at OR " +
            "(earlier.created_at = a.created_at AND earlier.id < a.id)))) " +
            "ORDER BY a.created_at, a.id LIMIT :limit",
    )
    fun dueIds(scope: String, state: String, now: Long, limit: Int): List<String>

    @Insert(onConflict = OnConflictStrategy.ABORT)
    fun insert(action: OutboxActionEntity)

    @Insert(onConflict = OnConflictStrategy.REPLACE)
    fun replaceRevoked(revoked: OutboxRevokedEntity)

    @Query(
        "UPDATE outbox_actions SET lease_until = :leaseUntil, lease_token = :token, " +
            "updated_at = :now WHERE id = :id AND state = :state " +
            "AND lease_until <= :now AND next_attempt_at <= :now",
    )
    fun lease(id: String, state: String, token: String, now: Long, leaseUntil: Long): Int

    @Query(
        "UPDATE outbox_actions SET lease_until = :leaseUntil, updated_at = :now " +
            "WHERE id = :id AND lease_token = :token AND state = 'pending'",
    )
    fun renew(id: String, token: String, now: Long, leaseUntil: Long): Int

    @Query("UPDATE outbox_actions SET lease_until = 0, lease_token = NULL, updated_at = :now " +
        "WHERE id = :id AND lease_token = :token")
    fun release(id: String, token: String, now: Long): Int

    @Query(
        "UPDATE outbox_actions SET attempts = :attempts, lease_until = 0, lease_token = NULL, " +
            "updated_at = :at, last_error = :error, state = :state, next_attempt_at = :nextAttemptAt " +
            "WHERE id = :id AND lease_token = :token",
    )
    fun fail(
        id: String,
        token: String,
        attempts: Int,
        at: Long,
        error: String?,
        state: String,
        nextAttemptAt: Long,
    ): Int

    @Query("DELETE FROM outbox_actions WHERE id = :id AND lease_token = :token")
    fun delete(id: String, token: String): Int

    @Query("DELETE FROM outbox_actions WHERE scope = :scope AND expires_at IS NOT NULL AND expires_at <= :now")
    fun deleteExpired(scope: String, now: Long): Int

    @Query("DELETE FROM outbox_actions WHERE id = :id")
    fun deleteById(id: String): Int

    @Query("DELETE FROM outbox_actions WHERE scope = :scope AND kind = :kind AND idempotency_key = :key")
    fun deleteByKey(scope: String, kind: String, key: String): Int

    @Query(
        "SELECT MIN(a.next_attempt_at) FROM outbox_actions a " +
            "WHERE a.scope = :scope AND a.state = :state AND a.lease_until <= :now " +
            "AND (a.expires_at IS NULL OR a.expires_at > :now) " +
            "AND (a.kind != 'message' OR NOT EXISTS (" +
            "SELECT 1 FROM outbox_actions earlier WHERE earlier.scope = a.scope " +
            "AND earlier.session_id = a.session_id AND earlier.kind = 'message' " +
            "AND earlier.state = :state AND (" +
            "earlier.created_at < a.created_at OR " +
            "(earlier.created_at = a.created_at AND earlier.id < a.id))))",
    )
    fun nextDueAt(scope: String, state: String, now: Long): Long?

    @Query("SELECT * FROM outbox_actions WHERE scope = :scope AND state = :state ORDER BY created_at, id")
    fun pending(scope: String, state: String): List<OutboxActionEntity>

    @Query(
        "SELECT * FROM outbox_actions WHERE scope = :scope AND session_id = :sessionId " +
            "AND state = :state ORDER BY created_at, id",
    )
    fun pendingForSession(scope: String, sessionId: String, state: String): List<OutboxActionEntity>

    @Query("SELECT state, COUNT(*) AS count FROM outbox_actions WHERE scope = :scope GROUP BY state")
    fun counts(scope: String): List<OutboxStateCount>

    @Query("SELECT 1 FROM outbox_revoked WHERE scope = :scope AND session_id = :sessionId LIMIT 1")
    fun isRevoked(scope: String, sessionId: String): Int?

    @Query("SELECT * FROM outbox_actions WHERE scope = :scope AND session_id = :sessionId")
    fun actionsForSession(scope: String, sessionId: String): List<OutboxActionEntity>

    @Query("SELECT * FROM outbox_actions WHERE scope = :scope")
    fun actionsForScope(scope: String): List<OutboxActionEntity>

    @Query("DELETE FROM outbox_actions WHERE scope = :scope AND session_id = :sessionId")
    fun deleteSession(scope: String, sessionId: String)

    @Query(
        "DELETE FROM outbox_revoked WHERE scope = :scope AND rowid NOT IN " +
            "(SELECT rowid FROM outbox_revoked WHERE scope = :scope ORDER BY revoked_at DESC LIMIT :limit)",
    )
    fun trimTombstones(scope: String, limit: Int)

    @Query("DELETE FROM outbox_actions WHERE scope = :scope")
    fun clearScope(scope: String)
}

data class OutboxStateCount(val state: String, val count: Int)

@Database(
    entities = [OutboxActionEntity::class, OutboxRevokedEntity::class],
    version = 2,
    exportSchema = false,
)
abstract class OutboxDatabase : RoomDatabase() {
    abstract fun dao(): OutboxDao

    companion object {
        /**
         * Opens the Room database, importing a legacy `SQLiteOpenHelper`
         * database first when one is present. The legacy file is read in full
         * and only removed after the import transaction commits.
         */
        fun open(context: Context, name: String): OutboxDatabase {
            val app = context.applicationContext
            val legacy = readLegacyOutbox(app.getDatabasePath(name))
            if (legacy != null) deleteDatabaseFiles(app.getDatabasePath(name))
            val database = Room.databaseBuilder(app, OutboxDatabase::class.java, name)
                // Main-thread queries are rejected: clearing, revoking and flushing
                // all move to Dispatchers.IO so a large outbox cannot stall the UI.
                .addMigrations(MIGRATION_1_2)
                .build()
            if (legacy != null && (legacy.actions.isNotEmpty() || legacy.revoked.isNotEmpty())) {
                transaction(database) {
                    val dao = database.dao()
                    legacy.actions.forEach { dao.insert(it) }
                    legacy.revoked.forEach { dao.replaceRevoked(it) }
                }
            }
            return database
        }

        val MIGRATION_1_2 = object : androidx.room.migration.Migration(1, 2) {
            override fun migrate(db: androidx.sqlite.db.SupportSQLiteDatabase) {
                db.execSQL("ALTER TABLE outbox_actions ADD COLUMN lease_token TEXT")
                db.execSQL("ALTER TABLE outbox_actions ADD COLUMN expires_at INTEGER")
            }
        }

        private fun deleteDatabaseFiles(path: File) {
            for (suffix in listOf("", "-wal", "-shm", "-journal")) {
                File(path.path + suffix).delete()
            }
        }
    }
}

/** Runs [block] in one Room write transaction and rolls back on failure. */
internal inline fun <T> transaction(database: RoomDatabase, block: () -> T): T {
    database.beginTransaction()
    try {
        val result = block()
        database.setTransactionSuccessful()
        return result
    } finally {
        database.endTransaction()
    }
}

internal data class LegacyOutbox(
    val actions: List<OutboxActionEntity>,
    val revoked: List<OutboxRevokedEntity>,
)

/**
 * Reads a pre-Room outbox database. Returns null when the file does not exist
 * or is already a Room database (it carries `room_master_table`).
 */
internal fun readLegacyOutbox(path: File): LegacyOutbox? {
    if (!path.isFile || path.length() == 0L) return null
    return try {
        SQLiteDatabase.openDatabase(path.absolutePath, null, SQLiteDatabase.OPEN_READONLY).use { db ->
            val hasRoom = db.rawQuery(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='room_master_table' LIMIT 1",
                null,
            ).use { cursor -> cursor.moveToFirst() }
            if (hasRoom) return null
            val hasActions = db.rawQuery(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='outbox_actions' LIMIT 1",
                null,
            ).use { cursor -> cursor.moveToFirst() }
            if (!hasActions) return null
            val actions = ArrayList<OutboxActionEntity>()
            db.rawQuery("SELECT * FROM outbox_actions", null).use { cursor ->
                while (cursor.moveToNext()) {
                    actions += OutboxActionEntity(
                        id = cursor.getString(cursor.getColumnIndexOrThrow("id")),
                        scope = cursor.getString(cursor.getColumnIndexOrThrow("scope")),
                        sessionId = cursor.getString(cursor.getColumnIndexOrThrow("session_id")),
                        kind = cursor.getString(cursor.getColumnIndexOrThrow("kind")),
                        idempotencyKey = cursor.getString(cursor.getColumnIndexOrThrow("idempotency_key")),
                        payload = cursor.getString(cursor.getColumnIndexOrThrow("payload")),
                        state = cursor.getString(cursor.getColumnIndexOrThrow("state")),
                        attempts = cursor.getInt(cursor.getColumnIndexOrThrow("attempts")),
                        nextAttemptAt = cursor.getLong(cursor.getColumnIndexOrThrow("next_attempt_at")),
                        leaseUntil = cursor.getLong(cursor.getColumnIndexOrThrow("lease_until")),
                        createdAt = cursor.getLong(cursor.getColumnIndexOrThrow("created_at")),
                        updatedAt = cursor.getLong(cursor.getColumnIndexOrThrow("updated_at")),
                        lastError = cursor.getColumnIndexOrThrow("last_error").let { index ->
                            if (cursor.isNull(index)) null else cursor.getString(index)
                        },
                        leaseToken = null,
                        expiresAt = null,
                    )
                }
            }
            val revoked = ArrayList<OutboxRevokedEntity>()
            db.rawQuery("SELECT * FROM outbox_revoked", null).use { cursor ->
                while (cursor.moveToNext()) {
                    revoked += OutboxRevokedEntity(
                        scope = cursor.getString(cursor.getColumnIndexOrThrow("scope")),
                        sessionId = cursor.getString(cursor.getColumnIndexOrThrow("session_id")),
                        revokedAt = cursor.getLong(cursor.getColumnIndexOrThrow("revoked_at")),
                    )
                }
            }
            LegacyOutbox(actions, revoked)
        }
    } catch (_: Exception) {
        null
    }
}
