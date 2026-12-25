package com.agentary.app.feature.auth

import com.agentary.app.api.ApiException
import com.agentary.app.api.AuthApi
import com.agentary.app.api.AuthMeResponse
import com.agentary.app.api.AuthResponse
import com.agentary.app.api.normalizeServerOrigin
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext

class AuthController(
    private val api: AuthApi,
    private val sessionStore: AuthSessionStore,
) {
    fun savedServerUrl(): String {
        return sessionStore.readServerUrl()
    }

    fun savedUserId(): String {
        return sessionStore.readUserId()
    }

    fun savedRole(): String {
        return sessionStore.readRole()
    }

    fun signOut() {
        sessionStore.clearAuthSession()
    }

    fun normalizedServerUrl(serverUrl: String): String? {
        return normalizeServerUrl(serverUrl)
    }

    suspend fun me(): Result<AuthMeResponse> {
        val serverUrl = sessionStore.readServerUrl()
        val token = sessionStore.readAccessToken()
        if (serverUrl.isBlank() || token.isBlank()) {
            return Result.failure(IllegalStateException("Sign in again to load account."))
        }
        return withContext(Dispatchers.IO) {
            runCatching {
                api.me(serverUrl = serverUrl, token = token)
            }.recoverCatching { error ->
                if (error is ApiException) throw error
                throw IllegalStateException(error.message ?: "Could not load account.", error)
            }
        }
    }

    suspend fun accountAuthConfig(): Result<com.agentary.app.api.AuthConfigResponse> =
        withAccountCredentials { serverUrl, _ -> api.authConfig(serverUrl) }

    private suspend fun <T> withAccountCredentials(action: (String, String) -> T): Result<T> {
        val serverUrl = sessionStore.readServerUrl()
        val token = sessionStore.readAccessToken()
        if (serverUrl.isBlank() || token.isBlank()) {
            return Result.failure(IllegalStateException("Sign in again to update account."))
        }
        return withContext(Dispatchers.IO) {
            try {
                Result.success(action(serverUrl, token))
            } catch (error: CancellationException) {
                throw error
            } catch (error: Exception) {
                Result.failure(error)
            }
        }
    }

    suspend fun changePassword(newPassword: String): Result<Unit> {
        if (newPassword.length < 8) {
            return Result.failure(IllegalArgumentException("Password must be at least 8 characters."))
        }
        val serverUrl = sessionStore.readServerUrl()
        val token = sessionStore.readAccessToken()
        if (serverUrl.isBlank() || token.isBlank()) {
            return Result.failure(IllegalStateException("Sign in again to change password."))
        }
        return withContext(Dispatchers.IO) {
            runCatching {
                api.changePassword(serverUrl = serverUrl, token = token, newPassword = newPassword)
            }.recoverCatching { error ->
                if (error is ApiException) throw error
                throw IllegalStateException(error.message ?: "Could not change password.", error)
            }
        }
    }

    suspend fun createWebLoginSession(serverUrl: String): Result<WebLoginSession> {
        val server = runCatching { resolveLoginServer(serverUrl) }.getOrElse {
            return Result.failure(it)
        }

        return withContext(Dispatchers.IO) {
            runCatching {
                api.requireHealthyServer(serverUrl = server.serverUrl)
                api.requireWebLoginHost(webOrigin = server.oauthWebOrigin)
                currentCoroutineContext().ensureActive()
                sessionStore.saveServerUrl(server.serverUrl)
                com.agentary.app.feature.auth.createWebLoginSession(server)
            }.recoverCatching { error ->
                if (error is CancellationException) throw error
                if (error is ApiException) throw error
                throw IllegalStateException(error.message ?: "Could not reach the server.", error)
            }
        }
    }

    fun parseWebLoginCallback(
        callbackUrl: String,
        session: WebLoginSession,
    ): WebLoginCallback = com.agentary.app.feature.auth.parseWebLoginCallback(callbackUrl, session)

    suspend fun completeWebLogin(
        session: WebLoginSession,
        code: String,
    ): Result<Unit> {
        if (code.isBlank()) {
            return Result.failure(IllegalArgumentException("Missing authorization code."))
        }
        return withContext(Dispatchers.IO) {
            runCatching {
                val token = api.oauthToken(
                    serverUrl = session.serverUrl,
                    code = code,
                    codeVerifier = session.codeVerifier,
                )
                currentCoroutineContext().ensureActive()
                val operationContext = currentCoroutineContext()
                completeWebLoginSession(
                    token = token,
                    loadMe = { accessToken ->
                        api.me(serverUrl = session.serverUrl, token = accessToken)
                    },
                    saveSession = { auth, refreshToken ->
                        operationContext.ensureActive()
                        sessionStore.saveAuthSession(session.serverUrl, auth, refreshToken)
                    },
                )
            }.recoverCatching { error ->
                if (error is CancellationException) throw error
                if (error is ApiException) throw error
                throw IllegalStateException(error.message ?: "Could not complete web sign-in.", error)
            }
        }
    }

    private fun normalizeServerUrl(serverUrl: String): String? {
        return normalizeServerOrigin(serverUrl)
    }

}

internal fun completeWebLoginSession(
    token: com.agentary.app.api.OAuthTokenResponse,
    loadMe: (String) -> AuthMeResponse,
    saveSession: (AuthResponse, String?) -> Unit,
) {
    val me = loadMe(token.accessToken)
    saveSession(
        AuthResponse(
            userId = me.userId,
            email = me.email,
            displayName = me.displayName,
            emailVerified = me.emailVerified,
            role = me.role,
            accessToken = token.accessToken,
            tokenType = token.tokenType,
            serverTime = me.serverTime,
        ),
        token.refreshToken,
    )
}
