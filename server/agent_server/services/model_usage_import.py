"""Convert historical snapshots to model usage facts."""

from __future__ import annotations

import calendar
import json
import re
from collections import Counter, defaultdict
from datetime import UTC, date, datetime, time, timedelta
from hashlib import sha256
from pathlib import PureWindowsPath
from typing import Any
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

from pydantic import TypeAdapter, ValidationError

from agent_server.core.model_usage import TOOL_NAMES, Count, UsageRecord, UsageTool

_LEDGER_COUNTS = {
    "input": "inputTokens",
    "output": "outputTokens",
    "cacheRead": "cacheReadTokens",
    "cacheWrite": "cacheWriteTokens",
    "reasoning": "reasoningTokens",
    "calls": "calls",
}
_SPLITRAIL_COUNTS = {
    "inputTokens": "inputTokens",
    "outputTokens": "outputTokens",
    "cachedTokens": "cacheReadTokens",
    "reasoningTokens": "reasoningTokens",
    "messages": "replies",
    "toolCalls": "toolCalls",
    "filesRead": "fileReads",
    "filesEdited": "fileEdits",
    "terminalCommands": "shellCommands",
}
_SYNTHETIC_COUNTS = {
    "input": "inputTokens",
    "output": "outputTokens",
    "cached": "cacheReadTokens",
    "calls": "calls",
    "replies": "replies",
}
_TOOLS = {
    name.casefold(): tool
    for tool, label in TOOL_NAMES.items()
    for name in (tool, label)
}
_COUNT = TypeAdapter(Count)
_DATE_KEY = re.compile(r"[0-9]{4}-[0-9]{2}-[0-9]{2}")
_EPOCH = datetime(1970, 1, 1, tzinfo=UTC)


def _object(value: object, path: str) -> dict[str, Any]:
    if not isinstance(value, dict) or any(not isinstance(key, str) for key in value):
        raise ValueError(f"{path} must be an object")
    return value


def _array(value: object, path: str) -> list[Any]:
    if not isinstance(value, list):
        raise TypeError(f"{path} must be an array")
    return value


def _text(value: object, path: str) -> str | None:
    if value is None:
        return None
    if not isinstance(value, str):
        raise TypeError(f"{path} must be text")
    return value if value.strip() else None


def _count(value: object, path: str) -> int | None:
    if value is None:
        return None
    try:
        return _COUNT.validate_python(value)
    except ValidationError:
        raise ValueError(
            f"{path} must be a non-negative integer no greater than 10^15"
        ) from None


def _counts(row: dict[str, Any], mapping: dict[str, str], path: str) -> dict[str, int]:
    return {
        target: count
        for source, target in mapping.items()
        if (count := _count(row.get(source), f"{path}.{source}")) is not None
    }


def _date(value: object, path: str) -> date | None:
    text = _text(value, path)
    if text is not None and _DATE_KEY.fullmatch(text):
        try:
            year_text, month_text, day_text = text.split("-")
            year, month, day_of_month = int(year_text), int(month_text), int(day_text)
            if not 1 <= month <= 12 or not 1 <= day_of_month <= calendar.monthrange(year, month)[1]:
                return None
            day = date(year, month, day_of_month)
        except ValueError:
            return None
        if 2000 <= day.year <= 2200 and day.isoformat() == text:
            return day
    return None


def _timestamp(value: object, path: str) -> datetime:
    try:
        if type(value) is int:
            stamp = _EPOCH + timedelta(milliseconds=value)
        elif isinstance(value, str):
            stamp = datetime.fromisoformat(value)
        elif isinstance(value, datetime):
            stamp = value
        else:
            raise ValueError
        if stamp.utcoffset() is None or not 2000 <= stamp.year <= 2200:
            raise ValueError
        stamp = stamp.astimezone(UTC)
        if not 2000 <= stamp.year <= 2200:
            raise ValueError
        return stamp
    except (ValueError, OverflowError):
        raise ValueError(
            f"{path} must be a valid timestamp with a time zone or epoch milliseconds"
        ) from None


def _day_start(day: date, zone: ZoneInfo, path: str) -> datetime:
    instant = datetime.combine(day, time.min, zone).astimezone(UTC)
    if instant.astimezone(zone).date() != day:
        raise ValueError(f"{path} does not exist in the import time zone")
    return instant


def _tool(value: object, path: str) -> UsageTool:
    name = _text(value, path)
    if name is None or name.casefold() not in _TOOLS:
        raise ValueError(
            f"{path} must identify Codex CLI, Antigravity CLI, DeepSeek Harness "
            "or SenseTime Raccoon"
        )
    return _TOOLS[name.casefold()]


