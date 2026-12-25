package com.agentary.app.ui.screens.usage

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.Saver
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.api.USAGE_DEFAULT_ZONE
import com.agentary.app.api.UsageDimension
import com.agentary.app.api.UsagePeriod
import com.agentary.app.api.UsageQuery
import com.agentary.app.api.UsageReport
import com.agentary.app.api.UsageSettings
import com.agentary.app.api.nullableText
import com.agentary.app.feature.usage.UsageController
import com.agentary.app.ui.designsystem.AABottomSheet
import com.agentary.app.ui.designsystem.AABottomSheetItem
import com.agentary.app.ui.designsystem.AAButtonStyle
import com.agentary.app.ui.designsystem.AADropdownMenuItem
import com.agentary.app.ui.designsystem.AAIconButton
import com.agentary.app.ui.designsystem.AASpace
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.AAToastHost
import com.agentary.app.ui.designsystem.AAToastVisuals
import com.agentary.app.ui.designsystem.AuthErrorNotice
import com.agentary.app.ui.designsystem.BackIconButton
import com.agentary.app.ui.designsystem.LocalAAColors
import com.composables.icons.lucide.Calendar
import com.composables.icons.lucide.Coins
import com.composables.icons.lucide.Ellipsis
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Menu
import com.composables.icons.lucide.RefreshCw
import java.time.LocalDate
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import org.json.JSONObject

private enum class UsagePanel { Date, Manage, Prices }

private val fallbackTools = listOf("codex", "antigravity", "dsh", "claude")

private fun UsageReport?.enabledTools(): List<String> {
    val keys = this?.options?.get(UsageDimension.Tool).orEmpty()
        .filterNot { it.deleted }
        .map { it.key }
        .filter { it.isNotBlank() }
    return keys.ifEmpty { fallbackTools }
}

private fun UsageReport?.modelsFor(tool: String?): List<String> {
    val all = this?.options?.get(UsageDimension.Model).orEmpty()
        .filterNot { it.deleted }
        .map { it.key }
        .filter { it.isNotBlank() }
    if (tool == null) return all
    val allowed = this?.toolModels?.get(tool)
        ?: this?.modelTools
            ?.filter { it.tool == tool }
            ?.map { it.model }
            ?.filter { it.isNotBlank() }
            ?.distinct()
            ?.takeIf { it.isNotEmpty() }
        ?: return all
    val allowedSet = allowed.toSet()
    val ordered = all.filter { it in allowedSet }
    val extras = allowed.filter { it !in all }.sorted()
    return ordered + extras
}

private fun UsageDimension.rankFilter(): Boolean =
    this == UsageDimension.Tool || this == UsageDimension.Model

