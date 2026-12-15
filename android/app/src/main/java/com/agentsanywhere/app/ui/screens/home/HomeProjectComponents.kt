package com.agentsanywhere.app.ui.screens.home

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
import androidx.compose.runtime.saveable.rememberSaveable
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
import androidx.compose.runtime.getValue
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
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.compose.ui.window.Popup
import androidx.compose.ui.window.PopupProperties
import com.agentsanywhere.app.R
import com.agentsanywhere.app.feature.sessions.ProjectSessionStatusFilter
import com.agentsanywhere.app.feature.sessions.ProjectDeviceAgentFilter
import com.agentsanywhere.app.model.AgentDevice
import com.agentsanywhere.app.model.AgentProject
import com.agentsanywhere.app.model.AgentSession
import com.agentsanywhere.app.model.runtimeTypeLabel
import com.agentsanywhere.app.ui.designsystem.AABottomSheet
import com.agentsanywhere.app.ui.designsystem.AABottomSheetDefaults
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AAConfirmDialog
import com.agentsanywhere.app.ui.designsystem.AAMotion
import com.agentsanywhere.app.ui.designsystem.AARadius
import com.agentsanywhere.app.ui.designsystem.AASpace
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AATextField
import com.agentsanywhere.app.ui.designsystem.AuthErrorNotice
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.aaSpec
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import com.agentsanywhere.app.ui.screens.common.AppEmptyState
import com.composables.icons.lucide.Archive
import com.composables.icons.lucide.ChevronDown
import com.composables.icons.lucide.ChevronLeft
import com.composables.icons.lucide.Folder
import com.composables.icons.lucide.FolderOpen
import com.composables.icons.lucide.Ellipsis
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Pencil
import com.composables.icons.lucide.Pin
import com.composables.icons.lucide.Plus
import com.composables.icons.lucide.SquarePen
import com.composables.icons.lucide.X
import kotlin.math.roundToInt

internal data class HomeProjectActionMenu(
    val project: AgentProject,
    val rowBounds: Rect,
    val anchorBounds: Rect? = null,
    val expanded: Boolean = false,
)

