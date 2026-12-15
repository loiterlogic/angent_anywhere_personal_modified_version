package com.agentsanywhere.app.ui.screens.sessiondetail

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.feature.files.deliverableFileReferences
import com.agentsanywhere.app.feature.files.fileExtension
import com.agentsanywhere.app.feature.files.fileNameFromRemotePath
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import com.agentsanywhere.app.ui.designsystem.noRippleClickable
import com.composables.icons.lucide.ChevronRight
import com.composables.icons.lucide.File
import com.composables.icons.lucide.FileCode
import com.composables.icons.lucide.FileSpreadsheet
import com.composables.icons.lucide.FileText
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.Presentation

/**
 * Cards for the documents an agent message links to (reports, decks, sheets,
 * HTML pages). Tapping one opens the file preview page, which also offers
 * Download, Share and Open with.
 */
@Composable
internal fun GeneratedFileCards(
    markdown: String,
    onOpenFile: (String) -> Unit,
) {
    val files = remember(markdown) { deliverableFileReferences(markdown) }
    if (files.isEmpty()) return
    Column(
        modifier = Modifier.padding(horizontal = 4.dp),
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        files.forEach { path -> GeneratedFileCard(path = path, onClick = { onOpenFile(path) }) }
    }
}

@Composable
private fun GeneratedFileCard(path: String, onClick: () -> Unit) {
    val colors = LocalAAColors.current
    val extension = fileExtension(path)
    val icon = fileCardIcon(extension)
    val shape = RoundedCornerShape(12.dp)
    Row(
        modifier = Modifier
            .widthIn(max = 420.dp)
            .fillMaxWidth()
            .clip(shape)
            .background(colors.sessionMessageBubble)
            .border(1.dp, colors.border, shape)
            .noRippleClickable(onClick = onClick)
            .padding(horizontal = 12.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp),
    ) {
        Box(
            modifier = Modifier
                .size(36.dp)
                .clip(RoundedCornerShape(12.dp))
                .background(colors.subtle),
            contentAlignment = Alignment.Center,
        ) {
            Icon(icon, contentDescription = null, tint = colors.inkSoft, modifier = Modifier.size(20.dp))
        }
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = fileNameFromRemotePath(path),
                color = colors.ink,
                style = com.agentsanywhere.app.ui.designsystem.AAText.body.copy(fontWeight = FontWeight.SemiBold),
                maxLines = 1,
                overflow = TextOverflow.MiddleEllipsis,
            )
            Text(
                text = listOf(extension.uppercase(), stringResource(R.string.file_preview_card_hint))
                    .filter { it.isNotBlank() }
                    .joinToString(" · "),
                color = colors.muted,
                style = com.agentsanywhere.app.ui.designsystem.AAText.caption,
                maxLines = 1,
            )
        }
        Icon(Lucide.ChevronRight, contentDescription = null, tint = colors.faint, modifier = Modifier.size(16.dp))
    }
}

/** File types read as one monochrome family; colour no longer carries the category. */
private fun fileCardIcon(extension: String): ImageVector {
    return when (extension) {
        "pdf" -> Lucide.FileText
        "doc", "docx", "rtf", "odt", "pages" -> Lucide.FileText
        "ppt", "pptx", "pps", "ppsx", "odp", "key" -> Lucide.Presentation
        "xls", "xlsx", "xlsm", "ods", "numbers", "csv", "tsv" -> Lucide.FileSpreadsheet
        "html", "htm", "epub" -> Lucide.FileCode
        else -> Lucide.File
    }
}
