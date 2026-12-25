package com.agentary.app.feature.sessiondetail

import java.time.Instant
import java.time.OffsetDateTime
import java.time.format.DateTimeParseException
import kotlin.math.roundToLong

/**
 * Pure readers for the notice `context` contract (`rust/aa-contract/src/display.rs`).
 * Every client card reads the same fields; parsing lives here so JVM tests can
 * lock the wire shapes without Compose.
 */
internal fun RuntimeNotice.resolvedKind(): String {
    kind?.takeIf(String::isNotBlank)?.let { return it }
    // Historical rows only: `context.kind` is the notice category for
    // notifications, but the tool category for approvals.
    if (interactionType == "approval") return "approval"
    val legacy = (context["kind"] as? String)?.takeIf(String::isNotBlank)
        ?: (metadata["kind"] as? String)?.takeIf(String::isNotBlank)
    if (type == "interaction") return if (legacy == "form") "form" else "question"
    return legacy ?: "notice"
}

internal data class ApprovalDiffFile(
    val path: String,
    val kind: String,
    val additions: Int,
    val deletions: Int,
)

internal data class ApprovalDiffSummary(
    val filesChanged: Int,
    val additions: Int,
    val deletions: Int,
    val files: List<ApprovalDiffFile>,
    val message: String?,
)

internal fun RuntimeNotice.approvalCommand(): String? =
    (context["command"] as? String)?.takeIf(String::isNotBlank)

internal fun RuntimeNotice.approvalArgs(): List<String> =
    (context["args"] as? List<*>)?.mapNotNull { (it as? String)?.takeIf(String::isNotBlank) }.orEmpty()

internal fun RuntimeNotice.approvalCwd(): String? =
    (context["cwd"] as? String)?.takeIf(String::isNotBlank)

internal fun RuntimeNotice.approvalReason(): String? =
    (context["reason"] as? String)?.takeIf(String::isNotBlank)

internal fun RuntimeNotice.approvalDiff(): String? =
    (context["diff"] as? String)?.takeIf(String::isNotBlank)

internal fun RuntimeNotice.approvalDiffSummary(): ApprovalDiffSummary? {
    val raw = context["diffSummary"] as? Map<*, *> ?: return null
    val files = (raw["files"] as? List<*>).orEmpty().mapNotNull { item ->
        val file = item as? Map<*, *> ?: return@mapNotNull null
        val path = (file["path"] as? String)?.takeIf(String::isNotBlank) ?: return@mapNotNull null
        ApprovalDiffFile(
            path = path,
            kind = (file["kind"] as? String).orEmpty(),
            additions = (file["additions"] as? Number)?.toInt() ?: 0,
            deletions = (file["deletions"] as? Number)?.toInt() ?: 0,
        )
    }
    return ApprovalDiffSummary(
        filesChanged = (raw["filesChanged"] as? Number)?.toInt() ?: files.size,
        additions = (raw["additions"] as? Number)?.toInt() ?: files.sumOf { it.additions },
        deletions = (raw["deletions"] as? Number)?.toInt() ?: files.sumOf { it.deletions },
        files = files,
        message = (raw["message"] as? String)?.takeIf(String::isNotBlank),
    )
}

/** `context.securityWarning` is a plain string (Antigravity) or `{title, message}`. */
internal fun RuntimeNotice.securityWarningText(): String? {
    return when (val raw = context["securityWarning"]) {
        is String -> raw.takeIf(String::isNotBlank)
        is Map<*, *> -> {
            val title = (raw["title"] as? String)?.takeIf(String::isNotBlank)
            val message = (raw["message"] as? String)?.takeIf(String::isNotBlank)
            listOfNotNull(title, message).distinct().joinToString(" — ").takeIf(String::isNotBlank)
        }
        else -> null
    }
}

internal fun RuntimeNotice.compactState(): String =
    (context["state"] as? String)?.trim()?.lowercase()?.takeIf(String::isNotBlank) ?: "completed"

internal fun RuntimeNotice.contextCode(): String? =
    (context["code"] as? String)?.takeIf(String::isNotBlank)

internal fun RuntimeNotice.retryAttempt(): Pair<Int, Int>? {
    val attempt = (context["attempt"] as? Number)?.toInt() ?: return null
    val max = (context["maxRetries"] as? Number)?.toInt() ?: 0
    return attempt to max
}

/** `context.resetsAt` is ISO-8601 UTC millis; epoch seconds/ms are tolerated for old rows. */
internal fun parseResetsAtMillis(raw: Any?): Long? {
    return when (raw) {
        is Number -> {
            val value = raw.toLong()
            if (value <= 0) null else if (value < 10_000_000_000L) value * 1000 else value
        }
        is String -> {
            val text = raw.trim()
            if (text.isEmpty()) return null
            text.toLongOrNull()?.let { value ->
                return if (value <= 0) null else if (value < 10_000_000_000L) value * 1000 else value
            }
            try {
                Instant.parse(text).toEpochMilli()
            } catch (_: DateTimeParseException) {
                try {
                    OffsetDateTime.parse(text).toInstant().toEpochMilli()
                } catch (_: DateTimeParseException) {
                    null
                }
            }
        }
        else -> null
    }
}

internal fun RuntimeNotice.resetsAtMillis(): Long? = parseResetsAtMillis(context["resetsAt"])

/**
 * Remaining time computed against a monotonic elapsed clock so a wall-clock jump
 * (user changing the system time) cannot stretch or collapse the countdown.
 */
internal fun countdownRemainingMillis(
    resetsAtMillis: Long,
    capturedAtWallMillis: Long,
    elapsedSinceCaptureMillis: Long,
): Long = resetsAtMillis - (capturedAtWallMillis + elapsedSinceCaptureMillis)

internal fun formatResetCountdown(remainingMillis: Long): String {
    val totalSeconds = (remainingMillis.coerceAtLeast(0L) + 999L) / 1000L
    val days = totalSeconds / 86_400L
    val hours = (totalSeconds % 86_400L) / 3_600L
    val minutes = (totalSeconds % 3_600L) / 60L
    val seconds = totalSeconds % 60L
    return when {
        days > 0 -> "${days}d ${hours}h"
        hours > 0 -> "${hours}h ${minutes}m"
        minutes > 0 -> "${minutes}m ${seconds}s"
        else -> "${seconds}s"
    }
}

/** `45.2k` / `1.2M` / `850`; used by the context capsule and plan/usage rows. */
internal fun formatContextTokens(tokens: Long): String {
    val value = tokens.coerceAtLeast(0L)
    return when {
        value >= 1_000_000L -> {
            val scaled = (value / 100_000L).toDouble() / 10.0
            if (scaled % 1.0 == 0.0) "${scaled.toLong()}M" else "${"%.1f".format(java.util.Locale.US, scaled)}M"
        }
        value >= 1_000L -> {
            val scaled = (value / 100L).toDouble() / 10.0
            if (scaled % 1.0 == 0.0) "${scaled.toLong()}k" else "${"%.1f".format(java.util.Locale.US, scaled)}k"
        }
        else -> value.toString()
    }
}

internal fun contextUsagePercent(fraction: Float): Int =
    (fraction.coerceIn(0f, 1f) * 100f).roundToLong().toInt()

internal enum class ContextUsageLevel { Normal, Warning, Danger }

internal fun contextUsageLevel(fraction: Float): ContextUsageLevel = when {
    fraction > 0.85f -> ContextUsageLevel.Danger
    fraction >= 0.60f -> ContextUsageLevel.Warning
    else -> ContextUsageLevel.Normal
}
