package com.agentsanywhere.app.feature.outbox

import android.content.Context
import java.util.UUID

/**
 * Durable account-scoped outbox for sends and notice responses.
 *
 * The database never stores access tokens or credentials. Rows are keyed by an
 * account scope derived from server origin + user id, so switching accounts or
 * signing out cannot flush another account's pending actions.
 *
 * Backed by Room (`OutboxDatabase`). Databases created by the previous
 * `SQLiteOpenHelper` implementation are imported once and replaced, so pending
 * actions survive the upgrade.
 */
class OutboxStore(
    context: Context,
    name: String = DEFAULT_NAME,
    private val now: () -> Long = { System.currentTimeMillis() },
    private val idFactory: () -> String = { UUID.randomUUID().toString() },
) {
    private val database = OutboxDatabase.open(context.applicationContext, name)
    private val dao = database.dao()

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
        return transaction(database) {
            if (dao.isRevoked(scope, sessionId) != null) return@transaction null
            dao.findByKey(scope, kind.wire, idempotencyKey)?.let { return@transaction it.toAction() }
            val entity = OutboxActionEntity(
                id = idFactory(),
                scope = scope,
                sessionId = sessionId,
                kind = kind.wire,
                idempotencyKey = idempotencyKey,
                payload = payload,
                state = OutboxState.Pending.wire,
                attempts = 0,
                nextAttemptAt = createdAt,
                leaseUntil = 0L,
                createdAt = createdAt,
                updatedAt = createdAt,
                lastError = null,
            )
            dao.insert(entity)
            dao.findByKey(scope, kind.wire, idempotencyKey)?.toAction()
                ?: error("Outbox action disappeared after insert.")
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
        return transaction(database) {
            val ids = dao.dueIds(scope, OutboxState.Pending.wire, now, limit)
            val leased = ArrayList<OutboxAction>(ids.size)
            for (id in ids) {
                dao.lease(id, now, now + leaseMillis)
                dao.findById(id)?.let { leased += it.toAction() }
            }
            leased
        }
    }

    @Synchronized
    fun complete(id: String) {
        dao.delete(id)
    }

    @Synchronized
    fun completeByKey(scope: String, kind: OutboxKind, idempotencyKey: String): Boolean {
        return dao.deleteByKey(scope, kind.wire, idempotencyKey) > 0
    }

    /** Returns an action back to the queue without counting an attempt. */
    @Synchronized
    fun release(id: String) {
        dao.release(id, now())
    }

    @Synchronized
    fun fail(id: String, retryable: Boolean, error: String?, at: Long = now()) {
        transaction(database) {
            val current = dao.findById(id) ?: return@transaction
            val attempts = current.attempts + 1
            if (retryable) {
                dao.fail(
                    id = id,
                    attempts = attempts,
                    at = at,
                    error = error?.take(MAX_ERROR_CHARS),
                    state = OutboxState.Pending.wire,
                    nextAttemptAt = at + retryDelayMillis(attempts),
                )
            } else {
                dao.fail(
                    id = id,
                    attempts = attempts,
                    at = at,
                    error = error?.take(MAX_ERROR_CHARS),
                    state = OutboxState.Failed.wire,
                    nextAttemptAt = at,
                )
            }
        }
    }

    @Synchronized
    fun pending(scope: String, sessionId: String? = null): List<OutboxAction> {
        val rows = if (sessionId == null) {
            dao.pending(scope, OutboxState.Pending.wire)
        } else {
            dao.pendingForSession(scope, sessionId, OutboxState.Pending.wire)
        }
        return rows.map { it.toAction() }
    }

    @Synchronized
    fun find(scope: String, kind: OutboxKind, idempotencyKey: String): OutboxAction? {
        return dao.findByKey(scope, kind.wire, idempotencyKey)?.toAction()
    }

    @Synchronized
    fun counts(scope: String): OutboxCounts {
        val counts = dao.counts(scope).associate { it.state to it.count }
        return OutboxCounts(
            pending = counts[OutboxState.Pending.wire] ?: 0,
            failed = counts[OutboxState.Failed.wire] ?: 0,
        )
    }

    @Synchronized
    fun isRevoked(scope: String, sessionId: String): Boolean {
        return dao.isRevoked(scope, sessionId) != null
    }

    /**
     * Deletes queued actions for a revoked/deleted session and keeps a
     * tombstone so a late enqueue from an old screen or receiver is rejected.
     */
    @Synchronized
    fun revokeSession(scope: String, sessionId: String, revokedAt: Long = now()) {
        transaction(database) {
            dao.deleteSession(scope, sessionId)
            dao.replaceRevoked(OutboxRevokedEntity(scope, sessionId, revokedAt))
            dao.trimTombstones(scope, MAX_TOMBSTONES)
        }
    }

    /** Clears queued work on logout/account switch; tombstones remain bounded per scope. */
    @Synchronized
    fun clearScope(scope: String) {
        dao.clearScope(scope)
    }

    @Synchronized
    fun close() {
        database.close()
    }

    private fun OutboxActionEntity.toAction(): OutboxAction = OutboxAction(
        id = id,
        scope = scope,
        sessionId = sessionId,
        kind = OutboxKind.entries.firstOrNull { it.wire == kind }
            ?: error("Unknown outbox kind: $kind"),
        idempotencyKey = idempotencyKey,
        payload = payload,
        state = OutboxState.entries.firstOrNull { it.wire == state } ?: OutboxState.Pending,
        attempts = attempts,
        nextAttemptAt = nextAttemptAt,
        leaseUntil = leaseUntil,
        createdAt = createdAt,
        updatedAt = updatedAt,
        lastError = lastError,
    )

    companion object {
        const val DEFAULT_NAME = "aa_outbox.db"
        const val DEFAULT_LEASE_MILLIS = 60_000L
        const val MAX_ERROR_CHARS = 500
        const val MAX_TOMBSTONES = 512
        private const val RETRY_BASE_MILLIS = 2_000L
        private const val RETRY_MAX_MILLIS = 5 * 60_000L

        internal fun retryDelayMillis(attempts: Int): Long {
            val exponent = (attempts.coerceAtLeast(1) - 1).coerceAtMost(10)
            val base = RETRY_BASE_MILLIS shl exponent
            return if (base > RETRY_MAX_MILLIS) RETRY_MAX_MILLIS else base
        }
    }
}
