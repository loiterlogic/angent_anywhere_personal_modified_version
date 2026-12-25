package com.agentary.app.feature.auth

import com.agentary.app.api.AuthResponse
import com.agentary.app.api.OAuthTokenResponse
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [28], manifest = Config.NONE)
class AuthSessionStoreTest {
    private val serverUrl = "https://example.test"
    private val auth = AuthResponse("user", "member", "old", "bearer", "now")
    private val refreshed = OAuthTokenResponse(
        accessToken = "new",
        tokenType = "Bearer",
        expiresIn = 604_800,
        scope = "profile",
        refreshToken = "refresh",
        refreshExpiresIn = 2_592_000,
    )
    private lateinit var store: AuthSessionStore
    private lateinit var original: AuthRefreshSession

    @Before
    fun setUp() {
        store = AuthSessionStore(RuntimeEnvironment.getApplication())
        store.clearAuthSession()
        store.saveAuthSession(serverUrl, auth, "refresh")
        original = store.readAuthRefreshSession()
    }

    @Test
    fun refreshUpdatesAccessTokenWithoutReplacingRefreshToken() {
        assertTrue(store.saveRefreshedAuthSession(original, refreshed))
        assertEquals(original.copy(accessToken = "new"), store.readAuthRefreshSession())
        assertEquals("user", store.readUserId())
        assertEquals("member", store.readRole())
    }

    @Test
    fun refreshCannotRestoreSignedOutSession() {
        store.clearAuthSession()
        assertFalse(store.saveRefreshedAuthSession(original, refreshed))
        assertFalse(store.hasAuthSession())
        assertEquals("", store.readAuthRefreshSession().refreshToken)
    }

    @Test
    fun refreshCannotOverwriteNewLogin() {
        for (userId in listOf(auth.userId, "other-user")) {
            store.saveAuthSession(
                serverUrl,
                auth.copy(userId = userId, accessToken = "other"),
                "other-refresh",
            )
            val newLogin = store.readAuthRefreshSession()
            assertFalse(store.saveRefreshedAuthSession(original, refreshed))
            assertEquals(newLogin, store.readAuthRefreshSession())
            store.saveAuthSession(serverUrl, auth, "refresh")
        }
    }

    @Test
    fun refreshCannotOverwriteChangedServer() {
        store.saveServerUrl("https://other.test")
        val newSession = store.readAuthRefreshSession()
        assertFalse(store.saveRefreshedAuthSession(original, refreshed))
        assertEquals(newSession, store.readAuthRefreshSession())
    }
}
