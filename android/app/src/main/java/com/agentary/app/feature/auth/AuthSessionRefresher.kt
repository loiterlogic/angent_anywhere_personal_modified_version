package com.agentary.app.feature.auth

import com.agentary.app.api.ApiException
import com.agentary.app.api.AuthApi
import com.agentary.app.api.OAuthTokenResponse
import com.agentary.app.api.normalizeServerOrigin

data class AuthRefreshSession(
    val serverUrl: String,
    val accessToken: String,
    val refreshToken: String,
)

interface AuthRefreshSessionStore {
    fun readAuthRefreshSession(): AuthRefreshSession

    fun saveRefreshedAuthSession(session: AuthRefreshSession, token: OAuthTokenResponse): Boolean
}

class AuthSessionRefresher(
    private val sessionStore: AuthRefreshSessionStore,
    private val api: AuthApi = AuthApi(),
) {
    private var lastRefresh: Triple<String, String, String>? = null

    @Synchronized
    fun refreshAccessToken(serverUrl: String, accessToken: String): String? {
        val session = sessionStore.readAuthRefreshSession()
        if (session.serverUrl != normalizeServerOrigin(serverUrl)) return null
        if (session.accessToken != accessToken) {
            // Concurrent 401s may arrive after the first request has saved its refresh.
            return session.accessToken.takeIf {
                lastRefresh == Triple(session.serverUrl, accessToken, it)
            }
        }
        if (session.refreshToken.isBlank()) return null
        val token = try {
            api.refreshOAuthToken(session.serverUrl, session.refreshToken)
        } catch (exc: ApiException) {
            if (exc.statusCode == 401 || exc.statusCode == 400 || exc.statusCode == 403) return null
            throw exc
        }
        if (!sessionStore.saveRefreshedAuthSession(session, token)) return null
        lastRefresh = Triple(session.serverUrl, accessToken, token.accessToken)
        return token.accessToken
    }
}
