package com.agentary.app.ui.screens.profile

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.VisibilityThreshold
import androidx.compose.animation.core.snap
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.api.AuthMeResponse
import com.agentary.app.navigation.AppDestination
import com.agentary.app.ui.designsystem.AAAppearanceMode
import com.agentary.app.ui.designsystem.AAIconButton
import com.agentary.app.ui.designsystem.AABottomSheetDefaults
import com.agentary.app.ui.designsystem.AAMotion
import com.agentary.app.ui.designsystem.AARadius
import com.agentary.app.ui.designsystem.AASegmentedControl
import com.agentary.app.ui.designsystem.AASpace
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.AAWordmark
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.noRippleClickable
import com.agentary.app.ui.designsystem.rememberReducedMotion
import com.composables.icons.lucide.Archive
import com.composables.icons.lucide.Bell
import com.composables.icons.lucide.Coins
import com.composables.icons.lucide.LogOut
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Activity
import com.composables.icons.lucide.MessageSquare
import com.composables.icons.lucide.Folder
import com.composables.icons.lucide.X

private enum class ProfileDetailPage { None, Account }

@Composable
private fun ProfileDetailPage.titleLabel(): String = when (this) {
    ProfileDetailPage.Account -> stringResource(R.string.profile_account)
    ProfileDetailPage.None -> ""
}

