package com.agentary.app.ui.screens.usage

import android.content.Context
import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.api.UsagePeriod
import com.agentary.app.ui.designsystem.AAButton
import com.agentary.app.ui.designsystem.AAButtonStyle
import com.agentary.app.ui.designsystem.AADropdownMenu
import com.agentary.app.ui.designsystem.AAMotion
import com.agentary.app.ui.designsystem.AARadius
import com.agentary.app.ui.designsystem.AASpace
import com.agentary.app.ui.designsystem.AASurfaceCard
import com.agentary.app.ui.designsystem.AASwitch
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.aaSpec
import com.agentary.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.ChevronDown
import com.composables.icons.lucide.Lucide

/** `.aa-surface-card`: 16dp card, hairline border, 16dp inset. */
@Composable
internal fun UsageCard(
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    AASurfaceCard(modifier = modifier) {
        Column(
            modifier = Modifier.padding(AASpace.CardInset),
            verticalArrangement = Arrangement.spacedBy(10.dp),
            content = content,
        )
    }
}

@Composable
internal fun UsageHeading(
    text: String,
    modifier: Modifier = Modifier,
    trailing: String? = null,
) {
    val colors = LocalAAColors.current
    Row(modifier = modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(
            text = text,
            modifier = Modifier.weight(1f).semantics { heading() },
            style = AAText.cardTitle,
            color = colors.ink,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        trailing?.let { Text(text = it, style = AAText.caption, color = colors.faint) }
    }
}

/** Card title with an optional action slot on the right, matching the desktop ChartCard/Widget header. */
@Composable
internal fun UsageCardHeader(
    title: String,
    modifier: Modifier = Modifier,
    actions: (@Composable () -> Unit)? = null,
) {
    val colors = LocalAAColors.current
    Row(
        modifier = modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Text(
            text = title,
            modifier = Modifier.weight(1f).semantics { heading() },
            style = AAText.cardTitle,
            color = colors.ink,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        actions?.invoke()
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

private fun UsagePeriod.labelRes(): Int = when (this) {
    UsagePeriod.Today -> R.string.usage_today
    UsagePeriod.Week -> R.string.usage_week
    UsagePeriod.Month -> R.string.usage_month
    UsagePeriod.NinetyDays -> R.string.usage_quarter
    UsagePeriod.All -> R.string.usage_all
    UsagePeriod.Custom -> R.string.usage_custom
}

@Composable
internal fun UsagePeriod.label(): String = stringResource(labelRes())

/** Horizontally scrollable desktop-style segmented control for the report period. */
@Composable
internal fun UsagePeriodTabs(
    period: UsagePeriod,
    onSelect: (UsagePeriod) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalAAColors.current
    val scrollState = rememberScrollState()
    val shape = RoundedCornerShape(8.dp)
    Box(modifier = modifier.fillMaxWidth().height(AASpace.Touch)) {
        Box(
            modifier = Modifier
                .matchParentSize()
                .padding(vertical = 4.dp)
                .clip(RoundedCornerShape(11.dp))
                .background(colors.subtle),
        )
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(AASpace.Touch)
                .horizontalScroll(scrollState)
                .padding(horizontal = 2.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(1.dp),
        ) {
            UsagePeriod.entries.forEach { item ->
                val selected = item == period
                Box(
                    modifier = Modifier
                        .height(AASpace.Touch)
                        .padding(vertical = 4.dp, horizontal = 1.dp)
                        .clip(shape)
                        .then(
                            if (selected) {
                                Modifier
                                    .shadow(
                                        elevation = if (colors.isDark) 0.dp else 1.dp,
                                        shape = shape,
                                        ambientColor = colors.appShadow,
                                        spotColor = colors.appShadow,
                                    )
                                    .background(colors.surface)
                                    .border(1.dp, colors.border, shape)
                            } else {
                                Modifier
                            },
                        )
                        .noRippleClickable(role = Role.Tab) { onSelect(item) }
                        .padding(horizontal = 12.dp),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = stringResource(item.labelRes()),
                        style = AAText.secondary.copy(
                            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium,
                        ),
                        color = if (selected) colors.ink else colors.muted,
                        maxLines = 1,
                        softWrap = false,
                    )
                }
            }
        }
    }
}

/**
 * Desktop `DropdownSelect` trigger on a 44dp touch target: input background,
 * hairline border, terracotta ring while open, and an ivory [AADropdownMenu].
 */
@Composable
internal fun UsageFilterDropdown(
    label: String,
    enabled: Boolean,
    modifier: Modifier = Modifier,
    content: @Composable (close: () -> Unit) -> Unit,
) {
    val colors = LocalAAColors.current
    var expanded by remember { mutableStateOf(false) }
    val borderColor by animateColorAsState(
        targetValue = if (expanded) colors.accent else colors.border,
        animationSpec = aaSpec(AAMotion.fade()),
        label = "usage-dropdown-border",
    )
    Box(modifier = modifier) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .heightIn(min = AASpace.Touch)
                .clip(AARadius.Control)
                .background(colors.input)
                .border(1.dp, borderColor, AARadius.Control)
                .noRippleClickable(enabled = enabled, role = Role.Button) {
                    if (enabled) expanded = !expanded
                }
                .padding(horizontal = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Text(
                text = label,
                modifier = Modifier.weight(1f),
                style = AAText.body.copy(fontWeight = FontWeight.Medium),
                color = if (enabled) colors.ink else colors.muted.copy(alpha = 0.55f),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Icon(
                imageVector = Lucide.ChevronDown,
                contentDescription = null,
                tint = colors.muted.copy(alpha = if (enabled) 1f else 0.45f),
                modifier = Modifier.size(14.dp),
            )
        }
        AADropdownMenu(
            expanded = expanded && enabled,
            onDismissRequest = { expanded = false },
        ) {
            content { expanded = false }
        }
    }
}

/** Localized agent name without needing a composable context (safe inside list transforms). */
internal fun toolLabelFor(context: Context, key: String): String = when (key) {
    "codex" -> context.getString(R.string.usage_tool_codex)
    "antigravity" -> context.getString(R.string.usage_tool_antigravity)
    "dsh" -> context.getString(R.string.usage_tool_dsh)
    "claude" -> context.getString(R.string.usage_tool_claude)
    else -> key
}

@Composable
internal fun weekdays(): List<String> = listOf(
    R.string.usage_mon, R.string.usage_tue, R.string.usage_wed, R.string.usage_thu,
    R.string.usage_fri, R.string.usage_sat, R.string.usage_sun,
).map { stringResource(it) }
