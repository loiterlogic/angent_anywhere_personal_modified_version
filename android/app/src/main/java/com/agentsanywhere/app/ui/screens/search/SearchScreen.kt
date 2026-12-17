package com.agentsanywhere.app.ui.screens.search

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.SearchMessageHit
import com.agentsanywhere.app.api.SearchResults
import com.agentsanywhere.app.feature.search.SearchController
import com.agentsanywhere.app.feature.search.SearchState
import com.agentsanywhere.app.model.runtimeTypeLabel
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AAIconButton
import com.agentsanywhere.app.ui.designsystem.AARadius
import com.agentsanywhere.app.ui.designsystem.AASpace
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AATextField
import com.agentsanywhere.app.ui.designsystem.AuthErrorNotice
import com.agentsanywhere.app.ui.designsystem.BackIconButton
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.X
import kotlinx.coroutines.delay

/** Debounce before a typed term is sent, so each keystroke is not a request. */
private const val SEARCH_DEBOUNCE_MS = 400L

/**
 * Global search over sessions, message snippets and tasks. The Server does the
 * matching; this screen debounces the term and groups what comes back. Tapping
 * a session or message opens that session through [onOpenSession].
 */
@Composable
internal fun SearchScreen(
    controller: SearchController,
    onBack: () -> Unit,
    onOpenSession: (String) -> Unit,
    onOpenTasks: () -> Unit,
) {
    val colors = LocalAAColors.current
    val keyboard = LocalSoftwareKeyboardController.current
    var query by rememberSaveable { mutableStateOf("") }
    var submitted by rememberSaveable { mutableStateOf("") }
    var state by remember(controller) { mutableStateOf(SearchState()) }
    var revision by remember { mutableIntStateOf(0) }

    // Debounce typed edits; an IME search action submits at once and cancels the timer.
    LaunchedEffect(query) {
        val term = query.trim()
        if (term == submitted) return@LaunchedEffect
        delay(SEARCH_DEBOUNCE_MS)
        submitted = term
    }
    LaunchedEffect(controller, submitted, revision) {
        if (submitted.isEmpty()) {
            state = SearchState()
            return@LaunchedEffect
        }
        state = state.copy(loading = true, error = false)
        controller.search(submitted)
            .onSuccess { state = SearchState(results = it) }
            .onFailure { state = state.copy(loading = false, error = true) }
    }

    BackHandler(onBack = onBack)
    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(colors.canvas)
            .statusBarsPadding()
            .padding(horizontal = AASpace.Page),
        verticalArrangement = Arrangement.spacedBy(AASpace.Sm),
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().heightIn(min = 54.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AASpace.Sm),
        ) {
            BackIconButton(onClick = onBack)
            Text(
                text = stringResource(R.string.search_title),
                modifier = Modifier.weight(1f),
                style = AAText.pageTitle,
                color = colors.ink,
                maxLines = 1,
            )
        }
        AATextField(
            value = query,
            onValueChange = { query = it },
            placeholder = stringResource(R.string.search_placeholder),
            modifier = Modifier.fillMaxWidth(),
            keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
            keyboardActions = KeyboardActions(onSearch = {
                submitted = query.trim()
                revision++
                keyboard?.hide()
            }),
            trailing = {
                if (query.isNotEmpty()) {
                    AAIconButton(
                        icon = Lucide.X,
                        contentDescription = stringResource(R.string.search_clear),
                        onClick = {
                            query = ""
                            submitted = ""
                            revision++
                        },
                        iconSize = 16.dp,
                        tint = colors.muted,
                    )
                }
            },
        )
        when {
            submitted.isEmpty() -> Text(
                text = stringResource(R.string.search_hint),
                modifier = Modifier.padding(top = AASpace.Sm),
                style = AAText.secondary,
                color = colors.muted,
            )
            state.error && state.results == null -> Column(verticalArrangement = Arrangement.spacedBy(AASpace.Sm)) {
                AuthErrorNotice(stringResource(R.string.search_error))
                AAButton(
                    label = stringResource(R.string.common_retry),
                    onClick = { revision++ },
                )
            }
            state.loading && state.results == null -> Row(
                modifier = Modifier.fillMaxWidth().padding(top = AASpace.Lg),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(AASpace.Sm),
            ) {
                CircularProgressIndicator(modifier = Modifier.size(16.dp), color = colors.ink, strokeWidth = 2.dp)
                Text(text = stringResource(R.string.search_loading), style = AAText.secondary, color = colors.muted)
            }
            else -> state.results?.let { results ->
                SearchResultList(
                    results = results,
                    state = state,
                    onRetry = { revision++ },
                    onOpenSession = onOpenSession,
                    onOpenTasks = onOpenTasks,
                )
            }
        }
    }
}

