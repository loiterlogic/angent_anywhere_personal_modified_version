"""Raccoon's own session log: ``agent/sessions/<hash>/session.jsonl``.

Each row is one line of a JSON event stream. ``assistant/message`` carries the
model call's token counts, and the surrounding ``request/header`` row carries
the model that produced them. Only counts, model names and the session's
working directory leave this parser; prompts and tool arguments never do.

The runtime reports ``prompt_tokens``/``completion_tokens`` only — no cache
split — so the cache fields stay unset rather than being guessed.
"""

from __future__ import annotations

from collections.abc import Iterable, Iterator
from typing import Any

from connector.usage.record import (
    Record,
    call,
    count,
    label,
    object_value,
    timestamp,
    tool_counts,
    workspace,
)


def records(rows: Iterable[dict[str, Any]]) -> Iterator[Record]:
    session = project = model = None
    for row in rows:
        kind = row.get("type")
        data = object_value(row.get("data"))
        if kind == "session":
            # ``id`` is the upstream conversation id; ``cwd`` is the workspace.
            session = label(row.get("id"))
            project = workspace(row.get("cwd"))
            model = None
        elif kind == "request/header":
            config = object_value(object_value(data.get("header")).get("config"))
            model = label(config.get("model")) or model
        elif kind == "assistant/message" and session is not None:
            seq = count(row.get("seq"))
            at = timestamp(row.get("time"))
            message = object_value(data.get("message"))
            usage = object_value(message.get("usage"))
            if seq is None or at is None or not usage:
                continue
            calls = message.get("tool_calls")
            tools = (
                tool_counts(
                    object_value(item.get("function")).get("name")
                    for item in calls
                    if isinstance(item, dict)
                )
                if isinstance(calls, list)
                else None
            )
            turn = count(data.get("turn"))
            yield call(
                "raccoon", session, seq, at, project=project, model=model,
                turn=str(turn) if turn is not None else None, channel=None,
                tokens=(
                    usage.get("prompt_tokens"), usage.get("completion_tokens"),
                    usage.get("cached_tokens"), None, None,
                ),
                replies=int(bool(message.get("content"))), tools=tools,
            )