def _absolute_path(value: str | None) -> bool:
    return value is not None and (
        value.startswith("/") or PureWindowsPath(value).is_absolute()
    )


def _valid_project(value: str | None) -> str | None:
    return value if _absolute_path(value) else None


class _Import:
    def __init__(self) -> None:
        self.records: list[UsageRecord] = []
        self.notices: list[str] = []
        self.occurrences: Counter[str] = Counter()

    def emit(self, path: str, *, day: date | None = None, **fields: Any) -> None:
        if not fields.keys() & _USAGE_COUNT_FIELDS:
            raise ValueError(f"{path} has no usage counts")
        # Ignore prices and snapshot metadata when deriving identity. Day facts
        # retain their calendar key when interpreted in another time zone.
        identity = {
            **fields,
            "at": day.isoformat() if day else fields["at"].isoformat(),
        }
        encoded = json.dumps(identity, sort_keys=True, separators=(",", ":")).encode()
        digest = sha256(encoded).hexdigest()
        self.occurrences[digest] += 1
        suffix = self.occurrences[digest]
        record_id = f"{fields['origin']}:{digest}:{suffix}"
        try:
            record = UsageRecord.model_validate({"id": record_id, **fields})
        except ValidationError as exc:
            location = ".".join(map(str, exc.errors(include_input=False)[0]["loc"]))
            raise ValueError(
                f"{path} has an invalid {location or 'usage fact'}"
            ) from None
        self.records.append(record)


_USAGE_COUNT_FIELDS = (
    set(_LEDGER_COUNTS.values())
    | set(_SPLITRAIL_COUNTS.values())
    | set(_SYNTHETIC_COUNTS.values())
)


def _residual(
    total: dict[str, int], attributed: Counter[str], path: str
) -> dict[str, int]:
    remaining = {}
    for name, count in total.items():
        if count < attributed[name]:
            raise ValueError(f"{path} total for {name} is smaller than its breakdown")
        if name not in attributed or count > attributed[name]:
            remaining[name] = count - attributed[name]
    return remaining


def _ledger_models(
    row: dict[str, Any], path: str
) -> dict[tuple[str, str], dict[str, int]]:
    models = {}
    for index, (key, value) in enumerate(
        _object(row.get("byProviderModel", {}), f"{path}.byProviderModel").items()
    ):
        item = f"{path}.byProviderModel[{index}]"
        channel, sep, model = key.partition(":")
        if not sep or not channel.strip() or not model.strip():
            raise ValueError(f"{item} needs a channel:model key")
        counts = _counts(_object(value, item), _LEDGER_COUNTS, item)
        if not counts:
            raise ValueError(f"{item} has no usage counts")
        models[channel, model] = counts
    return models


def _ledger_date(
    result: _Import,
    key: str,
    day: dict[str, Any],
    timestamps: list[datetime | None],
    zone: ZoneInfo,
    path: str,
) -> date:
    keyed = _date(key, path)
    declared = _date(day.get("date"), f"{path}.date")
    if keyed is not None:
        if declared is not None and declared != keyed:
            raise ValueError(f"{path}.date disagrees with its day key")
        return keyed
    source_days = {
        stamp.astimezone(zone).date() for stamp in timestamps if stamp is not None
    }
    if day.get("at") is not None:
        source_days.add(_timestamp(day["at"], f"{path}.at").astimezone(zone).date())
    if declared is not None:
        source_days.add(declared)
    if len(source_days) != 1:
        raise ValueError(f"{path} has an invalid date and no unambiguous local date")
    recovered = source_days.pop()
    label = f" {key}" if _DATE_KEY.fullmatch(key) else ""
    result.notices.append(
        f"{path} recovered invalid day key{label} as {recovered.isoformat()}"
    )
    return recovered


