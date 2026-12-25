package com.agentary.app.ui.screens.sessiondetail

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.togetherWith
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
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
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.foundation.gestures.detectTapGestures
import com.agentary.app.feature.sessiondetail.ContextUsageLevel
import com.agentary.app.feature.sessiondetail.MessageDelivery
import com.agentary.app.feature.sessiondetail.SessionUsageSnapshot
import com.agentary.app.feature.sessiondetail.contextUsageLevel
import com.agentary.app.feature.sessiondetail.contextUsagePercent
import com.agentary.app.feature.sessiondetail.formatContextTokens
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.window.Popup
import com.agentary.app.R
import com.agentary.app.ui.designsystem.AAMotion
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.aaSpec
import com.agentary.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.Camera
import com.composables.icons.lucide.File
import com.composables.icons.lucide.Image
import com.composables.icons.lucide.Lucide
import kotlinx.coroutines.delay

@Composable
internal fun ComposerVeil(
    modifier: Modifier = Modifier,
    height: Dp = 184.dp,
) {
    val base = LocalAAColors.current.canvas
    Box(
        modifier = modifier
            .fillMaxWidth()
            .imePadding()
            .height(height)
            .background(
                Brush.verticalGradient(
                    0f to base.copy(alpha = 0f),
                    0.48f to base.copy(alpha = 0.72f),
                    1f to base.copy(alpha = 0.96f),
                ),
            ),
    )
}

@Composable
internal fun MessageComposer(
    darkMode: Boolean,
    draft: String,
    onDraftChange: (String) -> Unit,
    inputEnabled: Boolean,
    attachmentsEnabled: Boolean,
    canSend: Boolean,
    sending: Boolean,
    showInterrupt: Boolean,
    interrupting: Boolean,
    placeholder: String,
    attachments: List<PendingAttachment>,
    modelCapsuleLabel: String,
    effortCapsuleLabel: String,
    contextUsage: SessionUsageSnapshot? = null,
    onOpenRuntimeSettings: () -> Unit,
    onPickPhoto: () -> Unit,
    onPickFile: () -> Unit,
    onOpenCamera: () -> Unit,
    onRemoveAttachment: (PendingAttachment) -> Unit,
    onRetryAttachment: (PendingAttachment) -> Unit,
    onPreviewAttachment: (PendingAttachment) -> Unit,
    onSend: () -> Unit,
    onInterrupt: () -> Unit,
    modifier: Modifier = Modifier,
    /** Other ways to send, offered on long-press of the send button while the Agent runs. */
    alternativeDeliveries: List<MessageDelivery> = emptyList(),
    onSendWith: (MessageDelivery) -> Unit = {},
) {
    val colors = LocalAAColors.current
    val surface = colors.raisedSurface
    val border = colors.border
    val muted = colors.faint
    val input = if (inputEnabled) colors.inkSoft else muted
    var showAttachMenu by remember { mutableStateOf(false) }
    var keepAttachMenuMounted by remember { mutableStateOf(false) }
    val menuOffset = with(LocalDensity.current) { IntOffset(16.dp.roundToPx(), (-34).dp.roundToPx()) }
    val textFieldMaxHeight = if (attachments.isEmpty()) 96.dp else 40.dp
    LaunchedEffect(showAttachMenu) {
        if (showAttachMenu) {
            keepAttachMenuMounted = true
        } else {
            delay(150)
            keepAttachMenuMounted = false
        }
    }
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(start = 16.dp, end = 16.dp, bottom = 16.dp),
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 84.dp, max = 200.dp)
                .clip(RoundedCornerShape(16.dp))
                .background(surface)
                .border(1.dp, border, RoundedCornerShape(16.dp))
                .padding(start = 12.dp, top = 10.dp, end = 10.dp, bottom = 8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            if (attachments.isNotEmpty()) {
                PendingAttachmentStrip(
                    attachments = attachments,
                    darkMode = darkMode,
                    onRemoveAttachment = onRemoveAttachment,
                    onRetryAttachment = onRetryAttachment,
                    onPreviewAttachment = onPreviewAttachment,
                )
            }
            BasicTextField(
                value = draft,
                onValueChange = onDraftChange,
                enabled = inputEnabled,
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 24.dp, max = textFieldMaxHeight),
                textStyle = AAText.bubble.copy(color = input),
                cursorBrush = SolidColor(input),
                maxLines = 4,
                keyboardOptions = KeyboardOptions(imeAction = ImeAction.Send),
                keyboardActions = KeyboardActions(onSend = { if (canSend) onSend() }),
                decorationBox = { innerTextField ->
                    Box(
                        modifier = Modifier.fillMaxWidth(),
                        contentAlignment = Alignment.TopStart,
                    ) {
                        if (draft.isEmpty()) {
                            Text(
                                text = placeholder,
                                style = AAText.bubble,
                                color = muted,
                                maxLines = 4,
                            )
                        }
                        innerTextField()
                    }
                },
            )
            ComposerActions(
                darkMode = darkMode,
                modelCapsuleLabel = modelCapsuleLabel,
                effortCapsuleLabel = effortCapsuleLabel,
                contextUsage = contextUsage,
                attachmentsEnabled = attachmentsEnabled,
                canSend = canSend,
                sending = sending,
                showInterrupt = showInterrupt,
                interrupting = interrupting,
                onOpenRuntimeSettings = onOpenRuntimeSettings,
                onOpenAttachMenu = { if (attachmentsEnabled) showAttachMenu = true },
                onSend = onSend,
                onInterrupt = onInterrupt,
                alternativeDeliveries = alternativeDeliveries,
                onSendWith = onSendWith,
            )
        }
    }
    if (keepAttachMenuMounted) {
        Popup(
            alignment = Alignment.BottomStart,
            offset = menuOffset,
            onDismissRequest = { showAttachMenu = false },
        ) {
            AnimatedVisibility(
                visible = showAttachMenu,
                enter = fadeIn(animationSpec = aaSpec(AAMotion.fade())) + scaleIn(
                    animationSpec = aaSpec(AAMotion.snappy()),
                    initialScale = 0.72f,
                    transformOrigin = TransformOrigin(0.06f, 0.96f),
                ),
                exit = fadeOut(animationSpec = aaSpec(AAMotion.fade())) + scaleOut(
                    animationSpec = aaSpec(AAMotion.snappy()),
                    targetScale = 0.9f,
                    transformOrigin = TransformOrigin(0.06f, 0.96f),
                ),
            ) {
                AttachmentSourceMenu(
                    darkMode = darkMode,
                    onCamera = {
                        showAttachMenu = false
                        onOpenCamera()
                    },
                    onPhoto = {
                        showAttachMenu = false
                        onPickPhoto()
                    },
                    onFile = {
                        showAttachMenu = false
                        onPickFile()
                    },
                )
            }
        }
    }
}

