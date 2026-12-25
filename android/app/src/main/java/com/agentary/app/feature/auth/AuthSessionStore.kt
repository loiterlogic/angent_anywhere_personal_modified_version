package com.agentary.app.feature.auth

import android.content.Context
import com.agentary.app.api.AuthResponse
import com.agentary.app.api.OAuthTokenResponse
import com.agentary.app.api.normalizeServerOrigin
import java.util.UUID

class AuthSessionStore(context: Context) : AuthSessionReader, AuthRefreshSessionStore {
    private val preferences = context.applicationContext.getSharedPreferences(
        "agentary_auth",
        Context.MODE_PRIVATE,
    )

    override fun readServerUrl(): String {
        val stored = preferences.getString(KEY_SERVER_URL, "").orEmpty()
        return normalizeServerOrigin(stored).orEmpty()
    }

    override fun readAccessToken(): String {
        return preferences.getString(KEY_ACCESS_TOKEN, "").orEmpty()
    }

    override fun readUserId(): String {
        return preferences.getString(KEY_USER_ID, "").orEmpty()
    }

    fun readRole(): String {
        return preferences.getString(KEY_ROLE, "").orEmpty()
    }

    fun hasAuthSession(): Boolean {
        return readServerUrl().isNotBlank() && readAccessToken().isNotBlank()
    }

    @Synchronized
    override fun readAuthSessionId(): String? {
        if (!hasAuthSession()) return null
        // Give existing saved logins an identity without tying it to a renewable token.
        return preferences.getString(KEY_AUTH_SESSION_ID, null)
            ?: UUID.randomUUID().toString().also { id ->
                preferences.edit().putString(KEY_AUTH_SESSION_ID, id).apply()
            }
    }

    @Synchronized
    fun saveServerUrl(serverUrl: String) {
        val origin = serverUrl.asServerOrigin()
        preferences.edit()
            .apply { if (readServerUrl() != origin) clear() }
            .putString(KEY_SERVER_URL, origin)
            .apply()
    }

    @Synchronized
    fun saveAuthSession(
        serverUrl: String,
        auth: AuthResponse,
        refreshToken: String? = null,
    ) {
        preferences.edit()
            .putString(KEY_AUTH_SESSION_ID, UUID.randomUUID().toString())
            .putString(KEY_SERVER_URL, serverUrl.asServerOrigin())
            .putString(KEY_ACCESS_TOKEN, auth.accessToken)
            .putString(KEY_TOKEN_TYPE, auth.tokenType)
            .putString(KEY_USER_ID, auth.userId)
            .putString(KEY_ROLE, auth.role)
            .apply {
                if (!refreshToken.isNullOrBlank()) {
                    putString(KEY_REFRESH_TOKEN, refreshToken)
                } else {
                    remove(KEY_REFRESH_TOKEN)
                }
            }
            .apply()
    }

    @Synchronized
    override fun readAuthRefreshSession(): AuthRefreshSession {
        return AuthRefreshSession(
            serverUrl = readServerUrl(),
            accessToken = readAccessToken(),
            refreshToken = preferences.getString(KEY_REFRESH_TOKEN, "").orEmpty(),
        )
    }

    @Synchronized
    override fun saveRefreshedAuthSession(session: AuthRefreshSession, token: OAuthTokenResponse): Boolean {
        if (readAuthRefreshSession() != session || readUserId().isBlank()) return false
        preferences.edit()
            .putString(KEY_ACCESS_TOKEN, token.accessToken)
            .putString(KEY_TOKEN_TYPE, token.tokenType)
            .apply {
                if (!token.refreshToken.isNullOrBlank()) {
                    putString(KEY_REFRESH_TOKEN, token.refreshToken)
                }
            }
            .apply()
        return true
    }

    @Synchronized
    fun clearAuthSession() {
        clearAuthSessionKeepingServerUrl()
    }

    @Synchronized
    fun clearAuthSessionIfTokenMatches(accessToken: String): Boolean {
        if (!shouldClearAuthSession(readAccessToken(), accessToken)) return false
        clearAuthSessionKeepingServerUrl()
        return true
    }

    private fun clearAuthSessionKeepingServerUrl() {
        val serverUrl = readServerUrl()
        preferences.edit()
            .clear()
            .putString(KEY_SERVER_URL, serverUrl)
            .apply()
    }

    private fun String.asServerOrigin(): String {
        return requireNotNull(normalizeServerOrigin(this)) {
            "Server URL must be an HTTP(S) origin."
        }
    }

    companion object {
        private const val KEY_SERVER_URL = "server_url"
        private const val KEY_AUTH_SESSION_ID = "auth_session_id"
        private const val KEY_ACCESS_TOKEN = "access_token"
        private const val KEY_TOKEN_TYPE = "token_type"
        private const val KEY_USER_ID = "user_id"
        private const val KEY_ROLE = "role"
        private const val KEY_REFRESH_TOKEN = "refresh_token"
    }
}

interface AuthSessionReader {
    fun readAuthSessionId(): String? = null
    fun readUserId(): String = ""
    fun readServerUrl(): String

    fun readAccessToken(): String
}

internal fun shouldClearAuthSession(currentAccessToken: String, unauthorizedAccessToken: String): Boolean {
    return unauthorizedAccessToken.isNotBlank() && currentAccessToken == unauthorizedAccessToken
}
