package com.agentsanywhere.app.feature.usage

import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.async

/** Work belongs to the login's owner scope, not to the first screen awaiting it. */
internal class UsageReadFlights<K, V>(private val scope: CoroutineScope) {
    private val flights = mutableMapOf<K, Deferred<V>>()

    suspend fun read(key: K, load: suspend () -> V): V {
        val flight = synchronized(flights) {
            flights[key]?.takeUnless { it.isCompleted } ?: scope.async(start = CoroutineStart.LAZY) { load() }.also { started ->
                flights[key] = started
                started.invokeOnCompletion {
                    synchronized(flights) { if (flights[key] === started) flights.remove(key) }
                }
            }
        }
        flight.start()
        return flight.await()
    }
}
