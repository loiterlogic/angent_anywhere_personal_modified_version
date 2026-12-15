from __future__ import annotations

from typing import Any

from agent_server.core.models import TimelineItemIn

# Title provenance. A title a user typed must survive every later connector sync.
TITLE_SOURCE_CONNECTOR = "connector"
TITLE_SOURCE_USER = "user"
# Reading a session whose first user message is absent must not re-scan its
# timeline on every request. This sentinel is internal (never returned by the
# API) and is cleared by the write-side projection when a user message arrives.
TITLE_SOURCE_EMPTY = "empty"

DERIVED_SESSION_TITLE_MAX_CHARS = 48


def has_title(value: Any) -> bool:
    return isinstance(value, str) and bool(value.strip())


def truncate_session_title(text: str) -> str:
    if len(text) <= DERIVED_SESSION_TITLE_MAX_CHARS:
        return text
    return f"{text[:DERIVED_SESSION_TITLE_MAX_CHARS].rstrip()}..."


def title_from_user_message_content(content: Any) -> str | None:
    if not isinstance(content, dict):
        return None
    text = content.get("text")
    if not isinstance(text, str):
        return None
    collapsed = " ".join(text.split())
    return truncate_session_title(collapsed) if collapsed else None


def title_from_user_timeline_item(item: TimelineItemIn) -> str | None:
    if item.type != "message" or item.role != "user":
        return None
    return title_from_user_message_content(item.content)