@Composable
private fun SearchResultList(
    results: SearchResults,
    state: SearchState,
    onRetry: () -> Unit,
    onOpenSession: (String) -> Unit,
    onOpenTasks: () -> Unit,
) {
    val colors = LocalAAColors.current
    if (results.isEmpty) {
        Column(
            modifier = Modifier.fillMaxWidth().padding(top = AASpace.Xl),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(AASpace.Sm),
        ) {
            if (state.error) {
                AuthErrorNotice(stringResource(R.string.search_error))
                AAButton(label = stringResource(R.string.common_retry), onClick = onRetry)
            } else {
                Text(
                    text = stringResource(R.string.search_empty, results.query),
                    style = AAText.secondary,
                    color = colors.muted,
                )
            }
        }
        return
    }
    LazyColumn(
        modifier = Modifier.fillMaxSize(),
        contentPadding = PaddingValues(bottom = 24.dp),
        verticalArrangement = Arrangement.spacedBy(AASpace.Sm),
    ) {
        if (state.loading) {
            item("loading") {
                Row(
                    modifier = Modifier.fillMaxWidth().padding(vertical = AASpace.Xs),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(AASpace.Sm),
                ) {
                    CircularProgressIndicator(modifier = Modifier.size(14.dp), color = colors.ink, strokeWidth = 2.dp)
                    Text(stringResource(R.string.search_loading), style = AAText.caption, color = colors.muted)
                }
            }
        }
        if (state.error) {
            item("error") { AuthErrorNotice(stringResource(R.string.search_error)) }
        }
        if (results.sessions.isNotEmpty()) {
            item("sessions-header") { SectionHeader(stringResource(R.string.search_sessions), results.sessions.size) }
            items(results.sessions, key = { "session:${it.id}" }) { hit ->
                SearchCard(onClick = { onOpenSession(hit.id) }) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(AASpace.Sm),
                    ) {
                        Text(
                            text = hit.title?.takeIf(String::isNotBlank) ?: stringResource(R.string.session_untitled),
                            modifier = Modifier.weight(1f),
                            style = AAText.cardTitle,
                            color = colors.ink,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(text = hit.status, style = AAText.caption, color = colors.faint)
                    }
                    Text(
                        text = listOfNotNull(
                            hit.runtime.runtimeTypeLabel(),
                            hit.connectorName.takeIf(String::isNotBlank),
                        ).joinToString(" · "),
                        style = AAText.caption,
                        color = colors.muted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                }
            }
        }
        if (results.messages.isNotEmpty()) {
            item("messages-header") { SectionHeader(stringResource(R.string.search_messages), results.messages.size) }
            items(results.messages, key = { "message:${it.sessionId}:${it.itemId}" }) { hit ->
                MessageCard(hit, onClick = { onOpenSession(hit.sessionId) })
            }
        }
        if (results.tasks.isNotEmpty()) {
            item("tasks-header") { SectionHeader(stringResource(R.string.search_tasks), results.tasks.size) }
            items(results.tasks, key = { "task:${it.id}" }) { hit ->
                SearchCard(onClick = onOpenTasks) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(AASpace.Sm),
                    ) {
                        Text(
                            text = hit.title,
                            modifier = Modifier.weight(1f),
                            style = AAText.cardTitle,
                            color = colors.ink,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                        )
                        Text(text = hit.state, style = AAText.caption, color = colors.faint)
                    }
                    if (hit.snippet.isNotBlank()) {
                        Text(
                            text = hit.snippet,
                            style = AAText.secondary,
                            color = colors.inkSoft,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun SectionHeader(label: String, count: Int) {
    Text(
        text = stringResource(R.string.search_sections_count, label, count),
        modifier = Modifier.padding(top = AASpace.Sm),
        style = AAText.label,
        color = LocalAAColors.current.faint,
    )
}

/** A result card; tasks open the task list, which owns starting and completing them. */
@Composable
private fun SearchCard(
    onClick: () -> Unit,
    content: @Composable ColumnScope.() -> Unit,
) {
    val colors = LocalAAColors.current
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(AARadius.Card)
            .background(colors.raisedSurface)
            .border(1.dp, colors.border, AARadius.Card)
            .noRippleClickable(onClick = onClick)
            .padding(AASpace.Lg),
        verticalArrangement = Arrangement.spacedBy(AASpace.Xs),
        content = content,
    )
}

@Composable
private fun MessageCard(hit: SearchMessageHit, onClick: () -> Unit) {
    val colors = LocalAAColors.current
    val roleLabel = when (hit.role) {
        "user" -> stringResource(R.string.search_role_user)
        "assistant" -> stringResource(R.string.search_role_assistant)
        else -> stringResource(R.string.search_role_tool)
    }
    SearchCard(onClick = onClick) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(AASpace.Sm),
        ) {
            Text(
                text = hit.sessionTitle?.takeIf(String::isNotBlank) ?: stringResource(R.string.session_untitled),
                modifier = Modifier.weight(1f),
                style = AAText.cardTitle,
                color = colors.ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(text = roleLabel, style = AAText.caption, color = colors.faint)
        }
        if (hit.snippet.isNotBlank()) {
            Text(
                text = hit.snippet,
                style = AAText.secondary,
                color = colors.inkSoft,
                maxLines = 3,
                overflow = TextOverflow.Ellipsis,
            )
        }
        Text(
            text = hit.runtime.runtimeTypeLabel(),
            style = AAText.caption,
            color = colors.muted,
            maxLines = 1,
        )
    }
}
