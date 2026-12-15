package com.agentsanywhere.app.ui.screens.usage

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.UsageDisplay
import com.agentsanywhere.app.api.UsageWidget
import com.agentsanywhere.app.ui.designsystem.AABottomSheet
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AAChip
import com.agentsanywhere.app.ui.designsystem.AAIconButton
import com.agentsanywhere.app.ui.designsystem.AARadius
import com.agentsanywhere.app.ui.designsystem.AASwitch
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AATextField
import com.agentsanywhere.app.ui.designsystem.AuthErrorNotice
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.Check
import com.composables.icons.lucide.ChevronDown
import com.composables.icons.lucide.ChevronUp
import com.composables.icons.lucide.Lucide

private val layouts = listOf("simple", "standard", "combined", "icons", "compact")
private val leadMinutes = listOf(5, 10, 15, 30, 60)

@Composable
internal fun UsageDisplayEditor(
    display: UsageDisplay,
    onClose: () -> Unit,
    onBack: () -> Unit,
    busy: Boolean,
    error: Boolean,
    onSave: (UsageDisplay) -> Unit,
) {
    var draft by remember(display) { mutableStateOf(display) }
    var minutes by rememberSaveable(display) { mutableStateOf(display.reminders.minutesBefore.toString()) }
    val interval = minutes.toIntOrNull()?.takeIf { it in 1..120 }
    val canSave = validUsageZone(draft.timeZone) && interval != null
    val hero = draft.widgets.firstOrNull { it.key == "today" } ?: UsageWidget("today", true)
    val others = draft.widgets.filter { it.key != "today" }
    fun widgets(next: List<UsageWidget>) {
        draft = draft.copy(widgets = listOf(hero) + next)
    }
    AABottomSheet(
        title = stringResource(R.string.usage_display),
        onDismissRequest = onClose,
        dismissEnabled = !busy,
        onBack = onBack,
        bottomBar = {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .navigationBarsPadding()
                    .padding(horizontal = 16.dp, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp),
            ) {
                if (error) AuthErrorNotice(stringResource(R.string.usage_save_error))
                AAButton(
                    label = stringResource(R.string.common_save),
                    onClick = {
                        onSave(
                            draft.copy(
                                timeZone = draft.timeZone.trim(),
                                widgets = listOf(hero) + others,
                                reminders = draft.reminders.copy(minutesBefore = requireNotNull(interval)),
                            ),
                        )
                    },
                    modifier = Modifier.fillMaxWidth(),
                    enabled = canSave,
                    loading = busy,
                )
            }
        },
    ) {
        AATextField(
            value = draft.timeZone,
            onValueChange = { draft = draft.copy(timeZone = it) },
            label = stringResource(R.string.usage_zone),
            isError = !validUsageZone(draft.timeZone),
            supportingText = if (!validUsageZone(draft.timeZone)) stringResource(R.string.usage_price_zone_invalid) else null,
            mono = true,
        )
        SectionLabel(stringResource(R.string.usage_layout))
        layouts.forEach { layout ->
            LayoutRow(layout, selected = draft.sidebarLayout == layout) {
                draft = draft.copy(sidebarLayout = layout)
            }
        }
        SectionLabel(stringResource(R.string.usage_widgets))
        Row(
            modifier = Modifier.fillMaxWidth().heightIn(min = 52.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = stringResource(R.string.usage_overview),
                modifier = Modifier.weight(1f),
                style = AAText.body,
                color = LocalAAColors.current.ink,
            )
            Text(
                text = stringResource(R.string.usage_display_hero_fixed),
                style = AAText.caption,
                color = LocalAAColors.current.faint,
            )
        }
        others.forEachIndexed { index, widget ->
            val label = usageWidgetLabel(widget.key)
            Row(
                modifier = Modifier.fillMaxWidth().heightIn(min = 52.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = label,
                    modifier = Modifier.weight(1f),
                    style = AAText.body,
                    color = LocalAAColors.current.ink,
                )
                AASwitch(
                    checked = widget.enabled,
                    onCheckedChange = { enabled ->
                        widgets(others.map { if (it.key == widget.key) it.copy(enabled = enabled) else it })
                    },
                    contentDescription = label,
                )
                AAIconButton(
                    icon = Lucide.ChevronUp,
                    contentDescription = stringResource(R.string.usage_move_up, label),
                    onClick = {
                        val moved = others.toMutableList().apply { add(index - 1, removeAt(index)) }
                        widgets(moved)
                    },
                    enabled = index > 0,
                    iconSize = 18.dp,
                )
                AAIconButton(
                    icon = Lucide.ChevronDown,
                    contentDescription = stringResource(R.string.usage_move_down, label),
                    onClick = {
                        val moved = others.toMutableList().apply { add(index + 1, removeAt(index)) }
                        widgets(moved)
                    },
                    enabled = index < others.lastIndex,
                    iconSize = 18.dp,
                )
            }
        }
        SectionLabel(stringResource(R.string.usage_in_session))
        UsageSwitch(stringResource(R.string.usage_composer), draft.composer, onChange = { draft = draft.copy(composer = it) })
        UsageSwitch(stringResource(R.string.usage_turn_cost), draft.turnCost, onChange = { draft = draft.copy(turnCost = it) })
        SectionLabel(stringResource(R.string.usage_reminders))
        UsageSwitch(
            label = stringResource(R.string.usage_reminders_enabled),
            checked = draft.reminders.enabled,
            onChange = { draft = draft.copy(reminders = draft.reminders.copy(enabled = it)) },
        )
        if (draft.reminders.enabled) {
            Text(
                text = stringResource(R.string.usage_reminders_lead),
                style = AAText.caption,
                color = LocalAAColors.current.faint,
            )
            Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                leadMinutes.forEach { value ->
                    AAChip(
                        label = stringResource(R.string.usage_reminders_minutes_value, value),
                        onClick = {
                            minutes = value.toString()
                            draft = draft.copy(reminders = draft.reminders.copy(minutesBefore = value))
                        },
                        selected = minutes.toIntOrNull() == value,
                        modifier = Modifier.weight(1f),
                    )
                }
            }
            if (interval == null) UsageHint(stringResource(R.string.usage_display_invalid), error = true)
            UsageSwitch(
                label = stringResource(R.string.usage_reminders_popup),
                checked = draft.reminders.popup,
                onChange = { draft = draft.copy(reminders = draft.reminders.copy(popup = it)) },
            )
            UsageSwitch(
                label = stringResource(R.string.usage_reminders_notification),
                checked = draft.reminders.notification,
                onChange = { draft = draft.copy(reminders = draft.reminders.copy(notification = it)) },
            )
            if (draft.reminders.popup) {
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    listOf(
                        stringResource(R.string.usage_position_top) to "top-center",
                        stringResource(R.string.usage_position_bottom) to "bottom-center",
                    ).forEach { (label, position) ->
                        AAChip(
                            label = label,
                            onClick = { draft = draft.copy(reminders = draft.reminders.copy(position = position)) },
                            selected = draft.reminders.position.startsWith(position.substringBefore('-')),
                            modifier = Modifier.weight(1f),
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun SectionLabel(text: String) {
    Text(
        text = text,
        modifier = Modifier.padding(top = 12.dp),
        style = AAText.label,
        color = LocalAAColors.current.faint,
    )
}

/** One option per row with a wireframe of the hero it produces; the preview is the option. */
@Composable
private fun LayoutRow(layout: String, selected: Boolean, onClick: () -> Unit) {
    val colors = LocalAAColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .heightIn(min = 56.dp)
            .clip(AARadius.Control)
            .background(if (selected) colors.accentSoft else Color.Transparent)
            .noRippleClickable(onClick = onClick)
            .padding(horizontal = 10.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        LayoutThumbnail(layout)
        Text(
            text = usageLayoutLabel(layout),
            modifier = Modifier.weight(1f),
            style = AAText.body.copy(fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal),
            color = colors.ink,
        )
        if (selected) {
            Icon(Lucide.Check, contentDescription = null, tint = colors.ink, modifier = Modifier.size(18.dp))
        } else {
            Spacer(modifier = Modifier.size(18.dp))
        }
    }
}

@Composable
private fun LayoutThumbnail(layout: String) {
    val colors = LocalAAColors.current
    val shape = RoundedCornerShape(6.dp)
    Box(
        modifier = Modifier
            .size(width = 64.dp, height = 40.dp)
            .clip(shape)
            .background(colors.surface)
            .border(1.dp, colors.border, shape)
            .padding(6.dp),
    ) {
        Column(verticalArrangement = Arrangement.spacedBy(3.dp)) {
            Box(
                modifier = Modifier
                    .width(if (layout == "compact") 16.dp else 28.dp)
                    .height(6.dp)
                    .clip(CircleShape)
                    .background(colors.ink),
            )
            when (layout) {
                "simple" -> Unit
                "combined" -> Box(
                    modifier = Modifier.fillMaxWidth().height(3.dp).clip(CircleShape).background(colors.faint),
                )
                "icons" -> Row(horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                    repeat(4) {
                        Box(modifier = Modifier.size(5.dp).clip(CircleShape).background(colors.muted))
                    }
                }
                "compact" -> Row(
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(3.dp),
                ) {
                    repeat(3) {
                        Box(
                            modifier = Modifier.width(9.dp).height(3.dp).clip(CircleShape).background(colors.faint),
                        )
                    }
                }
                else -> Row(horizontalArrangement = Arrangement.spacedBy(3.dp)) {
                    repeat(4) {
                        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Box(
                                modifier = Modifier.width(9.dp).height(3.dp).clip(CircleShape).background(colors.ink),
                            )
                            Box(
                                modifier = Modifier.width(9.dp).height(2.dp).clip(CircleShape).background(colors.faint),
                            )
                        }
                    }
                }
            }
        }
    }
}
