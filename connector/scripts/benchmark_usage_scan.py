"""Synthetic usage scan: from connector/, run python scripts/benchmark_usage_scan.py.

For an A/B, run the same script with PYTHONPATH pointing to each checkout.
No native logs, actual Connector state, network calls, or external tools.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import sqlite3
import tempfile
import time
import tracemalloc
from contextlib import closing
from pathlib import Path
from unittest.mock import patch

from connector.usage.source import DesktopSources, Log
from connector.usage.state import UsageState


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--records", type=int, default=65_000)
    cli.add_argument("--small-files", type=int, default=500)
    cli.add_argument(
        "--no-trace",
        action="store_true",
        help="measure elapsed time without tracemalloc overhead",
    )
    args = cli.parse_args()
    with tempfile.TemporaryDirectory(prefix="connector-usage-bench-") as tmp:
        root = Path(tmp)
        sources = DesktopSources(root / "codex", (), root / "dsh", root / "raccoon")
        folder = sources.codex_home / "sessions"
        folder.mkdir(parents=True)
        for file_id in range(args.small_files + 1):
            with (folder / f"rollout-{file_id:05}.jsonl").open(
                "w", encoding="utf-8"
            ) as stream:
                print(
                    json.dumps(
                        {
                            "type": "session_meta",
                            "payload": {"id": f"session-{file_id}"},
                        }
                    ),
                    file=stream,
                )
                for index in range(args.records if file_id == 0 else 1):
                    totals = {"input_tokens": index + 10}
                    usage = {"input_tokens": 10, "output_tokens": 2}
                    # A legacy mirror plus its richer counterpart, not two billable calls.
                    print(
                        json.dumps(
                            {
                                "type": "event_msg",
                                "timestamp": "2026-01-01T00:00:00Z",
                                "ordinal": index,
                                "payload": {
                                    "type": "token_count",
                                    "info": {
                                        "last_token_usage": usage,
                                        "total_token_usage": totals,
                                    },
                                },
                            }
                        ),
                        file=stream,
                    )
                    print(
                        json.dumps(
                            {
                                "type": "token_usage_record",
                                "timestamp": "2026-01-01T00:00:00Z",
                                "payload": {
                                    "response_id": f"call-{index}",
                                    "usage": usage,
                                    "thread_token_usage": totals,
                                },
                            }
                        ),
                        file=stream,
                    )
        state = UsageState(root / "queue.sqlite3")
        connect, load = sqlite3.connect, Log.load
        counts: dict[str, int] = {}

        def counted_connect(database, *args, **kwargs):
            key = "queue_opens" if database == state.path else "scratch_opens"
            counts[key] = counts.get(key, 0) + 1
            return connect(database, *args, **kwargs)

        def counted_load(log):
            counts["log_opens"] = counts.get("log_opens", 0) + 1
            return load(log)

        with (
            patch.object(sqlite3, "connect", counted_connect),
            patch.object(Log, "load", counted_load),
        ):
            for phase in ("cold", "warm"):
                counts.clear()
                if not args.no_trace:
                    tracemalloc.start()
                start = time.perf_counter()
                state.scan(sources)
                elapsed = time.perf_counter() - start
                peak_mib = None
                if not args.no_trace:
                    _, peak = tracemalloc.get_traced_memory()
                    tracemalloc.stop()
                    peak_mib = round(peak / 1024**2, 3)
                print(
                    json.dumps(
                        {
                            "phase": phase,
                            "seconds": round(elapsed, 3),
                            "python_peak_mib": peak_mib,
                            **{
                                key: counts.get(key, 0)
                                for key in ("queue_opens", "scratch_opens", "log_opens")
                            },
                        }
                    )
                )
        digest = hashlib.sha256()
        rows = 0
        with closing(connect(state.path)) as db:
            for (payload,) in db.execute(
                "SELECT payload FROM usage_records ORDER BY tool, id"
            ):
                digest.update(payload.encode())
                rows += 1
        assert rows == args.records + args.small_files, rows
        print(
            json.dumps({"pending_records": rows, "payload_sha256": digest.hexdigest()})
        )


if __name__ == "__main__":
    main()