@Composable
internal fun HomeProjectList(
    projects: List<AgentProject>,
    devices: List<AgentDevice>,
    agentRuntimes: List<String>,
    deviceAgentFilter: ProjectDeviceAgentFilter,
    hasProjectsInOtherStatuses: Boolean,
    allSessions: List<AgentSession>,
    projectPreferences: HomeProjectPreferences,
    projectSessionStatus: ProjectSessionStatusFilter,
    onProjectSessionStatusChange: (ProjectSessionStatusFilter) -> Unit,
    projectErrors: Map<String, String>,
    onRetryProject: (String) -> Unit,
    onCreateProject: () -> Unit,
    pinnedSessions: List<AgentSession>,
    sessionsByProject: Map<String, List<AgentSession>>,
    loadingProjectIds: Set<String>,
    expandedProjectIds: Set<String>,
    onProjectExpandedChange: (AgentProject, Boolean) -> Unit,
    onProjectMenu: (HomeProjectActionMenu) -> Unit,
    onNewSession: (AgentProject) -> Unit,
    onSessionLongPress: (AgentSession, Rect) -> Unit,
    onOpenSession: (AgentSession) -> Unit,
    selectedSessionId: String? = null,
    ungroupedSessions: List<AgentSession> = emptyList(),
    canManage: Boolean = true,
    showLoadMore: Boolean = false,
    loadingMore: Boolean = false,
    onLoadMore: () -> Unit = {},
) {
    var pinnedExpanded by rememberSaveable { mutableStateOf(true) }
    val listState = rememberLazyListState()
    var filterAnchor by remember { mutableStateOf<Rect?>(null) }
    val projectsExpanded = projectPreferences.projectsExpanded
    val ordered = remember(projects, allSessions) {
        com.agentsanywhere.app.feature.sessions.sortProjectsByActivity(projects, allSessions)
    }
    val pinnedProjects = ordered.filter(AgentProject::pinned)
    val regularProjects = ordered.filterNot(AgentProject::pinned)
    val agentLabel = deviceAgentFilter.runtime?.runtimeTypeLabel()
    val filtersActive = deviceAgentFilter.active || projectSessionStatus != ProjectSessionStatusFilter.Active

    if (projects.isEmpty() && pinnedSessions.isEmpty() && ungroupedSessions.isEmpty() && !showLoadMore) {
        Box(Modifier.fillMaxSize()) {
            AppEmptyState(
                message = stringResource(
                    if (!canManage && !filtersActive) R.string.dashboard_no_saved_sessions
                    else if (deviceAgentFilter.active && loadingProjectIds.isNotEmpty()) R.string.home_project_filter_loading
                    else if (deviceAgentFilter.active) R.string.home_project_filter_empty else when (projectSessionStatus) {
                        ProjectSessionStatusFilter.Active -> R.string.home_no_active_projects_create
                        ProjectSessionStatusFilter.Archived -> R.string.home_no_archived_projects_yet
                        ProjectSessionStatusFilter.All -> R.string.home_no_projects_create
                    },
                ),
                buttonLabel = if (filtersActive || canManage) stringResource(if (filtersActive) R.string.home_project_filter_clear else R.string.new_session_create_project) else null,
                buttonIcon = if (filtersActive) Lucide.X else Lucide.Plus,
                onButtonClick = if (filtersActive) projectPreferences::clearFilters else onCreateProject,
            )
            // Keep a way out of an empty filter without restoring the section title.
            if (hasProjectsInOtherStatuses || filtersActive) Box(Modifier.align(Alignment.TopEnd)) {
                HomeProjectFilterButton(
                    expanded = filterAnchor != null,
                    onClick = { filterAnchor = it },
                    active = filtersActive,
                )
            }
        }
    } else LazyColumn(
        state = listState,
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(bottom = 96.dp),
    ) {
        if (pinnedProjects.isNotEmpty() || pinnedSessions.isNotEmpty()) {
            item("project-pinned-title") {
                HomeListSectionHeader(
                    label = stringResource(R.string.home_pinned),
                    expanded = pinnedExpanded,
                    onClick = { pinnedExpanded = !pinnedExpanded },
                )
            }
            if (pinnedExpanded) {
                items(pinnedProjects, key = { "pinned-project-${it.id}" }) { project ->
                    HomeProjectTreeItem(
                        project = project,
                        agentLabel = agentLabel,
                        sessions = sessionsByProject[project.id].orEmpty(),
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
                    )
                }
                items(pinnedSessions, key = { "pinned-session-${it.id}" }) { session ->
                    HomeProjectSessionRow(
                        session = session,
                        selected = session.id == selectedSessionId,
                        inset = false,
                        deviceOnline = session.connectorOnline,
                        onClick = { onOpenSession(session) },
                        onLongPress = if (canManage) ({ onSessionLongPress(session, it) }) else null,
                        showPresence = canManage,
                    )
                }
            }
        }

        items(ungroupedSessions, key = { "ungrouped-session-${it.id}" }) { session ->
            HomeProjectSessionRow(
                session = session,
                selected = session.id == selectedSessionId,
                inset = false,
                deviceOnline = session.connectorOnline,
                onClick = { onOpenSession(session) },
                onLongPress = if (canManage) ({ onSessionLongPress(session, it) }) else null,
                showPresence = canManage,
            )
        }
        item("projects-title") {
            HomeListSectionHeader(
                label = stringResource(R.string.home_projects),
                expanded = projectsExpanded,
                onClick = projectPreferences::toggleSection,
                onFilter = { filterAnchor = it },
                filterExpanded = filterAnchor != null,
                filterActive = filtersActive,
                onCreate = onCreateProject.takeIf { canManage },
            )
        }
        if (projectsExpanded) {
            if (regularProjects.isEmpty()) {
                item("projects-empty") {
                    HomeProjectEmptyText(stringResource(
                        if (deviceAgentFilter.active && loadingProjectIds.isNotEmpty()) R.string.home_project_filter_loading
                        else if (deviceAgentFilter.active) R.string.home_project_filter_empty
                        else R.string.home_no_projects,
                    ))
                }
            } else {
                items(regularProjects, key = { "project-${it.id}" }) { project ->
                    HomeProjectTreeItem(
                        project = project,
                        agentLabel = agentLabel,
                        sessions = sessionsByProject[project.id].orEmpty(),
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
                    )
                }
            }
        }
        if (showLoadMore) item("dashboard-load-more") {
            androidx.compose.material3.TextButton(
                onClick = onLoadMore,
                enabled = !loadingMore,
                modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
            ) { Text(stringResource(if (loadingMore) R.string.dashboard_retrying else R.string.dashboard_load_more)) }
        }
    }
    filterAnchor?.let { anchor ->
        HomeProjectFilterMenu(
            anchorBounds = anchor,
            selected = projectSessionStatus,
            deviceAgentFilter = deviceAgentFilter,
            devices = devices,
            agentRuntimes = agentRuntimes,
            onDismiss = { filterAnchor = null },
            onSelectStatus = onProjectSessionStatusChange,
            onSelectDevice = projectPreferences::selectDevice,
            onSelectAgent = projectPreferences::selectAgent,
            onClearFilters = projectPreferences::clearFilters,
        )
    }
}

