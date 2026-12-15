"""Model token and cost facts, independent of platform activity events."""

from __future__ import annotations

from datetime import UTC, datetime, timedelta
from decimal import Decimal
from hashlib import sha256
from string import hexdigits
from typing import Annotated, Literal
from zoneinfo import ZoneInfo, ZoneInfoNotFoundError

from pydantic import (
    AwareDatetime,
    BaseModel,
    ConfigDict,
    Field,
    StringConstraints,
    field_validator,
    model_validator,
)

UsageTool = Literal["codex", "antigravity", "dsh", "raccoon"]
UsageOrigin = Literal["native", "ledger", "splitrail", "synthetic"]
UsagePrecision = Literal["call", "bucket", "day"]
UsagePricePeriod = Literal["base", "peak"]
UsageImportFormat = Literal["dsh-ledger", "splitrail", "synthetic"]
TOOL_NAMES: dict[UsageTool, str] = {
    "codex": "Codex CLI",
    "antigravity": "Antigravity CLI",
    "dsh": "DeepSeek Harness",
    "raccoon": "商汤小浣熊",
}
DEFAULT_TIME_ZONE = "Asia/Shanghai"
SOURCE_TIME_ZONE = ZoneInfo(DEFAULT_TIME_ZONE)


def usage_session_key(
    tool: UsageTool, session_id: str | None, origin: UsageOrigin | None = None
) -> str | None:
    if session_id is None:
        return None
    if origin in (None, "splitrail"):
        prefix = TOOL_NAMES[tool] + ":"
        digest = session_id.removeprefix(prefix)
        if (
            digest != session_id
            and len(digest) == 64
            and all(character in hexdigits for character in digest)
        ):
            return digest.lower()
    return sha256(session_id.encode("utf-8")).hexdigest()


Key = Annotated[
    str, StringConstraints(min_length=1, max_length=256, pattern=r"^[^\x00-\x1f\x7f]+$")
]
PathText = Annotated[
    str,
    StringConstraints(min_length=1, max_length=4096, pattern=r"^[^\x00-\x1f\x7f]+$"),
]
Count = Annotated[int, Field(strict=True, ge=0, le=10**15)]
Rate = Annotated[
    Decimal, Field(ge=0, le=10**6, max_digits=13, decimal_places=6, allow_inf_nan=False)
]
COUNTS = {
    "inputTokens": "input_tokens",
    "outputTokens": "output_tokens",
    "cacheReadTokens": "cache_read_tokens",
    "cacheWriteTokens": "cache_write_tokens",
    "reasoningTokens": "reasoning_tokens",
    "replies": "replies",
    "calls": "calls",
    "toolCalls": "tool_calls",
    "fileReads": "file_reads",
    "fileEdits": "file_edits",
    "shellCommands": "shell_commands",
}


class UsagePayload(BaseModel):
    model_config = ConfigDict(extra="forbid")


class UsageRecord(UsagePayload):
    id: Key
    tool: UsageTool
    origin: UsageOrigin = "native"
    at: AwareDatetime
    precision: UsagePrecision
    model: Key | None = None
    project: PathText | None = None
    sessionId: Key | None = None
    turnId: Key | None = None
    channel: Key | None = None
    group: Key | None = None
    inputTokens: Count | None = None
    outputTokens: Count | None = None
    cacheReadTokens: Count | None = None
    cacheWriteTokens: Count | None = None
    reasoningTokens: Count | None = None
    replies: Count | None = None
    calls: Count | None = None
    toolCalls: Count | None = None
    fileReads: Count | None = None
    fileEdits: Count | None = None
    shellCommands: Count | None = None

    @field_validator("at")
    @classmethod
    def valid_timestamp(cls, value: datetime) -> datetime:
        if not 2000 <= value.year <= 2200:
            raise ValueError("timestamp is outside the supported desktop usage years")
        return value.astimezone(UTC)

    @model_validator(mode="before")
    @classmethod
    def drop_retired_effort(cls, data: object) -> object:
        # The thinking-effort dimension is retired. Connectors built before this
        # release still send it: accept the batch and ignore the value instead of
        # rejecting every record. It is never stored and never exported.
        if isinstance(data, dict) and "effort" in data:
            return {key: value for key, value in data.items() if key != "effort"}
        return data

    @model_validator(mode="after")
    def has_a_fact(self) -> UsageRecord:
        if all(getattr(self, name) is None for name in COUNTS):
            raise ValueError("at least one count is required")
        return self


class UsageIngest(UsagePayload):
    records: Annotated[list[UsageRecord], Field(min_length=1, max_length=250)]

    @field_validator("records")
    @classmethod
    def native_only(cls, records: list[UsageRecord]) -> list[UsageRecord]:
        if any(record.origin != "native" for record in records):
            raise ValueError("Connector must send native records")
        return records


class UsageRates(UsagePayload):
    input: Rate = Decimal(0)
    output: Rate = Decimal(0)
    cacheRead: Rate = Decimal(0)
    cacheWrite: Rate = Decimal(0)


class UsageWindow(UsagePayload):
    weekdays: Annotated[
        list[Annotated[int, Field(strict=True, ge=0, le=6)]],
        Field(min_length=1, max_length=7),
    ]
    startMinute: Annotated[int, Field(strict=True, ge=0, lt=1440)]
    endMinute: Annotated[int, Field(strict=True, ge=0, le=1440)]

    @model_validator(mode="after")
    def valid_window(self) -> UsageWindow:
        if self.startMinute == self.endMinute or len(set(self.weekdays)) != len(
            self.weekdays
        ):
            raise ValueError(
                "window must have a nonzero duration and distinct weekdays"
            )
        return self


