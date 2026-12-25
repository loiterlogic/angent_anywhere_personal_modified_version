package com.agentary.app.feature.outbox

import android.content.Context
import androidx.work.Constraints
import androidx.work.CoroutineWorker
import androidx.work.ExistingWorkPolicy
import androidx.work.NetworkType
import androidx.work.OneTimeWorkRequestBuilder
import androidx.work.WorkManager
import androidx.work.WorkerParameters
import androidx.work.workDataOf
import com.agentary.app.api.ApiClient
import com.agentary.app.api.SessionsApi
import com.agentary.app.feature.auth.AuthSessionStore
import com.agentary.app.feature.auth.AuthSessionRefresher
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull

const val OUTBOX_WORK_NAME = "agentary-outbox"

/**
 * Background actor for the durable outbox. It shares the Room database and
 * lease tokens with the foreground loop, so both can run safely at once.
 */
class OutboxWorker(
    appContext: Context,
    params: WorkerParameters,
) : CoroutineWorker(appContext, params) {
    override suspend fun doWork(): Result = withContext(Dispatchers.IO) {
        val store = OutboxStore(applicationContext)
        try {
            val sessionStore = AuthSessionStore(applicationContext)
            val apiClient = ApiClient(
                refreshAccessToken = AuthSessionRefresher(sessionStore)::refreshAccessToken,
            )
            val dispatcher = OutboxDispatcher(
                store = store,
                transport = SessionsOutboxTransport(SessionsApi(apiClient)),
                sessionStore = sessionStore,
            )
            val scope = dispatcher.currentScope()
            if (scope == null) {
                OutboxScheduler.cancel(applicationContext)
                return@withContext Result.success()
            }
            val summary = dispatcher.flush(scope)
            val next = store.nextDueAt(scope)
            if (next != null) {
                OutboxScheduler.scheduleAt(applicationContext, scope, next, append = true)
            }
            OutboxScheduler.notifyChanged()
            if (summary.stopped && !sessionStore.hasAuthSession()) {
                OutboxScheduler.cancel(applicationContext)
            }
            Result.success()
        } catch (cancelled: kotlinx.coroutines.CancellationException) {
            throw cancelled
        } catch (_: Exception) {
            // Network/credentials are not exceptional; the next wake or the
            // foreground loop will retry. Retry tells WorkManager to back off.
            Result.retry()
        } finally {
            store.close()
        }
    }
}

/**
 * Schedules one unique outbox worker at the earliest due time. WorkManager's
 * network constraint wakes the process after connectivity returns; the
 * foreground loop covers in-app retries at exact backoff points.
 */
object OutboxScheduler {
    /** Foreground wake-ups: a conflated channel keeps a signal sent before awaiting. */
    private val changes = Channel<Unit>(Channel.CONFLATED)

    /** Waits until the earliest due row or an external wake, whichever comes first. */
    suspend fun awaitDue(store: OutboxStore, scope: String, maxWaitMillis: Long = 60_000L) {
        val next = store.nextDueAt(scope)
        val wait = next?.minus(System.currentTimeMillis())?.coerceAtLeast(0L)
            ?.coerceAtMost(maxWaitMillis) ?: maxWaitMillis
        if (wait <= 0L) return
        withTimeoutOrNull(wait) { changes.receive() }
        Unit
    }

    fun notifyChanged() {
        changes.trySend(Unit)
    }

    fun scheduleAt(
        context: Context,
        scope: String,
        dueAtMillis: Long,
        append: Boolean = true,
    ) {
        enqueue(
            context,
            scope,
            dueAtMillis,
            if (append) ExistingWorkPolicy.APPEND_OR_REPLACE else ExistingWorkPolicy.REPLACE,
        )
    }

    private fun enqueue(
        context: Context,
        scope: String,
        dueAtMillis: Long,
        policy: ExistingWorkPolicy,
    ) {
        val delay = (dueAtMillis - System.currentTimeMillis()).coerceAtLeast(0L)
        val request = OneTimeWorkRequestBuilder<OutboxWorker>()
            .setInitialDelay(delay, java.util.concurrent.TimeUnit.MILLISECONDS)
            .setConstraints(
                Constraints.Builder()
                    .setRequiredNetworkType(NetworkType.CONNECTED)
                    .build(),
            )
            .setInputData(workDataOf("scope" to scope))
            .addTag(OUTBOX_WORK_NAME)
            .build()
        WorkManager.getInstance(context).enqueueUniqueWork(OUTBOX_WORK_NAME, policy, request)
    }

    fun wake(context: Context) {
        notifyChanged()
        val request = OneTimeWorkRequestBuilder<OutboxWorker>()
            .setConstraints(
                Constraints.Builder()
                    .setRequiredNetworkType(NetworkType.CONNECTED)
                    .build(),
            )
            .addTag(OUTBOX_WORK_NAME)
            .build()
        // A wake may overlap an in-flight worker; append instead of cancelling it,
        // because cancellation cannot stop an upload already in progress.
        WorkManager.getInstance(context).enqueueUniqueWork(
            OUTBOX_WORK_NAME,
            ExistingWorkPolicy.APPEND_OR_REPLACE,
            request,
        )
    }

    fun cancel(context: Context) {
        WorkManager.getInstance(context).cancelUniqueWork(OUTBOX_WORK_NAME)
    }
}
