package com.agentary.app.feature.sessions

import com.agentary.app.api.RemoteDashboardSnapshot
import com.agentary.app.api.RemoteSession
import com.agentary.app.model.AgentDevice
import com.agentary.app.model.AgentProject
import com.agentary.app.model.AgentSession

data class SessionsState(
    val sessions: List<AgentSession> = emptyList(),
    val archivedSessions: List<AgentSession> = emptyList(),
    val projects: List<AgentProject> = emptyList(),
    val devices: List<AgentDevice> = emptyList(),
    val isLoading: Boolean = false,
    val errorMessage: String? = null,
    val hasLoaded: Boolean = false,
    val activeHasMore: Boolean = false,
    val activeNextCursor: String? = null,
    val archivedHasMore: Boolean = false,
    val archivedNextCursor: String? = null,
    val isLoadingMoreActive: Boolean = false,
    val isLoadingMoreArchived: Boolean = false,
    val activeFirstPageIds: Set<String> = emptySet(),
    val activeFirstPageCursor: String? = null,
    val archivedFirstPageIds: Set<String> = emptySet(),
    val sessionRequestGenerations: Map<String, Long> = emptyMap(),
    val nextRequestGeneration: Long = 1L,
    val removedSessionIds: Set<String> = emptySet(),
)

data class SessionRequestStart(
    val state: SessionsState,
    val generation: Long,
)

data class SessionBatchUpdate(
    val sessions: List<AgentSession>,
    val notFound: List<String>,
    val serverTime: String?,
)

data class SessionPageAppend(
    val sessions: List<AgentSession>,
    val archived: Boolean,
    val hasMore: Boolean,
    val nextCursor: String?,
)

val SessionsState.pinnedSessions: List<AgentSession>
    get() = sessions.filter { it.pinned }

val SessionsState.recentSessions: List<AgentSession>
    get() = sessions.filterNot { it.pinned }

val SessionsState.pinnedProjects: List<AgentProject>
    get() = projects.filter { it.pinned }

val SessionsState.unpinnedProjects: List<AgentProject>
    get() = projects.filterNot { it.pinned }

fun SessionsState.withPatchedProject(project: AgentProject): SessionsState {
    val nextProjects = if (projects.any { it.id == project.id }) {
        projects.map { current -> if (current.id == project.id) project else current }
    } else {
        projects + project
    }
    return copy(
        projects = nextProjects.sortedWith(projectComparator()),
        isLoading = false,
        errorMessage = null,
        hasLoaded = true,
    )
}

fun SessionsState.withRemovedProject(projectId: String): SessionsState {
    return copy(
        projects = projects.filterNot { it.id == projectId },
        sessions = sessions.map { if (it.projectId == projectId) it.copy(projectId = null) else it },
        archivedSessions = archivedSessions.map { if (it.projectId == projectId) it.copy(projectId = null) else it },
        isLoading = false,
        errorMessage = null,
        hasLoaded = true,
    )
}

fun SessionsState.beginSessionRequest(ids: Collection<String> = emptyList()): SessionRequestStart {
    val generation = nextRequestGeneration
    val nextGenerations = if (ids.isEmpty()) {
        sessionRequestGenerations
    } else {
        sessionRequestGenerations + ids.associateWith { generation }
    }
    return SessionRequestStart(
        state = copy(
            sessionRequestGenerations = nextGenerations,
            nextRequestGeneration = generation + 1,
        ),
        generation = generation,
    )
}

fun mergeObservedSession(current: AgentSession?, incoming: AgentSession): AgentSession {
    if (current == null || current.id != incoming.id) return incoming
    val base = if (incoming.updatedSeq >= current.updatedSeq) incoming else current
    val lastReadSeq = maxOf(current.lastReadSeq, incoming.lastReadSeq)
    return base.copy(
        title = current.title,
        pinned = current.pinned,
        archived = incoming.archived,
        archivedAt = incoming.archivedAt,
        optimisticTopUntil = maxOf(current.optimisticTopUntil, incoming.optimisticTopUntil),
        unread = lastReadSeq < base.updatedSeq,
        lastReadSeq = lastReadSeq,
    )
}

fun mergeAuthoritativeSessionMetadata(current: AgentSession?, incoming: AgentSession): AgentSession {
    if (current == null || current.id != incoming.id) return incoming
    val base = if (incoming.updatedSeq >= current.updatedSeq) incoming else current
    val lastReadSeq = maxOf(current.lastReadSeq, incoming.lastReadSeq)
    return base.copy(
        title = incoming.title,
        pinned = incoming.pinned,
        archived = incoming.archived,
        archivedAt = incoming.archivedAt,
        optimisticTopUntil = maxOf(current.optimisticTopUntil, incoming.optimisticTopUntil),
        unread = lastReadSeq < base.updatedSeq,
        lastReadSeq = lastReadSeq,
    )
}

