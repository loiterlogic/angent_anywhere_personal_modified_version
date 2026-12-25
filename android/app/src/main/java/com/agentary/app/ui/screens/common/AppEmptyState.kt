package com.agentary.app.ui.screens.common

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agentary.app.ui.designsystem.AAButton
import com.agentary.app.ui.designsystem.AAButtonStyle
import com.agentary.app.ui.designsystem.AASurfacePanel
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.LocalAAColors

@Composable
fun AppEmptyState(
    message: String,
    buttonLabel: String? = null,
    buttonIcon: ImageVector? = null,
    onButtonClick: (() -> Unit)? = null,
    contentOffsetY: Dp = 0.dp,
    modifier: Modifier = Modifier,
) {
    val colors = LocalAAColors.current

    Column(
        modifier = modifier
            .fillMaxSize()
            .offset(y = contentOffsetY)
            .padding(horizontal = 20.dp, vertical = 28.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        AASurfacePanel(
            glow = true,
            modifier = Modifier.widthIn(max = 380.dp).fillMaxWidth(),
        ) {
            Column(
                modifier = Modifier.fillMaxWidth().padding(horizontal = 22.dp, vertical = 28.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.Center,
            ) {
                Text(
                    text = message,
                    modifier = Modifier.widthIn(max = 294.dp),
                    color = colors.ink,
                    style = AAText.sectionTitle,
                    textAlign = TextAlign.Center,
                )
                if (buttonLabel != null && onButtonClick != null) {
                    Spacer(Modifier.height(18.dp))
                    AAButton(
                        label = buttonLabel,
                        onClick = onButtonClick,
                        style = AAButtonStyle.Primary,
                        icon = buttonIcon,
                        height = 44.dp,
                    )
                }
            }
        }
    }
}
