package com.agentsanywhere.app.feature.notifications

import com.agentsanywhere.app.model.SessionStatus
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SessionNotificationPlannerTest {
    @Test
    fun aSessionSeenForTheFirstTimeDoesNotNotify() {
        val notifications = SessionNotificationPlanner.plan(
            previous = emptyMap(),
            current = listOf(session("s1", SessionStatus.WaitingApproval, unread = true)),
            openSessionId = null,
            enabled = true,
        )

        assertTrue(notifications.isEmpty())
    }

    @Test
    fun enteringWaitingApprovalNotifiesOnce() {
        val previous = mapOf("s1" to snapshot(SessionStatus.Running, unread = false, seq = 5))

        val first = SessionNotificationPlanner.plan(
            previous = previous,
            current = listOf(session("s1", SessionStatus.WaitingApproval, unread = true, seq = 6)),
            openSessionId = null,
            enabled = true,
        )
        assertEquals(listOf(SessionNotificationKind.WaitingForInput), first.map { it.kind })

        // A second snapshot that is still waiting is not a new interruption.
        val second = SessionNotificationPlanner.plan(
            previous = mapOf("s1" to snapshot(SessionStatus.WaitingApproval, unread = true, seq = 6)),
            current = listOf(session("s1", SessionStatus.WaitingApproval, unread = true, seq = 6)),
            openSessionId = null,
            enabled = true,
        )
        assertTrue(second.isEmpty())
    }

    @Test
    fun aFinishedTurnNotifiesWhenTheSessionBecomesUnread() {
        val notifications = SessionNotificationPlanner.plan(
            previous = mapOf("s1" to snapshot(SessionStatus.Running, unread = false, seq = 5)),
            current = listOf(session("s1", SessionStatus.Idle, unread = true, seq = 9)),
            openSessionId = null,
            enabled = true,
        )

        assertEquals(listOf(SessionNotificationKind.Completed), notifications.map { it.kind })
    }

    @Test
    fun aFinishedTurnTheUserAlreadyReadDoesNotNotify() {
        val notifications = SessionNotificationPlanner.plan(
            previous = mapOf("s1" to snapshot(SessionStatus.Running, unread = false, seq = 5)),
            current = listOf(session("s1", SessionStatus.Idle, unread = false, seq = 9)),
            openSessionId = null,
            enabled = true,
        )

        assertTrue(notifications.isEmpty())
    }

    @Test
    fun anErrorNotifiesAndAlsoNotifiesAgainOnANewError() {
        val first = SessionNotificationPlanner.plan(
            previous = mapOf("s1" to snapshot(SessionStatus.Running, unread = false, seq = 5)),
            current = listOf(session("s1", SessionStatus.Error, unread = true, seq = 6)),
            openSessionId = null,
            enabled = true,
        )
        assertEquals(listOf(SessionNotificationKind.Failed), first.map { it.kind })

        // Still the same error: silent.
        val repeated = SessionNotificationPlanner.plan(
            previous = mapOf("s1" to snapshot(SessionStatus.Error, unread = true, seq = 6)),
            current = listOf(session("s1", SessionStatus.Error, unread = true, seq = 6)),
            openSessionId = null,
            enabled = true,
        )
        assertTrue(repeated.isEmpty())

        // A fresh error after the user read the first one: notify again.
        val fresh = SessionNotificationPlanner.plan(
            previous = mapOf("s1" to snapshot(SessionStatus.Error, unread = false, seq = 6)),
            current = listOf(session("s1", SessionStatus.Error, unread = true, seq = 7)),
            openSessionId = null,
            enabled = true,
        )
        assertEquals(listOf(SessionNotificationKind.Failed), fresh.map { it.kind })
    }

    @Test
    fun theOpenSessionNeverNotifies() {
        val notifications = SessionNotificationPlanner.plan(
            previous = mapOf("s1" to snapshot(SessionStatus.Running, unread = false, seq = 5)),
            current = listOf(session("s1", SessionStatus.WaitingApproval, unread = true, seq = 6)),
            openSessionId = "s1",
            enabled = true,
        )

        assertTrue(notifications.isEmpty())
    }

    @Test
    fun notificationsCanBeTurnedOff() {
        val notifications = SessionNotificationPlanner.plan(
            previous = mapOf("s1" to snapshot(SessionStatus.Running, unread = false, seq = 5)),
            current = listOf(session("s1", SessionStatus.WaitingApproval, unread = true, seq = 6)),
            openSessionId = null,
            enabled = false,
        )

        assertTrue(notifications.isEmpty())
    }

    @Test
    fun oneSnapshotCanNotifyAboutSeveralSessions() {
        val notifications = SessionNotificationPlanner.plan(
            previous = mapOf(
                "s1" to snapshot(SessionStatus.Running, unread = false, seq = 5),
                "s2" to snapshot(SessionStatus.Running, unread = false, seq = 5),
            ),
            current = listOf(
                session("s1", SessionStatus.WaitingApproval, unread = true, seq = 6),
                session("s2", SessionStatus.Error, unread = true, seq = 6),
            ),
            openSessionId = null,
            enabled = true,
        )

        assertEquals(
            listOf(SessionNotificationKind.WaitingForInput, SessionNotificationKind.Failed),
            notifications.map { it.kind },
        )
    }

    @Test
    fun snapshotCarriesTheFieldsThePlannerCompares() {
        val snapshots = SessionNotificationPlanner.snapshot(
            listOf(session("s1", SessionStatus.Error, unread = true, seq = 42)),
        )

        assertEquals(SessionSnapshot(SessionStatus.Error, unread = true, updatedSeq = 42), snapshots["s1"])
    }

    @Test
    fun busyStatesAreTheOnesThatOwnTheTurn() {
        val busy = listOf(
            SessionStatus.Running,
            SessionStatus.Waiting,
            SessionStatus.Pending,
            SessionStatus.Stopping,
        )
        assertTrue(busy.all { it.isBusy() })
        assertEquals(false, SessionStatus.Idle.isBusy())
        assertEquals(false, SessionStatus.Error.isBusy())
        assertEquals(false, SessionStatus.WaitingApproval.isBusy())
    }

    private fun snapshot(status: SessionStatus, unread: Boolean, seq: Int) =
        SessionSnapshot(status = status, unread = unread, updatedSeq = seq)

    private fun session(
        id: String,
        status: SessionStatus,
        unread: Boolean,
        seq: Int = 1,
    ) = NotificationSession(
        id = id,
        title = "Session $id",
        status = status,
        statusLabel = status.name,
        unread = unread,
        updatedSeq = seq,
    )
}
