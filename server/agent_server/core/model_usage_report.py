"""Time ranges, metrics and wire types shared by model usage reads."""

from __future__ import annotations

from collections.abc import Iterable, Mapping
from dataclasses import dataclass
from datetime import date, datetime, timedelta
from decimal import Decimal, localcontext
from typing import Any, Literal
from zoneinfo import ZoneInfo

from pydantic import BaseModel

from agent_server.core.model_usage import (
    COUNTS,
    UsageDisplay,
    UsageModelPrice,
    UsagePricePeriod,
    UsageRecord,
    UsageTool,
    peak_status,
    usage_time_zone,
)

UsageReportPeriod = Literal["today", "7d", "30d", "90d", "all", "custom"]
UsageExportFormat = Literal["summary-csv", "calls-csv", "json"]
TOKEN_COLUMNS = (
    "input_tokens",
    "output_tokens",
    "cache_read_tokens",
    "cache_write_tokens",
)


@dataclass(frozen=True)
class UsageReportRange:
    time_zone: ZoneInfo
    from_date: date | None
    to_date: date | None

    @classmethod
    def resolve(
        cls,
        period: UsageReportPeriod,
        time_zone: str,
        from_date: date | None,
        to_date: date | None,
        *,
        now: datetime,
    ) -> UsageReportRange:
        zone = usage_time_zone(time_zone)
        if period == "all":
            return cls(zone, None, None)
        if period == "custom":
            if from_date is None or to_date is None:
                raise ValueError("custom requires fromDate and toDate")
            if from_date > to_date:
                raise ValueError("fromDate must be on or before toDate")
            return cls(zone, from_date, to_date)
        today = now.astimezone(zone).date()
        days = {"today": 1, "7d": 7, "30d": 30, "90d": 90}[period]
        return cls(zone, today - timedelta(days=days - 1), today)


@dataclass(frozen=True)
class UsageReportSelection:
    dates: UsageReportRange
    tools: tuple[UsageTool, ...] = ()
    models: tuple[str, ...] = ()
    projects: tuple[str, ...] = ()
    channels: tuple[str, ...] = ()
    groups: tuple[str, ...] = ()


class UsageTotals(BaseModel):
    inputTokens: int | None = None
    outputTokens: int | None = None
    cacheReadTokens: int | None = None
    cacheWriteTokens: int | None = None
    reasoningTokens: int | None = None
    replies: int | None = None
    calls: int | None = None
    toolCalls: int | None = None
    fileReads: int | None = None
    fileEdits: int | None = None
    shellCommands: int | None = None
    tokens: int = 0
    costCny: str = "0"


class UsageReportDay(UsageTotals):
    date: date


class UsageReportHour(UsageTotals):
    weekday: int
    hour: int


class UsageReportDayHour(UsageTotals):
    """One calendar day and hour of the report time zone."""

    date: date
    hour: int


class UsageRankItem(UsageTotals):
    key: str
    color: int | None


class UsageRankings(BaseModel):
    models: list[UsageRankItem]
    tools: list[UsageRankItem]
    projects: list[UsageRankItem]


class UsageLargestSession(UsageTotals):
    tool: UsageTool
    sessionId: str
    project: str | None


class UsageOption(BaseModel):
    key: str
    deleted: bool


class UsageOptions(BaseModel):
    tools: list[UsageOption]
    models: list[UsageOption]
    projects: list[UsageOption]
    channels: list[UsageOption]
    groups: list[UsageOption]


class UsagePeakStatus(BaseModel):
    model: str
    period: UsagePricePeriod
    nextAt: datetime | None
    nextPeriod: UsagePricePeriod | None


class ModelUsageReport(BaseModel):
    timeZone: str
    fromDate: date | None
    toDate: date | None
    totals: UsageTotals
    averageCostCny: str | None
    cacheHitRate: float | None
    days: list[UsageReportDay]
    hours: list[UsageReportHour]
    dayHours: list[UsageReportDayHour]
    # Day-precision facts have no hour; they are reported per date instead.
    dayOnly: list[UsageReportDay]
    rankings: UsageRankings
    largestSessions: list[UsageLargestSession]
    options: UsageOptions
    peak: list[UsagePeakStatus]


class UsageTurn(UsageTotals):
    turnId: str


class ModelUsageSession(BaseModel):
    display: UsageDisplay
    totals: UsageTotals
    cacheHitRate: float | None
    turns: list[UsageTurn]


class UsageExportFact(UsageRecord):
    priceId: str | None
    pricePeriod: UsagePricePeriod | None
    costCny: str


def money_text(value: Decimal) -> str:
    text = format(value, "f")
    return text.rstrip("0").rstrip(".") if "." in text else text


def usage_metrics(row: Mapping[str, Any]) -> dict[str, int | str | None]:
    counts = {
        name: int(value) if (value := row[column]) is not None else None
        for name, column in COUNTS.items()
    }
    # Reasoning tokens are already part of output tokens.
    return {
        **counts,
        "tokens": sum(
            counts[column] or 0
            for column in (
                "inputTokens",
                "outputTokens",
                "cacheReadTokens",
                "cacheWriteTokens",
            )
        ),
        "costCny": money_text(row["cost_cny"] or Decimal(0)),
    }


def average_cost(totals: UsageTotals) -> str | None:
    if not totals.calls:
        return None
    with localcontext() as context:
        context.prec = 64
        value = (Decimal(totals.costCny) / totals.calls).quantize(
            Decimal("0.000000000001")
        )
    return money_text(value)


def cache_hit_rate(row: Mapping[str, Any]) -> float | None:
    denominator = row["cache_input"]
    return float(row["cache_hits"] / denominator) if denominator else None


def rank_usage(
    rows: Iterable[Mapping[str, Any]], dimension: str
) -> list[UsageRankItem]:
    items = sorted(
        (row for row in rows if row[dimension] is not None),
        key=lambda row: (
            row["cost_cny"].copy_negate(),
            -sum(row[column] or 0 for column in TOKEN_COLUMNS),
            row[dimension],
        ),
    )
    return [
        UsageRankItem(
            key=row[dimension], color=index if index < 5 else None, **usage_metrics(row)
        )
        for index, row in enumerate(items)
    ]


def model_peak_status(
    prices: Iterable[UsageModelPrice], now: datetime
) -> list[UsagePeakStatus]:
    result = []
    for price in prices:
        version = next(
            (version for version in price.versions if version.effectiveAt <= now), None
        )
        if version is None:
            continue
        period, next_at, next_period = (
            peak_status(version.peak, now) if version.peak else ("base", None, None)
        )
        result.append(
            UsagePeakStatus(
                model=price.model, period=period, nextAt=next_at, nextPeriod=next_period
            )
        )
    return result
