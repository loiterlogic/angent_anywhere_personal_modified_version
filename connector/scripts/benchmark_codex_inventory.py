"""Synthetic Codex inventory; from connector/: PYTHONPATH=. python scripts/benchmark_codex_inventory.py."""

from __future__ import annotations

import asyncio
import json
import sqlite3
import tempfile
import time
from collections import Counter
from contextlib import closing
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch

from connector.runtimes.codex.sdk.runtime_client import CodexThreadListResult
from connector.runtimes.codex.sessions import history_index, reader


async def _noop(*args):
    pass


async def measure(root: Path):
    active, archived = [], []
    with closing(sqlite3.connect(root / "thread_history_1.sqlite")) as db, db:
        db.execute(
            "CREATE TABLE thread_turns (thread_id TEXT PRIMARY KEY, turn_id TEXT, status TEXT, rollout_ordinal INT)"
        )
        for kind, threads in [("sessions", active), ("archived_sessions", archived)]:
            (root / kind).mkdir()
            for i in range(500):
                thread_id = f"{kind}-{i}"
                path = root / kind / f"{i}.jsonl"
                path.write_text(
                    json.dumps(
                        {
                            "type": "session_meta",
                            "payload": {"id": thread_id, "history_mode": "paginated"},
                        }
                    )
                )
                threads.append({"id": thread_id, "path": str(path), "updatedAt": 1})
                db.execute(
                    "INSERT INTO thread_turns VALUES (?, ?, ?, 1)",
                    (thread_id, "turn", "completed"),
                )
    counts = Counter()

    async def list_threads(*, limit, cursor, archived: bool):
        counts["rpc_pages"] += 1
        refs = archived_refs if archived else active
        offset = int(cursor or 0)
        end = offset + limit
        return CodexThreadListResult(
            threads=tuple(refs[offset:end]),
            next_cursor=str(end) if end < len(refs) else None,
        )

    archived_refs = archived
    client = SimpleNamespace(list_threads=list_threads)
    host = SimpleNamespace(
        connector_id="fixture", sync_state_read=_noop, sync_state_write=_noop
    )
    sessions = reader.CodexSessionReader(
        host,
        client,
        None,
        SimpleNamespace(remember=lambda _: None),
        _noop,
        _noop,
        _noop,
    )
    original_signature = history_index.source_signature
    original_open = Path.open
    original_connect = sqlite3.connect

    def signature(thread):
        counts["source_stats"] += 1
        return original_signature(thread)

    def open_path(path, *args, **kwargs):
        if path.suffix == ".jsonl":
            counts["rollout_opens"] += 1
        return original_open(path, *args, **kwargs)

    def connect(*args, **kwargs):
        counts["index_opens"] += 1
        return original_connect(*args, **kwargs)

    # The baseline imported its first source signature at module load.
    with (
        patch.object(history_index, "source_signature", signature),
        patch.object(Path, "open", open_path),
        patch.object(sqlite3, "connect", connect),
        patch.object(reader, "source_signature", signature, create=True),
    ):
        start = time.perf_counter()
        inventory = await sessions.list_complete_session_inventory()
        duration = time.perf_counter() - start
    assert len(inventory) == 1000
    assert (
        sum(session.source_state.availability == "archived" for session in inventory)
        == 500
    )
    print(
        json.dumps(
            {"sessions": len(inventory), "seconds": round(duration, 3), **counts}
        )
    )


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(prefix="connector-inventory-bench-") as tmp:
        asyncio.run(measure(Path(tmp)))