@Composable
internal fun UsageScreen(
    controller: UsageController,
    onBack: () -> Unit,
    onOpenNavigation: (() -> Unit)? = null,
) {
    val colors = LocalAAColors.current
    val scope = rememberCoroutineScope()
    val toasts = remember { androidx.compose.material3.SnackbarHostState() }
    var query by rememberSaveable(stateSaver = querySaver) { mutableStateOf(UsageQuery()) }
    var panel by rememberSaveable { mutableStateOf<UsagePanel?>(null) }
    var revision by remember { mutableIntStateOf(0) }
    var refreshTick by remember { mutableIntStateOf(0) }
    val rememberedSettings = remember(controller) { controller.rememberedSettings() }
    var settings by remember(controller) { mutableStateOf(rememberedSettings) }
    var settingsReady by remember(controller) { mutableStateOf(rememberedSettings != null) }
    var settingsError by remember(controller) { mutableStateOf(false) }
    var busy by remember(controller) { mutableStateOf(false) }
    var mutationFailed by remember(controller) { mutableStateOf(false) }
    val timeZone = settings?.display?.timeZone ?: USAGE_DEFAULT_ZONE
    val rememberedReport = remember(controller, query, timeZone) {
        controller.rememberedReport(query, timeZone)
    }
    var report by remember(controller, query, timeZone) { mutableStateOf(rememberedReport) }
    var loading by remember(controller, query, timeZone) { mutableStateOf(rememberedReport == null) }
    var reportError by remember(controller, query, timeZone) { mutableStateOf(false) }
    val savedMessage = stringResource(R.string.usage_saved)
    val refreshFailedMessage = stringResource(R.string.usage_report_refresh_failed)

    LaunchedEffect(controller, revision) {
        settingsError = false
        if (!settingsReady) {
            val cached = controller.cachedSettings()
            currentCoroutineContext().ensureActive()
            if (cached != null) {
                settings = cached
                settingsReady = true
            }
        }
        val result = controller.settings()
        currentCoroutineContext().ensureActive()
        result.onSuccess { settings = it }.onFailure { settingsError = true }
        // Only use the default zone for a cold read when settings really are unavailable.
        settingsReady = true
    }
    // The Connector uploads usage about once a minute; keep the open page in
    // step with it instead of requiring the user to tap refresh.
    LaunchedEffect(controller) {
        while (true) {
            delay(60_000)
            refreshTick += 1
        }
    }
    LaunchedEffect(controller, query, revision, refreshTick, timeZone, settingsReady) {
        if (!settingsReady) return@LaunchedEffect
        loading = report == null
        reportError = false
        if (report == null) {
            val cached = controller.cachedReport(query, timeZone)
            currentCoroutineContext().ensureActive()
            report = cached
        }
        val result = controller.report(query, timeZone)
        currentCoroutineContext().ensureActive()
        loading = false
        result.onSuccess { report = it }.onFailure {
            reportError = true
            if (report != null) {
                toasts.showSnackbar(AAToastVisuals(refreshFailedMessage, isError = true, timeoutMillis = 3_000L))
            }
        }
    }
    // A restored query from an older session may still carry hidden filters.
    LaunchedEffect(report, query) {
        val current = report ?: return@LaunchedEffect
        val tool = query.filters[UsageDimension.Tool].orEmpty().singleOrNull() ?: return@LaunchedEffect
        val models = query.filters[UsageDimension.Model].orEmpty()
        if (models.isEmpty()) return@LaunchedEffect
        val catalog = current.options[UsageDimension.Model].orEmpty().filterNot { it.deleted }
        if (catalog.isEmpty()) return@LaunchedEffect
        val allowed = current.modelsFor(tool).toSet()
        if (allowed.isEmpty()) return@LaunchedEffect
        val kept = models.filter { it in allowed }
        if (kept.size != models.size) {
            query = query.copy(
                filters = if (kept.isEmpty()) query.filters - UsageDimension.Model
                else query.filters + (UsageDimension.Model to kept.toSet()),
            )
        }
    }

    fun mutate(work: suspend () -> Result<*>, onSuccess: () -> Unit = {}) {
        if (busy) return
        busy = true
        scope.launch {
            mutationFailed = false
            try {
                work().onSuccess {
                    onSuccess()
                    revision++
                    launch { toasts.showSnackbar(AAToastVisuals(savedMessage)) }
                }.onFailure { mutationFailed = true }
            } finally {
                busy = false
            }
        }
    }

    fun chooseTool(key: String?) {
        val filters = query.filters.toMutableMap()
        if (key == null) {
            filters.remove(UsageDimension.Tool)
        } else {
            filters[UsageDimension.Tool] = setOf(key)
        }
        val currentReport = report
        val constrained = key != null && currentReport != null &&
            (currentReport.toolModels.containsKey(key) || currentReport.modelTools.any { it.tool == key })
        if (constrained) {
            val allowed = currentReport.modelsFor(key).toSet()
            val kept = filters[UsageDimension.Model].orEmpty().filter { it in allowed }
            if (kept.isEmpty()) filters.remove(UsageDimension.Model)
            else filters[UsageDimension.Model] = kept.toSet()
        }
        query = query.copy(filters = filters)
    }

    fun chooseModel(key: String?) {
        val filters = query.filters.toMutableMap()
        if (key == null) filters.remove(UsageDimension.Model) else filters[UsageDimension.Model] = setOf(key)
        query = query.copy(filters = filters)
    }

    fun toggleRank(dimension: UsageDimension, key: String) {
        when (dimension) {
            UsageDimension.Tool -> {
                val current = query.filters[UsageDimension.Tool].orEmpty().singleOrNull()
                chooseTool(if (current == key) null else key)
            }
            UsageDimension.Model -> {
                val current = query.filters[UsageDimension.Model].orEmpty().singleOrNull()
                chooseModel(if (current == key) null else key)
            }
            else -> Unit
        }
    }

    BackHandler(enabled = !busy, onBack = onBack)
    Box(Modifier.fillMaxSize().background(colors.canvas)) {
        Column(Modifier.fillMaxSize().statusBarsPadding()) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .heightIn(min = 54.dp)
                    .padding(horizontal = AASpace.Header),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (onOpenNavigation != null) {
                    AAIconButton(
                        icon = Lucide.Menu,
                        contentDescription = stringResource(R.string.nav_open),
                        onClick = onOpenNavigation,
                        enabled = !busy,
                        tint = colors.ink,
                    )
                } else {
                    BackIconButton(onClick = onBack, enabled = !busy)
                }
                Text(
                    text = stringResource(R.string.usage_page_title),
                    modifier = Modifier.weight(1f).padding(start = 4.dp),
                    style = AAText.pageTitle,
                    color = colors.ink,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                )
                AAIconButton(
                    icon = Lucide.RefreshCw,
                    contentDescription = stringResource(R.string.usage_refresh),
                    onClick = { revision++ },
                    enabled = !busy,
                )
                AAIconButton(
                    icon = Lucide.Ellipsis,
                    contentDescription = stringResource(R.string.usage_manage),
                    onClick = { panel = UsagePanel.Manage },
                    enabled = !busy,
                )
            }
            // Refreshing with data on screen: a hairline under the header, never a row in the list.
            AnimatedVisibility(visible = loading && report != null) {
                LinearProgressIndicator(
                    modifier = Modifier.fillMaxWidth().height(2.dp),
                    color = colors.accent,
                    trackColor = colors.subtle,
                )
            }
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .widthIn(max = 760.dp)
                    .align(Alignment.CenterHorizontally)
                    .padding(horizontal = AASpace.Page, vertical = 2.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                UsagePeriodTabs(
                    period = query.period,
                    onSelect = { period ->
                        if (period == UsagePeriod.Custom) {
                            panel = UsagePanel.Date
                        } else {
                            query = query.copy(period = period, from = null, to = null)
                        }
                    },
                )
                UsageFilterRow(
                    report = report,
                    query = query,
                    onTool = { chooseTool(it) },
                    onModel = { chooseModel(it) },
                )
            }
            LazyColumn(
                modifier = Modifier
                    .fillMaxSize()
                    .widthIn(max = 760.dp)
                    .align(Alignment.CenterHorizontally),
                contentPadding = PaddingValues(
                    start = AASpace.Page,
                    end = AASpace.Page,
                    top = 10.dp,
                    bottom = 24.dp,
                ),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                when {
                    loading && report == null -> item("skeleton") { UsageSkeleton() }
                    reportError && report == null -> item("error") {
                        Column(verticalArrangement = Arrangement.spacedBy(12.dp)) {
                            AuthErrorNotice(stringResource(R.string.usage_report_error))
                            UsageButton(
                                label = stringResource(R.string.common_retry),
                                onClick = { revision++ },
                                style = AAButtonStyle.Primary,
                            )
                        }
                    }
                }
                val current = report
                if (current != null) {
                    usageDashboard(
                        report = current,
                        query = query,
                        onRank = { dimension, key -> toggleRank(dimension, key) },
                        onClearFilters = { query = query.copy(filters = emptyMap()) },
                        onViewAll = { query = query.copy(period = UsagePeriod.All, from = null, to = null) },
                    )
                }
            }
        }
        AAToastHost(
            hostState = toasts,
            modifier = Modifier
                .align(Alignment.TopCenter)
                .padding(top = 62.dp, start = 22.dp, end = 22.dp),
        )
    }

    fun open(next: UsagePanel?) {
        panel = next
        mutationFailed = false
    }
    val close = { open(null) }
    val manage = { open(UsagePanel.Manage) }
    when (panel) {
        UsagePanel.Date -> UsageDates(query, timeZone, close) { query = it; close() }
        UsagePanel.Manage -> AABottomSheet(stringResource(R.string.usage_more_actions), close) {
            AABottomSheetItem(
                text = stringResource(R.string.usage_prices),
                onClick = { open(UsagePanel.Prices) },
                icon = Lucide.Coins,
                showChevron = true,
            )
            AABottomSheetItem(
                text = stringResource(R.string.usage_custom_date),
                onClick = { open(UsagePanel.Date) },
                icon = Lucide.Calendar,
                showChevron = true,
            )
        }
        UsagePanel.Prices -> {
            val snapshot = settings
            if (snapshot == null) {
                AABottomSheet(stringResource(R.string.usage_prices), close, onBack = manage) {
                    UsageHint(
                        stringResource(if (settingsError) R.string.usage_settings_error else R.string.usage_loading),
                        error = settingsError,
                    )
                    if (settingsError) UsageButton(stringResource(R.string.common_retry), onClick = { revision++ })
                }
            } else {
                UsagePrices(snapshot, close, manage, busy, mutationFailed) { model, rates, peak, complete ->
                    mutate({ controller.savePrice(model, rates, peak) }) {
                        // Refresh the price version list before the same model can be edited again.
                        settings = null
                        complete()
                    }
                }
            }
        }
        null -> Unit
    }
}

