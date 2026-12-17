package com.agentsanywhere.app.ui.screens.usage

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.foundation.ExperimentalFoundationApi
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
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.UsageBudgetState
import com.agentsanywhere.app.api.UsageDimension
import com.agentsanywhere.app.api.UsageDisplay
import com.agentsanywhere.app.api.UsagePeriod
import com.agentsanywhere.app.api.UsageQuery
import com.agentsanywhere.app.api.UsageReport
import com.agentsanywhere.app.api.UsageSettings
import com.agentsanywhere.app.api.nullableText
import com.agentsanywhere.app.feature.usage.UsageController
import com.agentsanywhere.app.ui.designsystem.AABottomSheet
import com.agentsanywhere.app.ui.designsystem.AABottomSheetItem
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AAChip
import com.agentsanywhere.app.ui.designsystem.AAIconButton
import com.agentsanywhere.app.ui.designsystem.AASpace
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AAToastHost
import com.agentsanywhere.app.ui.designsystem.AAToastVisuals
import com.agentsanywhere.app.ui.designsystem.AAUnderlineTabs
import com.agentsanywhere.app.ui.designsystem.AuthErrorNotice
import com.agentsanywhere.app.ui.designsystem.BackIconButton
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.composables.icons.lucide.Coins
import com.composables.icons.lucide.Ellipsis
import com.composables.icons.lucide.Gauge
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.RefreshCw
import com.composables.icons.lucide.SlidersHorizontal
import com.composables.icons.lucide.X
import java.time.LocalDate
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import org.json.JSONObject

private enum class UsagePanel { Date, Filters, Manage, Prices, Display, Channels, Transfer, Budget }

