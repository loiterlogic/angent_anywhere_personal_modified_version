package com.agentsanywhere.app.feature.devices

import java.util.Locale
import java.util.concurrent.TimeUnit

/**
 * Text for the metrics card. Values are formatted here rather than in the composable
 * so the rules are testable: a missing value renders as null and never as a zero.
 */
object DeviceMetricsFormat {
    /** "12.5%" for a fraction, "12%" when the value is whole. */
    fun percent(value: Double?): String? {
        if (value == null || value.isNaN() || value.isInfinite()) return null
        val rounded = Math.round(value * 10.0) / 10.0
        val text = if (rounded % 1.0 == 0.0) {
            rounded.toLong().toString()
        } else {
            String.format(Locale.US, "%.1f", rounded)
        }
        return "$text%"
    }

    /** "15.3 GB" with one decimal. */
    fun bytes(value: Long?): String? {
        if (value == null || value < 0) return null
        val gigabytes = value.toDouble() / BYTES_PER_GIGABYTE
        return String.format(Locale.US, "%.1f GB", gigabytes)
    }

    /** "15.3 GB / 6.1 GB" when both halves are known, one of them otherwise. */
    fun memoryUsage(totalBytes: Long?, usedBytes: Long?): String? {
        val used = bytes(usedBytes)
        val total = bytes(totalBytes)
        return when {
            used != null && total != null -> "$used / $total"
            used != null -> used
            else -> total
        }
    }

    /** "73°C" with at most one decimal. */
    fun celsius(value: Double?): String? {
        if (value == null || value.isNaN() || value.isInfinite()) return null
        val rounded = Math.round(value * 10.0) / 10.0
        val text = if (rounded % 1.0 == 0.0) {
            rounded.toLong().toString()
        } else {
            String.format(Locale.US, "%.1f", rounded)
        }
        return "$text°C"
    }

    /** "2700 RPM"; the unit stays untranslated because it is a symbol. */
    fun rpm(value: Int?): String? {
        if (value == null || value < 0) return null
        return "$value RPM"
    }

    /** Whole seconds between [capturedAtMillis] and [nowMillis], never negative. */
    fun ageSeconds(capturedAtMillis: Long?, nowMillis: Long): Long? {
        if (capturedAtMillis == null) return null
        return TimeUnit.MILLISECONDS.toSeconds(nowMillis - capturedAtMillis).coerceAtLeast(0L)
    }

    private const val BYTES_PER_GIGABYTE = 1024.0 * 1024.0 * 1024.0
}