@Composable
private fun HomeProjectTreeItem(
    project: AgentProject,
    agentLabel: String?,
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
) {
    HomeProjectRow(
        project = project,
        agentLabel = agentLabel,
        expanded = expanded,
        onClick = { onExpandedChange(!expanded) },
        onMenu = onMenu,
        onNewSession = onNewSession,
    )
    AnimatedVisibility(
        visible = expanded,
        enter = expandVertically(animationSpec = aaSpec(AAMotion.accordion())) +
            fadeIn(animationSpec = aaSpec(AAMotion.fade())),
        exit = shrinkVertically(animationSpec = aaSpec(AAMotion.accordion())) +
            fadeOut(animationSpec = aaSpec(AAMotion.fade())),
    ) {
        // AnimatedVisibility places every direct child at the same origin, so the
        // rows must live inside a single Column; emitting them side by side drew
        // each session on top of the previous one.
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

                else -> sessions.forEach { session ->
                    HomeProjectSessionRow(
                        session = session,
                        selected = session.id == selectedSessionId,
                        deviceOnline = session.connectorOnline,
                        onClick = { onOpenSession(session) },
                        onLongPress = onSessionLongPress?.let { callback -> { callback(session, it) } },
                        showPresence = onSessionLongPress != null,
                    )
                }
            }
        }
    }
}

@Composable
private fun HomeProjectRow(
    project: AgentProject,
    agentLabel: String?,
    expanded: Boolean,
    onClick: () -> Unit,
    onMenu: ((HomeProjectActionMenu) -> Unit)?,
    onNewSession: (() -> Unit)?,
) {
    val colors = LocalAAColors.current
    val haptic = LocalHapticFeedback.current
    var bounds by remember { mutableStateOf(Rect.Zero) }

    Row(
        modifier = Modifier
            .fillMaxWidth()
            .height(if (agentLabel == null) 56.dp else 64.dp)
            .onGloballyPositioned { bounds = it.boundsInRoot() }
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
        horizontalArrangement = Arrangement.spacedBy(10.dp),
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
                modifier = Modifier.size(20.dp),
            )
        }
        Column(modifier = Modifier.weight(1f)) {
            HomeProjectTitle(project, Modifier.fillMaxWidth())
            if (agentLabel != null) Text(
                text = agentLabel,
                color = colors.faint,
                style = AAText.caption,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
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
                modifier = Modifier.size(20.dp),
            )
        }
    }
}

@Composable
private fun HomeProjectTitle(project: AgentProject, modifier: Modifier = Modifier) {
    Text(
        text = project.name,
        modifier = modifier,
        color = LocalAAColors.current.inkSoft,
        style = AAText.pageTitle,
        maxLines = 1,
        overflow = TextOverflow.Ellipsis,
    )
}

@Composable
internal fun HomeListSectionHeader(
    label: String,
    expanded: Boolean,
    onClick: () -> Unit,
    onFilter: ((Rect) -> Unit)? = null,
    filterExpanded: Boolean = false,
    filterActive: Boolean = false,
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
        onFilter?.let { onShow ->
            HomeProjectFilterButton(
                expanded = filterExpanded,
                active = filterActive,
                onClick = onShow,
            )
        }
        onCreate?.let { create ->
            HomeProjectIconButton(Lucide.Plus, stringResource(R.string.new_session_create_project)) { create() }
        }
    }
}

@Composable
private fun HomeProjectFilterButton(expanded: Boolean, active: Boolean, onClick: (Rect) -> Unit) {
    val rotation by animateFloatAsState(
        targetValue = if (expanded) -90f else 0f,
        animationSpec = aaSpec(AAMotion.snappy()),
        label = "project-filter-chevron-rotation",
    )
    HomeProjectIconButton(
        icon = Lucide.ChevronLeft,
        description = stringResource(R.string.home_project_filter_sessions),
        active = active,
        iconRotation = rotation,
        onClick = onClick,
    )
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
            modifier = Modifier.size(20.dp).rotate(iconRotation),
        )
    }
}

@Composable
private fun HomeProjectEmptyText(message: String) {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .height(72.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = message,
            color = LocalAAColors.current.faint,
            style = AAText.secondary.copy(fontWeight = FontWeight.SemiBold),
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
) {
    val colors = LocalAAColors.current
    val darkMode = colors.isDark
    val density = LocalDensity.current
    var overlayOrigin by remember { mutableStateOf(Offset.Zero) }
    val menuHeight = 168.dp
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
                HomeProjectActionCard(menu.project, Modifier.width(menuWidth), onEdit, onTogglePinned, onArchive)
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
        Icon(if (expanded) Lucide.FolderOpen else Lucide.Folder, contentDescription = null, tint = colors.faint, modifier = Modifier.size(20.dp))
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
            Text(
                text = stringResource(R.string.home_project_path_immutable),
                style = AAText.caption,
                color = colors.faint,
            )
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
