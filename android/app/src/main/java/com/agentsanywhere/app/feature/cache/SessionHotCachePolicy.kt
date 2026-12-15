package com.agentsanywhere.app.feature.cache

internal data class HotCacheLimit(val entries: Int, val bytes: Long) {
    fun scaled(divisor: Int) = HotCacheLimit(entries / divisor, bytes / divisor)

    companion object {
        val Disabled = HotCacheLimit(0, 0)
    }
}

/** Budgets are for detached data only; Android's normal per-app heap, not total RAM or largeHeap. */
internal data class SessionHotCachePolicy(val history: HotCacheLimit, val markdown: HotCacheLimit) {
    companion object {
        fun forHeapClass(heapMiB: Int, lowRam: Boolean): SessionHotCachePolicy {
            fun limit(entries: Int, miB: Int) = HotCacheLimit(entries, miB * 1024L * 1024)
            return when {
                lowRam || heapMiB < 128 -> SessionHotCachePolicy(limit(3, 2), limit(64, 1))
                heapMiB < 256 -> SessionHotCachePolicy(limit(6, 6), limit(192, 2))
                heapMiB < 512 -> SessionHotCachePolicy(limit(14, 14), limit(512, 6))
                else -> SessionHotCachePolicy(limit(28, 32), limit(1024, 12))
            }
        }
    }
}

internal enum class HotCachePressure {
    Normal, Moderate, Hidden, Critical;

    fun limit(base: HotCacheLimit): HotCacheLimit = when (this) {
        Normal -> base
        Moderate -> base.scaled(2)
        Hidden -> base.scaled(4)
        Critical -> HotCacheLimit.Disabled
    }
}

/** Access-ordered, unit-testable LRU. Owners serialize changes across scope and cache operations. */
internal class WeightedHotCache<K, V>(private var limit: HotCacheLimit) {
    private data class Entry<V>(val value: V, val bytes: Long)
    private val entries = LinkedHashMap<K, Entry<V>>(16, 0.75f, true)
    var bytes: Long = 0
        private set
    val size get() = entries.size
    val enabled get() = limit.entries > 0 && limit.bytes > 0
    val maxBytes get() = limit.bytes

    operator fun get(key: K): V? = entries[key]?.value

    fun put(key: K, value: V, weight: Long) {
        if (!enabled || weight <= 0 || weight > limit.bytes) return
        remove(key)
        entries[key] = Entry(value, weight)
        bytes += weight
        evict()
    }

    fun remove(key: K): V? = entries.remove(key)?.let { bytes -= it.bytes; it.value }

    fun removeWhere(predicate: (K) -> Boolean) {
        val iter = entries.entries.iterator()
        while (iter.hasNext()) {
            val entry = iter.next()
            if (predicate(entry.key)) {
                bytes -= entry.value.bytes
                iter.remove()
            }
        }
    }

    fun resize(next: HotCacheLimit) {
        limit = next
        evict()
    }

    fun clear() {
        entries.clear()
        bytes = 0
    }

    private fun evict() {
        if (entries.size <= limit.entries && bytes <= limit.bytes) return
        val iter = entries.values.iterator()
        while ((entries.size > limit.entries || bytes > limit.bytes) && iter.hasNext()) {
            bytes -= iter.next().bytes
            iter.remove()
        }
    }
}

/** Conservative string header + UTF-16 payload; shared strings may deliberately be charged twice. */
internal fun hotStringBytes(value: String?): Long = if (value.isNullOrEmpty()) 0 else 48L + 2L * value.length
