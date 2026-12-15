package com.agentsanywhere.app.ui.designsystem

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import com.agentsanywhere.app.R
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.TriangleAlert

/**
 * The one confirmation dialog (DESIGN.md §5.1.3): 16dp card, title at page-title
 * size, body in muted ink, two equal buttons. Destructive confirms get a
 * `TriangleAlert` on the left and a danger-coloured primary button.
 */
@Composable
fun AAConfirmDialog(
    title: String,
    body: String,
    confirmLabel: String,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
    modifier: Modifier = Modifier,
    dismissLabel: String = stringResource(R.string.common_cancel),
    danger: Boolean = false,
    busy: Boolean = false,
    errorMessage: String? = null,
    /** Back or an outside tap; defaults to the dismiss button's action. */
    onDismissRequest: () -> Unit = onDismiss,
) {
    val colors = LocalAAColors.current
    Dialog(
        onDismissRequest = { if (!busy) onDismissRequest() },
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Column(
            modifier = modifier
                .padding(horizontal = 22.dp)
                .widthIn(max = 380.dp)
                .shadow(
                    elevation = if (colors.isDark) 0.dp else 8.dp,
                    shape = AARadius.Card,
                    ambientColor = colors.appShadow,
                    spotColor = colors.appShadow,
                )
                .clip(AARadius.Card)
                .background(colors.dialogSurface)
                .border(1.dp, colors.border, AARadius.Card)
                .padding(20.dp),
            verticalArrangement = Arrangement.spacedBy(14.dp),
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                if (danger) {
                    Icon(
                        imageVector = Lucide.TriangleAlert,
                        contentDescription = null,
                        tint = colors.signalDanger,
                        modifier = Modifier.size(20.dp),
                    )
                }
                Text(text = title, style = AAText.pageTitle, color = colors.ink)
            }
            Text(text = body, style = AAText.body, color = colors.muted)
            errorMessage?.takeIf(String::isNotBlank)?.let { message ->
                AuthErrorNotice(message)
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                AAButton(
                    label = dismissLabel,
                    onClick = onDismiss,
                    style = AAButtonStyle.Secondary,
                    enabled = !busy,
                    modifier = Modifier.weight(1f),
                )
                AAButton(
                    label = confirmLabel,
                    onClick = onConfirm,
                    style = if (danger) AAButtonStyle.Danger else AAButtonStyle.Primary,
                    loading = busy,
                    modifier = Modifier.weight(1f),
                )
            }
        }
    }
}
