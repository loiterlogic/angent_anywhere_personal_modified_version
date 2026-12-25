package com.agentary.app.api

import org.json.JSONObject

const val MOBILE_OAUTH_CLIENT_ID = "agentary-mobile"

class AuthApi(
    private val client: ApiClient = ApiClient(),
) {
    fun me(
        serverUrl: String,
        token: String,
    ): AuthMeResponse {
        return client.getJson(
            serverUrl = serverUrl,
            path = "/auth/me",
            authorizationToken = token,
        ).toAuthMeResponse()
    }

    fun authConfig(serverUrl: String): AuthConfigResponse {
        return client.getJson(
            serverUrl = serverUrl,
            path = "/auth/config",
        ).toAuthConfigResponse()
    }

    fun requireHealthyServer(serverUrl: String) {
        val health = client.getJson(serverUrl = serverUrl, path = "/health")
        if (health.optString("status") != "ok") {
            throw ApiException("The address did not return a healthy Agentary server.")
        }
    }

    fun requireWebLoginHost(webOrigin: String) {
        client.requireHtmlDocument(serverUrl = webOrigin)
    }

    fun oauthToken(
        serverUrl: String,
        code: String,
        codeVerifier: String,
    ): OAuthTokenResponse {
        return client.postForm(
            serverUrl = serverUrl,
            path = "/oauth/token",
            fields = linkedMapOf(
                "grant_type" to "authorization_code",
                "code" to code,
                "client_id" to MOBILE_OAUTH_CLIENT_ID,
                "redirect_uri" to "agentary://oauth/callback",
                "code_verifier" to codeVerifier,
            ),
        ).toOAuthTokenResponse()
    }

    fun refreshOAuthToken(
        serverUrl: String,
        refreshToken: String,
    ): OAuthTokenResponse {
        return client.postForm(
            serverUrl = serverUrl,
            path = "/oauth/token",
            fields = linkedMapOf(
                "grant_type" to "refresh_token",
                "client_id" to MOBILE_OAUTH_CLIENT_ID,
                "refresh_token" to refreshToken,
            ),
        ).toOAuthTokenResponse()
    }

    fun revokeOAuthToken(serverUrl: String, refreshToken: String) {
        client.postForm(
            serverUrl = serverUrl,
            path = "/oauth/revoke",
            fields = linkedMapOf(
                "client_id" to MOBILE_OAUTH_CLIENT_ID,
                "token" to refreshToken,
            ),
        )
    }

    fun changePassword(
        serverUrl: String,
        token: String,
        newPassword: String,
    ) {
        client.postJson(
            serverUrl = serverUrl,
            path = "/auth/change-password",
            body = JSONObject().put("newPassword", newPassword),
            authorizationToken = token,
        )
    }

    private fun JSONObject.toAuthConfigResponse(): AuthConfigResponse {
        return AuthConfigResponse(
            needsBootstrap = optBoolean("needsBootstrap", false),
            setupTokenExpiresAt = optNullableString("setupTokenExpiresAt"),
            serverTime = getString("serverTime"),
        )
    }

    private fun JSONObject.toOAuthTokenResponse(): OAuthTokenResponse {
        return OAuthTokenResponse(
            accessToken = getString("access_token"),
            tokenType = optString("token_type", "Bearer"),
            expiresIn = getInt("expires_in"),
            scope = optString("scope"),
            refreshToken = optNullableString("refresh_token"),
            refreshExpiresIn = if (has("refresh_expires_in")) {
                optInt("refresh_expires_in").takeIf { it > 0 }
            } else {
                null
            },
        )
    }

    private fun JSONObject.toAuthMeResponse(): AuthMeResponse {
        return AuthMeResponse(
            userId = getString("userId"),
            email = optNullableString("email"),
            displayName = optString("displayName", ""),
            emailVerified = optBoolean("emailVerified", false),
            role = getString("role"),
            disabled = optBoolean("disabled", false),
            serverTime = getString("serverTime"),
        )
    }

    private fun JSONObject.optNullableString(name: String): String? {
        if (!has(name) || isNull(name)) return null
        return optString(name).takeIf { it.isNotBlank() }
    }

}