@Composable
private fun PendingAttachmentStrip(
    attachments: List<PendingAttachment>,
    darkMode: Boolean,
    onRemoveAttachment: (PendingAttachment) -> Unit,
    onRetryAttachment: (PendingAttachment) -> Unit,
    onPreviewAttachment: (PendingAttachment) -> Unit,
) {
    val scrollState = rememberScrollState()
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(96.dp)
            .horizontalScroll(scrollState),
        horizontalArrangement = Arrangement.spacedBy(10.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        attachments.forEach { attachment ->
            PendingAttachmentCard(
                attachment = attachment,
                darkMode = darkMode,
                onRemove = { onRemoveAttachment(attachment) },
                onRetry = { onRetryAttachment(attachment) },
                onPreview = { onPreviewAttachment(attachment) },
            )
        }
    }
}

@Composable
private fun PendingAttachmentCard(
    attachment: PendingAttachment,
    darkMode: Boolean,
    onRemove: () -> Unit,
    onRetry: () -> Unit,
    onPreview: () -> Unit,
) {
    if (attachment.isImage) {
        PendingImageAttachmentCard(
            attachment = attachment,
            onRemove = onRemove,
            onRetry = onRetry,
            onPreview = onPreview,
        )
    } else {
        PendingFileAttachmentCard(
            attachment = attachment,
            darkMode = darkMode,
            onRemove = onRemove,
            onRetry = onRetry,
        )
    }
}

@Composable
private fun PendingImageAttachmentCard(
    attachment: PendingAttachment,
    onRemove: () -> Unit,
    onRetry: () -> Unit,
    onPreview: () -> Unit,
) {
    Box(
        modifier = Modifier
            .width(116.dp)
            .height(92.dp)
            .clip(RoundedCornerShape(16.dp))
            .background(LocalAAColors.current.raisedSurface)
            .noRippleClickable(onClick = onPreview),
    ) {
        PendingAttachmentImage(
            attachment = attachment,
            modifier = Modifier.fillMaxSize(),
            contentScale = ContentScale.Crop,
        )
        AttachmentUploadOverlay(
            state = attachment.uploadState,
            onRemove = onRemove,
            onRetry = onRetry,
            modifier = Modifier.fillMaxSize(),
        )
    }
}