def usage_time_zone(name: str) -> ZoneInfo:
    try:
        return ZoneInfo(name)
    except (ValueError, ZoneInfoNotFoundError) as exc:
        raise ValueError("invalid IANA time zone") from exc


class UsagePeak(UsagePayload):
    rates: UsageRates
    timeZone: Annotated[str, StringConstraints(min_length=1, max_length=100)]
    windows: Annotated[list[UsageWindow], Field(min_length=1, max_length=24)]

    @field_validator("timeZone")
    @classmethod
    def valid_zone(cls, value: str) -> str:
        return usage_time_zone(value).key


class UsagePrice(UsagePayload):
    model: Key
    rates: UsageRates = Field(default_factory=UsageRates)
    peak: UsagePeak | None = None


class UsagePriceVersion(UsagePayload):
    id: str
    effectiveAt: AwareDatetime
    rates: UsageRates
    peak: UsagePeak | None = None


class UsageModelPrice(UsagePayload):
    model: str
    versions: list[UsagePriceVersion]


UsageWidgetKey = Literal["today", "models", "peak"]


class UsageWidget(UsagePayload):
    key: UsageWidgetKey
    enabled: bool = True


class UsageReminders(UsagePayload):
    enabled: bool = True
    minutesBefore: Annotated[int, Field(strict=True, ge=1, le=120)] = 10
    popup: bool = True
    notification: bool = True
    position: Literal[
        "top-right", "top-left", "bottom-right", "bottom-left", "top-center"
    ] = "top-right"


class UsageDisplay(UsagePayload):
    timeZone: Annotated[str, StringConstraints(min_length=1, max_length=100)] = (
        DEFAULT_TIME_ZONE
    )
    sidebarLayout: Literal["icons", "combined", "simple", "standard", "compact"] = (
        "standard"
    )
    widgets: list[UsageWidget] = Field(
        default_factory=lambda: [
            UsageWidget(key="today"),
            UsageWidget(key="models"),
            UsageWidget(key="peak"),
        ]
    )
    composer: bool = True
    turnCost: bool = True
    reminders: UsageReminders = Field(default_factory=UsageReminders)

    @field_validator("timeZone")
    @classmethod
    def valid_zone(cls, value: str) -> str:
        return usage_time_zone(value).key

    @field_validator("widgets")
    @classmethod
    def complete_order(cls, widgets: list[UsageWidget]) -> list[UsageWidget]:
        if len(widgets) != 3 or {widget.key for widget in widgets} != {
            "today",
            "models",
            "peak",
        }:
            raise ValueError("widgets must list today, models and peak once each")
        return widgets


class UsageGroup(UsagePayload):
    key: Key
    deleted: bool = False


class UsageChannel(UsageGroup):
    group: Key | None = None


class UsageSettings(UsagePayload):
    display: UsageDisplay
    prices: list[UsageModelPrice]
    channels: list[UsageChannel]
    groups: list[UsageGroup]


def price_period(peak: UsagePeak | None, at: datetime) -> UsagePricePeriod:
    if peak is None:
        return "base"
    local = at.astimezone(ZoneInfo(peak.timeZone))
    minute = 60 * local.hour + local.minute
    weekday = local.weekday()
    for window in peak.windows:
        if window.endMinute > window.startMinute:
            active = (
                weekday in window.weekdays
                and window.startMinute <= minute < window.endMinute
            )
        else:
            active = (weekday in window.weekdays and minute >= window.startMinute) or (
                (weekday - 1) % 7 in window.weekdays and minute < window.endMinute
            )
        if active:
            return "peak"
    return "base"


def peak_status(
    peak: UsagePeak, at: datetime
) -> tuple[UsagePricePeriod, datetime | None, UsagePricePeriod | None]:
    """Return the current period and the next schedule edge, including clock changes."""
    period = price_period(peak, at)
    zone = ZoneInfo(peak.timeZone)
    local = at.astimezone(zone)
    midnight = local.replace(hour=0, minute=0, second=0, microsecond=0)
    candidates: set[datetime] = set()
    minutes = {
        0,
        *(window.startMinute for window in peak.windows),
        *(window.endMinute for window in peak.windows),
    }
    for day in range(9):
        for minute in minutes:
            wall = midnight + timedelta(days=day, minutes=minute)
            for fold in (0, 1):
                candidates.add(wall.replace(fold=fold).astimezone(UTC))
    # A clock jump can skip a boundary entirely, or cross it backwards.
    step = timedelta(hours=6)
    start = at.astimezone(UTC).replace(second=0, microsecond=0)
    for offset in range(32):
        lo = start + offset * step
        hi = lo + step
        old_offset = lo.astimezone(zone).utcoffset()
        if hi.astimezone(zone).utcoffset() == old_offset:
            continue
        while hi - lo > timedelta(minutes=1):
            mid = lo + timedelta(minutes=(hi - lo) // timedelta(minutes=2))
            if mid.astimezone(zone).utcoffset() == old_offset:
                lo = mid
            else:
                hi = mid
        candidates.add(hi)
    next_period: UsagePricePeriod = "base" if period == "peak" else "peak"
    for candidate in sorted(candidates):
        if candidate > at and price_period(peak, candidate) == next_period:
            return period, candidate, next_period
    return period, None, None


def record_charge(
    record: UsageRecord, version: UsagePriceVersion
) -> tuple[Decimal, UsagePricePeriod]:
    period = (
        price_period(version.peak, record.at) if record.precision != "day" else "base"
    )
    rates = (
        version.peak.rates
        if version.peak is not None and period == "peak"
        else version.rates
    )
    return (
        (record.inputTokens or 0) * rates.input
        + (record.outputTokens or 0) * rates.output
        + (record.cacheReadTokens or 0) * rates.cacheRead
        + (record.cacheWriteTokens or 0) * rates.cacheWrite
    ) / 1_000_000, period
