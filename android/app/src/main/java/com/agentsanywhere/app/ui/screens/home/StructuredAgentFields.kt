package com.agentsanywhere.app.ui.screens.home

import androidx.compose.animation.animateColorAsState
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.ui.designsystem.AAChip
import com.agentsanywhere.app.ui.designsystem.AAMotion
import com.agentsanywhere.app.ui.designsystem.AASpace
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.AATextField
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.aaSpec
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.Check
import com.composables.icons.lucide.Lucide
import org.json.JSONObject

/** 20dp self-drawn check row (44dp tall touch target) that replaces Material's Checkbox. */
@Composable
internal fun AgentCheckRow(
    label: String,
    checked: Boolean,
    enabled: Boolean,
    onCheckedChange: (Boolean) -> Unit,
    modifier: Modifier = Modifier,
) {
    val colors = LocalAAColors.current
    val boxColor by animateColorAsState(
        targetValue = if (checked) colors.ink else Color.Transparent,
        animationSpec = aaSpec(AAMotion.snappy()),
        label = "agent-check",
    )
    Row(
        modifier = modifier
            .fillMaxWidth()
            .heightIn(min = AASpace.Touch)
            .clip(RoundedCornerShape(12.dp))
            .noRippleClickable(enabled = enabled, role = Role.Checkbox) { onCheckedChange(!checked) }
            .padding(horizontal = 12.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(
            modifier = Modifier
                .size(20.dp)
                .clip(RoundedCornerShape(8.dp))
                .background(boxColor)
                .border(1.dp, if (checked) colors.ink else colors.borderStrong, RoundedCornerShape(8.dp)),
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
            color = if (enabled) colors.ink else colors.faint,
            maxLines = 2,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
internal fun StructuredAgentFields(schema: JSONObject, values: Map<String, Any>, enabled: Boolean, change: (String, Any?) -> Unit) {
    val properties = schema.optJSONObject("properties") ?: return
    val colors = LocalAAColors.current
    Column(verticalArrangement = Arrangement.spacedBy(AASpace.Md)) {
        for (key in properties.keys().asSequence().toList()) {
            val field = properties.getJSONObject(key)
            val value = values[key]
            Column(verticalArrangement = Arrangement.spacedBy(AASpace.Sm)) {
                Text(field.optString("title", key), style = AAText.cardTitle, color = colors.ink)
                field.optString("description").takeIf { it.isNotEmpty() }?.let {
                    Text(it, style = AAText.secondary, color = colors.muted)
                }
                when {
                    field.optString("type") == "boolean" -> AgentCheckRow(
                        label = field.optString("title", key),
                        checked = value == true,
                        enabled = enabled,
                        onCheckedChange = { change(key, it) },
                    )
                    field.has("enum") -> {
                        val options = field.getJSONArray("enum")
                        val names = field.optJSONArray("enumNames")
                        for (i in 0 until options.length()) {
                            val item = options.getString(i)
                            AAChip(
                                label = names?.optString(i) ?: item,
                                onClick = { change(key, item) },
                                selected = value == item,
                                enabled = enabled,
                            )
                        }
                    }
                    field.optString("type") == "array" -> {
                        val options = field.optJSONObject("items")?.optJSONArray("enum")
                        for (i in 0 until (options?.length() ?: 0)) {
                            val item = options!!.getString(i)
                            val list = (value as? org.json.JSONArray)?.let { array -> (0 until array.length()).map { array.getString(it) } }.orEmpty()
                            AgentCheckRow(
                                label = item,
                                checked = item in list,
                                enabled = enabled,
                                onCheckedChange = { checked -> change(key, org.json.JSONArray(if (checked) list + item else list - item)) },
                            )
                        }
                    }
                    else -> AATextField(
                        value = value?.toString().orEmpty(),
                        onValueChange = { text ->
                            change(key, if (field.optString("type") in setOf("number", "integer")) text.toDoubleOrNull() ?: text.takeIf { it.isNotEmpty() } else text)
                        },
                        enabled = enabled,
                        modifier = Modifier.fillMaxWidth(),
                    )
                }
            }
        }
    }
}
