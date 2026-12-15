from __future__ import annotations

from collections.abc import Iterable, Iterator
from contextlib import closing
from typing import Any

from connector.usage.codex_mirrors import CodexMirrors, Totals
from connector.usage.record import (
    Record,
    call,
    count,
    label,
    object_value,
    stable_id,
    timestamp,
    workspace,
)

_TOKEN_FIELDS = ("input_tokens", "output_tokens", "cached_input_tokens", "cache_write_input_tokens",
                 "reasoning_output_tokens", "total_tokens")


def _totals(value: Any) -> Totals:
    usage = object_value(value)
    return tuple(count(usage.get(key)) for key in _TOKEN_FIELDS) if usage else ()


def records(rows: Iterable[dict[str, Any]]) -> Iterator[Record]:
    session = model = channel = project = turn = None
    # Rich records can be followed by response items before token_count mirrors them.
    last_total: dict[str, Totals] = {}
    with closing(CodexMirrors()) as mirrors:
        for row in rows:
            kind = row.get("type")
            payload = object_value(row.get("payload"))
            subtype = payload.get("type")
            if kind == "session_meta":
                session = label(payload.get("id")) or session
                project = workspace(payload.get("cwd")) or project
                channel = label(payload.get("model_provider")) or channel
                model = label(payload.get("model")) or model
            elif kind == "turn_context":
                turn = label(payload.get("turn_id")) or turn
                project = workspace(payload.get("cwd")) or project
                model = label(payload.get("model")) or model
                channel = label(payload.get("model_provider")) or channel
            elif kind == "event_msg" and subtype in ("task_started", "turn_started"):
                turn = label(payload.get("turn_id")) or turn
            elif session and (kind == "token_usage_record" or kind == "event_msg" and subtype == "token_count"):
                modern = kind == "token_usage_record"
                if modern and payload.get("thread_id") and payload.get("thread_id") != session:
                    # Codex forks may carry parent history with its original thread id.
                    continue
                info = object_value(payload.get("info"))
                usage = _totals(payload.get("usage") if modern else info.get("last_token_usage"))
                total = _totals(payload.get("thread_token_usage") if modern else info.get("total_token_usage"))
                at = timestamp(row.get("timestamp"))
                if not usage or at is None:
                    continue
                native_turn = label(payload.get("turn_id")) or turn
                identity = label(payload.get("response_id")) if modern else None
                if not modern and total:
                    if total == last_total.get(session):
                        # Codex can repeat the last usage and unchanged cumulative counters.
                        continue
                    last_total[session] = total
                if identity is None:
                    ordinal = count(row.get("ordinal"))
                    # Older rollouts without ordinals still have an event timestamp and counters.
                    identity = "token:" + stable_id(ordinal if ordinal is not None else at, *(
                        value if value is not None else -1 for value in total or usage
                    ))
                input_tokens, output, cache_read, cache_write, reasoning, _ = usage
                uncached = input_tokens - (cache_read or 0) if input_tokens is not None else None
                record = call(
                    "codex", session, identity, at, project=project, model=model, turn=native_turn,
                    channel=channel, tokens=(uncached, output, cache_read, cache_write, reasoning),
                )
                if modern and not total:
                    yield record
                else:
                    mirrors.add((session, total), record, rich=modern)
        yield from mirrors.records()