@Composable
private fun UsageFilterRow(
    report: UsageReport?,
    query: UsageQuery,
    onTool: (String?) -> Unit,
    onModel: (String?) -> Unit,
) {
    val context = LocalContext.current
    val selectedTool = query.filters[UsageDimension.Tool].orEmpty().singleOrNull()
    val selectedModel = query.filters[UsageDimension.Model].orEmpty().singleOrNull()
    val toolKeys = report.enabledTools().toMutableList()
    selectedTool?.let { if (it !in toolKeys) toolKeys.add(0, it) }
    val modelKeys = report.modelsFor(selectedTool).toMutableList()
    selectedModel?.let { if (it !in modelKeys) modelKeys.add(0, it) }
    val allAgents = stringResource(R.string.usage_all_agents)
    val allModels = stringResource(R.string.usage_all_models)
    val noModels = stringResource(R.string.usage_no_models)
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(AASpace.Sm),
    ) {
        UsageFilterDropdown(
            label = selectedTool?.let { toolLabelFor(context, it) } ?: allAgents,
            enabled = report != null,
            modifier = Modifier.weight(1f),
        ) { close ->
            AADropdownMenuItem(
                text = allAgents,
                selected = selectedTool == null,
                onClick = {
                    close()
                    onTool(null)
                },
            )
            toolKeys.forEach { key ->
                AADropdownMenuItem(
                    text = toolLabelFor(context, key),
                    selected = selectedTool == key,
                    onClick = {
                        close()
                        onTool(key)
                    },
                )
            }
        }
        UsageFilterDropdown(
            label = selectedModel ?: if (selectedTool != null && modelKeys.isEmpty()) noModels else allModels,
            enabled = report != null && modelKeys.isNotEmpty(),
            modifier = Modifier.weight(1f),
        ) { close ->
            AADropdownMenuItem(
                text = allModels,
                selected = selectedModel == null,
                onClick = {
                    close()
                    onModel(null)
                },
            )
            modelKeys.forEach { key ->
                AADropdownMenuItem(
                    text = key,
                    selected = selectedModel == key,
                    onClick = {
                        close()
                        onModel(key)
                    },
                )
            }
        }
    }
}

private val querySaver = Saver<UsageQuery, String>(
    save = { query ->
        val filters = JSONObject()
        listOf(UsageDimension.Tool, UsageDimension.Model).forEach { dimension ->
            query.filters[dimension]?.takeIf { it.isNotEmpty() }?.let { values ->
                filters.put(dimension.name, org.json.JSONArray(values.toList()))
            }
        }
        JSONObject()
            .put("period", query.period.name)
            .put("from", query.from?.toString())
            .put("to", query.to?.toString())
            .put("filters", filters)
            .toString()
    },
    restore = { value ->
        val json = JSONObject(value)
        val filters = json.optJSONObject("filters") ?: JSONObject()
        UsageQuery(
            UsagePeriod.valueOf(json.getString("period")),
            json.nullableText("from")?.let(LocalDate::parse),
            json.nullableText("to")?.let(LocalDate::parse),
            // Only the two filter dimensions the redesigned page exposes are restored.
            filters.keys().asSequence().mapNotNull { key ->
                val dimension = UsageDimension.entries.firstOrNull { it.name == key && it.rankFilter() }
                    ?: return@mapNotNull null
                val values = filters.getJSONArray(key)
                dimension to List(values.length(), values::getString).toSet()
            }.toMap(),
        )
    },
)
