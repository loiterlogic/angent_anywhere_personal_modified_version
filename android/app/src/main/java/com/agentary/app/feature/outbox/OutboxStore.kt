package com.agentary.app.feature.outbox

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
    private val tokenFactory: () -> String = { UUID.randomUUID().toString() },
    /** Lets the app schedule a background wake without coupling storage to WorkManager. */
    private val onPendingChanged: (scope: String, nextDueAt: Long?) -> Unit = { _, _ -> },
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
        expiresAt: Long? = null,
    ): OutboxAction? {
        require(scope.isNotBlank()) { "scope is required" }
        require(sessionId.isNotBlank()) { "sessionId is required" }
        require(idempotencyKey.isNotBlank()) { "idempotencyKey is required" }
        require(expiresAt == null || expiresAt > createdAt) { "expiresAt must be in the future" }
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
                leaseToken = null,
                expiresAt = expiresAt,
            )
            dao.insert(entity)
            dao.findByKey(scope, kind.wire, idempotencyKey)?.toAction()
                ?: error("Outbox action disappeared after insert.")
        }?.also { action ->
            if (action.state == OutboxState.Pending) {
                onPendingChanged(scope, nextDueAt(scope))
            }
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
        require(leaseMillis > 0) { "leaseMillis must be positive" }
        return transaction(database) {
            dao.deleteExpired(scope, now)
            val ids = dao.dueIds(scope, OutboxState.Pending.wire, now, limit)
            val leased = ArrayList<OutboxAction>(ids.size)
            for (id in ids) {
                val token = tokenFactory()
                // The WHERE clause re-checks the due predicates, so even an
                // inconsistent caller cannot steal a live lease or an expired row.
                if (dao.lease(id, OutboxState.Pending.wire, token, now, now + leaseMillis) > 0) {
                    dao.findById(id)?.let { leased += it.toAction() }
                }
            }
            leased
        }
    }

    /** Extends a lease only while [token] still owns the action. */
    @Synchronized
    fun renew(id: String, token: String, now: Long = this.now(), leaseMillis: Long = DEFAULT_LEASE_MILLIS): Boolean {
        return dao.renew(id, token, now, now + leaseMillis) > 0
    }

    /** Completes only if [token] still holds the lease; a reclaimed action is untouched. */
    @Synchronized
    fun complete(id: String, token: String): Boolean {
        return dao.delete(id, token) > 0
    }

    /** Deletes an action whose target no longer applies, without waiting for its lease. */
    @Synchronized
    fun discard(id: String): Boolean {
        return dao.deleteById(id) > 0
    }

    @Synchronized
    fun completeByKey(scope: String, kind: OutboxKind, idempotencyKey: String): Boolean {
        return dao.deleteByKey(scope, kind.wire, idempotencyKey) > 0
    }

    /** Returns an action back to the queue without counting an attempt. */
    @Synchronized
    fun release(id: String, token: String) {
        dao.release(id, token, now())
    }

    @Synchronized
    fun fail(id: String, token: String, retryable: Boolean, error: String?, at: Long = now()) {
        transaction(database) {
            val current = dao.findById(id) ?: return@transaction
            val attempts = current.attempts + 1
            if (retryable) {
                dao.fail(
                    id = id,
                    token = token,
                    attempts = attempts,
                    at = at,
                    error = error?.take(MAX_ERROR_CHARS),
                    state = OutboxState.Pending.wire,
                    nextAttemptAt = at + retryDelayMillis(attempts),
                )
            } else {
                dao.fail(
                    id = id,
                    token = token,
                    attempts = attempts,
                    at = at,
                    error = error?.take(MAX_ERROR_CHARS),
                    state = OutboxState.Failed.wire,
                    nextAttemptAt = at,
                )
            }
        }
        val affectedScope = dao.findById(id)?.scope
        if (affectedScope != null) onPendingChanged(affectedScope, nextDueAt(affectedScope))
    }

    /** Drops actions past their validity point and reports how many were removed. */
    @Synchronized
    fun discardExpired(scope: String, now: Long = this.now()): Int = dao.deleteExpired(scope, now)

    /** Earliest time a pending row in this scope becomes due, ignoring expired rows. */
    @Synchronized
    fun nextDueAt(scope: String, now: Long = this.now()): Long? {
        return dao.nextDueAt(scope, OutboxState.Pending.wire, now)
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
        val removed = dao.actionsForSession(scope, sessionId)
        transaction(database) {
            dao.deleteSession(scope, sessionId)
            dao.replaceRevoked(OutboxRevokedEntity(scope, sessionId, revokedAt))
            dao.trimTombstones(scope, MAX_TOMBSTONES)
        }
        deleteAttachmentFiles(removed)
    }

    /** Clears queued work on logout/account switch; tombstones remain bounded per scope. */
    @Synchronized
    fun clearScope(scope: String) {
        val removed = dao.actionsForScope(scope)
        dao.clearScope(scope)
        deleteAttachmentFiles(removed)
    }

    /** Drops app-private pending attachment files once their rows are gone. */
    private fun deleteAttachmentFiles(actions: List<OutboxActionEntity>) {
        for (action in actions) {
            if (action.kind != OutboxKind.Message.wire) continue
            OutboxPayloads.parseAttachments(action.payload).forEach { attachment ->
                attachment.localPath
                    ?.takeIf(String::isNotBlank)
                    ?.let { path -> runCatching { java.io.File(path).delete() } }
            }
        }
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
        leaseToken = leaseToken,
        expiresAt = expiresAt,
    )

    companion object {
        const val DEFAULT_NAME = "aa_outbox.db"
        const val DEFAULT_LEASE_MILLIS = 60_000L
        const val INTERRUPT_TTL_MILLIS = 5 * 60_000L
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
