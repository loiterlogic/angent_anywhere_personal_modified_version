package com.agentary.app.feature.sessiondetail

import com.agentary.app.api.ApiClient
import com.agentary.app.api.RemoteRuntimeCapabilities
import com.agentary.app.api.RemoteRuntimeCapabilitySet
import com.agentary.app.api.RemoteSession
import com.agentary.app.api.RemoteSessionEventEnvelope
import com.agentary.app.api.RemoteSessionEventPayload
import com.agentary.app.api.RemoteSessionResponse
import com.agentary.app.api.RemoteSessionRuntimeState
import com.agentary.app.api.RemoteSessionRuntimeStateResponse
import com.agentary.app.api.SessionsApi
import com.agentary.app.feature.auth.AuthSessionReader
import com.agentary.app.feature.sessions.SessionLabels
import kotlinx.coroutines.runBlocking
import okhttp3.mockwebserver.Dispatcher
import okhttp3.mockwebserver.MockResponse
import okhttp3.mockwebserver.MockWebServer
import okhttp3.mockwebserver.RecordedRequest
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Test
import java.util.concurrent.atomic.AtomicInteger

class SessionLiveDomainCacheTest {
    @Test
    fun cacheReturnsSameTypedValueWithinTtlAndDropsAfterExpiry() {
        var now = 1_000L
        val cache = SessionLiveDomainCache(ttlMillis = 8_000L, clock = { now })
        cache.useScope("account")
        val value = RemoteRuntimeCapabilities(
            connectorId = "conn",
            capabilitySet = RemoteRuntimeCapabilitySet(revision = 3, capabilities = emptyList()),
            serverTime = null,
        )
        cache.put("account", "session-1", LiveDomainNames.CAPABILITIES, value)
        assertSame(value, cache.capabilities("account", "session-1"))

        now += 7_999L
        assertSame(value, cache.capabilities("account", "session-1"))
        now += 2L
        assertNull(cache.capabilities("account", "session-1"))
    }

    @Test
    fun cacheIsScopedToAccountAndSession() {
        val cache = SessionLiveDomainCache()
        cache.useScope("account-a")
        cache.put("account-a", "session-1", LiveDomainNames.RUNTIME, runtime("run-a"))
        assertNull(cache.runtime("account-b", "session-1"))
        assertNull(cache.runtime("account-a", "session-2"))
        // Switching the cache scope drops the old account's entries.
        cache.useScope("account-b")
        assertNull(cache.runtime("account-a", "session-1"))
    }

    @Test
    fun invalidateDropsOnlyThatDomain() {
        val cache = SessionLiveDomainCache()
        cache.useScope("account")
        val meta = RemoteSessionResponse(
            session = session("session-1"),
            serverTime = null,
        )
        val caps = RemoteRuntimeCapabilities(
            connectorId = "conn",
            capabilitySet = RemoteRuntimeCapabilitySet(revision = 1, capabilities = emptyList()),
            serverTime = null,
        )
        cache.put("account", "session-1", LiveDomainNames.META, meta)
        cache.put("account", "session-1", LiveDomainNames.CAPABILITIES, caps)
        cache.invalidate("account", "session-1", LiveDomainNames.CAPABILITIES)
        assertSame(meta, cache.meta("account", "session-1"))
        assertNull(cache.capabilities("account", "session-1"))
    }

