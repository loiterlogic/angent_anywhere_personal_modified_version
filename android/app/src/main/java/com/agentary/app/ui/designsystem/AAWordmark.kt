package com.agentary.app.ui.designsystem

import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.sp

@Composable
fun AAWordmark(
    modifier: Modifier = Modifier,
    color: Color = LocalAAColors.current.ink,
    fontSize: TextUnit = 20.sp,
    lineHeight: TextUnit = 24.sp,
    textAlign: TextAlign? = null,
) {
    Text(
        text = "Agentary",
        modifier = modifier,
        color = color,
        fontSize = fontSize,
        fontFamily = AAFont.SerifDisplay,
        fontWeight = FontWeight.SemiBold,
        lineHeight = lineHeight,
        letterSpacing = TextUnit.Unspecified,
        textAlign = textAlign,
        maxLines = 1,
    )
}
