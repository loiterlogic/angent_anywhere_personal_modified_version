package com.agentary.app.ui.screens.sessiondetail

import android.os.SystemClock
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Icon
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.agentary.app.R
import com.agentary.app.feature.sessiondetail.ApprovalDiffSummary
import com.agentary.app.feature.sessiondetail.RuntimeNotice
import com.agentary.app.feature.sessiondetail.resolvedKind
import com.agentary.app.feature.sessiondetail.approvalArgs
import com.agentary.app.feature.sessiondetail.approvalCommand
import com.agentary.app.feature.sessiondetail.approvalCwd
import com.agentary.app.feature.sessiondetail.approvalDiff
import com.agentary.app.feature.sessiondetail.approvalDiffSummary
import com.agentary.app.feature.sessiondetail.approvalReason
import com.agentary.app.feature.sessiondetail.compactState
import com.agentary.app.feature.sessiondetail.contextCode
import com.agentary.app.feature.sessiondetail.countdownRemainingMillis
import com.agentary.app.feature.sessiondetail.formatResetCountdown
import com.agentary.app.feature.sessiondetail.resetsAtMillis
import com.agentary.app.feature.sessiondetail.retryAttempt
import com.agentary.app.feature.sessiondetail.securityWarningText
import com.agentary.app.ui.designsystem.LocalAAColors
import com.agentary.app.ui.designsystem.AAText
import com.agentary.app.ui.designsystem.noRippleClickable
import com.agentary.app.ui.designsystem.runtimeErrorText
import com.composables.icons.lucide.ChevronDown
import com.composables.icons.lucide.ChevronUp
import com.composables.icons.lucide.Copy
import com.composables.icons.lucide.Lucide
import com.composables.icons.lucide.TriangleAlert
import kotlinx.coroutines.delay

/**
 * Display fields shared by the three runtimes' approval cards
 * (`docs/api/session-run-targets.md`): command + args, cwd/reason,
 * security warning (Antigravity), and Codex file-change diff summary/diff.
 */
@Composable
internal fun ApprovalNoticeDetails(
    notice: RuntimeNotice,
    darkMode: Boolean,
    modifier: Modifier = Modifier,
) {
    val colors = LocalAAColors.current
    val command = notice.approvalCommand()
    val args = notice.approvalArgs()
    val cwd = notice.approvalCwd()
    val reason = notice.approvalReason()
    val warning = notice.securityWarningText()
    val diff = notice.approvalDiff()
    val summary = notice.approvalDiffSummary()
    if (command == null && args.isEmpty() && cwd == null && reason == null && warning == null &&
        diff == null && summary == null
    ) return
    Column(modifier = modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        warning?.let { SecurityWarningBanner(it) }
        command?.let { NoticeCommandBlock(it, darkMode) }
        if (args.isNotEmpty()) {
            Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(
                    text = stringResource(R.string.session_notice_approval_args),
                    color = colors.muted,
                    style = AAText.label,
                )
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .clip(RoundedCornerShape(10.dp))
                        .background(colors.well)
                        .padding(horizontal = 10.dp, vertical = 8.dp),
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                ) {
                    args.forEachIndexed { index, arg ->
                        Text(
                            text = "[$index] $arg",
                            color = colors.inkSoft,
                            style = AAText.code,
                            maxLines = 2,
                            overflow = TextOverflow.Ellipsis,
                        )
                    }
                }
            }
        }
        cwd?.let { NoticeKeyValue(stringResource(R.string.session_notice_approval_cwd), it, mono = true) }
        reason?.let { NoticeKeyValue(stringResource(R.string.session_notice_approval_reason), it) }
        summary?.let { ApprovalDiffSummaryBlock(it, diff, darkMode) }
        if (summary == null && diff != null) {
            ApprovalDiffBlock(diff, darkMode)
        }
    }
}

@Composable
private fun SecurityWarningBanner(text: String) {
    val colors = LocalAAColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(10.dp))
            .background(colors.signalWarmSoft)
            .border(1.dp, colors.signalWarmBorder, RoundedCornerShape(10.dp))
            .padding(horizontal = 10.dp, vertical = 8.dp),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.Top,
    ) {
        Icon(
            imageVector = Lucide.TriangleAlert,
            contentDescription = null,
            tint = colors.noticeWarning,
            modifier = Modifier.size(16.dp),
        )
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(
                text = stringResource(R.string.session_notice_security_warning),
                color = colors.ink,
                style = AAText.secondary.copy(fontWeight = FontWeight.SemiBold),
            )
            Text(text = text, color = colors.inkSoft, style = AAText.body)
        }
    }
}

