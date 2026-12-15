from __future__ import annotations

import json
import sqlite3
from contextlib import closing
from threading import Event
from types import SimpleNamespace

import pytest
from test_connector_usage import AT, _codex_rows, _write_jsonl, usage

from connector.usage import codex, codex_mirrors
from connector.usage.source import Log

__all__ = ["usage"]


def test_usage_growth_partial_tail_truncation_and_rename(usage, monkeypatch):
    _, state, sources = usage
    path = sources.codex_home / "sessions" / "rollout-fixture.jsonl"
    rows = _codex_rows(5)
    _write_jsonl(path, rows[:4])
    original_load = Log.load
    opens = []

    def load(log):
        opens.append(log.path)
        yield from original_load(log)

    monkeypatch.setattr(Log, "load", load)
    state.scan(sources)
    first_batch = state.batch()
    original_ids = {record["id"] for record in first_batch}
    assert len(original_ids) == 2
    state.scan(sources)
    assert opens == [path]
    assert (
        state.batch() == first_batch
    )  # No acknowledgment yet; retry exactly the same rows.
    state.acknowledge(first_batch)

    partial = (json.dumps(rows[4]) + "\n").encode()
    with path.open("ab") as stream:
        stream.write(partial[: len(partial) // 2])
    state.scan(sources)
    assert not state.batch()
    with path.open("ab") as stream:
        stream.write(partial[len(partial) // 2 :])
    state.scan(sources)
    (grow,) = state.batch()
    assert grow["id"] not in original_ids
    state.acknowledge([grow])

    _write_jsonl(path, [rows[0], rows[2], rows[5]])
    state.scan(sources)
    (truncate,) = state.batch()
    assert truncate["id"] not in original_ids | {grow["id"]}
    state.acknowledge([truncate])

    archive = sources.codex_home / "archived_sessions" / path.name
    archive.parent.mkdir()
    path.rename(archive)
    with archive.open("a") as stream:
        stream.write(json.dumps(rows[6]) + "\n")
    state.scan(sources)
    (rename,) = state.batch()
    assert rename["id"] not in original_ids | {grow["id"], truncate["id"]}


@pytest.mark.parametrize("failure", ["read-error", "stop"])
def test_usage_interrupted_second_log_never_advances_its_scan(
    usage, monkeypatch, failure
):
    _, state, sources = usage
    folder = sources.codex_home / "sessions"
    _write_jsonl(folder / "rollout-first.jsonl", _codex_rows(2))
    rows = _codex_rows(3)
    rows[0]["payload"]["id"] = "another-session"
    second = folder / "rollout-second.jsonl"
    _write_jsonl(second, rows)
    stop = Event()
    original_load = Log.load

    def interrupt(log):
        with closing(original_load(log)) as records:
            for index, record in enumerate(records):
                if log.path == second and index == 1:
                    if failure == "read-error":
                        raise OSError("synthetic read failure")
                    stop.set()
                yield record

    with monkeypatch.context() as mp:
        mp.setattr(Log, "load", interrupt)
        state.scan(sources, stop)
    first = state.batch()
    assert len(first) == 2
    assert {record["sessionId"] for record in first} == {"session"}
    with closing(sqlite3.connect(state.path)) as db:
        assert list(db.execute("SELECT source, acknowledged FROM usage_files")) == [
            (f"codex:{folder / 'rollout-first.jsonl'}", None),
        ]
    state.scan(sources)
    pending = state.batch()
    assert len(pending) == 5
    state.acknowledge(pending[:2])
    with closing(sqlite3.connect(state.path)) as db:
        assert db.execute("SELECT COUNT(acknowledged) FROM usage_files").fetchone() == (
            0,
        )
    state.acknowledge(pending[2:])
    with closing(sqlite3.connect(state.path)) as db:
        assert db.execute(
            "SELECT COUNT(*) FROM usage_files WHERE scanned = acknowledged"
        ).fetchone() == (2,)


def test_usage_keeps_successfully_read_rows_when_log_moves_mid_scan(usage, monkeypatch):
    _, state, sources = usage
    path = sources.codex_home / "sessions" / "rollout-move.jsonl"
    archive = sources.codex_home / "archived_sessions" / path.name
    archive.parent.mkdir(parents=True)
    _write_jsonl(path, _codex_rows(3))
    original_load = Log.load

    def load(log):
        yield from original_load(log)
        if log.path == path:
            path.rename(archive)

    monkeypatch.setattr(Log, "load", load)
    log = next(sources.logs())
    state.scan(SimpleNamespace(logs=lambda: iter([log])))
    batch = state.batch()
    assert len(batch) == 3
    with closing(sqlite3.connect(state.path)) as db:
        assert db.execute("SELECT scanned FROM usage_files").fetchone() == (None,)
    state.acknowledge(batch)
    state.scan(sources)
    assert not state.batch()


def test_codex_mirror_spill_matches_memory_with_late_mirrors_and_duplicate_ids(
    monkeypatch,
):
    def rich(response_id, total, value):
        return {
            "type": "token_usage_record",
            "timestamp": AT,
            "payload": {
                "response_id": response_id,
                "usage": {"input_tokens": value},
                "thread_token_usage": {"input_tokens": total},
            },
        }

    def legacy(ordinal, total, value):
        payload = {"last_token_usage": {"input_tokens": value}}
        if total is not None:
            payload["total_token_usage"] = {"input_tokens": total}
        return {
            "type": "event_msg",
            "ordinal": ordinal,
            "timestamp": AT,
            "payload": {"type": "token_count", "info": payload},
        }

    rows = [
        *_codex_rows(1),
        legacy(1, 10, 4),
        legacy(2, 11, 5),
        legacy(3, None, 7),
        rich("modern-a", 10, 8),
        rich("modern-b", 20, 9),
        rich("modern-final", 10, 10),
        legacy(4, 30, 11),
        legacy(4, 30, 11),
    ]
    expected = list(codex.records(rows))
    assert [row["inputTokens"] for row in expected] == [90, 10, 9, 5, 7, 11]
    monkeypatch.setattr(codex_mirrors, "_MEMORY_RECORDS", 2)
    assert list(codex.records(rows)) == expected