def _parse_ledger(result: _Import, document: object, zone: ZoneInfo) -> None:
    doc = _object(document, "ledger")
    days = _object(doc.get("days"), "ledger.days")
    seen: set[date] = set()
    for index, (key, value) in enumerate(days.items()):
        path = f"ledger.days[{index}]"
        day = _object(value, path)
        sessions = [
            _object(session, f"{path}.sessions[{i}]")
            for i, session in enumerate(
                _array(day.get("sessions", []), f"{path}.sessions")
            )
        ]
        stamps = [
            _timestamp(session["at"], f"{path}.sessions[{i}].at")
            if session.get("at") is not None
            else None
            for i, session in enumerate(sessions)
        ]
        date_key = _ledger_date(result, key, day, stamps, zone, path)
        if date_key in seen:
            raise ValueError(f"{path} resolves to a duplicate ledger day")
        seen.add(date_key)
        midnight = _day_start(date_key, zone, path)
        session_models: dict[tuple[str, str], Counter[str]] = defaultdict(Counter)
        session_remainder: Counter[str] = Counter()
        daily_attributed: Counter[str] = Counter()
        session_ids: set[str] = set()
        for i, (session, stamp) in enumerate(zip(sessions, stamps, strict=True)):
            item = f"{path}.sessions[{i}]"
            session_id = _text(session.get("id"), f"{item}.id")
            if session_id is not None:
                if session_id in session_ids:
                    raise ValueError(f"{item} repeats a session in the same ledger day")
                session_ids.add(session_id)
            at = (
                stamp
                if stamp is not None and stamp.astimezone(zone).date() == date_key
                else midnight
            )
            base = {
                "origin": "ledger",
                "tool": "dsh",
                "precision": "day",
                "at": at,
                "sessionId": session_id,
                "project": _valid_project(
                    _text(session.get("project"), f"{item}.project")
                ),
            }
            per_session: Counter[str] = Counter()
            for (channel, model), counts in _ledger_models(session, item).items():
                result.emit(
                    item, day=date_key, **base, channel=channel, model=model, **counts
                )
                session_models[channel, model].update(counts)
                per_session.update(counts)
            unknown_model = _residual(
                _counts(session, _LEDGER_COUNTS, item), per_session, item
            )
            if unknown_model:
                result.emit(item, day=date_key, **base, **unknown_model)
                session_remainder.update(unknown_model)
            daily_attributed.update(per_session)
            daily_attributed.update(unknown_model)

        day_base = {
            "origin": "ledger",
            "tool": "dsh",
            "precision": "day",
            "at": midnight,
        }
        day_model_remainder: Counter[str] = Counter()
        for (channel, model), counts in _ledger_models(day, path).items():
            remaining = _residual(
                counts, session_models[channel, model], f"{path}.byProviderModel"
            )
            if remaining:
                result.emit(
                    path,
                    day=date_key,
                    **day_base,
                    channel=channel,
                    model=model,
                    **remaining,
                )
                daily_attributed.update(remaining)
                day_model_remainder.update(remaining)
        declared = _counts(day, _LEDGER_COUNTS, path)
        if any(
            session_remainder[name] and name not in declared
            for name in day_model_remainder
            if day_model_remainder[name]
        ):
            raise ValueError(
                f"{path} cannot reconcile unmodelled sessions without day totals"
            )
        unknown = _residual(declared, daily_attributed, path)
        if unknown:
            result.emit(path, day=date_key, **day_base, **unknown)
        if any(day_model_remainder.values()) or any(unknown.values()):
            result.notices.append(
                f"{path} on {date_key.isoformat()} includes usage without a session"
            )


def _splitrail_projects(snapshot: dict[str, Any]) -> dict[str, str | None]:
    projects = {}
    for index, value in enumerate(
        _array(snapshot.get("projects", []), "splitrail.projects")
    ):
        path = f"splitrail.projects[{index}]"
        project = _object(value, path)
        key = _text(project.get("id"), f"{path}.id")
        if key is None:
            raise ValueError(f"{path}.id is required")
        candidates = {
            name
            for item in _array(project.get("paths"), f"{path}.paths")
            if (name := _valid_project(_text(item, f"{path}.paths"))) is not None
        }
        resolved = _valid_project(key) or (
            candidates.pop() if len(candidates) == 1 else None
        )
        if key in projects and projects[key] != resolved:
            raise ValueError(f"{path} has a conflicting project mapping")
        projects[key] = resolved
    return projects


