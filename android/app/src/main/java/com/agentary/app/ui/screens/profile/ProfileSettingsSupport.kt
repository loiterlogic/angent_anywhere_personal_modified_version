package com.agentary.app.ui.screens.profile

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.res.stringResource
import com.agentary.app.R
import com.agentary.app.ui.designsystem.AAAppearanceMode

@Composable
internal fun String.labelForAppearance(): String = when (this) {
    AAAppearanceMode.Light -> stringResource(R.string.profile_light)
    AAAppearanceMode.Dark -> stringResource(R.string.profile_dark)
    // "Follow system" without the effective mode reads as a shrug; say which one is live.
    else -> stringResource(R.string.profile_system) + " · " +
        stringResource(if (isSystemInDarkTheme()) R.string.profile_dark else R.string.profile_light)
}

@Composable
internal fun String.prettyRole(): String = when (lowercase()) {
    "admin" -> stringResource(R.string.profile_role_admin)
    "member" -> stringResource(R.string.profile_role_member)
    else -> replaceFirstChar { if (it.isLowerCase()) it.titlecase() else it.toString() }
}