/** Subagents are read inside their parent conversation; they never enter a session list. */
internal fun List<AgentSession>.withoutSubagents(): List<AgentSession> = filterNot(AgentSession::isSubagent)

fun SessionsState.withPatchedSession(
    session: AgentSession,
    generation: Long? = null,
): SessionsState {
    if (session.id in removedSessionIds || session.isSubagent) return this
    val current = sessions.firstOrNull { it.id == session.id }
        ?: archivedSessions.firstOrNull { it.id == session.id }
    val currentGeneration = sessionRequestGenerations[session.id] ?: 0L
    if (generation != null && currentGeneration > generation) return this
    val accepted = if (generation == null) {
        mergeObservedSession(current, session)
    } else {
        mergeAuthoritativeSessionMetadata(current, session)
    }

    val nextSessions = if (accepted.archived) {
        sessions.filterNot { it.id == accepted.id }
    } else {
        val hadSession = sessions.any { it.id == accepted.id }
        val merged = if (hadSession) {
            sessions.map { existing -> if (existing.id == accepted.id) accepted else existing }
        } else {
            sessions + accepted
        }
        merged.sortedWith(sessionListComparator())
    }
    val nextArchivedSessions = if (accepted.archived) {
        val hadSession = archivedSessions.any { it.id == accepted.id }
        val merged = if (hadSession) {
            archivedSessions.map { existing -> if (existing.id == accepted.id) accepted else existing }
        } else {
            archivedSessions + accepted
        }
        merged.sortedWith(archivedSessionComparator())
    } else {
        archivedSessions.filterNot { it.id == accepted.id }
    }

    return copy(
        sessions = nextSessions,
        archivedSessions = nextArchivedSessions,
        isLoading = false,
        errorMessage = null,
        hasLoaded = true,
        sessionRequestGenerations = if (generation == null) {
            sessionRequestGenerations
        } else {
            sessionRequestGenerations + (accepted.id to generation)
        },
    )
}

fun SessionsState.withPatchedSessions(
    updated: List<AgentSession>,
    generation: Long? = null,
): SessionsState {
    return updated.fold(this) { state, session -> state.withPatchedSession(session, generation) }
}

fun SessionsState.withMissingSessionsRemoved(
    ids: Collection<String>,
    generation: Long? = null,
): SessionsState {
    if (ids.isEmpty()) return this
    val missing = ids.filter { id ->
        generation == null || (sessionRequestGenerations[id] ?: 0L) <= generation
    }.toSet()
    return copy(
        sessions = sessions.filterNot { it.id in missing },
        archivedSessions = archivedSessions.filterNot { it.id in missing },
        sessionRequestGenerations = sessionRequestGenerations - missing,
        removedSessionIds = (removedSessionIds + missing).takeLastTombstones(),
    )
}

fun SessionsState.mergedWithRefresh(
    loaded: SessionsState,
    generation: Long,
): SessionsState {
    val currentById = (sessions + archivedSessions).associateBy { it.id }
    val loadedById = (loaded.sessions + loaded.archivedSessions).associateBy { it.id }
    val mergedLoaded = loadedById.values.map { incoming ->
        val current = currentById[incoming.id]
        val currentGeneration = sessionRequestGenerations[incoming.id] ?: 0L
        if (current != null && currentGeneration > generation) current else incoming.copy(
            optimisticTopUntil = maxOf(current?.optimisticTopUntil ?: 0L, incoming.optimisticTopUntil),
        )
    }
    val createdAfterRefresh = currentById.values.filter { current ->
        current.id !in loadedById && (sessionRequestGenerations[current.id] ?: 0L) > generation
    }
    val merged = mergedLoaded + createdAfterRefresh
    val nextGenerations = merged.associate { session ->
        val currentGeneration = sessionRequestGenerations[session.id] ?: 0L
        session.id to maxOf(currentGeneration, generation)
    }
    return loaded.copy(
        sessions = emptyList(),
        archivedSessions = emptyList(),
        sessionRequestGenerations = nextGenerations,
        nextRequestGeneration = maxOf(nextRequestGeneration, generation + 1),
    ).withPatchedSessions(merged)
}

