package com.agentsanywhere.app.ui.screens.home

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.ExperimentalComposeUiApi
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import com.agentsanywhere.app.R
import com.agentsanywhere.app.model.AgentSession
import com.agentsanywhere.app.ui.designsystem.AABottomSheetDefaults
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AARadius
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AATextField
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.Archive
import com.composables.icons.lucide.ArchiveRestore
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Pencil
import com.composables.icons.lucide.Pin
import kotlin.math.roundToInt

internal data class HomeSessionActionMenu(
    val session: AgentSession,
    val rowBounds: Rect,
    val projectView: Boolean = false,
    val contextLabel: String = "",
)

private const val SESSION_TITLE_DISPLAY_MAX_CHARS = 15

@Composable
internal fun HomeSessionActionOverlay(
    menu: HomeSessionActionMenu,
    onDismiss: () -> Unit,
    onRename: () -> Unit,
    onTogglePinned: () -> Unit,
    onToggleArchived: () -> Unit,
) {
    val colors = LocalAAColors.current
    val darkMode = colors.isDark
    val density = LocalDensity.current
    var overlayOrigin by remember { mutableStateOf(Offset.Zero) }
    val menuHeight = 168.dp
    val gap = 10.dp
    val margin = 18.dp
    val menuHeightPx = with(density) { menuHeight.toPx() }
    val gapPx = with(density) { gap.toPx() }
    val marginPx = with(density) { margin.toPx() }
    val highlightShape = AARadius.Control

    BoxWithConstraints(
        modifier = Modifier
            .fillMaxSize()
            .onGloballyPositioned { overlayOrigin = it.boundsInRoot().topLeft },
    ) {
        val row = menu.rowBounds.translate(-overlayOrigin.x, -overlayOrigin.y)
        val menuWidth = minOf(252.dp, (maxWidth - 36.dp).coerceAtLeast(0.dp))
        val menuWidthPx = with(density) { menuWidth.toPx() }
        val screenWidthPx = with(density) { maxWidth.toPx() }
        val screenHeightPx = with(density) { maxHeight.toPx() }
        val minX = minOf(marginPx, (screenWidthPx - menuWidthPx).coerceAtLeast(0f))
        val maxX = (screenWidthPx - menuWidthPx - marginPx).coerceAtLeast(minX)
        val menuX = (row.left + 120f).coerceIn(minX, maxX)
        val belowY = row.bottom + gapPx
        val aboveY = row.top - menuHeightPx - gapPx
        val minY = minOf(marginPx, (screenHeightPx - menuHeightPx).coerceAtLeast(0f))
        val maxY = (screenHeightPx - menuHeightPx - marginPx).coerceAtLeast(minY)
        val menuY = (if (belowY + menuHeightPx + marginPx <= screenHeightPx) belowY else aboveY)
            .coerceIn(minY, maxY)

        Popup(
            alignment = Alignment.TopStart,
            onDismissRequest = onDismiss,
            properties = PopupProperties(focusable = true),
        ) {
            Box(
                Modifier.width(maxWidth).height(maxHeight)
                    .background(AABottomSheetDefaults.colors().scrim)
                    .pointerInput(Unit) { detectTapGestures(onTap = { onDismiss() }) },
            ) {
                Box(
                    modifier = Modifier
                        .offset { IntOffset(row.left.roundToInt(), row.top.roundToInt()) }
                        .width(with(density) { row.width.toDp() })
                        .height(with(density) { row.height.toDp() })
                        .clip(highlightShape)
                        .background(colors.raisedSurface)
                        .clearAndSetSemantics { },
                ) {
                    if (menu.projectView) {
                        HomeProjectSessionRow(
                            session = menu.session,
                            inset = !menu.session.pinned || menu.session.archived,
                            onClick = {},
                            onLongPress = {},
                        )
                    } else {
                        HomeSessionHighlightRow(session = menu.session, contextLabel = menu.contextLabel, darkMode = darkMode)
                    }
                }
                HomeSessionActionMenuCard(
                    session = menu.session,
                    modifier = Modifier.width(menuWidth).offset { IntOffset(menuX.roundToInt(), menuY.roundToInt()) },
                    onRename = onRename,
                    onTogglePinned = onTogglePinned,
                    onToggleArchived = onToggleArchived,
                )
            }
        }
    }
}

