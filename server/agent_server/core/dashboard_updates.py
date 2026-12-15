"""Internal Dashboard hints, not a replay log or a source of row values."""

from __future__ import annotations

import json
from typing import Any

MAX_DASHBOARD_SESSION_IDS = 64
MAX_DASHBOARD_SESSION_ID_LENGTH = 256


def dashboard_session_ids(message: str) -> frozenset[str] | None:
    """Return bounded, proven narrow scope; None means authoritative replacement."""
    try:
        payload = json.loads(message)
    except (ValueError, RecursionError):
        return None
    if not isinstance(payload, dict) or payload.get("type") != "dashboard.changed":
        return None
    ids = payload.get("timelineSessionIds")
    if not isinstance(ids, list) or not 0 < len(ids) <= MAX_DASHBOARD_SESSION_IDS:
        return None
    if any(not isinstance(item, str) or not 0 < len(item) <= MAX_DASHBOARD_SESSION_ID_LENGTH for item in ids):
        return None
    return frozenset(ids)


def merge_dashboard_ids(
    first: frozenset[str] | None, second: frozenset[str] | None,
) -> frozenset[str] | None:
    if first is None or second is None:
        return None
    merged = first | second
    return merged if len(merged) <= MAX_DASHBOARD_SESSION_IDS else None


def dashboard_hint(payload: dict[str, Any]) -> str:
    return json.dumps({**payload, "type": "dashboard.changed"}, ensure_ascii=False, separators=(",", ":"))


FULL_DASHBOARD_HINT = dashboard_hint({})


def merge_dashboard_hints(first: str, second: str) -> str:
    ids = merge_dashboard_ids(dashboard_session_ids(first), dashboard_session_ids(second))
    try:
        latest = json.loads(second)
    except (ValueError, RecursionError):
        latest = {}
    payload: dict[str, Any] = {}
    if isinstance(latest, dict) and isinstance(latest.get("serverTime"), str):
        payload["serverTime"] = latest["serverTime"]
    if ids is not None:
        payload["timelineSessionIds"] = sorted(ids)
    return dashboard_hint(payload)