def _parse_splitrail(result: _Import, document: object, zone: ZoneInfo) -> None:
    if isinstance(document, list):
        if len(document) != 3 or _text(document[0], "splitrail version") is None:
            raise ValueError(
                "splitrail cache must contain version, time zone and snapshot"
            )
        name = _text(document[1], "splitrail time zone")
        try:
            zone = ZoneInfo(name or "")
        except (ValueError, ZoneInfoNotFoundError):
            raise ValueError("splitrail cache time zone must be an IANA name") from None
        document = document[2]
    snapshot = _object(document, "splitrail snapshot")
    projects = _splitrail_projects(snapshot)
    bad_dates = 0
    combined_cache = False
    for index, value in enumerate(_array(snapshot.get("rows"), "splitrail.rows")):
        path = f"splitrail.rows[{index}]"
        row = _object(value, path)
        tool = _tool(row.get("tool"), f"{path}.tool")
        stamp = _timestamp(row.get("timestamp"), f"{path}.timestamp")
        local = stamp.astimezone(zone)
        declared = _date(row.get("date"), f"{path}.date")
        if declared is None:
            bad_dates += 1
        elif isinstance(document, dict) and declared != local.date():
            # The export can be a web response without its original time zone.
            # Its epoch timestamp still supplies the actual instant.
            bad_dates += 1
        hour = row.get("hour")
        if hour is not None and (type(hour) is not int or not 0 <= hour < 24):
            raise ValueError(f"{path}.hour must be an integer from 0 to 23")
        counts = _counts(row, _SPLITRAIL_COUNTS, path)
        added = _count(row.get("filesAdded"), f"{path}.filesAdded")
        if added is not None:
            counts["fileEdits"] = counts.get("fileEdits", 0) + added
        # cachedTokens combines reads and writes. Retain the combined total
        # in the cache read field when the snapshot cannot split it.
        combined_cache |= bool(counts.get("cacheReadTokens"))
        if tool == "antigravity" and counts.get("cacheReadTokens") == 0:
            counts.pop("cacheReadTokens")
        project = _text(row.get("project"), f"{path}.project")
        model = _text(row.get("model"), f"{path}.model")
        result.emit(
            path,
            origin="splitrail",
            tool=tool,
            precision="bucket",
            at=stamp,
            project=projects.get(project, _valid_project(project)),
            model=None if model == "Unknown model" else model,
            sessionId=_text(row.get("session"), f"{path}.session"),
            **counts,
        )
    if bad_dates:
        result.notices.append(
            f"Splitrail used epoch timestamps for {bad_dates} rows with missing or inconsistent dates"
        )
    if combined_cache:
        result.notices.append(
            "Splitrail reports cached tokens together, so the combined counts are in cacheReadTokens"
        )


def _parse_synthetic(result: _Import, document: object, zone: ZoneInfo) -> None:
    doc = _object(document, "synthetic")
    if "schema" in doc and doc["schema"] != "agents-anywhere/usage-baseline/v1":
        raise ValueError("synthetic.schema is not a supported usage baseline")
    days: set[date] = set()
    totals: Counter[str] = Counter()
    for index, value in enumerate(_array(doc.get("days"), "synthetic.days")):
        path = f"synthetic.days[{index}]"
        day = _object(value, path)
        date_key = _date(day.get("date"), f"{path}.date")
        if date_key is None:
            raise ValueError(f"{path}.date must be a valid calendar date")
        if date_key in days:
            raise ValueError(f"{path} repeats a synthetic day")
        days.add(date_key)
        midnight = _day_start(date_key, zone, path)
        for i, value in enumerate(_array(day.get("rows"), f"{path}.rows")):
            item = f"{path}.rows[{i}]"
            row = _object(value, item)
            if "date" in row and _date(row["date"], f"{item}.date") != date_key:
                raise ValueError(f"{item}.date disagrees with its synthetic day")
            counts = _counts(row, _SYNTHETIC_COUNTS, item)
            result.emit(
                item,
                day=date_key,
                origin="synthetic",
                tool="dsh",
                precision="day",
                at=midnight,
                model=_text(row.get("model"), f"{item}.model"),
                **counts,
            )
            totals.update(counts)
    declared = _count(doc.get("totalTokens"), "synthetic.totalTokens")
    if declared is not None and declared != sum(
        totals[name] for name in ("inputTokens", "outputTokens", "cacheReadTokens")
    ):
        raise ValueError("synthetic.totalTokens disagrees with the sum of daily rows")


def parse_import(
    format: str, document: object, time_zone: ZoneInfo
) -> tuple[list[UsageRecord], list[str]]:
    """Validate a snapshot and return all facts and reconciliation notices.

    Malformed data raises ValueError before the caller writes any facts.
    """
    parsers = {
        "dsh-ledger": _parse_ledger,
        "splitrail": _parse_splitrail,
        "synthetic": _parse_synthetic,
    }
    if format not in parsers:
        raise ValueError("unsupported usage import format")
    result = _Import()
    parsers[format](result, document, time_zone)
    return result.records, result.notices
