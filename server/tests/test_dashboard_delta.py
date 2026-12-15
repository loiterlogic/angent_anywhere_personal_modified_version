"""No DB: uv run --no-sync pytest --noconftest -q tests/test_dashboard_delta.py."""
from __future__ import annotations

import argparse
import asyncio
import json
import statistics
import time
from types import SimpleNamespace

from agent_server.api.dashboard_stream import (
    _dashboard_json,
    dashboard_ws,
)
from agent_server.core.dashboard_updates import dashboard_session_ids
from agent_server.core.models import SessionView
from agent_server.infra.timeline_broker import TimelineBroker
from agent_server.services.dashboard_events import publish_dashboard_changed


class FakeStore:
    def __init__(self, count=3):
        self.inventory_calls = 0
        self.precise_calls = []
        self.rows = {
            f"s_{i}": SessionView(
                id=f"s_{i}", connectorId="conn_a", connectorStatus="offline",
                runtime="codex", title=f"A representative session: {i}", cwd="/work/projects/example",
                status="idle", updatedSeq=i,
                archived=i % 2 == 0, sortAt="2026-12-01T00:00:00Z",
            ) for i in range(count)
        }

    async def list_connectors(self, *, user_id):
        return []

    async def list_projects(self, *, user_id):
        return []

    async def list_user_device_runtimes(self, *, user_id):
        return []

    async def list_session_inventory(self, *, user_id):
        assert user_id == "alice"
        self.inventory_calls += 1
        return list(self.rows.values())

    async def list_dashboard_sessions_by_ids(self, *, user_id, session_ids):
        assert user_id == "alice"
        self.precise_calls.append(session_ids)
        return [self.rows[key] for key in session_ids if key in self.rows]

    async def list_subagent_session_ids(self, *, user_id, session_ids):
        assert user_id == "alice"
        return frozenset()

    async def get_session_user_id(self, session_id):
        assert session_id in self.rows
        return "alice"


class FakePresence:
    async def online_statuses(self, ids):
        return dict.fromkeys(ids, False)


class FakeRuntimeStates:
    async def get_many(self, ids):
        return {}


class FakeTickets:
    async def consume_scope(self, ticket, *, scope):
        assert ticket == "ticket" and scope == "dashboard"
        return SimpleNamespace(user_id="alice")


class FakeSocket:
    def __init__(self, mode):
        self.query_params = {"ticket": "ticket", "mode": mode}
        self.app = SimpleNamespace(state=SimpleNamespace(usage_recorder=self))
        self.output = asyncio.Queue()
        self.disconnect = asyncio.Event()

    async def accept(self):
        pass

    async def touch_user(self, user_id):
        assert user_id == "alice"

    async def send_json(self, frame):
        self.output.put_nowait(frame)

    async def send_text(self, body):
        await self.send_json(json.loads(body))

    async def receive(self):
        await self.disconnect.wait()
        return {"type": "websocket.disconnect"}

    async def next_frame(self):
        return await asyncio.wait_for(self.output.get(), timeout=1)


