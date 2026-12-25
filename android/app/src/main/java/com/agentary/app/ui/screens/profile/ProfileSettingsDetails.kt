package com.agentary.app.ui.screens.profile

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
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
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.foundation.shape.CircleShape
import com.agentary.app.R
import com.agentary.app.api.AuthMeResponse
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.ChevronRight
import com.composables.icons.lucide.KeyRound
import com.composables.icons.lucide.LogOut
import com.composables.icons.lucide.Lucide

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
                .height(58.dp)
                .then(if (onClick != null) Modifier.noRippleClickable(onClick = onClick) else Modifier)
                .padding(horizontal = 10.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            ProfileAvatar(account = account, size = 34)
            Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
                Text(
                    text = account.accountLabel.ifBlank { stringResource(R.string.profile_account_fallback) },
                    color = colors.ink,
                    style = AAText.body.copy(fontWeight = FontWeight.SemiBold),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = serviceLabel,
                    color = colors.muted,
                    style = AAText.caption,
                    maxLines = 1,
                )
            }
            if (onClick != null) {
                Icon(
                    imageVector = Lucide.ChevronRight,
                    contentDescription = null,
                    tint = colors.faint,
                    modifier = Modifier.size(18.dp),
                )
            }
        }
    }
}

@Composable
internal fun AccountDetailPage(
    account: AuthMeResponse,
    onChangePassword: () -> Unit,
    onSignOut: () -> Unit,
) {
    val colors = LocalAAColors.current
    Column(
        modifier = Modifier.fillMaxWidth(),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Spacer(Modifier.height(16.dp))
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
        Spacer(Modifier.height(14.dp))
        ProfileCard {
            AccountActionRow(icon = Lucide.KeyRound, text = stringResource(R.string.profile_change_password), onClick = onChangePassword)
        }
        Spacer(Modifier.height(12.dp))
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
            .height(48.dp)
            .padding(start = 14.dp, end = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = label,
            modifier = Modifier.weight(1f),
            color = colors.muted,
            style = AAText.caption,
            maxLines = 1,
        )
        Text(
            text = value,
            color = colors.ink,
            style = AAText.body,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        if (showChevron) {
            Spacer(Modifier.width(8.dp))
            Icon(Lucide.ChevronRight, contentDescription = null, tint = colors.faint, modifier = Modifier.size(18.dp))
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
            .height(48.dp)
            .noRippleClickable(onClick = onClick)
            .padding(start = 10.dp, end = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        SettingIcon(icon = icon, tint = if (tint == null) colors.muted else contentColor)
        Text(
            text = text,
            color = contentColor,
            style = AAText.body.copy(fontWeight = FontWeight.Medium),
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
            .background(colors.subtle),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = letter,
            color = colors.ink,
            style = if (size >= 64) AAText.cardTitle else AAText.caption.copy(fontWeight = FontWeight.SemiBold),
        )
        if (account.disabled) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(colors.canvas.copy(alpha = 0.55f)),
            )
        }
    }
}