@Composable
private fun PendingFileAttachmentCard(
    attachment: PendingAttachment,
    darkMode: Boolean,
    onRemove: () -> Unit,
    onRetry: () -> Unit,
) {
    val colors = LocalAAColors.current
    val surface = colors.subtle
    val text = colors.ink
    val muted = colors.muted
    Box(
        modifier = Modifier
            .width(174.dp)
            .height(92.dp)
            .clip(RoundedCornerShape(16.dp))
            .background(surface),
    ) {
        Row(
            modifier = Modifier
                .fillMaxSize()
                .padding(10.dp),
            horizontalArrangement = Arrangement.spacedBy(10.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(44.dp)
                    .clip(RoundedCornerShape(12.dp))
                .background(colors.raisedSurface.copy(alpha = 0.86f)),
                contentAlignment = Alignment.Center,
            ) {
                androidx.compose.material3.Icon(
                    imageVector = Lucide.File,
                    contentDescription = stringResource(R.string.session_attachment_file),
                    tint = text,
                    modifier = Modifier.size(20.dp),
                )
            }
            Column(Modifier.weight(1f)) {
                Text(
                    text = attachment.name,
                    color = text,
                    style = AAText.secondary.copy(fontWeight = FontWeight.SemiBold),
                    maxLines = 2,
                    overflow = TextOverflow.Ellipsis,
                )
                Text(
                    text = formatBytes(attachment.size),
                    color = muted,
                    style = AAText.caption,
                    maxLines = 1,
                )
            }
        }
        AttachmentUploadOverlay(
            state = attachment.uploadState,
            onRemove = onRemove,
            onRetry = onRetry,
            modifier = Modifier.fillMaxSize(),
        )
    }
}

@Composable
private fun AttachmentUploadOverlay(
    state: AttachmentUploadState,
    onRemove: () -> Unit,
    onRetry: () -> Unit,
    modifier: Modifier,
) {
    val colors = LocalAAColors.current
    when (state) {
        AttachmentUploadState.Uploading -> Box(
            modifier = modifier.background(Color.Black.copy(alpha = 0.28f)),
            contentAlignment = Alignment.Center,
        ) {
            CircularProgressIndicator(
                modifier = Modifier.size(16.dp),
                color = colors.ink,
                strokeWidth = 2.dp,
            )
        }
        AttachmentUploadState.Uploaded -> Box(modifier = modifier) {
            AttachmentRemoveButton(
                onRemove = onRemove,
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .padding(6.dp),
            )
        }
        AttachmentUploadState.Failed -> Box(
            modifier = modifier.background(Color.Black.copy(alpha = 0.48f)),
        ) {
            Text(
                text = stringResource(R.string.common_retry),
                color = colors.onRaisedSurface,
                style = AAText.caption.copy(fontWeight = FontWeight.Bold),
                modifier = Modifier
                    .align(Alignment.Center)
                    .clip(RoundedCornerShape(12.dp))
                    .background(colors.raisedSurface.copy(alpha = 0.8f))
                    .noRippleClickable(onClick = onRetry)
                    .heightIn(min = 44.dp)
                    .padding(horizontal = 12.dp, vertical = 8.dp),
            )
            AttachmentRemoveButton(
                onRemove = onRemove,
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .padding(6.dp),
            )
        }
    }
}

@Composable
private fun AttachmentRemoveButton(
    onRemove: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalAAColors.current
    Box(
        modifier = modifier
            .size(44.dp)
            .noRippleClickable(onClick = onRemove),
        contentAlignment = Alignment.TopEnd,
    ) {
        Box(
            modifier = Modifier
                .size(20.dp)
                .clip(CircleShape)
                .background(colors.raisedSurface),
            contentAlignment = Alignment.Center,
        ) {
            XGlyph(colors.onRaisedSurface, sizeDp = 14)
        }
    }
}

