package com.agentary.app.api

data class AuthResponse(
    val userId: String,
    val role: String,
    val accessToken: String,
    val tokenType: String,
    val serverTime: String,
    val email: String? = null,
    val displayName: String = "",
    val emailVerified: Boolean = false,
)

data class AuthMeResponse(
    val userId: String,
    val role: String,
    val disabled: Boolean,
    val serverTime: String,
    val email: String? = null,
    val displayName: String = "",
    val emailVerified: Boolean = false,
) {
    val accountLabel: String
        get() = displayName.ifBlank { email.orEmpty() }
}

data class AuthConfigResponse(
    val needsBootstrap: Boolean,
    val setupTokenExpiresAt: String?,
    val serverTime: String,
)

data class OAuthTokenResponse(
    val accessToken: String,
    val tokenType: String,
    val expiresIn: Int,
    val scope: String,
    val refreshToken: String?,
    val refreshExpiresIn: Int? = null,
)
