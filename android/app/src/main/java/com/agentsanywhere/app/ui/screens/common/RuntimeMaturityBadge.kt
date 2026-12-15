package com.agentsanywhere.app.ui.screens.common

import androidx.compose.foundation.border
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.feature.sessions.RuntimeMaturityBadge
import com.agentsanywhere.app.feature.sessions.runtimeMaturityBadge
import com.agentsanywhere.app.ui.designsystem.AAText
import com.agentsanywhere.app.ui.designsystem.LocalAAColors

/** "Beta" / "Experimental" for a runtime's maturity; null for stable or unknown. */
@Composable
fun runtimeMaturityLabel(maturity: String?): String? = when (runtimeMaturityBadge(maturity)) {
    RuntimeMaturityBadge.Beta -> stringResource(R.string.runtime_maturity_beta)
    RuntimeMaturityBadge.Experimental -> stringResource(R.string.runtime_maturity_experimental)
    null -> null
}

/** Shown beside a runtime's status, never instead of it. Stable shows nothing. */
@Composable
fun RuntimeMaturityBadge(maturity: String?, modifier: Modifier = Modifier) {
    val badge = runtimeMaturityBadge(maturity) ?: return
    val label = runtimeMaturityLabel(maturity) ?: return
    val description = stringResource(
        when (badge) {
            RuntimeMaturityBadge.Beta -> R.string.runtime_maturity_beta_description
            RuntimeMaturityBadge.Experimental -> R.string.runtime_maturity_experimental_description
        },
    )
    val colors = LocalAAColors.current
    Text(
        text = label,
        modifier = modifier
            .border(1.dp, colors.muted.copy(alpha = 0.45f), CircleShape)
            .padding(horizontal = 7.dp, vertical = 2.dp)
            .semantics { contentDescription = "$label. $description" },
        color = colors.muted,
        style = AAText.caption.copy(fontWeight = FontWeight.SemiBold),
        maxLines = 1,
    )
}