@Composable
private fun NoticeCommandBlock(command: String, darkMode: Boolean) {
    val colors = LocalAAColors.current
    val clipboard = LocalClipboardManager.current
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = stringResource(R.string.session_notice_approval_command),
                color = colors.muted,
                style = AAText.label,
            )
            Row(
                modifier = Modifier
                    .clip(RoundedCornerShape(8.dp))
                    .noRippleClickable { clipboard.setText(AnnotatedString(command)) }
                    .padding(horizontal = 6.dp, vertical = 4.dp),
                horizontalArrangement = Arrangement.spacedBy(4.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Icon(
                    imageVector = Lucide.Copy,
                    contentDescription = stringResource(R.string.common_copy),
                    tint = colors.muted,
                    modifier = Modifier.size(14.dp),
                )
                Text(
                    text = stringResource(R.string.common_copy),
                    color = colors.muted,
                    style = AAText.caption,
                )
            }
        }
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(10.dp))
                .background(colors.well)
                .padding(horizontal = 10.dp, vertical = 8.dp),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.Top,
        ) {
            Text(
                text = "$",
                color = colors.muted,
                style = AAText.code.copy(fontWeight = FontWeight.Bold),
            )
            Text(
                text = command,
                color = colors.inkSoft,
                style = AAText.code,
                modifier = Modifier.weight(1f),
            )
        }
    }
}

@Composable
private fun NoticeKeyValue(label: String, value: String, mono: Boolean = false) {
    val colors = LocalAAColors.current
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        Text(text = label, color = colors.muted, style = AAText.label)
        Text(
            text = value,
            color = colors.inkSoft,
            style = if (mono) AAText.code else AAText.body,
            maxLines = 3,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
private fun ApprovalDiffSummaryBlock(summary: ApprovalDiffSummary, diff: String?, darkMode: Boolean) {
    val colors = LocalAAColors.current
    Column(verticalArrangement = Arrangement.spacedBy(6.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Text(
                text = stringResource(R.string.session_notice_approval_files_changed, summary.filesChanged),
                color = colors.ink,
                style = AAText.secondary.copy(fontWeight = FontWeight.SemiBold),
            )
            Text(
                text = "+${summary.additions}",
                color = colors.noticeSuccess,
                style = AAText.code,
            )
            Text(
                text = "-${summary.deletions}",
                color = colors.errorText,
                style = AAText.code,
            )
        }
        summary.files.forEach { file ->
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .clip(RoundedCornerShape(8.dp))
                    .background(colors.well)
                    .padding(horizontal = 8.dp, vertical = 6.dp),
                horizontalArrangement = Arrangement.spacedBy(8.dp),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Text(
                    text = file.path,
                    color = colors.inkSoft,
                    style = AAText.code,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f),
                )
                if (file.additions > 0) {
                    Text(text = "+${file.additions}", color = colors.noticeSuccess, style = AAText.code)
                }
                if (file.deletions > 0) {
                    Text(text = "-${file.deletions}", color = colors.errorText, style = AAText.code)
                }
            }
        }
        if (diff != null) ApprovalDiffBlock(diff, darkMode)
    }
}

@Composable
private fun ApprovalDiffBlock(diff: String, darkMode: Boolean) {
    val colors = LocalAAColors.current
    var expanded by remember(diff) { mutableStateOf(false) }
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(8.dp))
                .noRippleClickable { expanded = !expanded }
                .padding(vertical = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            Icon(
                imageVector = if (expanded) Lucide.ChevronUp else Lucide.ChevronDown,
                contentDescription = null,
                tint = colors.muted,
                modifier = Modifier.size(15.dp),
            )
            Text(
                text = stringResource(
                    if (expanded) R.string.session_notice_approval_hide_diff else R.string.session_notice_approval_show_diff,
                ),
                color = colors.inkSoft,
                style = AAText.secondary.copy(fontWeight = FontWeight.Medium),
            )
        }
        if (expanded) {
            val preview = remember(diff) { diffPreview(diff) }
            SoraCodeBlock(
                text = preview.text.ifBlank { stringResource(R.string.session_no_preview) },
                languageHint = null,
                darkMode = darkMode,
                diffHighlights = preview.highlights,
                maxHeight = 260.dp,
            )
        }
    }
}

