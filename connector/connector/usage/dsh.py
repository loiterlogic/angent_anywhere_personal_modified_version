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
    session = project = model = channel = None
    for row in rows:
        kind = row.get("type")
        data = object_value(row.get("data"))
        if kind == "session":
            session = label(row.get("id"))
            project = workspace(row.get("cwd"))
            model = channel = None
        elif kind in ("model/selection", "request/context", "request/header"):
            route = object_value(object_value(data.get("header")).get("config")) if kind == "request/header" else data
            model = label(route.get("model")) or model
            channel = label(route.get("provider")) or channel
        elif kind == "assistant/message" and session is not None:
            seq = count(row.get("seq"))
            at = timestamp(row.get("time"))
            usage = object_value(data.get("usage"))
            if seq is None or at is None or not usage:
                continue
            message = object_value(data.get("message"))
            content = message.get("content")
            replies = tools = None
            if isinstance(content, list):
                parts = [part for part in content if isinstance(part, dict)]
                replies = int(any(part.get("type") == "text" and bool(part.get("text")) for part in parts))
                tools = tool_counts(part.get("name") for part in parts if part.get("type") == "tool-call")
            turn = count(data.get("turn"))
            yield call(
                "dsh", session, seq, at, project=project, model=model,
                turn=str(turn) if turn is not None else label(data.get("turn")), channel=channel,
                # DSH's normalized input is already uncached, and reasoning belongs to output.
                tokens=(usage.get("inputTokens"), usage.get("outputTokens"), usage.get("cacheReadTokens"),
                        usage.get("cacheWriteTokens"), usage.get("reasoningTokens")),
                replies=replies, tools=tools,
            )
