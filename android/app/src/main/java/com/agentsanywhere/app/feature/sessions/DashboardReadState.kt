package com.agentsanywhere.app.feature.sessions

import com.agentsanywhere.app.model.AgentDevice
import com.agentsanywhere.app.model.AgentProject
import com.agentsanywhere.app.model.AgentSession

/** Main-thread fence. An unversioned HTTP result must not replace a newer observation. */
internal class DashboardReadFence {
    private var active = 0L
    private var projects = 0L
    private var devices = 0L
    private var socket = 0L

    data class Stamp(val active: Long, val projects: Long, val devices: Long, val socket: Long)

    fun stamp() = Stamp(active, projects, devices, socket)
    fun acceptsSessions(stamp: Stamp) = active == stamp.active && socket == stamp.socket
    fun acceptsProjects(stamp: Stamp) = projects == stamp.projects && socket == stamp.socket
    fun acceptsDevices(stamp: Stamp) = devices == stamp.devices && socket == stamp.socket
    fun acceptsProjectSessions(stamp: Stamp) = acceptsSessions(stamp) && acceptsProjects(stamp)
    fun acceptsHydration(stamp: Stamp) = stamp == stamp()
    fun sessionsChanged() { active++ }
    fun projectsChanged() { projects++ }
    fun devicesChanged() { devices++ }
    fun snapshotAccepted() { socket++ }
    fun accessLost() { active++; projects++; devices++; socket++ }
}

internal data class DashboardFetchPage(
    val sessions: List<AgentSession>,
    val hasMore: Boolean,
    val cursor: String?,
)

/** Replace the first active page only; auxiliary slices and locally loaded pages are independent. */
internal fun SessionsState.withActiveDashboardPage(page: DashboardFetchPage): SessionsState {
    val incoming = page.sessions.withoutSubagents()
    val incomingById = incoming.associateBy(AgentSession::id)
    val kept = if (page.hasMore) sessions.filterNot { it.id in activeFirstPageIds || it.id in incomingById } else emptyList()
    val current = sessions.associateBy(AgentSession::id)
    val newSessions = incoming.map { row ->
        val previous = current[row.id]
        if (previous != null && previous.updatedSeq > row.updatedSeq) previous else row.copy(
            optimisticTopUntil = maxOf(previous?.optimisticTopUntil ?: 0L, row.optimisticTopUntil),
        )
    }
    val keepTailCursor = page.hasMore && activeFirstPageCursor == page.cursor && activeFirstPageCursor != activeNextCursor
    return copy(
        sessions = (kept + newSessions).sortedWith(sessionListComparator()),
        archivedSessions = archivedSessions.filterNot { it.id in incomingById },
        activeFirstPageIds = incomingById.keys,
        activeFirstPageCursor = page.cursor,
        activeHasMore = if (keepTailCursor) activeHasMore else page.hasMore,
        activeNextCursor = if (keepTailCursor) activeNextCursor else page.cursor,
        hasLoaded = true,
        isLoading = false,
        isLoadingMoreActive = false,
        errorMessage = null,
    )
}

internal fun SessionsState.withDashboardProjects(newProjects: List<AgentProject>) = copy(projects = newProjects)

internal fun SessionsState.withDashboardDevices(newDevices: List<AgentDevice>): SessionsState {
    val byId = newDevices.associateBy(AgentDevice::id)
    fun AgentSession.withDeviceName(): AgentSession = byId[connectorId]?.let { copy(deviceName = it.name) } ?: this
    return copy(devices = newDevices, sessions = sessions.map { it.withDeviceName() }, archivedSessions = archivedSessions.map { it.withDeviceName() })
}
