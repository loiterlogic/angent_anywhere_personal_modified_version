package com.agentary.app.ui.screens.home

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.Crossfade
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.Icon
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Text
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.boundsInRoot
import androidx.compose.ui.layout.boundsInWindow
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.zIndex
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import com.agentary.app.R
import com.agentary.app.feature.sessions.SessionListIndicator
import com.agentary.app.feature.sessions.listIndicator
import com.agentary.app.model.AgentDevice
import com.agentary.app.model.AgentProject
import com.agentary.app.model.AgentSession
import com.agentary.app.model.runtimeTypeLabel
import com.agentary.app.ui.designsystem.AABottomSheet
import com.agentary.app.ui.designsystem.AABottomSheetDefaults
import com.agentary.app.ui.designsystem.AAButton
import com.agentary.app.ui.designsystem.AAButtonStyle
import com.agentary.app.ui.designsystem.AAConfirmDialog
import com.agentary.app.ui.designsystem.AAMotion
import com.agentary.app.ui.designsystem.AARadius
import com.agentary.app.ui.designsystem.AASpace
import com.agentary.app.ui.designsystem.AAStatusDot
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.AATextField
import com.agentary.app.ui.designsystem.AuthErrorNotice
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.aaSpec
import com.agentary.app.ui.designsystem.noRippleClickable
import com.agentary.app.ui.screens.common.AppEmptyState
import com.composables.icons.lucide.Archive
import com.composables.icons.lucide.ChevronDown
import com.composables.icons.lucide.ChevronLeft
import com.composables.icons.lucide.Folder
import com.composables.icons.lucide.FolderOpen
import com.composables.icons.lucide.GripVertical
import com.composables.icons.lucide.Ellipsis
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Pencil
import com.composables.icons.lucide.Pin
import com.composables.icons.lucide.Plus
import com.composables.icons.lucide.SquarePen
import com.composables.icons.lucide.Trash2
import com.composables.icons.lucide.X
import kotlin.math.roundToInt

internal data class HomeProjectActionMenu(
    val project: AgentProject,
    val rowBounds: Rect,
    val anchorBounds: Rect? = null,
    val expanded: Boolean = false,
)

private enum class ProjectActivityLight { Running, Unread }

private fun projectActivityLight(sessions: List<AgentSession>): ProjectActivityLight? {
    val indicators = sessions.map(AgentSession::listIndicator)
    return when {
        indicators.any { it == SessionListIndicator.Busy || it == SessionListIndicator.WaitingApproval } ->
            ProjectActivityLight.Running
        indicators.any { it == SessionListIndicator.Unread } -> ProjectActivityLight.Unread
        else -> null
    }
}

private class ProjectReorderState(initial: List<AgentProject>) {
    var order by mutableStateOf(initial)
    var draggedId by mutableStateOf<String?>(null)
    var dragOffsetY by mutableFloatStateOf(0f)
    private var dragAnchorCenterY = 0f
    val itemBounds = mutableMapOf<String, Rect>()
    val rowBounds = mutableMapOf<String, Rect>()

    fun sync(projects: List<AgentProject>) {
        if (draggedId == null && projects.map(AgentProject::id) != order.map(AgentProject::id)) {
            order = projects
        }
    }

    fun dragStart(id: String) {
        draggedId = id
        dragOffsetY = 0f
        dragAnchorCenterY = rowBounds[id]?.center?.y ?: 0f
    }

    fun drag(deltaY: Float) {
        if (draggedId != null) dragOffsetY += deltaY
    }

    fun dragEnd(onOrder: (List<String>) -> Unit) {
        val id = draggedId
        val current = order
        if (id != null) {
            val from = current.indexOfFirst { it.id == id }
            if (from >= 0 && rowBounds[id] != null) {
                val pointerY = dragAnchorCenterY + dragOffsetY
                val containing = current.indexOfFirst { project ->
                    project.id != id && itemBounds[project.id]?.let { pointerY in it.top..it.bottom } == true
                }
                val firstTop = itemBounds[current.firstOrNull()?.id]?.top
                val lastBottom = itemBounds[current.lastOrNull()?.id]?.bottom
                val to = when {
                    containing >= 0 -> containing
                    firstTop != null && pointerY < firstTop -> 0
                    lastBottom != null && pointerY > lastBottom -> current.lastIndex
                    else -> from
                }
                if (to != from) {
                    val moved = current.toMutableList().apply { add(to, removeAt(from)) }
                    order = moved
                    onOrder(moved.map(AgentProject::id))
                }
            }
        }
        draggedId = null
        dragOffsetY = 0f
    }

