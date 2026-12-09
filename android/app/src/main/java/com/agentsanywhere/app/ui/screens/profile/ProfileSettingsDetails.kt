package com.agentsanywhere.app.ui.screens.profile

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.res.vectorResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.foundation.shape.CircleShape
import coil3.compose.AsyncImage
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.AuthMeResponse
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.ChevronRight
import com.composables.icons.lucide.KeyRound
import com.composables.icons.lucide.LogOut
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.MailCheck

@Composable
internal fun IdentityCard(
    account: AuthMeResponse,
    serviceLabel: String,
    onClick: (() -> Unit)? = null,
) {
    val colors = LocalAAColors.current
    ProfileCard {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(72.dp)
                .then(if (onClick != null) Modifier.noRippleClickable(onClick = onClick) else Modifier)
                .padding(start = 12.dp, end = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(11.dp),
        ) {
            ProfileAvatar(account = account, size = 42)
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                Text(
                    text = account.accountLabel.ifBlank { stringResource(R.string.profile_account_fallback) },
                    color = colors.ink,
                    fontSize = 17.sp,
                    fontWeight = FontWeight.SemiBold,
                    lineHeight = 21.sp,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = serviceLabel,
                    color = colors.muted,
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Medium,
                    lineHeight = 16.sp,
                    maxLines = 1,
                )
            }
            if (onClick != null) {
                Icon(
                    imageVector = Lucide.ChevronRight,
                    contentDescription = null,
                    tint = colors.faint,
                    modifier = Modifier.size(20.dp),
                )
            }
        }
    }
}

@Composable
internal fun AccountDetailPage(
    account: AuthMeResponse,
    avatarBusy: Boolean,
    onChangeAvatar: () -> Unit,
    onChangeNickname: () -> Unit,
    onChangeEmail: () -> Unit,
    onChangePassword: () -> Unit,
    onSignOut: () -> Unit,
) {
    val colors = LocalAAColors.current
    Column(
        modifier = Modifier.fillMaxWidth(),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Spacer(Modifier.height(24.dp))
        Box(
            modifier = Modifier.noRippleClickable(enabled = !avatarBusy, onClick = onChangeAvatar),
        ) {
            ProfileAvatar(account = account, size = 86)
        }
        Text(
            text = if (avatarBusy) stringResource(R.string.profile_avatar_updating) else stringResource(R.string.profile_avatar_change),
            modifier = Modifier
                .padding(top = 15.dp)
                .noRippleClickable(enabled = !avatarBusy, onClick = onChangeAvatar),
            color = colors.muted,
            fontSize = 16.sp,
            fontWeight = FontWeight.SemiBold,
            lineHeight = 20.sp,
            maxLines = 1,
        )
        Spacer(Modifier.height(28.dp))
        ProfileCard {
            AccountInfoRow(
                label = stringResource(R.string.profile_nickname),
                value = account.displayName.ifBlank { stringResource(R.string.profile_account_fallback) },
            )
            ProfileDivider(start = 12.dp, end = 12.dp)
            AccountInfoRow(
                label = stringResource(R.string.profile_email),
                value = account.email ?: stringResource(R.string.profile_email_unbound),
            )
            ProfileDivider(start = 12.dp, end = 12.dp)
            AccountInfoRow(label = stringResource(R.string.profile_role), value = account.role.ifBlank { "member" }.prettyRole())
        }
        Spacer(Modifier.height(24.dp))
        ProfileCard {
            AccountActionRow(
                icon = ImageVector.vectorResource(R.drawable.ic_user_round_arrow_left),
                text = stringResource(R.string.profile_edit_nickname),
                onClick = onChangeNickname,
            )
            ProfileDivider(start = 12.dp, end = 12.dp)
            AccountActionRow(
                icon = Lucide.MailCheck,
                text = stringResource(R.string.profile_bind_email),
                onClick = onChangeEmail,
            )
            ProfileDivider(start = 12.dp, end = 12.dp)
            AccountActionRow(icon = Lucide.KeyRound, text = stringResource(R.string.profile_change_password), onClick = onChangePassword)
        }
        Spacer(Modifier.height(18.dp))
        ProfileCard {
            AccountActionRow(icon = Lucide.LogOut, text = stringResource(R.string.profile_sign_out), tint = colors.errorText, onClick = onSignOut)
        }
    }
}

@Composable
private fun AccountInfoRow(
    label: String,
    value: String,
    showChevron: Boolean = false,
) {
    val colors = LocalAAColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(56.dp)
            .padding(start = 16.dp, end = 14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = label,
            modifier = Modifier.weight(1f),
            color = colors.ink,
            fontSize = 16.sp,
            fontWeight = FontWeight.SemiBold,
            lineHeight = 20.sp,
            maxLines = 1,
        )
        Text(
            text = value,
            color = colors.muted,
            fontSize = 15.sp,
            fontWeight = FontWeight.SemiBold,
            lineHeight = 19.sp,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (showChevron) {
            Spacer(Modifier.width(8.dp))
            Icon(Lucide.ChevronRight, contentDescription = null, tint = colors.faint, modifier = Modifier.size(19.dp))
        }
    }
}

@Composable
private fun AccountActionRow(
    icon: ImageVector,
    text: String,
    tint: Color? = null,
    onClick: () -> Unit,
) {
    val colors = LocalAAColors.current
    val contentColor = tint ?: colors.ink
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(56.dp)
            .noRippleClickable(onClick = onClick)
            .padding(start = 12.dp, end = 16.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(11.dp),
    ) {
        SettingIcon(icon = icon, tint = contentColor)
        Text(
            text = text,
            color = contentColor,
            fontSize = 16.sp,
            fontWeight = FontWeight.SemiBold,
            lineHeight = 20.sp,
            maxLines = 1,
        )
    }
}

@Composable
private fun ProfileAvatar(account: AuthMeResponse, size: Int) {
    val colors = LocalAAColors.current
    val letter = account.accountLabel.trim().firstOrNull()?.uppercaseChar()?.toString() ?: "A"
    Box(
        modifier = Modifier
            .size(size.dp)
            .clip(CircleShape)
            .background(Color(0xFF7857D8)),
        contentAlignment = Alignment.Center,
    ) {
        if (!account.avatar.isNullOrBlank()) {
            AsyncImage(
                model = account.avatar,
                contentDescription = null,
                modifier = Modifier.fillMaxSize(),
                contentScale = ContentScale.Crop,
            )
        } else {
            Text(
                text = letter,
                color = Color.White,
                fontSize = (size * 0.52f).sp,
                fontWeight = FontWeight.Medium,
            )
        }
        if (account.disabled) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(colors.canvas.copy(alpha = 0.55f)),
            )
        }
    }
}