@Composable
private fun ComposerActions(
    darkMode: Boolean,
    modelCapsuleLabel: String,
    effortCapsuleLabel: String,
    contextUsage: SessionUsageSnapshot?,
    attachmentsEnabled: Boolean,
    canSend: Boolean,
    sending: Boolean,
    showInterrupt: Boolean,
    interrupting: Boolean,
    onOpenRuntimeSettings: () -> Unit,
    onOpenAttachMenu: () -> Unit,
    onSend: () -> Unit,
    onInterrupt: () -> Unit,
    alternativeDeliveries: List<MessageDelivery>,
    onSendWith: (MessageDelivery) -> Unit,
) {
    var showDeliveryMenu by remember { mutableStateOf(false) }
    val offersAlternatives = !showInterrupt && canSend && alternativeDeliveries.isNotEmpty()
    val colors = LocalAAColors.current
    val icon = colors.inkSoft
    val capsuleText = colors.inkSoft
    val primaryActionEnabled = if (showInterrupt) !interrupting else canSend
    val primaryActionBusy = sending || interrupting
    // DESIGN.md §5.2: the send button becomes a real stop button while running.
    val primaryActionSurface = when {
        showInterrupt -> colors.signalDanger
        canSend -> colors.primaryAction
        else -> colors.subtle
    }
    val primaryActionIcon = when {
        showInterrupt -> colors.onPrimaryAction
        canSend -> colors.onPrimaryAction
        else -> colors.faint
    }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(44.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Row(
            modifier = Modifier.weight(1f),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Box(
                modifier = Modifier
                    .size(44.dp)
                    .noRippleClickable(
                        enabled = attachmentsEnabled,
                        onClick = onOpenAttachMenu,
                    ),
                contentAlignment = Alignment.Center,
            ) {
                Box(
                    modifier = Modifier
                        .size(32.dp)
                        .clip(CircleShape)
                        .background(colors.well),
                    contentAlignment = Alignment.Center,
                ) {
                    PlusMiniGlyph(icon)
                }
            }
            Box(
                modifier = Modifier
                    .heightIn(min = 44.dp)
                    .weight(1f, fill = false)
                    .noRippleClickable(onClick = onOpenRuntimeSettings),
                contentAlignment = Alignment.CenterStart,
            ) {
                Row(
                    modifier = Modifier
                        .height(30.dp)
                        .clip(CircleShape)
                        .background(colors.well)
                        .padding(horizontal = 10.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Text(
                        text = "$modelCapsuleLabel · $effortCapsuleLabel",
                        style = AAText.caption.copy(fontWeight = FontWeight.SemiBold),
                        color = capsuleText,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
            contextUsage?.takeIf { it.hasContext }?.let { usage ->
                ContextUsageCapsule(usage = usage)
            }
        }
        Box(
            modifier = Modifier
                .size(44.dp)
                .clip(CircleShape)
                .background(primaryActionSurface)
                .then(
                    when {
                        !primaryActionEnabled -> Modifier
                        offersAlternatives -> Modifier.pointerInput(alternativeDeliveries, onSend) {
                            detectTapGestures(
                                onTap = { onSend() },
                                onLongPress = { showDeliveryMenu = true },
                            )
                        }
                        else -> Modifier.noRippleClickable(
                            onClick = if (showInterrupt) onInterrupt else onSend,
                        )
                    },
                ),
            contentAlignment = Alignment.Center,
        ) {
            DropdownMenu(
                expanded = showDeliveryMenu && offersAlternatives,
                onDismissRequest = { showDeliveryMenu = false },
            ) {
                DeliveryMenuItem(R.string.session_delivery_queue) {
                    showDeliveryMenu = false
                    onSend()
                }
                alternativeDeliveries.forEach { delivery ->
                    val steer = delivery == MessageDelivery.Steer
                    DeliveryMenuItem(
                        if (steer) R.string.session_delivery_steer else R.string.session_delivery_interrupt,
                    ) {
                        showDeliveryMenu = false
                        onSendWith(delivery)
                    }
                }
            }
            androidx.compose.animation.AnimatedContent(
                targetState = when {
                    primaryActionBusy -> 2
                    showInterrupt -> 1
                    else -> 0
                },
                transitionSpec = {
                    fadeIn(animationSpec = AAMotion.fade()) togetherWith fadeOut(animationSpec = AAMotion.fade())
                },
                label = "composer-primary-action",
            ) { state ->
                when (state) {
                    2 -> CircularProgressIndicator(
                        color = primaryActionIcon,
                        strokeWidth = 2.dp,
                        modifier = Modifier.size(16.dp),
                    )
                    1 -> Box(
                        modifier = Modifier
                            .size(10.dp)
                            .clip(RoundedCornerShape(2.dp))
                            .background(primaryActionIcon),
                    )
                    else -> ArrowUpGlyph(primaryActionIcon)
                }
            }
        }
    }
}

@Composable
private fun DeliveryMenuItem(title: Int, onClick: () -> Unit) {
    val colors = LocalAAColors.current
    DropdownMenuItem(
        text = {
            Text(stringResource(title), style = AAText.body, color = colors.ink)
        },
        onClick = onClick,
    )
}

@Composable
private fun AttachmentSourceMenu(
    darkMode: Boolean,
    onCamera: () -> Unit,
    onPhoto: () -> Unit,
    onFile: () -> Unit,
) {
    val colors = LocalAAColors.current
    val surface = colors.raisedSurface
    val border = colors.border
    val text = colors.ink
    val iconSurface = colors.subtle
    val menuShape = RoundedCornerShape(16.dp)
    Column(
        modifier = Modifier
            .width(270.dp)
            .shadow(
                elevation = if (colors.isDark) 0.dp else 8.dp,
                shape = menuShape,
                ambientColor = colors.appShadow,
                spotColor = colors.appShadow,
            )
            .clip(menuShape)
            .background(surface)
            .border(1.dp, border, menuShape)
            .padding(horizontal = 18.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        AttachmentSourceRow(
            label = stringResource(R.string.session_attachment_camera),
            icon = Lucide.Camera,
            iconSurface = iconSurface,
            text = text,
            onClick = onCamera,
        )
        AttachmentSourceRow(
            label = stringResource(R.string.session_attachment_photos),
            icon = Lucide.Image,
            iconSurface = iconSurface,
            text = text,
            onClick = onPhoto,
        )
        AttachmentSourceRow(
            label = stringResource(R.string.session_attachment_file),
            icon = Lucide.File,
            iconSurface = iconSurface,
            text = text,
            onClick = onFile,
        )
    }
}

@Composable
private fun AttachmentSourceRow(
    label: String,
    icon: androidx.compose.ui.graphics.vector.ImageVector,
    iconSurface: Color,
    text: Color,
    onClick: () -> Unit,
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(50.dp)
            .noRippleClickable(onClick = onClick),
        horizontalArrangement = Arrangement.spacedBy(14.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(
            modifier = Modifier
                .size(42.dp)
                .clip(CircleShape)
                .background(iconSurface),
            contentAlignment = Alignment.Center,
        ) {
            androidx.compose.material3.Icon(
                imageVector = icon,
                contentDescription = label,
                tint = text,
                modifier = Modifier.size(20.dp),
            )
        }
        Text(
            text = label,
            color = text,
            style = AAText.readingCompact.copy(fontWeight = FontWeight.SemiBold),
            maxLines = 1,
        )
    }
}

/**
 * Compact context-usage capsule next to the model selector:
 * `45.2k · 23%` with a thin progress ring. Thresholds: <60% normal,
 * 60-85% warning, >85% danger. Unknown context window shows tokens only;
 * a null snapshot renders nothing.
 */
@Composable
private fun ContextUsageCapsule(usage: SessionUsageSnapshot) {
    val colors = LocalAAColors.current
    val fraction = usage.fraction
    val level = fraction?.let(::contextUsageLevel)
    val accent = when (level) {
        ContextUsageLevel.Danger -> colors.errorIcon
        ContextUsageLevel.Warning -> colors.noticeWarning
        ContextUsageLevel.Normal -> colors.inkSoft
        null -> colors.inkSoft
    }
    val percent = fraction?.let(::contextUsagePercent)
    val label = buildString {
        append(formatContextTokens(usage.contextTokens))
        if (percent != null) {
            append(" · ")
            append(percent)
            append('%')
        }
    }
    val description = if (percent != null) {
        stringResource(R.string.session_context_usage_content_description, percent)
    } else {
        label
    }
    Row(
        modifier = Modifier
            .height(30.dp)
            .semantics { contentDescription = description }
            .clip(CircleShape)
            .background(colors.well)
            .padding(horizontal = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(5.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        if (fraction != null) {
            Canvas(modifier = Modifier.size(12.dp)) {
                val stroke = 2.dp.toPx()
                val inset = stroke / 2f
                val arcSize = Size(size.width - stroke, size.height - stroke)
                drawArc(
                    color = colors.border,
                    startAngle = -90f,
                    sweepAngle = 360f,
                    useCenter = false,
                    topLeft = Offset(inset, inset),
                    size = arcSize,
                    style = Stroke(width = stroke, cap = StrokeCap.Round),
                )
                drawArc(
                    color = accent,
                    startAngle = -90f,
                    sweepAngle = 360f * fraction.coerceIn(0f, 1f),
                    useCenter = false,
                    topLeft = Offset(inset, inset),
                    size = arcSize,
                    style = Stroke(width = stroke, cap = StrokeCap.Round),
                )
            }
        }
        Text(
            text = label,
            style = AAText.caption.copy(fontWeight = FontWeight.SemiBold),
            color = accent,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}
