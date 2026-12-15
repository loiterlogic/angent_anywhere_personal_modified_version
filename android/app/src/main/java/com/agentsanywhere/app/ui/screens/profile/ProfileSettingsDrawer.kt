package com.agentsanywhere.app.ui.screens.profile

import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.PickVisualMediaRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.core.snap
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.AuthMeResponse
import com.agentsanywhere.app.config.AppConfig
import com.agentsanywhere.app.feature.notifications.SessionMonitorService
import com.agentsanywhere.app.ui.designsystem.AABottomSheetDefaults
import com.agentsanywhere.app.ui.designsystem.AAMotion
import com.agentsanywhere.app.ui.designsystem.AASpace
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.rememberReducedMotion
import com.composables.icons.lucide.Archive
import com.composables.icons.lucide.Bell
import com.composables.icons.lucide.ChevronsUpDown
import com.composables.icons.lucide.Coins
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Moon
import com.composables.icons.lucide.SlidersHorizontal
import kotlinx.coroutines.launch

private enum class ProfileDetailPage { None, Account }

@Composable
private fun ProfileDetailPage.titleLabel(): String = when (this) {
    ProfileDetailPage.Account -> stringResource(R.string.profile_account)
    ProfileDetailPage.None -> ""
}

@Composable
fun ProfileSettingsDrawer(
    open: Boolean,
    userId: String,
    role: String,
    serverUrl: String,
    appearanceMode: String,
    onAppearanceModeChange: (String) -> Unit,
    notificationsEnabled: Boolean = true,
    onNotificationsEnabledChange: (Boolean) -> Unit = {},
    onLoadAccount: suspend () -> Result<AuthMeResponse>,
    onLoadAccountAuthConfig: suspend () -> Result<com.agentsanywhere.app.api.AuthConfigResponse>,
    onUpdateDisplayName: suspend (String) -> Result<com.agentsanywhere.app.api.AuthMeResponse>,
    onSendEmailCode: suspend (String) -> Result<com.agentsanywhere.app.api.EmailCodeResponse>,
    onBindEmail: suspend (String, String?) -> Result<com.agentsanywhere.app.api.AuthMeResponse>,
    onUpdateAvatar: suspend (String) -> Result<AuthMeResponse>,
    onClearAvatar: suspend () -> Result<AuthMeResponse>,
    onChangePassword: suspend (String) -> Result<Unit>,
    onOpenArchivedSessions: () -> Unit,
    onOpenUsage: (() -> Unit)? = null,
    onSignOut: () -> Unit,
    onClose: () -> Unit,
    onNotice: (String, Boolean) -> Unit,
) {
    val context = LocalContext.current
    val colors = LocalAAColors.current
    val scope = rememberCoroutineScope()
    var account by remember(userId, role) {
        mutableStateOf(
            AuthMeResponse(
                userId = userId,
                role = role.ifBlank { "member" },
                disabled = false,
                avatar = null,
                serverTime = "",
            ),
        )
    }
    var avatarBusy by remember { mutableStateOf(false) }
    var detailPage by remember { mutableStateOf(ProfileDetailPage.None) }
    var appearanceMenuOpen by remember { mutableStateOf(false) }
    var nicknameOpen by remember { mutableStateOf(false) }
    var emailOpen by remember { mutableStateOf(false) }
    var passwordOpen by remember { mutableStateOf(false) }
    var signOutOpen by remember { mutableStateOf(false) }
    val picker = rememberLauncherForActivityResult(
        contract = ActivityResultContracts.PickVisualMedia(),
    ) { uri ->
        if (uri == null || avatarBusy) return@rememberLauncherForActivityResult
        scope.launch {
            avatarBusy = true
            runCatching { context.avatarDataUrl(uri) }
                .getOrNull()
                ?.let { dataUrl ->
                    onUpdateAvatar(dataUrl)
                        .onSuccess {
                            account = it
                            onNotice(context.getString(R.string.profile_avatar_updated), false)
                        }
                        .onFailure { error ->
                            onNotice(error.message ?: context.getString(R.string.profile_avatar_update_failed), true)
                        }
                }
                ?: onNotice(context.getString(R.string.profile_avatar_read_failed), true)
            avatarBusy = false
        }
    }

    BackHandler(enabled = open) {
        if (detailPage != ProfileDetailPage.None) detailPage = ProfileDetailPage.None else onClose()
    }

    LaunchedEffect(open) {
        if (!open) {
            detailPage = ProfileDetailPage.None
            appearanceMenuOpen = false
            return@LaunchedEffect
        }
        onLoadAccount()
            .onSuccess { account = it }
            .onFailure { onNotice(it.message ?: context.getString(R.string.profile_account_load_failed), true) }
    }

    val reducedMotion = rememberReducedMotion()
    val slideSpec = if (reducedMotion) snap() else AAMotion.navigation(IntOffset.VisibilityThreshold)
    val fadeSpec = if (reducedMotion) snap() else AAMotion.fade<Float>()
    AnimatedVisibility(
        visible = open,
        enter = fadeIn(animationSpec = fadeSpec),
        exit = fadeOut(animationSpec = fadeSpec),
    ) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .background(AABottomSheetDefaults.colors().scrim)
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClick = onClose,
                ),
        ) {
            AnimatedVisibility(
                visible = open,
                modifier = Modifier.align(Alignment.CenterStart),
                enter = slideInHorizontally(animationSpec = slideSpec, initialOffsetX = { -it }),
                exit = slideOutHorizontally(animationSpec = slideSpec, targetOffsetX = { -it }),
            ) {
                Box(
                    modifier = Modifier
                        .widthIn(max = 360.dp)
                        .fillMaxWidth(0.86f)
                        .fillMaxHeight()
                        .background(colors.canvas)
                        .clickable(
                            interactionSource = remember { MutableInteractionSource() },
                            indication = null,
                            onClick = {},
                        ),
                ) {
                    LazyColumn(
                        modifier = Modifier
                            .fillMaxSize()
                            .statusBarsPadding()
                            .navigationBarsPadding()
                            .padding(horizontal = AASpace.Page),
                        contentPadding = PaddingValues(top = 0.dp, bottom = 28.dp),
                        verticalArrangement = Arrangement.spacedBy(AASpace.Md),
                    ) {
                if (detailPage != ProfileDetailPage.None) {
                    item("account-detail-header") {
                        ProfileHeader(title = detailPage.titleLabel(), onClose = { detailPage = ProfileDetailPage.None })
                    }
                    when (detailPage) {
                        ProfileDetailPage.Account -> item("account-detail") {
                            AccountDetailPage(
                                account = account,
                                avatarBusy = avatarBusy,
                                onChangeAvatar = {
                                    picker.launch(PickVisualMediaRequest(ActivityResultContracts.PickVisualMedia.ImageOnly))
                                },
                                onChangeNickname = { nicknameOpen = true },
                                onChangeEmail = { emailOpen = true },
                                onChangePassword = { passwordOpen = true },
                                onSignOut = { signOutOpen = true },
                            )
                        }
                        ProfileDetailPage.None -> Unit
                    }
                } else {
                    item("header") {
                        ProfileHeader(title = stringResource(R.string.profile_settings), onClose = onClose)
                    }
                    item("identity") {
                        IdentityCard(
                            account = account,
                            serviceLabel = if (AppConfig.isOfficialServer(serverUrl)) {
                                stringResource(R.string.profile_official_service)
                            } else {
                                stringResource(R.string.profile_self_hosted)
                            },
                            onClick = { detailPage = ProfileDetailPage.Account },
                        )
                    }
                    item("appearance") {
                        ProfileCard {
                            ProfileRow(
                                icon = Lucide.Moon,
                                title = stringResource(R.string.profile_appearance),
                                trailing = appearanceMode.labelForAppearance(),
                                trailingIcon = Lucide.ChevronsUpDown,
                                showChevron = false,
                                onClick = { appearanceMenuOpen = true },
                            )
                            AppearancePopup(
                                open = appearanceMenuOpen,
                                selectedMode = appearanceMode,
                                onSelect = {
                                    onAppearanceModeChange(it)
                                    appearanceMenuOpen = false
                                },
                                onDismiss = { appearanceMenuOpen = false },
                            )
                        }
                    }
                    item("session-notifications") {
                        ProfileCard {
                            ProfileRow(
                                icon = Lucide.Bell,
                                title = stringResource(R.string.session_notifications_title),
                                subtitle = stringResource(R.string.session_notifications_description),
                                trailing = if (notificationsEnabled) {
                                    stringResource(R.string.profile_notifications_on)
                                } else {
                                    stringResource(R.string.profile_notifications_off)
                                },
                                trailingIcon = Lucide.ChevronsUpDown,
                                showChevron = false,
                                onClick = { onNotificationsEnabledChange(!notificationsEnabled) },
                            )
                        }
                    }
                    if (notificationsEnabled) item("session-monitor-notification") {
                        val monitorHidden = SessionMonitorService.isMonitorChannelBlocked(context)
                        ProfileCard {
                            ProfileRow(
                                icon = Lucide.Bell,
                                title = stringResource(R.string.session_monitor_notification_title),
                                subtitle = stringResource(R.string.session_monitor_notification_description),
                                trailing = if (monitorHidden) {
                                    stringResource(R.string.session_monitor_notification_hidden)
                                } else {
                                    stringResource(R.string.session_monitor_notification_action)
                                },
                                trailingIcon = Lucide.ChevronsUpDown,
                                showChevron = false,
                                onClick = { SessionMonitorService.openNotificationSettings(context) },
                            )
                        }
                    }
                    if (onOpenUsage != null) item("usage") {
                        ProfileCard {
                            ProfileRow(
                                icon = Lucide.Coins,
                                title = stringResource(R.string.usage_title),
                                onClick = onOpenUsage,
                            )
                        }
                    }
                    item("archived-sessions") {
                        ProfileCard {
                            ProfileRow(
                                icon = Lucide.Archive,
                                title = stringResource(R.string.profile_archived_sessions),
                                onClick = onOpenArchivedSessions,
                            )
                        }
                    }
                    item("sign-out") {
                        SignOutCard(onClick = { signOutOpen = true })
                    }
                    }
                }
            }
        }
    }
    }

    if (nicknameOpen) {
        NicknameDialog(
            displayName = account.displayName,
            onDismiss = { nicknameOpen = false },
            onSave = { displayName ->
                onUpdateDisplayName(displayName).onSuccess {
                    account = it
                    nicknameOpen = false
                    onNotice(context.getString(R.string.profile_updated), false)
                }
            },
        )
    }

    if (emailOpen) {
        EmailBindingDialog(
            currentEmail = account.email.orEmpty(),
            onDismiss = { emailOpen = false },
            onLoadConfig = onLoadAccountAuthConfig,
            onSendCode = onSendEmailCode,
            onSave = { email, code ->
                onBindEmail(email, code).onSuccess {
                    account = it
                    emailOpen = false
                    onNotice(context.getString(R.string.profile_updated), false)
                }
            },
        )
    }

    if (passwordOpen) {
        ChangePasswordDialog(
            onDismiss = { passwordOpen = false },
            onSave = { password ->
                onChangePassword(password)
                    .onSuccess {
                        passwordOpen = false
                        onNotice(context.getString(R.string.profile_password_updated), false)
                    }
                    .onFailure { onNotice(it.message ?: context.getString(R.string.profile_password_update_failed), true) }
            },
        )
    }

    if (signOutOpen) {
        ConfirmSignOutDialog(
            onDismiss = { signOutOpen = false },
            onConfirm = {
                signOutOpen = false
                onSignOut()
            },
        )
    }
}
