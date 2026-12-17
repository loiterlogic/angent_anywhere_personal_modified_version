package com.agentsanywhere.app.ui.screens.usage

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.UsageBudget
import com.agentsanywhere.app.api.UsageBudgetPeriod
import com.agentsanywhere.app.api.UsageBudgetState
import com.agentsanywhere.app.api.parseUsageBudgetLimit
import com.agentsanywhere.app.api.parseUsageBudgetThresholds
import com.agentsanywhere.app.ui.designsystem.AABottomSheet
import com.agentsanywhere.app.ui.designsystem.AAButton
import com.agentsanywhere.app.ui.designsystem.AAButtonStyle
import com.agentsanywhere.app.ui.designsystem.AAChip
import com.agentsanywhere.app.ui.designsystem.AASkeleton
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AATextField
import com.agentsanywhere.app.ui.designsystem.AuthErrorNotice
import com.agentsanywhere.app.ui.designsystem.LocalAAColors

/**
 * Compact budget card for the usage page. The Server computes [UsageBudgetState.percent]
 * and [UsageBudgetState.spentCny]; this card only lays them out and opens the editor.
 */
@Composable
internal fun UsageBudgetCard(
    state: UsageBudgetState?,
    loading: Boolean,
    error: Boolean,
    busy: Boolean,
    onEdit: () -> Unit,
    onRetry: () -> Unit,
) {
    val colors = LocalAAColors.current
    UsageCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            UsageHeading(stringResource(R.string.usage_budget_title), Modifier.weight(1f))
            when {
                state?.hasBudget == true -> UsageButton(
                    label = stringResource(R.string.usage_budget_edit),
                    onClick = onEdit,
                    enabled = !busy,
                    style = AAButtonStyle.Ghost,
                )
                state != null -> UsageButton(
                    label = stringResource(R.string.usage_budget_set),
                    onClick = onEdit,
                    enabled = !busy,
                    style = AAButtonStyle.Ghost,
                )
            }
        }
        when {
            state == null && loading -> AASkeleton(modifier = Modifier.fillMaxWidth().height(44.dp))
            state == null && error -> Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                UsageHint(stringResource(R.string.usage_budget_load_error), error = true)
                UsageButton(label = stringResource(R.string.common_retry), onClick = onRetry)
            }
            state == null -> UsageHint(stringResource(R.string.usage_budget_none))
            state.budget == null -> UsageHint(stringResource(R.string.usage_budget_none))
            else -> {
                val budget = requireNotNull(state.budget)
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.Bottom,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    UsageNumber(moneyText(state.spentCny), large = true)
                    Text(
                        text = stringResource(
                            R.string.usage_budget_limit_detail,
                            moneyText(budget.limitCny),
                            percentText(state.percent / 100.0),
                        ),
                        modifier = Modifier.weight(1f).padding(bottom = 4.dp),
                        style = AAText.caption,
                        color = colors.muted,
                    )
                }
                LinearProgressIndicator(
                    progress = { state.ratio },
                    color = if (state.reachedThreshold) colors.signalDanger else colors.ink,
                    trackColor = colors.subtle,
                    modifier = Modifier.fillMaxWidth().height(4.dp),
                )
                when {
                    !budget.enabled -> UsageHint(stringResource(R.string.usage_budget_off))
                    state.reachedThreshold -> Text(
                        text = stringResource(R.string.usage_budget_reached, state.thresholdReached),
                        style = AAText.caption,
                        color = colors.signalDanger,
                    )
                }
            }
        }
    }
}

/**
 * Editor for the single rolling budget. The Server accepts a positive limit,
 * 1 to 10 whole thresholds between 1 and 1000, and a day/week/month period;
 * invalid text keeps Save disabled instead of sending a request it will reject.
 */
@Composable
internal fun UsageBudgetEditor(
    budget: UsageBudget?,
    busy: Boolean,
    error: Boolean,
    onClose: () -> Unit,
    onSave: (UsageBudget) -> Unit,
) {
    var period by rememberSaveable(budget) {
        mutableStateOf(budget?.period ?: UsageBudgetPeriod.Month)
    }
    var limitText by rememberSaveable(budget) {
        mutableStateOf(budget?.limitText.orEmpty())
    }
    var thresholdsText by rememberSaveable(budget) {
        mutableStateOf(budget?.thresholds?.joinToString(", ") ?: "80, 100")
    }
    var enabled by rememberSaveable(budget) { mutableStateOf(budget?.enabled ?: true) }
    val limit = parseUsageBudgetLimit(limitText)
    val thresholds = parseUsageBudgetThresholds(thresholdsText)
    val canSave = limit != null && thresholds != null && !busy
    AABottomSheet(
        title = stringResource(if (budget == null) R.string.usage_budget_set else R.string.usage_budget_edit),
        onDismissRequest = onClose,
        dismissEnabled = !busy,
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
                        val parsedLimit = limit ?: return@AAButton
                        val parsedThresholds = thresholds ?: return@AAButton
                        onSave(
                            UsageBudget(
                                period = period,
                                limitCny = parsedLimit,
                                thresholds = parsedThresholds,
                                enabled = enabled,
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
        Text(
            text = stringResource(R.string.usage_budget_period),
            style = AAText.caption,
            color = LocalAAColors.current.faint,
        )
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            UsageBudgetPeriod.entries.forEach { option ->
                AAChip(
                    label = budgetPeriodLabel(option),
                    onClick = { period = option },
                    selected = period == option,
                    modifier = Modifier.weight(1f),
                )
            }
        }
        AATextField(
            value = limitText,
            onValueChange = { limitText = it },
            label = stringResource(R.string.usage_budget_limit),
            isError = limitText.isNotBlank() && limit == null,
            supportingText = if (limitText.isNotBlank() && limit == null) {
                stringResource(R.string.usage_budget_limit_invalid)
            } else {
                null
            },
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Decimal),
            mono = true,
        )
        AATextField(
            value = thresholdsText,
            onValueChange = { thresholdsText = it },
            label = stringResource(R.string.usage_budget_thresholds),
            isError = thresholds == null,
            supportingText = stringResource(
                if (thresholds == null) R.string.usage_budget_thresholds_invalid else R.string.usage_budget_thresholds_hint,
            ),
            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Text),
            mono = true,
        )
        UsageSwitch(
            label = stringResource(R.string.usage_budget_alert),
            checked = enabled,
            onChange = { enabled = it },
        )
    }
}

@Composable
private fun budgetPeriodLabel(period: UsageBudgetPeriod): String = stringResource(
    when (period) {
        UsageBudgetPeriod.Day -> R.string.usage_today
        UsageBudgetPeriod.Week -> R.string.usage_week
        UsageBudgetPeriod.Month -> R.string.usage_month
    },
)
