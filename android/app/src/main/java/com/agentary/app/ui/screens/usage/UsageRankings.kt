package com.agentary.app.ui.screens.usage

import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.api.UsageDimension
import com.agentary.app.api.UsageModelToolRank
import com.agentary.app.api.UsageQuery
import com.agentary.app.api.UsageRank
import com.agentary.app.api.UsageReport
import com.agentary.app.ui.designsystem.AAChartPalette
import com.agentary.app.ui.designsystem.AAMotion
import com.agentary.app.ui.designsystem.AARadius
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.aaSpec
import com.agentary.app.ui.designsystem.noRippleClickable
import java.math.BigDecimal

private data class RankEntry(
    val label: String,
    val filterKey: String,
    val dimension: UsageDimension,
    val cost: BigDecimal,
    val tokens: Long,
    val color: Color,
    val selected: Boolean,
)

private fun List<UsageRank>.byCost(): List<UsageRank> =
    sortedWith(compareByDescending<UsageRank> { it.metric.cost }.thenByDescending { it.metric.tokens })

private fun List<UsageModelToolRank>.byModelToolCost(): List<UsageModelToolRank> =
    sortedWith(compareByDescending<UsageModelToolRank> { it.metric.cost }.thenByDescending { it.metric.tokens })

/** Tool consumption ranking; tapping a row toggles that agent in the report query. */
@Composable
internal fun UsageToolRankCard(
    report: UsageReport,
    query: UsageQuery,
    onRank: (UsageDimension, String) -> Unit,
) {
    val context = LocalContext.current
    val colors = LocalAAColors.current
    val selected = query.filters[UsageDimension.Tool].orEmpty()
    val entries = report.rankings[UsageDimension.Tool].orEmpty().byCost().mapIndexed { index, rank ->
        RankEntry(
            label = toolLabelFor(context, rank.key),
            filterKey = rank.key,
            dimension = UsageDimension.Tool,
            cost = rank.metric.cost,
            tokens = rank.metric.tokens,
            color = AAChartPalette.forAgent(rank.key, rank.shade ?: index, colors),
            selected = rank.key in selected,
        )
    }
    UsageRankCard(
        title = stringResource(R.string.usage_tool_consumption),
        entries = entries,
        onRank = onRank,
    )
}

/**
 * Model consumption ranking. With `modelTools` each agent/model pair is kept
 * separate and colored by agent; scoped to one agent the labels drop the prefix.
 * Older Servers without `modelTools` fall back to the plain model ranking.
 */
@Composable
internal fun UsageModelRankCard(
    report: UsageReport,
    query: UsageQuery,
    onRank: (UsageDimension, String) -> Unit,
) {
    val context = LocalContext.current
    val colors = LocalAAColors.current
    val unknown = stringResource(R.string.usage_unknown)
    val selectedTools = query.filters[UsageDimension.Tool].orEmpty()
    val scopeTool = selectedTools.singleOrNull()
    val selectedModels = query.filters[UsageDimension.Model].orEmpty()
    val entries = if (report.modelTools.isNotEmpty()) {
        report.modelTools
            .filter { scopeTool == null || it.tool == scopeTool }
            .byModelToolCost()
            .mapIndexed { index, row ->
                val model = row.model.ifBlank { unknown }
                val label = if (scopeTool == null) "${toolLabelFor(context, row.tool)} · $model" else model
                RankEntry(
                    label = label,
                    filterKey = row.model,
                    dimension = UsageDimension.Model,
                    cost = row.metric.cost,
                    tokens = row.metric.tokens,
                    color = AAChartPalette.forAgent(row.tool, index, colors),
                    selected = row.model in selectedModels,
                )
            }
    } else {
        report.rankings[UsageDimension.Model].orEmpty().byCost().mapIndexed { index, rank ->
            RankEntry(
                label = rank.key.ifBlank { unknown },
                filterKey = rank.key,
                dimension = UsageDimension.Model,
                cost = rank.metric.cost,
                tokens = rank.metric.tokens,
                color = AAChartPalette.shadeColor(rank.shade ?: index, colors),
                selected = rank.key in selectedModels,
            )
        }
    }
    UsageRankCard(
        title = stringResource(R.string.usage_model_consumption),
        entries = entries,
        onRank = onRank,
    )
}

@Composable
private fun UsageRankCard(
    title: String,
    entries: List<RankEntry>,
    onRank: (UsageDimension, String) -> Unit,
) {
    val colors = LocalAAColors.current
    val empty = stringResource(R.string.usage_dimension_empty)
    UsageCard {
        UsageHeading(title)
        if (entries.isEmpty()) {
            Text(text = empty, style = AAText.secondary, color = colors.muted)
        } else {
            val total = entries.fold(BigDecimal.ZERO) { sum, item -> sum + item.cost }
            val max = entries.maxOf { it.cost }
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                entries.forEachIndexed { index, entry ->
                    UsageRankRow(
                        ordinal = index + 1,
                        entry = entry,
                        max = max,
                        total = total,
                        onClick = { onRank(entry.dimension, entry.filterKey) },
                    )
                }
            }
        }
    }
}

@Composable
private fun UsageRankRow(
    ordinal: Int,
    entry: RankEntry,
    max: BigDecimal,
    total: BigDecimal,
    onClick: () -> Unit,
) {
    val colors = LocalAAColors.current
    val fraction = when {
        entry.cost.signum() == 0 || max.signum() == 0 -> 0f
        else -> (entry.cost.toDouble() / max.toDouble()).toFloat().coerceIn(0.02f, 1f)
    }
    val share = if (total.signum() == 0) null else entry.cost.toDouble() / total.toDouble()
    val animated by animateFloatAsState(
        targetValue = fraction,
        animationSpec = aaSpec(AAMotion.snappy()),
        label = "usage-rank-bar",
    )
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(AARadius.Control)
            .background(if (entry.selected) colors.accentSoft else Color.Transparent)
            .noRippleClickable(onClick = onClick)
            .padding(horizontal = 6.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = ordinal.toString(),
                modifier = Modifier.width(18.dp),
                style = AAText.numeric,
                color = colors.faint,
                textAlign = TextAlign.End,
                maxLines = 1,
            )
            Text(
                text = entry.label,
                modifier = Modifier.weight(1f),
                style = AAText.body.copy(fontWeight = FontWeight.Medium),
                color = colors.ink,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Text(
                text = moneyText(entry.cost),
                style = AAText.numericLarge,
                color = colors.ink,
                maxLines = 1,
            )
        }
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Spacer(modifier = Modifier.width(26.dp))
            Box(
                modifier = Modifier
                    .weight(1f)
                    .height(4.dp)
                    .clip(CircleShape)
                    .background(colors.subtle),
            ) {
                Box(
                    modifier = Modifier
                        .fillMaxWidth(animated)
                        .height(4.dp)
                        .clip(CircleShape)
                        .background(entry.color),
                )
            }
            Text(
                text = percentText(share),
                modifier = Modifier.width(44.dp),
                style = AAText.caption,
                color = colors.muted,
                textAlign = TextAlign.End,
                maxLines = 1,
            )
        }
    }
}