fun SessionsState.replacedByDashboardSnapshot(loaded: SessionsState): SessionsState {
    val currentById = (sessions + archivedSessions).associateBy { it.id }
    val activeIncoming = loaded.sessions.mapTo(mutableSetOf(), AgentSession::id)
    val archivedIncoming = loaded.archivedSessions.mapTo(mutableSetOf(), AgentSession::id)
    val preserved = currentById.values.filter { session ->
        session.id !in activeIncoming && session.id !in archivedIncoming &&
            if (session.archived) loaded.archivedHasMore && session.id !in archivedFirstPageIds
            else loaded.activeHasMore && session.id !in activeFirstPageIds
    }
    val accepted = preserved + (loaded.sessions + loaded.archivedSessions).map { incoming ->
        val current = currentById[incoming.id]
        val merged = if (current != null && current.updatedSeq > incoming.updatedSeq &&
            current.archived == incoming.archived
        ) current
            else mergeAuthoritativeSessionMetadata(current, incoming)
        merged.copy(
            connectorOnline = incoming.connectorOnline,
        )
    }
    val acceptedIds = accepted.mapTo(mutableSetOf(), AgentSession::id)
    val absent = if (!loaded.activeHasMore && !loaded.archivedHasMore) currentById.keys - acceptedIds else emptySet()
    val keepActiveCursor = loaded.activeHasMore && activeFirstPageCursor == loaded.activeNextCursor && activeFirstPageCursor != activeNextCursor
    return loaded.copy(
        sessions = accepted.filterNot { it.archived }.sortedWith(sessionListComparator()),
        archivedSessions = accepted.filter { it.archived }.sortedWith(archivedSessionComparator()),
        activeFirstPageCursor = loaded.activeNextCursor,
        activeNextCursor = if (keepActiveCursor) activeNextCursor else loaded.activeNextCursor,
        activeHasMore = if (keepActiveCursor) activeHasMore else loaded.activeHasMore,
        sessionRequestGenerations = sessionRequestGenerations.filterKeys { it in acceptedIds },
        nextRequestGeneration = nextRequestGeneration,
        removedSessionIds = ((removedSessionIds + absent) - acceptedIds).takeLastTombstones(),
    )
}

/** Row conversion for a dashboard delta; built off the main thread. */
internal data class PreparedDashboardDelta(
    val removedSessionIds: Set<String>,
    val changedSessions: List<AgentSession>,
)

/** Converts the changed rows of a delta away from the main thread. */
internal fun prepareDashboardSnapshotDelta(
    devices: List<AgentDevice>,
    snapshot: RemoteDashboardSnapshot,
    labels: SessionLabels,
): PreparedDashboardDelta {
    val devicesById = devices.associateBy(AgentDevice::id)
    val changedById = LinkedHashMap<String, AgentSession>()
    snapshot.changedSessions.forEach { remote ->
        if (remote.kind != "subagent") {
            changedById[remote.id] = remote.toAgentSession(labels, devicesById)
        }
    }
    return PreparedDashboardDelta(
        removedSessionIds = snapshot.removedSessionIds,
        changedSessions = changedById.values.toList(),
    )
}

/**
 * Patch the rows a dashboard delta touched. Unchanged sessions, devices and
 * projects are reused instead of being re-created and re-sorted as a whole.
 */
internal fun SessionsState.applyingDashboardSnapshotDelta(
    snapshot: RemoteDashboardSnapshot,
    labels: SessionLabels,
): SessionsState = applyingPreparedDashboardDelta(
    prepareDashboardSnapshotDelta(devices, snapshot, labels),
)

internal fun SessionsState.applyingPreparedDashboardDelta(
    prepared: PreparedDashboardDelta,
): SessionsState {
    val removed = prepared.removedSessionIds
    var active = sessions
    var archived = archivedSessions
    if (removed.isNotEmpty()) {
        active = active.filterNot { it.id in removed }
        archived = archived.filterNot { it.id in removed }
    }
    val changedRows = prepared.changedSessions
    if (changedRows.isNotEmpty()) {
        val previousById = (sessions + archivedSessions).associateBy(AgentSession::id)
        val changedIds = changedRows.mapTo(HashSet(changedRows.size)) { it.id }
        val activeComparator = sessionListComparator()
        val archivedComparator = archivedSessionComparator()
        val activeNew = ArrayList<AgentSession>(changedRows.size)
        val archivedNew = ArrayList<AgentSession>(changedRows.size)
        changedRows.forEach { incoming ->
            val previous = previousById[incoming.id]
            val merged = if (previous != null && previous.updatedSeq > incoming.updatedSeq &&
                previous.archived == incoming.archived
            ) {
                previous
            } else {
                mergeAuthoritativeSessionMetadata(previous, incoming)
            }
            val replacement = merged.copy(connectorOnline = incoming.connectorOnline)
            if (replacement.archived) archivedNew += replacement else activeNew += replacement
        }
        active = mergeSortedSessions(
            active.filterNot { it.id in changedIds },
            activeNew.sortedWith(activeComparator),
            activeComparator,
        )
        archived = mergeSortedSessions(
            archived.filterNot { it.id in changedIds },
            archivedNew.sortedWith(archivedComparator),
            archivedComparator,
        )
    }
    return copy(
        sessions = active,
        archivedSessions = archived,
        activeFirstPageIds = activeFirstPageIds - removed,
        archivedFirstPageIds = archivedFirstPageIds - removed,
        sessionRequestGenerations = sessionRequestGenerations.filterKeys { it !in removed },
        removedSessionIds = (removedSessionIds + removed).takeLastTombstones(),
        hasLoaded = true,
        isLoading = false,
        errorMessage = null,
    )
}

