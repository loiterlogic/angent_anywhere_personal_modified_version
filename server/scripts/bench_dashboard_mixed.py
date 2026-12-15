"""Compare full/precise Dashboard projections with concurrent reads, writes and reports.

Run from server/ with PYTHONPATH=. and the Server environment. Requires a
DISPOSABLE PostgreSQL test database; the shared setup truncates every table.
No WAN, HTTP/WS framing, Redis, or production data is involved.
"""
from __future__ import annotations

import argparse
import asyncio
import json
import math
import time
from datetime import UTC, datetime, timedelta

from _bench_db import add_db_url_argument, open_bench_store, resolve_bench_db_url
from sqlalchemy import event

from agent_server.api.dashboard_stream import _dashboard_delta, _dashboard_json, _dashboard_snapshot
from agent_server.core.model_usage import UsageRecord
from agent_server.core.models import TimelineItemIn
from agent_server.services.session_runtime_state_cache import SessionRuntimeStateCache

OWNER = "perf-owner"


class Presence:
    async def is_online(self, _connector_id: str) -> bool:
        return True


def summary(samples: list[float]) -> dict:
    ordered = sorted(samples)
    return {
        f"p{p}_ms": round(ordered[math.ceil(len(ordered) * p / 100) - 1], 3)
        for p in (50, 95, 99)
    }


async def run(args: argparse.Namespace) -> None:
    store = await open_bench_store(args.db_url)
    try:
        await store.create_user(user_id=OWNER, password="benchmark-local-only")
        connector, _, _ = await store.create_connector(name="bench", user_id=OWNER)
        project = await store.create_project(
            user_id=OWNER, connector_id=connector.id, name="Bench", workspace_path="/bench",
        )
        session_ids = []
        for i in range(args.sessions):
            session = await store.create_session(
                connector_id=connector.id, project_id=project.id, user_id=OWNER,
                runtime="codex", external_session_id=f"thread-{i}", title=f"Bench {i}", cwd="/bench",
            )
            session_ids.append(session.id)
        hot = session_ids[0]
        now = datetime.now(UTC)
        for start in range(0, args.usage_rows, 250):
            await store.ingest_model_usage(OWNER, [
                UsageRecord(
                    id=f"usage-{i}", tool="codex", at=now - timedelta(minutes=i),
                    precision="call", sessionId=session_ids[i % len(session_ids)],
                    model="bench-model", inputTokens=100, outputTokens=50, calls=1,
                ) for i in range(start, min(start + 250, args.usage_rows))
            ])
        dashboard_args = dict(
            db=store, manager=Presence(), runtime_state_cache=SessionRuntimeStateCache(), user_id=OWNER,
        )
        report_args = dict(period="all", time_zone="UTC", from_date=None, to_date=None, filters={})
        item = TimelineItemIn.model_validate(dict(
            id="bench-item", sessionId=hot, type="message", status="done", role="assistant",
            content={"text": "benchmark " * 80}, source={"runtime": "codex", "sessionId": "thread-0"},
            orderSeq=1, revision=1, contentHash="sha256:seed",
        ))
        revision = 1
        await store.upsert_timeline_item(session_id=hot, item=item)
        await _dashboard_snapshot(**dashboard_args)
        await store.get_model_usage_report(OWNER, **report_args)

        async def case(mode: str) -> dict:
            nonlocal revision
            timings = {name: [] for name in ("dashboard", "history", "write", "report_burst")}
            wire = 0
            statements = 0

            def count(*_unused):
                nonlocal statements
                statements += 1

            async def timed(name, operation):
                started = time.perf_counter()
                result = await operation
                timings[name].append((time.perf_counter() - started) * 1000)
                return result

            async def dashboard():
                nonlocal wire
                if mode == "full_unmerged":
                    payload = await _dashboard_snapshot(**dashboard_args)
                    assert len(payload["sessions"]) == args.sessions
                else:
                    payload = await _dashboard_delta(**dashboard_args, ids=frozenset({hot}))
                    assert payload is not None and [row["id"] for row in payload["sessionsUpsert"]] == [hot]
                wire += len(_dashboard_json(payload).encode())

            async def reports():
                store.invalidate_usage_report_cache()  # Same cold-query workload in both modes.
                read = store._build_usage_report if mode == "full_unmerged" else store.get_model_usage_report
                results = await asyncio.gather(*(read(OWNER, **report_args) for _ in range(args.readers)))
                assert all(report.totals.calls == args.usage_rows for report in results)

            engine = store.engine.sync_engine
            event.listen(engine, "before_cursor_execute", count)
            started = time.perf_counter()
            try:
                for _ in range(args.rounds):
                    revision += 1
                    updated = item.model_copy(update={"revision": revision, "contentHash": f"sha256:{revision}"})
                    async with asyncio.TaskGroup() as group:
                        group.create_task(timed("dashboard", dashboard()))
                        group.create_task(timed("history", store.read_session_history_snapshot(hot, user_id=OWNER, limit=100)))
                        group.create_task(timed("write", store.upsert_timeline_item(session_id=hot, item=updated)))
                        group.create_task(timed("report_burst", reports()))
            finally:
                event.remove(engine, "before_cursor_execute", count)
            return {
                "elapsed_s": round(time.perf_counter() - started, 3), "sql_statements": statements,
                "dashboard_payload_bytes": wire, **{name: summary(rows) for name, rows in timings.items()},
            }

        modes = ("full_unmerged", "precise_merged")
        if args.reverse:
            modes = tuple(reversed(modes))
        print(json.dumps({
            "sessions": args.sessions, "usage_rows": args.usage_rows,
            "report_readers_per_round": args.readers, "rounds": args.rounds,
            "results": {mode: await case(mode) for mode in modes},
        }, indent=2))
    finally:
        await store.close()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    add_db_url_argument(parser)
    for key, default in (("sessions", 500), ("usage-rows", 10_000), ("readers", 8), ("rounds", 30)):
        parser.add_argument(f"--{key}", type=int, default=default)
    parser.add_argument("--reverse", action="store_true", help="Run the optimized path first")
    args = parser.parse_args()
    if min(args.sessions, args.usage_rows, args.readers, args.rounds) < 1:
        parser.error("workload sizes must be positive")
    args.db_url = resolve_bench_db_url(args.db_url)
    asyncio.run(run(args))


if __name__ == "__main__":
    main()