@Composable
fun ProfileSettingsDrawer(
    open: Boolean,
    currentDestination: AppDestination?,
    onNavigate: (AppDestination) -> Unit,
    userId: String,
    role: String,
    serverUrl: String,
    appearanceMode: String,
    onAppearanceModeChange: (String) -> Unit,
    notificationsEnabled: Boolean = true,
    onNotificationsEnabledChange: (Boolean) -> Unit = {},
    onLoadAccount: suspend () -> Result<AuthMeResponse>,
    onChangePassword: suspend (String) -> Result<Unit>,
    onOpenArchivedSessions: () -> Unit,
    canOpenUsage: Boolean = false,
    onSignOut: () -> Unit,
    onClose: () -> Unit,
    onNotice: (String, Boolean) -> Unit,
) {
    val context = LocalContext.current
    val colors = LocalAAColors.current
    var account by remember(userId, role) {
        mutableStateOf(
            AuthMeResponse(
                userId = userId,
                role = role.ifBlank { "member" },
                disabled = false,
                serverTime = "",
            ),
        )
    }
    var detailPage by remember { mutableStateOf(ProfileDetailPage.None) }
    var passwordOpen by remember { mutableStateOf(false) }
    var signOutOpen by remember { mutableStateOf(false) }
    BackHandler(enabled = open) {
        if (detailPage != ProfileDetailPage.None) detailPage = ProfileDetailPage.None else onClose()
    }

    LaunchedEffect(open) {
        if (!open) {
            detailPage = ProfileDetailPage.None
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
                        .widthIn(max = 320.dp)
                        .fillMaxWidth(0.86f)
                        .fillMaxHeight()
                        .background(colors.sidebar)
                        .clickable(
                            interactionSource = remember { MutableInteractionSource() },
                            indication = null,
                            onClick = {},
                        ),
                ) {
                    if (detailPage != ProfileDetailPage.None) {
                        LazyColumn(
                            modifier = Modifier
                                .fillMaxSize()
                                .statusBarsPadding()
                                .navigationBarsPadding()
                                .padding(horizontal = AASpace.Page),
                            contentPadding = PaddingValues(top = 0.dp, bottom = 28.dp),
                            verticalArrangement = Arrangement.spacedBy(AASpace.Md),
                        ) {
                            item("account-detail-header") {
                                ProfileHeader(title = detailPage.titleLabel(), onClose = { detailPage = ProfileDetailPage.None })
                            }
                            when (detailPage) {
                                ProfileDetailPage.Account -> item("account-detail") {
                                    AccountDetailPage(
                                        account = account,
                                        onChangePassword = { passwordOpen = true },
                                        onSignOut = { signOutOpen = true },
                                    )
                                }
                                ProfileDetailPage.None -> Unit
                            }
                        }
                    } else {
                        Column(
                            modifier = Modifier
                                .fillMaxSize()
                                .statusBarsPadding()
                                .navigationBarsPadding(),
                        ) {
                            Row(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .height(56.dp)
                                    .padding(start = 16.dp, end = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                            ) {
                                AAWordmark()
                                androidx.compose.foundation.layout.Spacer(Modifier.weight(1f))
                                AAIconButton(
                                    icon = Lucide.X,
                                    contentDescription = stringResource(R.string.common_close),
                                    onClick = onClose,
                                    tint = colors.muted,
                                )
                            }
                            LazyColumn(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .weight(1f)
                                    .padding(horizontal = AASpace.Page),
                                contentPadding = PaddingValues(top = 2.dp, bottom = 12.dp),
                                verticalArrangement = Arrangement.spacedBy(10.dp),
                            ) {
                                item("nav-workspace") {
                                    DrawerNavGroup(
                                        title = stringResource(R.string.nav_group_workspace),
                                        items = listOf(
                                            DrawerNavEntry(
                                                label = stringResource(R.string.home_sessions_title),
                                                icon = Lucide.MessageSquare,
                                                destination = AppDestination.Sessions,
                                                selected = currentDestination == AppDestination.Sessions ||
                                                    currentDestination == AppDestination.SessionDetail,
                                            ),
                                            DrawerNavEntry(
                                                label = stringResource(R.string.home_projects),
                                                icon = Lucide.Folder,
                                                destination = AppDestination.Projects,
                                                selected = currentDestination == AppDestination.Projects,
                                            ),
                                        ),
                                        onSelect = { destination ->
                                            onClose()
                                            onNavigate(destination)
                                        },
                                    )
                                }
                                item("nav-gateway") {
                                    ProfileCard {
                                        ProfileRow(
                                            icon = Lucide.Activity,
                                            title = stringResource(R.string.gateway_title),
                                            onClick = {
                                                onClose()
                                                onNavigate(AppDestination.Gateway)
                                            },
                                        )
                                    }
                                }
                                if (canOpenUsage) item("nav-analysis") {
                                    DrawerNavGroup(
                                        title = stringResource(R.string.nav_group_analysis),
                                        items = listOf(
                                            DrawerNavEntry(
                                                label = stringResource(R.string.usage_title),
                                                icon = Lucide.Coins,
                                                destination = AppDestination.Usage,
                                                selected = currentDestination == AppDestination.Usage,
                                            ),
                                        ),
                                        onSelect = { destination ->
                                            onClose()
                                            onNavigate(destination)
                                        },
                                    )
                                }
                                item("settings-title") {
                                    DrawerGroupLabel(stringResource(R.string.profile_settings))
                                }
                                item("settings") {
                                    val modes = listOf(
                                        AAAppearanceMode.System,
                                        AAAppearanceMode.Light,
                                        AAAppearanceMode.Dark,
                                    )
                                    ProfileCard {
                                        Column(modifier = Modifier.fillMaxWidth()) {
                                            Column(
                                                modifier = Modifier
                                                    .fillMaxWidth()
                                                    .padding(horizontal = 12.dp, vertical = 10.dp),
                                                verticalArrangement = Arrangement.spacedBy(6.dp),
                                            ) {
                                                Text(
                                                    text = stringResource(R.string.profile_appearance),
                                                    style = AAText.caption,
                                                    color = colors.muted,
                                                )
                                                AASegmentedControl(
                                                    options = listOf(
                                                        stringResource(R.string.profile_follow_system),
                                                        stringResource(R.string.profile_light),
                                                        stringResource(R.string.profile_dark),
                                                    ),
                                                    selectedIndex = modes.indexOf(appearanceMode).coerceAtLeast(0),
                                                    onSelect = { onAppearanceModeChange(modes[it]) },
                                                    modifier = Modifier.fillMaxWidth(),
                                                    fillWidth = true,
                                                )
                                            }
                                            ProfileDivider(start = 12.dp, end = 12.dp)
                                            ProfileSwitchRow(
                                                icon = Lucide.Bell,
                                                title = stringResource(R.string.session_notifications_title),
                                                checked = notificationsEnabled,
                                                onCheckedChange = onNotificationsEnabledChange,
                                            )
                                            ProfileDivider(start = 46.dp, end = 12.dp)
                                            ProfileRow(
                                                icon = Lucide.Archive,
                                                title = stringResource(R.string.profile_archived_sessions),
                                                onClick = onOpenArchivedSessions,
                                            )
                                            ProfileDivider(start = 46.dp, end = 12.dp)
                                            ProfileRow(
                                                icon = Lucide.LogOut,
                                                title = stringResource(R.string.profile_sign_out),
                                                danger = true,
                                                showChevron = false,
                                                onClick = { signOutOpen = true },
                                            )
                                        }
                                    }
                                }
                            }
                            Box(
                                modifier = Modifier
                                    .fillMaxWidth()
                                    .padding(horizontal = AASpace.Page, vertical = 10.dp),
                            ) {
                                IdentityCard(
                                    account = account,
                                    serviceLabel = serverUrl,
                                    onClick = { detailPage = ProfileDetailPage.Account },
                                )
                            }
                        }
                    }
                }
            }
        }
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

private data class DrawerNavEntry(
    val label: String,
    val icon: ImageVector,
    val destination: AppDestination,
    val selected: Boolean,
)

@Composable
private fun DrawerGroupLabel(title: String) {
    val colors = LocalAAColors.current
    Text(
        text = title,
        modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
        style = AAText.label,
        color = colors.muted,
    )
}

@Composable
private fun DrawerNavGroup(
    title: String,
    items: List<DrawerNavEntry>,
    onSelect: (AppDestination) -> Unit,
) {
    val colors = LocalAAColors.current
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        DrawerGroupLabel(title)
        items.forEach { item ->
            val shape = AARadius.Control
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(48.dp)
                    .then(
                        if (item.selected) {
                            Modifier.shadow(
                                elevation = if (colors.isDark) 0.dp else 1.dp,
                                shape = shape,
                                ambientColor = colors.appShadow,
                                spotColor = colors.appShadow,
                            )
                        } else {
                            Modifier
                        },
                    )
                    .clip(shape)
                    .background(if (item.selected) colors.activeNav else Color.Transparent)
                    .then(if (item.selected) Modifier.border(1.dp, colors.border, shape) else Modifier)
                    .noRippleClickable { onSelect(item.destination) }
                    .padding(horizontal = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                Icon(
                    imageVector = item.icon,
                    contentDescription = null,
                    tint = if (item.selected) colors.accent else colors.muted,
                    modifier = Modifier.size(18.dp),
                )
                Text(
                    text = item.label,
                    style = AAText.body.copy(
                        fontWeight = if (item.selected) FontWeight.SemiBold else FontWeight.Medium,
                    ),
                    color = if (item.selected) colors.accent else colors.muted,
                    maxLines = 1,
                )
            }
        }
    }
}
