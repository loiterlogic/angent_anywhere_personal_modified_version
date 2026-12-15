package com.agentsanywhere.app.ui.screens.usage

import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.runtime.*
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import com.agentsanywhere.app.R
import com.agentsanywhere.app.api.ApiException
import com.agentsanywhere.app.api.UsageExportFormat
import com.agentsanywhere.app.api.UsageImportFormat
import com.agentsanywhere.app.api.UsageImportResult
import com.agentsanywhere.app.api.UsageQuery
import com.agentsanywhere.app.feature.usage.UsageController
import com.agentsanywhere.app.feature.usage.UsageFileTooLarge
import com.agentsanywhere.app.ui.designsystem.AABottomSheet
import com.agentsanywhere.app.ui.designsystem.AABottomSheetItem
import com.agentsanywhere.app.ui.designsystem.LocalAAColors
import kotlinx.coroutines.launch

@Composable
internal fun UsageDocuments(
    controller: UsageController, query: UsageQuery, timeZone: String,
    onClose: () -> Unit, onBack: () -> Unit, onImported: () -> Unit,
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var pendingImport by rememberSaveable { mutableStateOf<UsageImportFormat?>(null) }
    var busy by remember { mutableStateOf(false) }
    var importResult by remember { mutableStateOf<UsageImportResult?>(null) }
    var message by remember { mutableStateOf<Int?>(null) }
    var failed by remember { mutableStateOf(false) }
    val openDocument = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        val format = pendingImport
        pendingImport = null
        if (uri == null || format == null || busy) return@rememberLauncherForActivityResult
        scope.launch {
            busy = true
            failed = false
            message = null
            importResult = null
            try {
                controller.import(context, uri, format, timeZone).onSuccess {
                    importResult = it
                    onImported()
                }.onFailure {
                    failed = true
                    message = when {
                        it is UsageFileTooLarge || (it as? ApiException)?.statusCode == 413 -> R.string.usage_import_large
                        (it as? ApiException)?.statusCode == 422 -> R.string.usage_import_invalid
                        else -> R.string.usage_import_error
                    }
                }
            } finally { busy = false }
        }
    }
    val launchers = UsageExportFormat.entries.map { format ->
        rememberLauncherForActivityResult(ActivityResultContracts.CreateDocument(format.mimeType)) { uri ->
            if (uri == null || busy) return@rememberLauncherForActivityResult
            scope.launch {
                busy = true
                importResult = null
                message = null
                try {
                    val result = controller.export(context, uri, query, timeZone, format)
                    failed = result.isFailure
                    message = if (failed) R.string.usage_export_error else R.string.usage_export_success
                } finally { busy = false }
            }
        }
    }
    AABottomSheet(stringResource(R.string.usage_transfer), onClose, dismissEnabled = !busy, onBack = onBack) {
        if (busy) {
            LinearProgressIndicator(
                modifier = Modifier.fillMaxWidth().height(2.dp),
                color = LocalAAColors.current.ink,
                trackColor = LocalAAColors.current.subtle,
            )
        }
        message?.let { UsageHint(stringResource(it), Modifier.internalLiveRegion(), error = failed) }
        importResult?.let { result ->
            UsageHint(stringResource(R.string.usage_import_result, result.inserted, result.records), Modifier.internalLiveRegion())
            result.notices.forEach { UsageHint(it) }
        }
        UsageHeading(stringResource(R.string.usage_export))
        UsageHint(stringResource(R.string.usage_export_hint))
        UsageExportFormat.entries.forEachIndexed { index, format ->
            AABottomSheetItem(stringResource(when (format) {
                UsageExportFormat.Summary -> R.string.usage_export_summary
                UsageExportFormat.Calls -> R.string.usage_export_calls
                UsageExportFormat.Json -> R.string.usage_export_json
            }), enabled = !busy, onClick = { launchers[index].launch("usage-${format.wire}.${format.extension}") })
        }
        UsageHeading(stringResource(R.string.usage_import))
        UsageHint(stringResource(R.string.usage_import_hint))
        UsageImportFormat.entries.forEach { format ->
            AABottomSheetItem(stringResource(when (format) {
                UsageImportFormat.Ledger -> R.string.usage_import_ledger
                UsageImportFormat.Splitrail -> R.string.usage_import_splitrail
                UsageImportFormat.Synthetic -> R.string.usage_import_synthetic
            }), enabled = !busy, onClick = {
                pendingImport = format
                // Some document providers label JSON files as plain text or octet-stream.
                openDocument.launch(arrayOf("application/json", "text/plain", "application/octet-stream"))
            })
        }
    }
}
