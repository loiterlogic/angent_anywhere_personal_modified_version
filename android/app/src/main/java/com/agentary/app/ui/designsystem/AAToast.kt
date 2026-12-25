package com.agentary.app.ui.designsystem

import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.IntrinsicSize
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.SnackbarData
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarVisuals
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.delay

/**
 * `PhoneToast` from DESIGN.md §5.1.4: an inverted capsule pinned near the top of
 * the screen (`top-[62px]` in the prototype), never at the bottom where it would
 * cover the composer or the FAB. Undoable actions carry an inline 撤销 button.
 */
@Composable
fun AAToastHost(
    hostState: SnackbarHostState,
    modifier: Modifier = Modifier,
) {
    Box(
        modifier = modifier
            .fillMaxWidth()
            .padding(top = 8.dp),
        contentAlignment = Alignment.TopCenter,
    ) {
        SnackbarHost(hostState = hostState) { data ->
            val timeoutMillis = (data.visuals as? AAToastVisuals)?.timeoutMillis
            LaunchedEffect(data, timeoutMillis) {
                if (timeoutMillis != null) {
                    delay(timeoutMillis)
                    data.dismiss()
                }
            }
            AAToast(data)
        }
    }
}

@Composable
private fun AAToast(data: SnackbarData) {
    val colors = LocalAAColors.current
    val visuals = data.visuals as? AAToastVisuals
    val isError = visuals?.isError == true

    // Desktop `.toast`: dark warm tooltip surface, 10dp radius, 4dp semantic bar.
    val barColor = when {
        isError -> colors.signalDanger
        data.visuals.actionLabel != null -> colors.accent
        else -> colors.signalLive
    }
    val interaction = remember { androidx.compose.foundation.interaction.MutableInteractionSource() }
    val shape = RoundedCornerShape(10.dp)
    Row(
        modifier = Modifier
            .widthIn(max = 340.dp)
            .shadow(
                elevation = if (colors.isDark) 0.dp else 8.dp,
                shape = shape,
                ambientColor = colors.appShadow,
                spotColor = colors.appShadow,
            )
            .clip(shape)
            .background(colors.tooltipBg)
            .height(IntrinsicSize.Min)
            .heightIn(min = AASpace.Touch),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .width(4.dp)
                .fillMaxHeight()
                .background(barColor),
        )
        Row(
            modifier = Modifier
                .weight(1f)
                .padding(start = 12.dp, end = 12.dp, top = 6.dp, bottom = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            Text(
                text = data.visuals.message,
                style = AAText.secondary.copy(fontWeight = FontWeight.Medium),
                color = colors.tooltipInk,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.weight(1f, fill = false),
            )
            data.visuals.actionLabel?.let { label ->
                Text(
                    text = label,
                    style = AAText.label,
                    color = colors.accent,
                    fontWeight = FontWeight.Bold,
                    modifier = Modifier
                        .clip(RoundedCornerShape(8.dp))
                        .noRippleClickable(interactionSource = interaction) { data.performAction() }
                        .heightIn(min = AASpace.Touch)
                        .padding(horizontal = 8.dp),
                )
            }
        }
    }
}

data class AAToastVisuals(
    override val message: String,
    override val actionLabel: String? = null,
    val isError: Boolean = false,
    val timeoutMillis: Long? = if (actionLabel == null) 1_600L else null,
    override val withDismissAction: Boolean = false,
    override val duration: SnackbarDuration = SnackbarDuration.Short,
) : SnackbarVisuals
