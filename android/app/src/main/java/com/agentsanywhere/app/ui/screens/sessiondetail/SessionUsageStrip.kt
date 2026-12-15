package com.agentsanywhere.app.ui.screens.sessiondetail

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.UsageSession
import com.agentsanywhere.app.feature.sessiondetail.cacheHitRate
import com.agentsanywhere.app.feature.sessiondetail.cacheTokens
import com.agentsanywhere.app.feature.sessiondetail.inputTokens
import com.agentsanywhere.app.feature.sessiondetail.outputTokens
import com.agentsanywhere.app.feature.sessiondetail.turnMetric
import com.agentsanywhere.app.ui.designsystem.AABottomSheet
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import com.agentsanywhere.app.ui.screens.usage.UsageButton
import com.agentsanywhere.app.ui.screens.usage.UsageHeading
import com.agentsanywhere.app.ui.screens.usage.UsageHint
import com.agentsanywhere.app.ui.screens.usage.compactTokens
import com.agentsanywhere.app.ui.screens.usage.moneyText
import com.agentsanywhere.app.ui.screens.usage.percentText
import com.composables.icons.lucide.ChevronRight
import com.composables.icons.lucide.Lucide

/**
 * One line under the composer: cost, cache hit rate, total tokens. Three
 * segments at most, so it never overflows; input / cache / output live in the
 * detail sheet. Numbers share the usage page's formatter.
 */
@Composable
internal fun SessionComposerCost(
    session: UsageSession?,
    darkMode: Boolean,
    onOpen: () -> Unit,
    modifier: Modifier = Modifier,
) {
    if (session == null) return
    val colors = LocalAAColors.current
    val totals = session.totals
    val description = stringResource(R.string.usage_session_cost_label, moneyText(totals.cost))
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 44.dp)
            .padding(horizontal = 14.dp)
            .semantics { contentDescription = description }
            .noRippleClickable(onClick = onOpen),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(text = moneyText(totals.cost), style = AAText.numeric, color = colors.ink, maxLines = 1)
        Text(
            text = stringResource(R.string.usage_composer_hit, percentText(session.cacheHitRate())),
            modifier = Modifier.weight(1f, fill = false),
            style = AAText.numeric,
            color = colors.faint,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Text(
            text = stringResource(R.string.usage_composer_tokens, compactTokens(totals.tokens)),
            style = AAText.numeric,
            color = colors.faint,
            maxLines = 1,
        )
        Icon(
            imageVector = Lucide.ChevronRight,
            contentDescription = null,
            tint = colors.faint,
            modifier = Modifier.size(14.dp),
        )
    }
}

/** One settled turn: appended below the reply actions, never for a running turn. */
@Composable
internal fun SessionTurnCost(
    session: UsageSession?,
    turnId: String?,
    darkMode: Boolean,
    modifier: Modifier = Modifier,
) {
    val metric = session?.turnMetric(turnId) ?: return
    val colors = LocalAAColors.current
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(start = 4.dp, end = 4.dp, top = 4.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            text = stringResource(R.string.usage_turn_cost_value, moneyText(metric.cost)),
            style = AAText.numeric,
            color = colors.faint,
        )
        Text(
            text = stringResource(R.string.usage_turn_output, compactTokens(metric.outputTokens)),
            style = AAText.numeric,
            color = colors.faint,
        )
    }
}

/** Detail sheet: total, the three token groups, then one row per turn. */
@Composable
internal fun SessionUsageSheet(
    session: UsageSession?,
    darkMode: Boolean,
    onDismiss: () -> Unit,
) {
    val colors = LocalAAColors.current
    AABottomSheet(
        title = stringResource(R.string.usage_session_details),
        onDismissRequest = onDismiss,
    ) {
        if (session == null) {
            UsageHint(stringResource(R.string.usage_loading))
            return@AABottomSheet
        }
        var showAll by rememberSaveable { mutableStateOf(false) }
        val turns = session.turns.entries.toList()
        val visible = if (showAll) turns.asReversed() else turns.takeLast(10).asReversed()
        Column(
            modifier = Modifier.padding(vertical = 4.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Text(text = moneyText(session.totals.cost), style = AAText.heroValue, color = colors.ink)
            UsageHint(
                stringResource(
                    R.string.usage_session_summary,
                    compactTokens(session.totals.tokens),
                    percentText(session.cacheHitRate()),
                ),
            )
            Column {
                SessionUsageMetricRow(stringResource(R.string.usage_input_label), compactTokens(session.totals.inputTokens))
                SessionUsageMetricRow(stringResource(R.string.usage_cache_label_short), compactTokens(session.totals.cacheTokens))
                SessionUsageMetricRow(stringResource(R.string.usage_output_label), compactTokens(session.totals.outputTokens))
            }
            if (turns.isEmpty()) {
                UsageHint(stringResource(R.string.usage_session_empty))
            } else {
                UsageHeading(stringResource(R.string.usage_turns))
                visible.forEach { (turnId, metric) ->
                    val ordinal = turns.indexOfFirst { it.key == turnId } + 1
                    Row(
                        modifier = Modifier.fillMaxWidth().heightIn(min = 44.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                    ) {
                        Text(
                            text = stringResource(R.string.usage_turn_label, ordinal),
                            modifier = Modifier.weight(1f),
                            style = AAText.body,
                            color = colors.muted,
                        )
                        Text(text = moneyText(metric.cost), style = AAText.numericLarge, color = colors.ink)
                        Text(text = compactTokens(metric.tokens), style = AAText.numeric, color = colors.faint)
                    }
                }
                if (turns.size > 10 && !showAll) {
                    UsageButton(
                        label = stringResource(R.string.usage_show_all_turns),
                        onClick = { showAll = true },
                        style = AAButtonStyle.Ghost,
                    )
                }
            }
        }
    }
}

@Composable
private fun SessionUsageMetricRow(label: String, value: String) {
    val colors = LocalAAColors.current
    Row(
        modifier = Modifier.fillMaxWidth().heightIn(min = 44.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Text(text = label, modifier = Modifier.weight(1f), style = AAText.secondary, color = colors.muted)
        Text(text = value, style = AAText.numericLarge, color = colors.ink)
    }
}