private fun mergeSortedSessions(
    sorted: List<AgentSession>,
    additions: List<AgentSession>,
    comparator: Comparator<AgentSession>,
): List<AgentSession> {
    if (additions.isEmpty()) return sorted
    val merged = ArrayList<AgentSession>(sorted.size + additions.size)
    var addIndex = 0
    for (session in sorted) {
        while (addIndex < additions.size && comparator.compare(additions[addIndex], session) < 0) {
            merged += additions[addIndex++]
        }
        merged += session
    }
    while (addIndex < additions.size) merged += additions[addIndex++]
    return merged
}

/** Suppress late per-session responses; an authoritative list can explicitly reintroduce an ID. */
private fun Set<String>.takeLastTombstones(): Set<String> =
    if (size <= 2_000) this else toList().takeLast(2_000).toSet()

fun SessionsState.withSessionPageLoading(archived: Boolean, loading: Boolean): SessionsState {
    return if (archived) {
        copy(isLoadingMoreArchived = loading)
    } else {
        copy(isLoadingMoreActive = loading)
    }
}

fun SessionsState.withAppendedSessionPage(page: SessionPageAppend): SessionsState {
    val currentById = (sessions + archivedSessions).associateBy { it.id }.toMutableMap()
    page.sessions.withoutSubagents().forEach { incoming ->
        currentById[incoming.id] = mergeObservedSession(currentById[incoming.id], incoming)
    }
    val all = currentById.values
    return copy(
        sessions = all.filterNot { it.archived }
            .sortedWith(sessionListComparator()),
        archivedSessions = all.filter { it.archived }.sortedWith(archivedSessionComparator()),
        activeHasMore = if (page.archived) activeHasMore else page.hasMore,
        activeNextCursor = if (page.archived) activeNextCursor else page.nextCursor,
        archivedHasMore = if (page.archived) page.hasMore else archivedHasMore,
        archivedNextCursor = if (page.archived) page.nextCursor else archivedNextCursor,
        isLoadingMoreActive = if (page.archived) isLoadingMoreActive else false,
        isLoadingMoreArchived = if (page.archived) false else isLoadingMoreArchived,
    )
}

fun SessionsState.withPatchedDevice(device: AgentDevice): SessionsState {
    val hadDevice = devices.any { it.id == device.id }
    val nextDevices = if (hadDevice) {
        devices.map { current -> if (current.id == device.id) device else current }
    } else {
        devices + device
    }.sortedBy { it.name.lowercase() }

    return copy(
        devices = nextDevices,
        sessions = sessions.map { session -> session.withDeviceInfo(device) },
        archivedSessions = archivedSessions.map { session -> session.withDeviceInfo(device) },
        isLoading = false,
        errorMessage = null,
        hasLoaded = true,
    )
}

fun SessionsState.withDeletedDevice(deviceId: String): SessionsState {
    return copy(
        devices = devices.filterNot { it.id == deviceId },
        projects = projects.filterNot { it.connectorId == deviceId },
        sessions = sessions.filterNot { it.connectorId == deviceId },
        archivedSessions = archivedSessions.filterNot { it.connectorId == deviceId },
        isLoading = false,
        errorMessage = null,
        hasLoaded = true,
    )
}

private fun projectComparator(): Comparator<AgentProject> {
    return compareByDescending<AgentProject> { it.pinned }
        .thenByDescending { it.pinnedAt.orEmpty() }
        .thenByDescending { it.lastActivityAt.orEmpty() }
        .thenByDescending { it.updatedAt }
}

private fun AgentSession.withDeviceInfo(device: AgentDevice): AgentSession {
    if (connectorId != device.id) return this
    val parts = metaLabel
        .split("  ·  ")
        .toMutableList()
    if (parts.size >= 2) {
        parts[1] = device.name
    }
    return copy(
        deviceName = device.name,
        connectorOnline = device.online,
        metaLabel = parts.joinToString("  ·  "),
    )
}

val SessionsState.emptyKind: SessionsEmptyKind?
    get() {
        if (isLoading || errorMessage != null || sessions.isNotEmpty()) return null
        return if (devices.isEmpty()) SessionsEmptyKind.NoDevice else SessionsEmptyKind.NoSession
    }

enum class SessionsEmptyKind {
    NoSession,
    NoDevice,
}