/**
 * `context.resetsAt` countdown. Wall-clock capture + monotonic elapsed time so
 * changing the device clock cannot stretch or collapse the remaining time.
 */
@Composable
internal fun UsageLimitCountdown(notice: RuntimeNotice) {
    val colors = LocalAAColors.current
    val resetsAt = remember(notice.noticeId, notice.revision, notice.updatedAt) { notice.resetsAtMillis() }
    if (resetsAt == null) {
        notice.message?.takeIf(String::isNotBlank)?.let { message ->
            Text(text = message, color = colors.muted, style = AAText.body)
        }
        return
    }
    val capturedAtWall = remember(resetsAt) { System.currentTimeMillis() }
    val capturedElapsed = remember(resetsAt) { SystemClock.elapsedRealtime() }
    var remaining by remember(resetsAt) {
        mutableLongStateOf(countdownRemainingMillis(resetsAt, capturedAtWall, 0L))
    }
    LaunchedEffect(resetsAt) {
        while (true) {
            val elapsed = SystemClock.elapsedRealtime() - capturedElapsed
            remaining = countdownRemainingMillis(resetsAt, capturedAtWall, elapsed)
            if (remaining <= 0L) break
            // Refresh once a second: the display only has second resolution.
            delay(1_000L)
        }
    }
    Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
        notice.message?.takeIf(String::isNotBlank)?.let { message ->
            Text(text = message, color = colors.muted, style = AAText.body)
        }
        Text(
            text = if (remaining > 0L) {
                stringResource(R.string.session_notice_usage_limit_resets_in, formatResetCountdown(remaining))
            } else {
                stringResource(R.string.session_notice_usage_limit_expired)
            },
            color = if (remaining > 0L) colors.inkSoft else colors.noticeSuccess,
            style = AAText.secondary.copy(fontWeight = FontWeight.Medium),
        )
    }
}

/** Localized title for notification kinds; interaction titles keep their existing path. */
@Composable
internal fun localizedNotificationTitle(notice: RuntimeNotice): String {
    return when (notice.resolvedKind()) {
        "usage_limit" -> stringResource(R.string.session_notice_usage_limit_title)
        "compact" -> stringResource(
            when (notice.compactState()) {
                "started", "running", "in_progress", "inprogress" -> R.string.session_notice_compact_started
                "failed", "error" -> R.string.session_notice_compact_failed
                else -> R.string.session_notice_compact_completed
            },
        )
        "auth_error" -> stringResource(R.string.session_notice_auth_title)
        "retry" -> stringResource(R.string.session_notice_retry_title)
        else -> notice.title
    }
}

@Composable
internal fun NotificationNoticeBody(notice: RuntimeNotice) {
    val colors = LocalAAColors.current
    val context = LocalContext.current
    when (notice.resolvedKind()) {
        "usage_limit" -> UsageLimitCountdown(notice)
        "compact" -> notice.message?.takeIf(String::isNotBlank)?.let { message ->
            Text(text = message, color = colors.muted, style = AAText.body)
        }
        "auth_error" -> {
            val code = notice.contextCode()
            val text = runtimeErrorText(context, code, notice.message)
            text?.takeIf(String::isNotBlank)?.let { message ->
                Text(text = message, color = colors.muted, style = AAText.body)
            }
        }
        "retry" -> {
            notice.retryAttempt()?.let { (attempt, max) ->
                Text(
                    text = if (max > 0) {
                        stringResource(R.string.session_notice_retry_detail, attempt, max)
                    } else {
                        stringResource(R.string.session_notice_retry_detail, attempt, attempt)
                    },
                    color = colors.muted,
                    style = AAText.secondary,
                )
            }
            notice.message?.takeIf(String::isNotBlank)?.let { message ->
                Text(text = message, color = colors.muted, style = AAText.body)
            }
        }
        else -> notice.message?.takeIf(String::isNotBlank)?.let { message ->
            Text(text = message, color = colors.muted, style = AAText.body)
        }
    }
}