    @Test
    fun reconnectReusesFreshFactsAndRefetchesAfterLiveEventInvalidation() = runBlocking {
        val server = MockWebServer()
        val requests = AtomicInteger()
        val capabilities = AtomicInteger()
        server.dispatcher = object : Dispatcher() {
            override fun dispatch(request: RecordedRequest): MockResponse {
                val path = request.requestUrl?.encodedPath.orEmpty()
                requests.incrementAndGet()
                return when {
                    path.endsWith("/meta") -> MockResponse().setBody(
                        """{"session":{"id":"s1","connectorId":"conn","runtime":"codex","status":"idle","runtimeId":"codex","updatedSeq":1}}""",
                    )
                    path.endsWith("/runtime/state") -> MockResponse().setBody(
                        """{"state":{"sessionId":"s1","runtime":"codex","status":"idle","updatedSeq":1}}""",
                    )
                    path.endsWith("/runtime/capabilities") -> {
                        capabilities.incrementAndGet()
                        MockResponse().setBody(
                            """{"connectorId":"conn","capabilitySet":{"revision":2,"capabilities":[{"capabilityId":"session.send_message","supported":true,"available":true,"allowed":true}]}}""",
                        )
                    }
                    path.endsWith("/runtime/notices") -> MockResponse().setBody("""{"notices":[]}""")
                    path.endsWith("/runtime/usage") -> MockResponse().setBody(
                        """{"sessionId":"s1","usage":null,"serverTime":"2026-01-01T00:00:00Z"}""",
                    )
                    path.endsWith("/planning") -> MockResponse().setBody(
                        """{"sessionId":"s1","effectiveMode":"off","freshness":"fresh","epoch":"e1","revision":1}""",
                    )
                    path.endsWith("/runtime/queue") -> MockResponse().setBody("""{"sessionId":"s1","revision":1,"items":[]}""")
                    else -> MockResponse().setResponseCode(404)
                }
            }
        }
        server.start()
        try {
            val origin = "http://127.0.0.1:${server.port}"
            val controller = SessionDetailController(
                labels = SessionLabels { id, _ -> id.toString() },
                sessionsApi = SessionsApi(ApiClient()),
                sessionStore = auth(origin),
            )
            var state = SessionDetailState()

            controller.observeRuntimeLiveDomains(
                sessionId = "s1",
                devices = emptyList(),
                requestState = state,
                onAccessRevoked = {},
            ) { apply -> state = apply(state) }

            assertEquals(7, requests.get())
            val afterFirst = state

            // A second connection activation with no events reuses the fresh
            // facts instead of issuing the same seven reads again.
            controller.observeRuntimeLiveDomains(
                sessionId = "s1",
                devices = emptyList(),
                requestState = afterFirst,
                onAccessRevoked = {},
            ) { apply -> state = apply(state) }
            assertEquals(7, requests.get())
            assertEquals(afterFirst, state)

            // A pushed capability event invalidates only that domain: the next
            // activation refetches it while still reusing the rest.
            controller.applyRealtimeEvents(
                current = state,
                events = listOf(
                    RemoteSessionEventEnvelope(
                        protocolVersion = "3.0",
                        eventId = "cap-1",
                        sequence = 2,
                        cursor = "seq:2",
                        type = "runtime.capability.updated",
                        sessionId = "s1",
                        emittedAt = null,
                        payload = RemoteSessionEventPayload(
                            capabilitySet = RemoteRuntimeCapabilitySet(
                                revision = 3,
                                capabilities = emptyList(),
                            ),
                        ),
                    ),
                ),
                devices = emptyList(),
            )
            controller.observeRuntimeLiveDomains(
                sessionId = "s1",
                devices = emptyList(),
                requestState = state,
                onAccessRevoked = {},
            ) { apply -> state = apply(state) }
            assertEquals(8, requests.get())
            assertEquals(2, capabilities.get())
            controller.dispose()
        } finally {
            server.shutdown()
        }
    }

    private fun auth(origin: String) = object : AuthSessionReader {
        override fun readServerUrl() = origin
        override fun readUserId() = "user-1"
        override fun readAccessToken() = "token-1"
        override fun readAuthSessionId() = "auth-1"
    }

    private fun runtime(runId: String) = RemoteSessionRuntimeStateResponse(
        state = RemoteSessionRuntimeState(
            sessionId = "session-1",
            runtime = "codex",
            externalSessionId = null,
            status = "idle",
            selections = emptyMap(),
            statusReason = null,
            error = null,
            metadata = emptyMap(),
            updatedSeq = 1,
            createdAt = null,
            updatedAt = null,
            runtimeId = "codex",
            runtimeType = "codex",
            runtimeName = "codex",
            runId = runId,
        ),
        serverTime = null,
    )

    private fun session(id: String) = RemoteSession(
        id = id,
        connectorId = "conn",
        projectId = null,
        connectorStatus = "online",
        runtime = "codex",
        externalSessionId = null,
        title = null,
        cwd = null,
        status = "idle",
        pinned = false,
        pinnedAt = null,
        archived = false,
        archivedAt = null,
        unread = false,
        lastReadSeq = 0,
        lastSyncedAt = null,
        sourceObservedAt = null,
        lastActivityAt = null,
        lastItemAt = null,
        lastItemOrderSeq = null,
        sortAt = null,
        updatedSeq = 1,
    )
}