@OptIn(ExperimentalFoundationApi::class)
@Composable
internal fun UsageScreen(controller: UsageController, onBack: () -> Unit) {
    val context = LocalContext.current
    val colors = LocalAAColors.current
    val scope = rememberCoroutineScope()
    val toasts = remember { androidx.compose.material3.SnackbarHostState() }
    var query by rememberSaveable(stateSaver = querySaver) { mutableStateOf(UsageQuery()) }
    var panel by rememberSaveable { mutableStateOf<UsagePanel?>(null) }
    var revision by remember { mutableIntStateOf(0) }
    var refreshTick by remember { mutableIntStateOf(0) }
    var settings by remember(controller) { mutableStateOf<UsageSettings?>(null) }
    var settingsReady by remember(controller) { mutableStateOf(false) }
    var settingsError by remember(controller) { mutableStateOf(false) }
    var busy by remember(controller) { mutableStateOf(false) }
    var mutationFailed by remember(controller) { mutableStateOf(false) }
    var display by remember(controller) { mutableStateOf(UsageDisplay()) }
    var budget by remember(controller) { mutableStateOf<UsageBudgetState?>(null) }
    var budgetError by remember(controller) { mutableStateOf(false) }
    val timeZone = display.timeZone
    var report by remember(controller, query, timeZone) { mutableStateOf<UsageReport?>(null) }
    var loading by remember(controller, query, timeZone) { mutableStateOf(true) }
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
                display = cached.display
                settingsReady = true
            }
        }
        val result = controller.settings()
        currentCoroutineContext().ensureActive()
        result.onSuccess { settings = it; display = it.display }.onFailure { settingsError = true }
        // Only use the default zone for a cold read when settings really are unavailable.
        settingsReady = true
    }
    LaunchedEffect(controller, revision, refreshTick) {
        budgetError = false
        controller.budget()
            .onSuccess { budget = it }
            .onFailure { budgetError = true }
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

    val unpricedModels = remember(report, settings) {
        report?.options?.get(UsageDimension.Model).orEmpty().count { option ->
            settings?.prices?.firstOrNull { it.model == option.key }?.versions.isNullOrEmpty()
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
                BackIconButton(onClick = onBack, enabled = !busy)
                Text(
                    text = stringResource(R.string.usage_title),
                    modifier = Modifier.weight(1f),
                    style = AAText.pageTitle,
                    color = colors.ink,
                    textAlign = TextAlign.Center,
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
                    color = colors.ink,
                    trackColor = colors.subtle,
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
                    top = 4.dp,
                    bottom = 24.dp,
                ),
                verticalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                stickyHeader(key = "period") {
                    Column(modifier = Modifier.fillMaxWidth().background(colors.canvas)) {
                        // Six periods no longer fit every phone width on one line: the row scrolls.
                        AAUnderlineTabs(
                            labels = UsagePeriod.entries.map { it.label() },
                            selectedIndex = UsagePeriod.entries.indexOf(query.period),
                            scrollable = true,
                            onSelect = { index ->
                                val period = UsagePeriod.entries[index]
                                if (period == UsagePeriod.Custom) {
                                    panel = UsagePanel.Date
                                } else {
                                    query = query.copy(period = period, from = null, to = null)
                                }
                            },
                        )
                        Row(
                            modifier = Modifier.fillMaxWidth().heightIn(min = 32.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                        ) {
                            val loaded = report
                            Text(
                                text = if (loaded?.from != null && loaded.to != null) {
                                    stringResource(
                                        R.string.usage_range_zone,
                                        stringResource(R.string.usage_range, loaded.from, loaded.to),
                                        loaded.timeZone,
                                    )
                                } else {
                                    ""
                                },
                                modifier = Modifier.weight(1f),
                                style = AAText.caption,
                                color = colors.faint,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis,
                            )
                            val count = query.filters.values.sumOf { it.size }
                            AAChip(
                                label = if (count > 0) {
                                    stringResource(R.string.usage_filter_count, count)
                                } else {
                                    stringResource(R.string.usage_filters)
                                },
                                onClick = { panel = UsagePanel.Filters },
                                leadingIcon = Lucide.SlidersHorizontal,
                                enabled = loaded != null,
                            )
                        }
                    }
                }
                if (query.filters.isNotEmpty()) {
                    item("filter-chips") {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalAlignment = Alignment.CenterVertically,
                        ) {
                            query.filters.forEach { (dimension, values) ->
                                AAChip(
                                    label = stringResource(R.string.usage_filter_chip, dimension.label(), values.size),
                                    onClick = { panel = UsagePanel.Filters },
                                    trailingIcon = Lucide.X,
                                    trailingContentDescription = stringResource(R.string.usage_filter_remove, dimension.label()),
                                    onTrailingClick = { query = query.copy(filters = query.filters - dimension) },
                                    height = 44.dp,
                                )
                            }
                        }
                    }
                }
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
                item("budget") {
                    UsageBudgetCard(
                        state = budget,
                        loading = budget == null && !budgetError,
                        error = budgetError,
                        busy = busy,
                        onEdit = { panel = UsagePanel.Budget; mutationFailed = false },
                        onRetry = { revision++ },
                    )
                }
                val current = report
                if (current != null) {
                    usageDashboard(
                        report = current,
                        display = display,
                        query = query,
                        unpricedModels = unpricedModels,
                        onRank = { dimension, value -> query = query.toggle(dimension, value) },
                        onOpenPrices = { panel = UsagePanel.Prices },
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
        UsagePanel.Date -> UsageDates(query, display, close) { query = it; close() }
        UsagePanel.Filters -> report?.let { UsageFilters(it.options, query, close) { query = it; close() } }
        UsagePanel.Manage -> AABottomSheet(stringResource(R.string.usage_manage), close) {
            AABottomSheetItem(
                text = stringResource(R.string.usage_budget_title),
                onClick = { open(UsagePanel.Budget) },
                icon = Lucide.Gauge,
                showChevron = true,
            )
            AABottomSheetItem(
                text = stringResource(R.string.usage_prices),
                onClick = { open(UsagePanel.Prices) },
                icon = Lucide.Coins,
                supportingText = stringResource(R.string.usage_price_hint),
                showChevron = true,
            )
            AABottomSheetItem(
                text = stringResource(R.string.usage_display),
                onClick = { open(UsagePanel.Display) },
                icon = Lucide.SlidersHorizontal,
                showChevron = true,
            )
            AABottomSheetItem(
                text = stringResource(R.string.usage_channel_management),
                onClick = { open(UsagePanel.Channels) },
                showChevron = true,
            )
            AABottomSheetItem(
                text = stringResource(R.string.usage_transfer),
                onClick = { open(UsagePanel.Transfer) },
                showChevron = true,
            )
        }
        UsagePanel.Prices, UsagePanel.Display, UsagePanel.Channels -> {
            val snapshot = settings
            if (snapshot == null) {
                AABottomSheet(stringResource(R.string.usage_manage), close, onBack = manage) {
                    UsageHint(stringResource(if (settingsError) R.string.usage_settings_error else R.string.usage_loading), error = settingsError)
                    if (settingsError) UsageButton(stringResource(R.string.common_retry), onClick = { revision++ })
                }
            } else when (panel) {
                UsagePanel.Prices -> UsagePrices(snapshot, close, manage, busy, mutationFailed) { model, rates, peak, complete ->
                    mutate({ controller.savePrice(model, rates, peak) }) {
                        // Refresh the price version list before the same model can be edited again.
                        settings = null
                        complete()
                    }
                }
                UsagePanel.Display -> UsageDisplayEditor(snapshot.display, close, manage, busy, mutationFailed) { draft ->
                    mutate({ controller.saveDisplay(draft) }) { settings = snapshot.copy(display = draft); display = draft; manage() }
                }
                UsagePanel.Channels -> UsageChannels(snapshot, close, manage, busy, mutationFailed,
                    onSaveChannel = { channel, complete -> mutate({ controller.saveChannel(channel) }) {
                        settings = snapshot.copy(channels = snapshot.channels.filterNot { it.key == channel.key } + channel)
                        complete()
                    } },
                    onSaveGroup = { group, complete -> mutate({ controller.saveGroup(group) }) {
                        settings = null
                        complete()
                    } },
                )
                else -> Unit
            }
        }
        UsagePanel.Transfer -> UsageDocuments(controller, query, display.timeZone, close, manage, onImported = { revision++ })
        UsagePanel.Budget -> UsageBudgetEditor(budget?.budget, busy, mutationFailed, onClose = close) { draft ->
            mutate({ controller.saveBudget(draft) }) { close() }
        }
        null -> Unit
    }
}

private val querySaver = Saver<UsageQuery, String>(
    save = { query ->
        JSONObject().put("period", query.period.name).put("from", query.from?.toString()).put("to", query.to?.toString())
            .put("filters", JSONObject().apply { query.filters.forEach { (dimension, values) ->
                put(dimension.name, org.json.JSONArray(values.toList()))
            } }).toString()
    },
    restore = { value ->
        val json = JSONObject(value)
        val filters = json.getJSONObject("filters")
        UsageQuery(
            UsagePeriod.valueOf(json.getString("period")), json.nullableText("from")?.let(LocalDate::parse),
            json.nullableText("to")?.let(LocalDate::parse),
            // A dimension the Server dropped (the old effort filter) is no longer
            // in the enum; skip it instead of failing to restore the query.
            filters.keys().asSequence().mapNotNull { key ->
                val dimension = UsageDimension.entries.firstOrNull { it.name == key } ?: return@mapNotNull null
                val values = filters.getJSONArray(key)
                dimension to List(values.length(), values::getString).toSet()
            }.toMap(),
        )
    },
)