def test_wire_negotiation_precise_commit_and_revocation():
    async def exercise():
        store, broker = FakeStore(), TimelineBroker()
        old, new = FakeSocket(""), FakeSocket("delta-v1")
        tasks = [asyncio.create_task(dashboard_ws(
            ws, store, broker, FakePresence(), FakeRuntimeStates(), FakeTickets(),
        )) for ws in (old, new)]
        try:
            snapshot_old, snapshot_new = await asyncio.gather(old.next_frame(), new.next_frame())
            assert snapshot_old["type"] == snapshot_new["type"] == "dashboard.snapshot"
            assert "revision" not in snapshot_old and snapshot_new["revision"] == 1
            assert snapshot_new["dashboardProtocol"] == "delta-v1"
            assert snapshot_old["sessions"] == snapshot_new["sessions"]
            store.rows["s_1"].title = "edited"
            await publish_dashboard_changed(store, broker, session_id="s_1", reason="timeline.persisted")
            old_frame, delta = await asyncio.gather(old.next_frame(), new.next_frame())
            assert old_frame["type"] == "dashboard.snapshot"
            assert delta["type"] == "dashboard.delta" and delta["revision"] == 2
            assert [row["title"] for row in delta["sessionsUpsert"]] == ["edited"]
            assert store.precise_calls == [frozenset({"s_1"})]
            assert store.inventory_calls == 3  # only legacy rebuilt its inventory
            del store.rows["s_1"]
            await broker.publish_dashboard("alice", {"timelineSessionIds": ["s_1"]})
            frame = await new.next_frame()
            assert frame["type"] == "dashboard.snapshot" and frame["revision"] == 3
            assert {row["id"] for row in frame["sessions"]} == {"s_0", "s_2"}
            await publish_dashboard_changed(store, broker, session_id="s_0", reason="session.updated")
            frame = await new.next_frame()
            assert frame["type"] == "dashboard.snapshot" and frame["revision"] == 4
        finally:
            old.disconnect.set()
            new.disconnect.set()
            await asyncio.gather(*tasks)
            await broker.close()
    asyncio.run(exercise())


def test_debounce_throttle_unknown_and_overflow_do_not_lose_ids():
    async def exercise():
        broker = TimelineBroker(dashboard_debounce_seconds=0.001, dashboard_min_interval_seconds=0.06)
        queue = await broker.register_dashboard("alice")
        other = await broker.register_dashboard("other")

        async def hint(user, *ids):
            await broker.publish_dashboard(user, {"timelineSessionIds": list(ids)})

        try:
            await hint("alice", "one")
            await hint("alice", "two")
            assert dashboard_session_ids(await asyncio.wait_for(queue.get(), 1)) == {"one", "two"}
            await hint("alice", "three")
            await asyncio.sleep(0.01)
            await hint("alice", "four")
            assert dashboard_session_ids(await asyncio.wait_for(queue.get(), 1)) == {"three", "four"}
            await hint("alice", "five")
            await broker.publish_dashboard("alice", {})
            assert dashboard_session_ids(await asyncio.wait_for(queue.get(), 1)) is None
            await hint("alice", *(f"many_{i}" for i in range(64)))
            await hint("alice", "one_more")
            assert dashboard_session_ids(await asyncio.wait_for(queue.get(), 1)) is None
            assert other.empty()
        finally:
            await broker.close()
        broker = TimelineBroker()
        queue = await broker.register_dashboard("alice")
        for i in range(queue.maxsize + 1):
            await broker.publish_dashboard("alice", {"timelineSessionIds": [f"session_{i}"]})
        assert queue.qsize() == 1 and dashboard_session_ids(queue.get_nowait()) is None
        await broker.close()
    asyncio.run(exercise())


def test_initial_snapshot_shares_only_before_first_read():
    async def exercise():
        broker = TimelineBroker()
        entered, release = asyncio.Event(), asyncio.Event()
        count = 0

        async def build():
            nonlocal count
            count += 1
            ordinal = count
            entered.set()
            await release.wait()
            return ordinal

        a, b, other = (asyncio.create_task(broker.prepare_dashboard_initial(user, build))
                       for user in ("alice", "alice", "other"))
        await entered.wait()
        c = asyncio.create_task(broker.prepare_dashboard_initial("alice", build))
        release.set()
        assert await a == await b
        assert len({await a, await c, await other}) == 3
        assert count == 3
        await broker.close()
    asyncio.run(exercise())