@Composable
internal fun HomeSessionHighlightRow(session: AgentSession, contextLabel: String, darkMode: Boolean) {
    val colors = LocalAAColors.current
    Row(
        modifier = Modifier
            .fillMaxSize()
            .padding(horizontal = 12.dp, vertical = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(12.dp),
        verticalAlignment = Alignment.Top,
    ) {
        SessionAgentIcon(
            runtime = session.runtime,
            runtimeType = session.runtimeType,
            modifier = Modifier.padding(top = 2.dp),
        )
        Column(
            modifier = Modifier.weight(1f),
            verticalArrangement = Arrangement.spacedBy(3.dp),
        ) {
            Text(
                text = session.title,
                style = AAText.cardTitle,
                color = colors.ink,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis,
            )
            if (session.summary.isNotBlank()) {
                Text(
                    text = session.summary,
                    style = AAText.secondary,
                    color = colors.muted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
            }
            Text(
                text = contextLabel,
                style = AAText.caption,
                color = colors.faint,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun HomeSessionActionMenuCard(
    session: AgentSession,
    modifier: Modifier = Modifier,
    onRename: () -> Unit,
    onTogglePinned: () -> Unit,
    onToggleArchived: () -> Unit,
) {
    val colors = LocalAAColors.current

    Column(
        modifier = modifier
            .shadow(
                if (colors.isDark) 0.dp else 8.dp,
                AARadius.Card,
                ambientColor = colors.appShadow,
                spotColor = colors.appShadow,
            )
            .clip(AARadius.Card)
            .background(colors.raisedSurface)
            .border(1.dp, colors.border, AARadius.Card)
            .padding(vertical = 7.dp),
    ) {
        HomeSessionActionMenuRow(
            label = stringResource(R.string.home_rename),
            icon = Lucide.Pencil,
            onClick = onRename,
        )
        HomeSessionActionMenuRow(
            label = stringResource(if (session.archived) R.string.home_unarchive else R.string.home_archive),
            icon = if (session.archived) Lucide.ArchiveRestore else Lucide.Archive,
            onClick = onToggleArchived,
        )
        HomeSessionActionMenuRow(
            label = stringResource(if (session.pinned) R.string.home_unpin else R.string.home_pin),
            icon = Lucide.Pin,
            onClick = onTogglePinned,
        )
    }
}

@Composable
private fun HomeSessionActionMenuRow(
    label: String,
    icon: ImageVector,
    onClick: () -> Unit,
) {
    val colors = LocalAAColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(50.dp)
            .clip(AARadius.Control)
            .noRippleClickable(onClick = onClick)
            .padding(horizontal = 20.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = label,
            modifier = Modifier.weight(1f).padding(end = 8.dp),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            color = colors.ink,
            style = AAText.body.copy(fontWeight = FontWeight.SemiBold),
        )
        Icon(
            imageVector = icon,
            contentDescription = null,
            tint = colors.ink,
            modifier = Modifier.size(20.dp),
        )
    }
}

@OptIn(ExperimentalComposeUiApi::class)
@Composable
internal fun HomeRenameSessionDialog(
    session: AgentSession,
    errorMessage: String?,
    busy: Boolean,
    onDismiss: () -> Unit,
    onSave: (String) -> Unit,
) {
    val colors = LocalAAColors.current
    val shape = AARadius.Card
    val surface = colors.dialogSurface
    var name by remember(session.id) { mutableStateOf(session.title) }
    var fieldError by remember(session.id, errorMessage) { mutableStateOf(errorMessage) }
    val titleRequired = stringResource(R.string.home_title_required)
    val canSave = name != session.title && !busy
    val focusRequester = remember { FocusRequester() }
    val keyboard = LocalSoftwareKeyboardController.current

    fun submit() {
        when {
            busy || name == session.title -> Unit
            name.isEmpty() -> fieldError = titleRequired
            else -> onSave(name)
        }
    }

    LaunchedEffect(Unit) {
        focusRequester.requestFocus()
        keyboard?.show()
    }

    Dialog(
        onDismissRequest = onDismiss,
        properties = DialogProperties(usePlatformDefaultWidth = false),
    ) {
        Column(
            modifier = Modifier
                .padding(horizontal = 22.dp)
                .widthIn(max = 380.dp)
                .shadow(
                    if (colors.isDark) 0.dp else 8.dp,
                    shape,
                    ambientColor = colors.appShadow,
                    spotColor = colors.appShadow,
                )
                .clip(shape)
                .background(surface)
                .border(1.dp, colors.border, shape)
                .padding(22.dp),
            verticalArrangement = Arrangement.spacedBy(18.dp),
        ) {
            Text(
                text = stringResource(R.string.home_rename_session),
                color = colors.ink,
                style = AAText.pageTitle,
            )
            AATextField(
                value = name,
                onValueChange = { next ->
                    name = next
                    fieldError = null
                },
                modifier = Modifier.fillMaxWidth(),
                singleLine = true,
                isError = fieldError != null,
                supportingText = fieldError,
                keyboardOptions = KeyboardOptions(
                    capitalization = KeyboardCapitalization.Sentences,
                    imeAction = ImeAction.Done,
                ),
                keyboardActions = KeyboardActions(onDone = { submit() }),
                fieldModifier = Modifier.focusRequester(focusRequester),
            )
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(top = 6.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                AAButton(
                    label = stringResource(R.string.common_cancel),
                    onClick = onDismiss,
                    modifier = Modifier.weight(1f),
                    style = AAButtonStyle.Secondary,
                )
                AAButton(
                    label = stringResource(R.string.common_save),
                    onClick = { submit() },
                    modifier = Modifier.weight(1f),
                    style = AAButtonStyle.Primary,
                    enabled = canSave,
                )
            }
        }
    }
}

internal fun String.sessionDisplayTitle(): String {
    if (length <= SESSION_TITLE_DISPLAY_MAX_CHARS) return this
    return "${take(SESSION_TITLE_DISPLAY_MAX_CHARS).trimEnd()}..."
}
