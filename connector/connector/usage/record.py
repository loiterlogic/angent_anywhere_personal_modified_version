from __future__ import annotations

import hashlib
import json
import ntpath
import posixpath
from collections.abc import Iterable
from datetime import UTC, datetime, timedelta
from typing import Any, Literal

Tool = Literal["codex", "antigravity", "dsh", "raccoon"]
Record = dict[str, str | int | None]
_MAX_COUNT = 10**15
_COUNT_FIELDS = (
    "inputTokens", "outputTokens", "cacheReadTokens", "cacheWriteTokens", "reasoningTokens",
    "replies", "calls", "toolCalls", "fileReads", "fileEdits", "shellCommands",
)
_LABEL_FIELDS = ("model", "sessionId", "turnId", "channel")


def count(value: Any) -> int | None:
    return value if type(value) is int and 0 <= value <= _MAX_COUNT else None


def label(value: Any, limit: int = 256) -> str | None:
    if not isinstance(value, str) or not value or len(value) > limit:
        return None
    if any(ord(char) < 32 or ord(char) == 127 or 0xD800 <= ord(char) <= 0xDFFF for char in value):
        return None
    return value


def workspace(value: Any) -> str | None:
    value = label(value, 4096)
    if value and (posixpath.isabs(value) or ntpath.splitdrive(value)[0] and ntpath.isabs(value)):
        return value
    return None


def timestamp(value: Any) -> str | None:
    try:
        if isinstance(value, str) and len(value) <= 64:
            parsed = datetime.fromisoformat(value)
            if parsed.utcoffset() is None:
                return None
        elif count(value) is not None:
            parsed = datetime(1970, 1, 1, tzinfo=UTC) + timedelta(milliseconds=value)
        else:
            return None
        parsed = parsed.astimezone(UTC)
        if not 2000 <= parsed.year <= 2200:
            return None
        return parsed.isoformat().replace("+00:00", "Z")
    except (ValueError, OverflowError):
        return None


def native_payload(record: Record) -> Record:
    """Project queued data onto the native usage wire fields; never forward extra keys."""
    record_id = label(record.get("id"))
    tool = record.get("tool")
    at = timestamp(record.get("at"))
    labels = {key: label(record.get(key)) for key in _LABEL_FIELDS}
    counts = {key: count(record.get(key)) for key in _COUNT_FIELDS}
    if (
        record_id is None or tool not in ("codex", "antigravity", "dsh", "raccoon") or at is None
        or labels["sessionId"] is None or record.get("origin") != "native"
        or record.get("precision") != "call" or counts["calls"] != 1
    ):
        raise ValueError("invalid queued native usage record")
    return {
        "id": record_id, "tool": tool, "origin": "native", "at": at, "precision": "call",
        "project": workspace(record.get("project")), "group": None,
        **labels, **counts,
    }


def object_value(value: Any) -> dict[str, Any]:
    return value if isinstance(value, dict) else {}


def stable_id(*native_keys: str | int) -> str:
    return hashlib.sha256(json.dumps(native_keys, separators=(",", ":")).encode()).hexdigest()


_FILE_READS = {"read", "read_file", "view_file"}
_FILE_EDITS = {
    "apply_patch", "edit", "edit_file", "multi_edit", "multi_replace_file_content",
    "replace_file_content", "write", "write_file", "write_to_file",
}
_SHELL_COMMANDS = {"bash", "exec_command", "execute_command", "run_command", "shell"}


def tool_counts(names: Iterable[Any]) -> dict[str, int]:
    result = {"toolCalls": 0, "fileReads": 0, "fileEdits": 0, "shellCommands": 0}
    for name in names:
        result["toolCalls"] += 1
        if not isinstance(name, str):
            continue
        if name in _FILE_READS:
            result["fileReads"] += 1
        elif name in _FILE_EDITS:
            result["fileEdits"] += 1
        elif name in _SHELL_COMMANDS:
            result["shellCommands"] += 1
    return result


def call(
    tool: Tool, session: str, event: str | int, at: str, *,
    project: str | None, model: str | None, turn: str | None, channel: str | None,
    tokens: Iterable[Any], replies: int | None = None, tools: dict[str, int] | None = None,
) -> Record:
    # Construct an allowlisted payload. No native messages or tool arguments leave the parser.
    input_tokens, output, cache_read, cache_write, reasoning = map(count, tokens)
    tools = tools or {}
    return {
        "id": stable_id(session, event), "tool": tool, "origin": "native", "at": at,
        "precision": "call", "model": model, "project": project, "sessionId": session,
        "turnId": turn, "channel": channel, "group": None,
        "inputTokens": input_tokens, "outputTokens": output, "cacheReadTokens": cache_read,
        "cacheWriteTokens": cache_write, "reasoningTokens": reasoning,
        "replies": replies, "calls": 1, "toolCalls": tools.get("toolCalls"),
        "fileReads": tools.get("fileReads"), "fileEdits": tools.get("fileEdits"),
        "shellCommands": tools.get("shellCommands"),
    }
