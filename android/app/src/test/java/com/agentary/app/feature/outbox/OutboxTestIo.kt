package com.agentary.app.feature.outbox

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.runBlocking

/**
 * Room rejects main-thread queries in production; Robolectric test bodies run
 * on the main thread, so outbox tests execute their bodies on Dispatchers.IO.
 */
internal fun runOutboxTest(block: suspend () -> Unit) {
    runBlocking(Dispatchers.IO) { block() }
}
