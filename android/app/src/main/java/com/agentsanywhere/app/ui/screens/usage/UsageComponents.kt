package com.agentsanywhere.app.ui.screens.usage

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.UsageDimension
import com.agentsanywhere.app.api.UsagePeriod
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AAMotion
import com.agentsanywhere.app.ui.designsystem.AARadius
import com.agentsanywhere.app.ui.designsystem.AASurfaceCard
import com.agentsanywhere.app.ui.designsystem.AASwitch
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.aaSpec
import com.composables.icons.lucide.Check
import com.composables.icons.lucide.Lucide

/** `.aa-surface-card`: 16dp card, hairline border, 14dp inset. */
@Composable
internal fun UsageCard(content: @Composable ColumnScope.() -> Unit) {
    AASurfaceCard {
        Column(
            modifier = Modifier.padding(14.dp),
            verticalArrangement = Arrangement.spacedBy(10.dp),
            content = content,
        )
    }
}

@Composable
internal fun UsageHeading(text: String, modifier: Modifier = Modifier, trailing: String? = null) {
    val colors = LocalAAColors.current
    Row(modifier = modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(
            text = text,
            modifier = Modifier.weight(1f).semantics { heading() },
            style = AAText.cardTitle,
            color = colors.ink,
        )
        trailing?.let { Text(text = it, style = AAText.caption, color = colors.faint) }
    }
}

@Composable
internal fun UsageHint(text: String, modifier: Modifier = Modifier, error: Boolean = false) {
    val colors = LocalAAColors.current
    Text(
        text = text,
        modifier = modifier,
        style = AAText.secondary,
        color = if (error) colors.errorText else colors.muted,
    )
}

/** Mono tabular figure; `large` is the hero size. */
@Composable
internal fun UsageNumber(text: String, modifier: Modifier = Modifier, large: Boolean = false) {
    Text(
        text = text,
        modifier = modifier,
        style = if (large) AAText.heroValue else AAText.numericLarge,
        color = LocalAAColors.current.ink,
    )
}

@Composable
internal fun UsageButton(
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    loading: Boolean = false,
    style: AAButtonStyle = AAButtonStyle.Secondary,
    icon: ImageVector? = null,
) = AAButton(
    label = label,
    onClick = onClick,
    modifier = modifier,
    style = style,
    enabled = enabled,
    loading = loading,
    icon = icon,
    height = 44.dp,
)

@Composable
internal fun UsageSwitch(
    label: String,
    checked: Boolean,
    onChange: (Boolean) -> Unit,
    description: String? = null,
) {
    val colors = LocalAAColors.current
    Row(
        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(text = label, style = AAText.body, color = colors.ink)
            description?.let { Text(text = it, style = AAText.caption, color = colors.muted) }
        }
        AASwitch(
            checked = checked,
            onCheckedChange = onChange,
            contentDescription = label,
        )
    }
}

/** 48dp check row with a 20dp box, in place of Material's Checkbox. */
@Composable
internal fun UsageToggle(
    label: String,
    checked: Boolean,
    onChange: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalAAColors.current
    val fill by animateColorAsState(
        targetValue = if (checked) colors.ink else Color.Transparent,
        animationSpec = aaSpec(AAMotion.snappy()),
        label = "usage-toggle",
    )
    val boxShape = RoundedCornerShape(6.dp)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = 48.dp)
            .clip(AARadius.Control)
            .toggleable(
                value = checked,
                role = Role.Checkbox,
                interactionSource = remember { MutableInteractionSource() },
                indication = null,
                onValueChange = { onChange() },
            )
            .padding(horizontal = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(
            modifier = Modifier
                .size(20.dp)
                .clip(boxShape)
                .background(fill)
                .border(1.5.dp, if (checked) colors.ink else colors.borderStrong, boxShape),
            contentAlignment = Alignment.Center,
        ) {
            if (checked) {
                Icon(
                    imageVector = Lucide.Check,
                    contentDescription = null,
                    tint = colors.onPrimaryAction,
                    modifier = Modifier.size(14.dp),
                )
            }
        }
        Text(
            text = label,
            style = AAText.body,
            color = colors.ink,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
internal fun UsagePeriod.label() = stringResource(when (this) {
    UsagePeriod.Today -> R.string.usage_today
    UsagePeriod.Week -> R.string.usage_week
    UsagePeriod.Month -> R.string.usage_month
    UsagePeriod.NinetyDays -> R.string.usage_quarter
    UsagePeriod.All -> R.string.usage_all
    UsagePeriod.Custom -> R.string.usage_custom
})

@Composable
internal fun UsageDimension.label() = stringResource(when (this) {
    UsageDimension.Tool -> R.string.usage_tools
    UsageDimension.Model -> R.string.usage_models
    UsageDimension.Project -> R.string.usage_projects
    UsageDimension.Channel -> R.string.usage_channels
    UsageDimension.Group -> R.string.usage_groups
})

@Composable
internal fun UsageDimension.valueLabel(key: String): String = if (this == UsageDimension.Tool) when (key) {
    "codex" -> stringResource(R.string.usage_tool_codex)
    "antigravity" -> stringResource(R.string.usage_tool_antigravity)
    "dsh" -> stringResource(R.string.usage_tool_dsh)
    "raccoon" -> stringResource(R.string.usage_tool_raccoon)
    else -> key
} else key

@Composable
internal fun usageWidgetLabel(key: String) = stringResource(when (key) {
    "today" -> R.string.usage_overview
    "models" -> R.string.usage_models
    else -> R.string.usage_peak_status
})

@Composable
internal fun usageLayoutLabel(layout: String) = stringResource(when (layout) {
    "icons" -> R.string.usage_layout_icons
    "combined" -> R.string.usage_layout_combined
    "simple" -> R.string.usage_layout_simple
    "compact" -> R.string.usage_layout_compact
    else -> R.string.usage_layout_standard
})

@Composable
internal fun weekdays(): List<String> = listOf(R.string.usage_mon, R.string.usage_tue, R.string.usage_wed, R.string.usage_thu,
    R.string.usage_fri, R.string.usage_sat, R.string.usage_sun).map { stringResource(it) }
