from __future__ import annotations

import json
import re
import sqlite3
from collections.abc import Iterable, Iterator
from contextlib import closing
from pathlib import Path
from typing import Any
from urllib.parse import unquote, urlsplit
from urllib.request import url2pathname

from connector.usage.record import (
    Record,
    call,
    count,
    label,
    timestamp,
    tool_counts,
    workspace,
)

_UUID = re.compile(r"[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}")


def session_id(name: str) -> str | None:
    return name if _UUID.fullmatch(name) else None


def projects(root: Path) -> dict[str, str]:
    summary = root / "conversation_summaries.db"
    if not summary.is_file():
        return {}
    with closing(sqlite3.connect(summary.absolute().as_uri() + "?mode=ro", uri=True, timeout=1)) as conn:
        result = {}
        for session, uris in conn.execute("SELECT conversation_id, workspace_uris FROM conversation_summaries"):
            if not isinstance(uris, str) or not uris:
                continue
            try:
                values = json.loads(uris)
            except (ValueError, RecursionError):
                continue
            if not isinstance(values, list):
                continue
            # The summaries list the primary workspace first when there are several.
            for value in values:
                project = _file_uri(value)
                if project is not None and isinstance(session, str):
                    result[session] = project
                    break
    return result


def _file_uri(value: Any) -> str | None:
    value = label(value, 8192)
    if value is None:
        return None
    try:
        url = urlsplit(value)
        # A workspace can carry a local path or UNC host, but not URI credentials.
        if url.scheme != "file" or url.query or url.fragment:
            return None
        if url.username is not None or url.port is not None or any(char in url.netloc for char in "%\\"):
            return None
        if url.netloc not in ("", "localhost"):
            return workspace(f"//{url.netloc}{unquote(url.path)}")
        return workspace(url2pathname(url.path))
    except ValueError:
        return None


def records(rows: Iterable[dict[str, Any]], session: str, project: str | None) -> Iterator[Record]:
    turn = None
    user_step = None
    for row in rows:
        kind = row.get("type")
        step = count(row.get("step_index"))
        if step is None:
            continue
        if kind == "USER_INPUT":
            user_step = step
            turn = label(row.get("turn_id"))
            continue
        if kind != "PLANNER_RESPONSE" or row.get("status") in ("RUNNING", "PENDING", "STREAMING"):
            continue
        tokens = tuple(row.get(key) for key in (
            "input_tokens", "output_tokens", "cache_read_tokens", "cache_write_tokens", "reasoning_tokens",
        ))
        at = timestamp(row.get("created_at"))
        if at is None or not any(count(value) is not None for value in tokens):
            continue
        native_turn = label(row.get("turn_id")) or turn
        if native_turn is None and user_step is not None:
            native_turn = str(user_step)
        calls = row.get("tool_calls", [])
        tools = tool_counts(item.get("name") if isinstance(item, dict) else None for item in calls) if isinstance(calls, list) else None
        yield call(
            "antigravity", session, step, at, project=project,
            model=label(row.get("model")), turn=native_turn, channel=None,
            tokens=tokens, replies=int(bool(row.get("content"))), tools=tools,
        )