    fun dragCancel() {
        draggedId = null
        dragOffsetY = 0f
    }
}

@Composable
internal fun HomeProjectList(
    projects: List<AgentProject>,
    allSessions: List<AgentSession>,
    projectPreferences: HomeProjectPreferences,
    projectErrors: Map<String, String>,
    onRetryProject: (String) -> Unit,
    onCreateProject: () -> Unit,
    sessionsByProject: Map<String, List<AgentSession>>,
    loadingProjectIds: Set<String>,
    expandedProjectIds: Set<String>,
    onProjectExpandedChange: (AgentProject, Boolean) -> Unit,
    onProjectMenu: (HomeProjectActionMenu) -> Unit,
    onNewSession: (AgentProject) -> Unit,
    onSessionLongPress: (AgentSession, Rect) -> Unit,
    onOpenSession: (AgentSession) -> Unit,
    selectedSessionId: String? = null,
    canManage: Boolean = true,
) {
    val listState = rememberLazyListState()
    val projectsExpanded = projectPreferences.projectsExpanded
    val defaultOrdered = remember(projects, allSessions) {
        com.agentary.app.feature.sessions.sortProjectsByActivity(projects, allSessions)
            .sortedWith(compareByDescending<AgentProject> { it.pinned })
    }
    val ordered = remember(defaultOrdered, projectPreferences.savedProjectOrder) {
        val byId = defaultOrdered.associateBy(AgentProject::id)
        val saved = projectPreferences.savedProjectOrder.mapNotNull(byId::get)
        val savedIds = saved.mapTo(mutableSetOf(), AgentProject::id)
        saved + defaultOrdered.filterNot { it.id in savedIds }
    }
    val reorderState = remember { ProjectReorderState(ordered) }
    LaunchedEffect(ordered) { reorderState.sync(ordered) }
    if (projects.isEmpty()) {
        Box(Modifier.fillMaxSize()) {
            AppEmptyState(
                message = stringResource(if (!canManage) R.string.dashboard_no_saved_sessions else R.string.home_projects_empty),
                buttonLabel = if (canManage) stringResource(R.string.new_session_create_project) else null,
                buttonIcon = if (canManage) Lucide.Plus else null,
                onButtonClick = if (canManage) onCreateProject else null,
            )
        }
    } else LazyColumn(
        state = listState,
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(top = 8.dp, bottom = 96.dp),
    ) {
        item("projects-title") {
            HomeListSectionHeader(
                label = stringResource(R.string.home_projects),
                expanded = projectsExpanded,
                onClick = projectPreferences::toggleSection,
                onCreate = onCreateProject.takeIf { canManage },
            )
        }
        if (projectsExpanded) {
            items(reorderState.order, key = { "project-${it.id}" }) { project ->
                val dragging = reorderState.draggedId == project.id
                val sessions = sessionsByProject[project.id].orEmpty()
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .zIndex(if (dragging) 1f else 0f)
                        .onGloballyPositioned { reorderState.itemBounds[project.id] = it.boundsInRoot() },
                ) {
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .graphicsLayer { translationY = if (dragging) reorderState.dragOffsetY else 0f },
                    ) {
                        HomeProjectTreeItem(
                            project = project,
                            sessions = sessions,
                            expanded = project.id in expandedProjectIds,
                            loading = project.id in loadingProjectIds,
                            onExpandedChange = { onProjectExpandedChange(project, it) },
                            onMenu = onProjectMenu.takeIf { canManage },
                            error = projectErrors[project.id],
                            onRetry = { onRetryProject(project.id) },
                            onNewSession = if (canManage) ({ onNewSession(project) }) else null,
                            onSessionLongPress = onSessionLongPress.takeIf { canManage },
                            onOpenSession = onOpenSession,
                            selectedSessionId = selectedSessionId,
                            light = projectActivityLight(sessions),
                            dragModifier = if (canManage) Modifier.pointerInput(project.id, reorderState) {
                                detectDragGestures(
                                    onDragStart = { reorderState.dragStart(project.id) },
                                    onDrag = { change, dragAmount ->
                                        change.consume()
                                        reorderState.drag(dragAmount.y)
                                    },
                                    onDragEnd = { reorderState.dragEnd(projectPreferences::setProjectOrder) },
                                    onDragCancel = { reorderState.dragCancel() },
                                )
                            } else null,
                            onRowBounds = { reorderState.rowBounds[project.id] = it },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun HomeProjectTreeItem(
    project: AgentProject,
    sessions: List<AgentSession>,
    expanded: Boolean,
    loading: Boolean,
    onExpandedChange: (Boolean) -> Unit,
    onMenu: ((HomeProjectActionMenu) -> Unit)?,
    error: String?,
    onRetry: () -> Unit,
    onNewSession: (() -> Unit)?,
    onSessionLongPress: ((AgentSession, Rect) -> Unit)?,
    onOpenSession: (AgentSession) -> Unit,
    selectedSessionId: String? = null,
    light: ProjectActivityLight? = null,
    dragModifier: Modifier? = null,
    onRowBounds: ((Rect) -> Unit)? = null,
) {
    Column {
        HomeProjectRow(
            project = project,
            expanded = expanded,
            light = light,
            onClick = { onExpandedChange(!expanded) },
            onMenu = onMenu,
            onNewSession = onNewSession,
            dragModifier = dragModifier,
            onRowBounds = onRowBounds,
        )
        AnimatedVisibility(
            visible = expanded,
            enter = expandVertically(animationSpec = aaSpec(AAMotion.accordion())) +
                fadeIn(animationSpec = aaSpec(AAMotion.fade())),
            exit = shrinkVertically(animationSpec = aaSpec(AAMotion.accordion())) +
                fadeOut(animationSpec = aaSpec(AAMotion.fade())),
        ) {
            Column {
                if (error != null) {
                    Text(
                        text = stringResource(R.string.home_project_load_retry),
                        color = LocalAAColors.current.errorText,
                        style = AAText.secondary,
                        modifier = Modifier
                            .fillMaxWidth()
                            .heightIn(min = 44.dp)
                            .noRippleClickable(onClick = onRetry)
                            .padding(start = 34.dp, top = 10.dp, bottom = 10.dp),
                    )
                }
                when {
                    loading && sessions.isEmpty() -> Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(48.dp)
                            .padding(start = 38.dp),
                        contentAlignment = Alignment.CenterStart,
                    ) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(16.dp),
                            color = LocalAAColors.current.ink,
                            strokeWidth = 2.dp,
                        )
                    }

                    sessions.isEmpty() && error == null -> Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .height(42.dp)
                            .padding(start = 38.dp),
                        contentAlignment = Alignment.CenterStart,
                    ) {
                        Text(
                            text = stringResource(R.string.home_project_no_sessions),
                            color = LocalAAColors.current.faint,
                            style = AAText.secondary.copy(fontWeight = FontWeight.SemiBold),
                        )
                    }

                    else -> sessions.forEachIndexed { index, session ->
                        HomeProjectSessionRow(
                            session = session,
                            selected = session.id == selectedSessionId,
                            deviceOnline = session.connectorOnline,
                            onClick = { onOpenSession(session) },
                            onLongPress = onSessionLongPress?.let { callback -> { callback(session, it) } },
                            showPresence = onSessionLongPress != null,
                            showDivider = index < sessions.lastIndex,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun HomeProjectRow(
    project: AgentProject,
    expanded: Boolean,
    light: ProjectActivityLight?,
    onClick: () -> Unit,
    onMenu: ((HomeProjectActionMenu) -> Unit)?,
    onNewSession: (() -> Unit)?,
    dragModifier: Modifier?,
    onRowBounds: ((Rect) -> Unit)?,
) {
    val colors = LocalAAColors.current
    val haptic = LocalHapticFeedback.current
    var bounds by remember { mutableStateOf(Rect.Zero) }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(48.dp)
            .onGloballyPositioned {
                bounds = it.boundsInRoot()
                onRowBounds?.invoke(bounds)
            }
            .pointerInput(onClick, onMenu, bounds, expanded) {
                detectTapGestures(
                    onTap = {
                        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                        onClick()
                    },
                    onLongPress = onMenu?.let { callback -> {
                        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                        callback(HomeProjectActionMenu(project, bounds, expanded = expanded))
                    } },
                )
            }
            .padding(vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Crossfade(
            targetState = expanded,
            animationSpec = aaSpec(AAMotion.fade()),
            label = "project-folder",
        ) { open ->
            Icon(
                imageVector = if (open) Lucide.FolderOpen else Lucide.Folder,
                contentDescription = null,
                tint = colors.faint,
                modifier = Modifier.size(18.dp),
            )
        }
        Column(modifier = Modifier.weight(1f)) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp),
            ) {
                HomeProjectTitle(project, Modifier.weight(1f, fill = false))
                light?.let { state ->
                    AAStatusDot(
                        color = when (state) {
                            ProjectActivityLight.Running -> colors.signalWarm
                            ProjectActivityLight.Unread -> colors.signalLive
                        },
                        size = 6.dp,
                    )
                }
            }
        }
        if (onMenu != null) HomeProjectIconButton(Lucide.Ellipsis, stringResource(R.string.home_project_options)) { anchor ->
            onMenu(HomeProjectActionMenu(project, bounds, anchorBounds = anchor, expanded = expanded))
        }
        if (onNewSession != null) Box(
            modifier = Modifier
                .size(44.dp)
                .clip(CircleShape)
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    onClick = onNewSession,
                ),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = Lucide.SquarePen,
                contentDescription = stringResource(R.string.home_new_session_in_project, project.name),
                tint = colors.faint,
                modifier = Modifier.size(18.dp),
            )
        }
        if (dragModifier != null) Box(
            modifier = Modifier
                .size(36.dp)
                .clip(CircleShape)
                .then(dragModifier),
            contentAlignment = Alignment.Center,
        ) {
            Icon(
                imageVector = Lucide.GripVertical,
                contentDescription = stringResource(R.string.home_project_reorder),
                tint = colors.faint,
                modifier = Modifier.size(18.dp),
            )
        }
    }
}

@Composable
private fun HomeProjectTitle(project: AgentProject, modifier: Modifier = Modifier) {
    Text(
        text = project.name,
        modifier = modifier,
        color = LocalAAColors.current.ink,
        style = AAText.rowTitle,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
    )
}

@Composable
internal fun HomeListSectionHeader(
    label: String,
    expanded: Boolean,
    onClick: () -> Unit,
    onCreate: (() -> Unit)? = null,
) {
    val colors = LocalAAColors.current
    val haptic = LocalHapticFeedback.current
    val chevronRotation by animateFloatAsState(
        targetValue = if (expanded) 0f else -90f,
        animationSpec = aaSpec(AAMotion.snappy()),
        label = "section-chevron",
    )
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(44.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Row(
            modifier = Modifier.weight(1f).height(44.dp).clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onClick = {
                    haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                    onClick()
                },
            ),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Text(
                text = label,
                color = colors.faint,
                style = AAText.label,
                maxLines = 1,
            )
            Icon(
                imageVector = Lucide.ChevronDown,
                contentDescription = null,
                tint = colors.faint,
                modifier = Modifier
                    .size(16.dp)
                    .graphicsLayer { rotationZ = chevronRotation },
            )
        }
        onCreate?.let { create ->
            HomeProjectIconButton(Lucide.Plus, stringResource(R.string.new_session_create_project)) { create() }
        }
    }
}

@Composable
private fun HomeProjectIconButton(icon: ImageVector, description: String, active: Boolean = false, iconRotation: Float = 0f, onClick: (Rect) -> Unit) {
    var bounds by remember { mutableStateOf(Rect.Zero) }
    Box(
        modifier = Modifier.size(44.dp).clip(CircleShape)
            .onGloballyPositioned { bounds = it.boundsInWindow() }
            .noRippleClickable { onClick(bounds) },
        contentAlignment = Alignment.Center,
    ) {
        Icon(
            icon,
            contentDescription = description,
            tint = if (active) LocalAAColors.current.inkSoft else LocalAAColors.current.faint,
            modifier = Modifier.size(18.dp).rotate(iconRotation),
        )
    }
}

@Composable
internal fun HomeProjectActionOverlay(
    menu: HomeProjectActionMenu,
    onDismiss: () -> Unit,
    onEdit: () -> Unit,
    onTogglePinned: () -> Unit,
    onArchive: () -> Unit,
    onDelete: () -> Unit,
) {
    val colors = LocalAAColors.current
    val darkMode = colors.isDark
    val density = LocalDensity.current
    var overlayOrigin by remember { mutableStateOf(Offset.Zero) }
    val menuHeight = 216.dp
    val gapPx = with(density) { 10.dp.toPx() }
    val marginPx = with(density) { 18.dp.toPx() }
    val menuHeightPx = with(density) { menuHeight.toPx() }
    val highlightShape = AARadius.Control

    BoxWithConstraints(
        modifier = Modifier.fillMaxSize()
            .onGloballyPositioned { overlayOrigin = it.boundsInRoot().topLeft },
    ) {
        val menuWidth = minOf(252.dp, (maxWidth - 36.dp).coerceAtLeast(0.dp))
        menu.anchorBounds?.let { anchor ->
            HomeProjectAnchoredPopup(anchor, onDismiss) {
                HomeProjectActionCard(menu.project, Modifier.width(menuWidth), onEdit, onTogglePinned, onArchive, onDelete)
            }
            return@BoxWithConstraints
        }
        val row = menu.rowBounds.translate(-overlayOrigin.x, -overlayOrigin.y)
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
            Box(Modifier.width(maxWidth).height(maxHeight)) {
                Box(Modifier.fillMaxSize()
                    .background(AABottomSheetDefaults.colors().scrim)
                    .pointerInput(Unit) { detectTapGestures(onTap = { onDismiss() }) })
                Box(
                    modifier = Modifier
                        .offset { IntOffset(row.left.roundToInt(), row.top.roundToInt()) }
                        .width(with(density) { row.width.toDp() })
                        .height(with(density) { row.height.toDp() })
                        .clip(highlightShape)
                        .background(colors.raisedSurface)
                        .clearAndSetSemantics { },
                ) {
                    HomeProjectHighlightRow(menu.project, menu.expanded)
                }
                HomeProjectActionCard(
                    project = menu.project,
                    modifier = Modifier.width(menuWidth).offset { IntOffset(menuX.roundToInt(), menuY.roundToInt()) },
                    onEdit = onEdit,
                    onTogglePinned = onTogglePinned,
                    onArchive = onArchive,
                    onDelete = onDelete,
                )
            }
        }
    }
}

@Composable
private fun HomeProjectHighlightRow(project: AgentProject, expanded: Boolean) {
    val colors = LocalAAColors.current
    Row(
        modifier = Modifier
            .fillMaxSize()
            .padding(horizontal = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Icon(if (expanded) Lucide.FolderOpen else Lucide.Folder, contentDescription = null, tint = colors.faint, modifier = Modifier.size(18.dp))
        Column(modifier = Modifier.weight(1f)) {
            HomeProjectTitle(project, Modifier.fillMaxWidth())
            Text(
                text = project.workspacePath,
                color = colors.faint,
                style = AAText.code,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
private fun HomeProjectActionCard(
    project: AgentProject,
    modifier: Modifier,
    onEdit: () -> Unit,
    onTogglePinned: () -> Unit,
    onArchive: () -> Unit,
    onDelete: () -> Unit,
) {
    val colors = LocalAAColors.current
    Column(
        modifier = modifier
            .clip(AARadius.Card)
            .background(colors.raisedSurface)
            .border(1.dp, colors.border, AARadius.Card)
            .padding(AASpace.Xs),
    ) {
        HomeProjectActionRow(Lucide.Pencil, stringResource(R.string.home_project_edit), false, onEdit)
        HomeProjectActionRow(
            Lucide.Pin,
            stringResource(if (project.pinned) R.string.home_project_unpin else R.string.home_project_pin),
            false,
            onTogglePinned,
        )
        HomeProjectActionRow(Lucide.Archive, stringResource(R.string.home_project_archive), true, onArchive)
        HomeProjectActionRow(Lucide.Trash2, stringResource(R.string.home_project_delete), true, onDelete)
    }
}

@Composable
private fun HomeProjectActionRow(
    icon: ImageVector,
    label: String,
    danger: Boolean,
    onClick: () -> Unit,
) {
    val colors = LocalAAColors.current
    val tint = if (danger) colors.signalDanger else colors.ink
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 50.dp)
            .clip(AARadius.Control)
            .noRippleClickable(onClick = onClick)
            .padding(horizontal = 16.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = label,
            modifier = Modifier.weight(1f).padding(end = 8.dp),
            color = tint,
            style = AAText.body.copy(fontWeight = FontWeight.SemiBold),
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Icon(icon, contentDescription = null, tint = tint, modifier = Modifier.size(20.dp))
    }
}

@Composable
internal fun HomeProjectEditSheet(
    project: AgentProject,
    deviceName: String,
    name: String,
    onNameChange: (String) -> Unit,
    busy: Boolean,
    errorMessage: String?,
    onDismiss: () -> Unit,
    onSave: () -> Unit,
) {
    val colors = LocalAAColors.current
    val canSave = !busy && name.trim().isNotEmpty() && name.trim() != project.name
    AABottomSheet(
        title = stringResource(R.string.home_project_edit_title),
        onDismissRequest = onDismiss,
        dismissEnabled = !busy,
        bottomBar = {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(horizontal = 16.dp, vertical = 12.dp),
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                AAButton(
                    label = stringResource(R.string.common_cancel),
                    onClick = onDismiss,
                    modifier = Modifier.weight(1f),
                    style = AAButtonStyle.Secondary,
                    enabled = !busy,
                )
                AAButton(
                    label = stringResource(R.string.common_save),
                    onClick = onSave,
                    modifier = Modifier.weight(1f),
                    enabled = canSave,
                    loading = busy,
                )
            }
        },
    ) {
        Column(
            modifier = Modifier.padding(vertical = 4.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            AATextField(
                value = name,
                onValueChange = { if (it.codePointCount(0, it.length) <= 255) onNameChange(it) },
                label = stringResource(R.string.home_project_name),
                enabled = !busy,
            )
            ProjectReadOnlyRow(stringResource(R.string.home_project_device), deviceName, mono = false)
            ProjectReadOnlyRow(stringResource(R.string.home_project_path), project.workspacePath, mono = true)
            errorMessage?.takeIf(String::isNotBlank)?.let { AuthErrorNotice(it) }
        }
    }
}

@Composable
private fun ProjectReadOnlyRow(label: String, value: String, mono: Boolean) {
    val colors = LocalAAColors.current
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Text(text = label, style = AAText.caption, color = colors.faint)
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp)
                .clip(AARadius.Control)
                .background(colors.well)
                .border(1.dp, colors.border, AARadius.Control)
                .padding(horizontal = 12.dp),
            contentAlignment = Alignment.CenterStart,
        ) {
            Text(
                text = value,
                style = if (mono) AAText.code else AAText.body,
                color = colors.faint,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
internal fun HomeDeleteProjectDialog(
    project: AgentProject,
    busy: Boolean,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    AAConfirmDialog(
        title = stringResource(R.string.home_project_delete_title),
        body = stringResource(R.string.home_project_delete_description, project.name),
        confirmLabel = stringResource(R.string.home_project_delete),
        busy = busy,
        danger = true,
        onDismiss = onDismiss,
        onConfirm = onConfirm,
    )
}

/** Archiving is reversible, so this is a plain confirm rather than a danger one. */
@Composable
internal fun HomeArchiveProjectDialog(
    project: AgentProject,
    busy: Boolean,
    onDismiss: () -> Unit,
    onConfirm: () -> Unit,
) {
    AAConfirmDialog(
        title = stringResource(R.string.home_project_archive_title),
        body = stringResource(R.string.home_project_archive_description, project.name),
        confirmLabel = stringResource(R.string.home_project_archive),
        busy = busy,
        onDismiss = onDismiss,
        onConfirm = onConfirm,
    )
}