def test_full_invalidation_during_precise_query_supersedes_candidate():
    async def exercise():
        entered, release = asyncio.Event(), asyncio.Event()

        class DelayedStore(FakeStore):
            async def list_dashboard_sessions_by_ids(self, **kwargs):
                rows = await super().list_dashboard_sessions_by_ids(**kwargs)
                entered.set()
                await release.wait()
                return rows

        store, broker, socket = DelayedStore(), TimelineBroker(), FakeSocket("delta-v1")
        task = asyncio.create_task(dashboard_ws(socket, store, broker, FakePresence(), FakeRuntimeStates(), FakeTickets()))
        try:
            assert (await socket.next_frame())["revision"] == 1
            await broker.publish_dashboard("alice", {"timelineSessionIds": ["s_1"]})
            await asyncio.wait_for(entered.wait(), timeout=1)
            del store.rows["s_1"]
            await broker.publish_dashboard("alice", {})
            release.set()
            frame = await socket.next_frame()
            assert frame["type"] == "dashboard.snapshot" and frame["revision"] == 2
            assert all(row["id"] != "s_1" for row in frame["sessions"])
        finally:
            release.set()
            socket.disconnect.set()
            await task
            await broker.close()
    asyncio.run(exercise())


def test_first_snapshot_is_rebuilt_if_visibility_changes_during_read():
    async def exercise():
        entered, release = asyncio.Event(), asyncio.Event()

        class DelayedStore(FakeStore):
            async def list_session_inventory(self, **kwargs):
                rows = await super().list_session_inventory(**kwargs)
                if self.inventory_calls == 1:
                    entered.set()
                    await release.wait()
                return rows

        store, broker, socket = DelayedStore(), TimelineBroker(), FakeSocket("delta-v1")
        task = asyncio.create_task(dashboard_ws(socket, store, broker, FakePresence(), FakeRuntimeStates(), FakeTickets()))
        try:
            await asyncio.wait_for(entered.wait(), timeout=1)
            del store.rows["s_1"]
            await broker.publish_dashboard("alice", {})
            release.set()
            frame = await socket.next_frame()
            assert frame["revision"] == 1
            assert {row["id"] for row in frame["sessions"]} == {"s_0", "s_2"}
            assert store.inventory_calls == 2
        finally:
            release.set()
            socket.disconnect.set()
            await task
            await broker.close()
    asyncio.run(exercise())


async def benchmark(count: int, iterations: int, changed: int):
    ids = [f"s_{i}" for i in range(changed)]

    class MeasuringSocket(FakeSocket):
        # Observe bytes as the real route hands its completed frame to ASGI;
        # no JSON decode, loopback TCP, network delay, DB or Redis in this run.
        async def send_json(self, frame):
            await self.send_text(_dashboard_json(frame))

        async def send_text(self, body):
            self.output.put_nowait((time.perf_counter_ns(), time.process_time_ns(), len(body.encode("utf-8"))))

    for mode in ("legacy full", "negotiated delta"):
        store, broker = FakeStore(count), TimelineBroker()
        socket = MeasuringSocket("" if mode == "legacy full" else "delta-v1")
        task = asyncio.create_task(dashboard_ws(socket, store, broker, FakePresence(), FakeRuntimeStates(), FakeTickets()))
        try:
            await socket.next_frame()  # warm snapshot, not part of the update benchmark
            samples = []
            for _ in range(iterations + 1):  # one warm-up per mode
                wall, cpu = time.perf_counter_ns(), time.process_time_ns()
                await broker.publish_dashboard("alice", {"timelineSessionIds": ids})
                sent_wall, sent_cpu, size = await socket.next_frame()
                samples.append(((sent_wall - wall) / 1e6, (sent_cpu - cpu) / 1e6))
            print(f"{mode}: bytes={size}, median CPU={statistics.median(s[1] for s in samples[1:]):.3f} ms, "
                  f"median in-process update TTFB={statistics.median(s[0] for s in samples[1:]):.3f} ms")
        finally:
            socket.disconnect.set()
            await task
            await broker.close()


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--sessions", type=int, default=5000)
    parser.add_argument("--iterations", type=int, default=30)
    parser.add_argument("--changed", type=int, default=1)
    opts = parser.parse_args()
    asyncio.run(benchmark(opts.sessions, opts.iterations, opts.changed))
