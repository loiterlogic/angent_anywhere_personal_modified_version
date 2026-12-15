"""Account-scoped reports over the effective model usage facts."""

from __future__ import annotations

import asyncio
import logging
from collections import OrderedDict
from collections.abc import AsyncIterator, Mapping
from contextlib import asynccontextmanager
from dataclasses import dataclass
from datetime import UTC, date, datetime, time, timedelta
from time import monotonic as _monotonic
from typing import Any

from sqlalchemy import (
    Date,
    and_,
    case,
    cast,
    exists,
    extract,
    func,
    literal,
    or_,
    select,
    text,
    tuple_,
    union_all,
)
from sqlalchemy.ext.asyncio import AsyncConnection, AsyncEngine

from agent_server.core.model_usage import COUNTS, UsageTool, usage_session_key
from agent_server.core.model_usage_report import (
    TOKEN_COLUMNS,
    ModelUsageReport,
    ModelUsageSession,
    UsageExportFact,
    UsageLargestSession,
    UsageOption,
    UsageOptions,
    UsageRankings,
    UsageReportDay,
    UsageReportDayHour,
    UsageReportHour,
    UsageReportPeriod,
    UsageReportRange,
    UsageReportSelection,
    UsageTotals,
    UsageTurn,
    average_cost,
    cache_hit_rate,
    model_peak_status,
    money_text,
    rank_usage,
    usage_metrics,
)
from agent_server.infra.db.engine import read_connection
from agent_server.infra.db.schema import model_usage_channels as channels
from agent_server.infra.db.schema import model_usage_groups as groups
from agent_server.infra.db.schema import model_usage_records as records
from agent_server.infra.repositories.model_usage import ModelUsageRepositoryMixin

MAX_EXPORT_FACTS = 100_000
MAX_CUSTOM_DAYS = 366
_EXPORT_BATCH = 250
_LARGEST_SESSIONS = 10


class UsageReportError(ValueError):
    """An invalid date range, time zone, or excessively large export."""


@asynccontextmanager
async def _report_snapshot(engine: AsyncEngine) -> AsyncIterator[AsyncConnection]:
    async with read_connection(engine) as conn:
        # Exit AUTOCOMMIT before autobegin so asyncpg can open server-side
        # cursors and SQLAlchemy rolls back the transaction on checkout close.
        await conn.execution_options(isolation_level="REPEATABLE READ")
        await conn.execute(
            text("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        )
        # A reporting aggregate over 60k rows crosses the JIT cost threshold on
        # the deployed server, so every read paid ~0.6s to compile LLVM code for
        # a query that runs once. Reporting reads are not hot loops.
        await conn.execute(text("SET LOCAL jit = off"))
        yield conn


def _effective_facts(user_id: str):
    """Facts whose day is not already covered by a higher-priority origin.

    A correlated EXISTS here re-ran per row and cost seconds on a 60k-row
    account. One grouped pass over the same index answers the same question:
    a session day with a native fact hides its ledger and Splitrail facts, and
    a day with a ledger fact hides its Splitrail facts.
    """
    higher = records.alias("higher")
    covered = (
        select(
            higher.c.tool,
            higher.c.session_key,
            higher.c.source_day,
        )
        .where(
            higher.c.user_id == user_id,
            higher.c.session_key.is_not(None),
            higher.c.origin.in_(("native", "ledger")),
        )
        .group_by(higher.c.tool, higher.c.session_key, higher.c.source_day)
        .subquery("covered_days")
    )
    native_day = exists(
        select(literal(1)).where(
            covered.c.tool == records.c.tool,
            covered.c.session_key == records.c.session_key,
            covered.c.source_day == records.c.source_day,
        )
    )
    # Compare before applying report filters (including the display date). A
    # higher-priority fact on the same source day may have different metadata.
    return (
        records.c.user_id == user_id,
        or_(
            records.c.session_key.is_(None),
            records.c.origin.not_in(("ledger", "splitrail")),
            ~native_day,
        ),
    )


def _selected_facts(user_id: str, selection: UsageReportSelection):
    dates = selection.dates
    local_at = func.timezone(dates.time_zone.key, records.c.occurred_at)
    is_day = records.c.precision == "day"
    report_day = case((is_day, records.c.source_day), else_=cast(local_at, Date))
    weekday = case((~is_day, extract("isodow", local_at) - 1))
    hour = case((~is_day, extract("hour", local_at)))
    query = select(
        *(column for column in records.c if column is not records.c.user_id),
        report_day.label("report_day"),
        weekday.label("weekday"),
        hour.label("hour"),
    ).where(*_effective_facts(user_id))
    if dates.from_date is not None and dates.to_date is not None:
        by_instant = cast(local_at, Date).between(dates.from_date, dates.to_date)
        # A conservative instant prefilter can use the occurred_at index. The
        # exact local date predicate handles DST and skipped/repeated midnights.
        one_day = timedelta(days=1)
        if dates.from_date > date.min and dates.to_date < date.max - one_day:
            lo = datetime.combine(dates.from_date - one_day, time.min, UTC)
            hi = datetime.combine(dates.to_date + 2 * one_day, time.min, UTC)
            by_instant = and_(
                records.c.occurred_at >= lo, records.c.occurred_at < hi, by_instant
            )
        query = query.where(
            or_(
                and_(
                    is_day, records.c.source_day.between(dates.from_date, dates.to_date)
                ),
                and_(~is_day, by_instant),
            )
        )
    for column, values in (
        (records.c.tool, selection.tools),
        (records.c.model, selection.models),
        (records.c.project, selection.projects),
        (records.c.channel, selection.channels),
        (records.c.group_key, selection.groups),
    ):
        if values:
            query = query.where(column.in_(values))
    return query.cte("selected_usage")


def _metric_columns(c):
    paired = and_(
        c.input_tokens.is_not(None),
        c.cache_read_tokens.is_not(None),
        # Splitrail stores combined cache reads and writes in the read field.
        # It counts toward tokens, not the hit rate.
        c.origin != "splitrail",
    )
    return (
        *(func.sum(c[column]).label(column) for column in COUNTS.values()),
        func.sum(c.cost_cny).label("cost_cny"),
        func.sum(case((paired, c.cache_read_tokens))).label("cache_hits"),
        func.sum(case((paired, c.input_tokens + c.cache_read_tokens))).label(
            "cache_input"
        ),
    )


# Dimension order of every GROUPING mask below. One grouped scan answers all
# report sections; each mask has exactly one bit set per grouped dimension and
# one bit clear per aggregated-away dimension, so sections never collide.
_MASK_PROJECT = 1 << 0
_MASK_TOOL = 1 << 1
_MASK_MODEL = 1 << 2
_MASK_HOUR = 1 << 3
_MASK_WEEKDAY = 1 << 4
_MASK_REPORT_DAY = 1 << 5
_ALL_DIMENSIONS = (
    _MASK_REPORT_DAY
    | _MASK_WEEKDAY
    | _MASK_HOUR
    | _MASK_MODEL
    | _MASK_TOOL
    | _MASK_PROJECT
)


async def _report_metrics(conn: AsyncConnection, c):
    by_dimension = (
        c.report_day,
        c.weekday,
        c.hour,
        c.model,
        c.tool,
        c.project,
    )
    # PostgreSQL's GROUPING mask distinguishes a missing dimension value from
    # the all-facts row, and allows all these aggregates in one scan.
    mask = func.grouping(*by_dimension).label("mask")
    query = select(*by_dimension, mask, *_metric_columns(c)).group_by(
        func.grouping_sets(
            tuple_(),
            c.report_day,
            tuple_(c.weekday, c.hour),
            tuple_(c.report_day, c.hour),
            c.model,
            c.tool,
            c.project,
        )
    )
    by_mask: dict[int, list[Mapping[str, Any]]] = {}
    for row in (await conn.execute(query)).mappings():
        by_mask.setdefault(row["mask"], []).append(row)
    totals_row = by_mask[_ALL_DIMENSIONS][0]
    days = [
        UsageReportDay(date=row["report_day"], **usage_metrics(row))
        for row in sorted(
            by_mask.get(_ALL_DIMENSIONS & ~_MASK_REPORT_DAY, []),
            key=lambda row: row["report_day"],
        )
    ]
    hours = [
        UsageReportHour(
            weekday=int(row["weekday"]), hour=int(row["hour"]), **usage_metrics(row)
        )
        for row in sorted(
            (
                row
                for row in by_mask.get(
                    _ALL_DIMENSIONS & ~(_MASK_WEEKDAY | _MASK_HOUR), []
                )
                if row["weekday"] is not None
            ),
            key=lambda row: (row["weekday"], row["hour"]),
        )
    ]
    # Day facts have no hour; they stay out of both hourly sections.
    day_hour_rows = by_mask.get(
        _ALL_DIMENSIONS & ~(_MASK_REPORT_DAY | _MASK_HOUR), []
    )
    day_hours = [
        UsageReportDayHour(
            date=row["report_day"], hour=int(row["hour"]), **usage_metrics(row)
        )
        for row in sorted(
            (
                row
                for row in day_hour_rows
                if row["report_day"] is not None and row["hour"] is not None
            ),
            key=lambda row: (row["report_day"], row["hour"]),
        )
    ]
    # Day-precision history (ledger and splitrail imports) has no hour at all.
    # It gets its own per-day section so the 30-day time-band view can show it
    # instead of losing every day before the first hourly fact.
    day_only = [
        UsageReportDay(date=row["report_day"], **usage_metrics(row))
        for row in sorted(
            (
                row
                for row in day_hour_rows
                if row["report_day"] is not None and row["hour"] is None
            ),
            key=lambda row: row["report_day"],
        )
    ]
    ranks = UsageRankings(
        models=rank_usage(by_mask.get(_ALL_DIMENSIONS & ~_MASK_MODEL, ()), "model"),
        tools=rank_usage(by_mask.get(_ALL_DIMENSIONS & ~_MASK_TOOL, ()), "tool"),
        projects=rank_usage(
            by_mask.get(_ALL_DIMENSIONS & ~_MASK_PROJECT, ()), "project"
        ),
    )
    return totals_row, days, hours, day_hours, day_only, ranks


def _preferred(c, column):
    return func.coalesce(
        *(
            func.min(column).filter(c.origin == origin)
            for origin in ("native", "ledger", "splitrail")
        )
    )


async def _largest_sessions(conn: AsyncConnection, c) -> list[UsageLargestSession]:
    session_id = _preferred(c, c.session_id).label("session_id")
    query = (
        select(
            c.tool,
            session_id,
            _preferred(c, c.project).label("project"),
            *_metric_columns(c),
        )
        .where(c.origin != "synthetic", c.session_key.is_not(None))
        .group_by(c.tool, c.session_key)
        .order_by(
            func.sum(c.cost_cny).desc(),
            sum(
                func.coalesce(func.sum(c[column]), 0) for column in TOKEN_COLUMNS
            ).desc(),
            c.tool,
            session_id,
            c.session_key,
        )
        .limit(_LARGEST_SESSIONS)
    )
    return [
        UsageLargestSession(
            tool=row["tool"],
            sessionId=row["session_id"],
            project=row["project"],
            **usage_metrics(row),
        )
        for row in (await conn.execute(query)).mappings()
    ]


async def _report_options(conn: AsyncConnection, user_id: str) -> UsageOptions:
    dimensions = (
        ("tools", records.c.tool),
        ("models", records.c.model),
        ("projects", records.c.project),
        ("channels", records.c.channel),
        ("groups", records.c.group_key),
    )
    # Options are independent of the active filters. Union account history and
    # settings so historical keys stay selectable, including after deletion.
    statements = [
        select(
            literal(kind).label("kind"),
            column.label("key"),
            literal(False).label("deleted"),
        )
        .where(records.c.user_id == user_id, column.is_not(None))
        .distinct()
        for kind, column in dimensions
    ]
    statements.extend(
        select(literal(kind), table.c.key, table.c.deleted_at.is_not(None)).where(
            table.c.user_id == user_id
        )
        for kind, table in (("channels", channels), ("groups", groups))
    )
    options: dict[str, dict[str, bool]] = {kind: {} for kind, _ in dimensions}
    for kind, key, deleted in await conn.execute(union_all(*statements)):
        options[kind][key] = deleted or options[kind].get(key, False)
    return UsageOptions(
        **{
            kind: [
                UsageOption(key=key, deleted=deleted)
                for key, deleted in sorted(keys.items())
            ]
            for kind, keys in options.items()
        }
    )


def _export_fact(row: Mapping[str, Any]) -> UsageExportFact:
    return UsageExportFact(
        id=row["event_id"],
        tool=row["tool"],
        origin=row["origin"],
        at=row["occurred_at"],
        precision=row["precision"],
        model=row["model"],
        project=row["project"],
        sessionId=row["session_id"],
        turnId=row["turn_id"],
        channel=row["channel"],
        group=row["group_key"],
        priceId=row["price_id"],
        pricePeriod=row["price_period"],
        costCny=money_text(row["cost_cny"]),
        **{name: row[column] for name, column in COUNTS.items()},
    )


logger = logging.getLogger(__name__)

_REPORT_CACHE_ENTRIES = 16
_REPORT_CACHE_TTL = 300.0


@dataclass
class _ReportFlight:
    task: asyncio.Task[ModelUsageReport]
    waiters: int = 0


class ModelUsageReportRepositoryMixin(ModelUsageRepositoryMixin):
    def _init_usage_reports(self) -> None:
        # Store-local: neither results nor tasks can leak between database engines.
        self._usage_report_cache: OrderedDict[tuple, tuple[float, ModelUsageReport]] = OrderedDict()
        self._usage_report_flights: dict[tuple, _ReportFlight] = {}
        self._usage_report_query_slots = asyncio.Semaphore(2)
        self._usage_report_epoch = 0
        self._usage_reports_closed = False
        self._usage_report_invalidated: asyncio.Event | None = None

    def usage_report_invalidated_event(self) -> asyncio.Event:
        """Set whenever a write invalidates the cache; the warmer waits on it."""
        if self._usage_report_invalidated is None:
            self._usage_report_invalidated = asyncio.Event()
        return self._usage_report_invalidated

    def invalidate_usage_report_cache(self) -> None:
        self._usage_report_cache.clear()
        self._usage_report_epoch += 1
        if self._usage_report_invalidated is not None:
            self._usage_report_invalidated.set()

    async def warm_usage_report_cache(
        self, *, periods: tuple[str, ...] = ("today", "7d", "30d", "90d", "all")
    ) -> None:
        """Pre-build each period's unfiltered report so the first open is a cache hit.

        Best effort: a warmer must never fail a request or a write.
        """
        try:
            async with read_connection(self._engine) as conn:
                rows = await conn.execute(select(records.c.user_id).distinct())
                user_ids = [str(row[0]) for row in rows.all()]
        except Exception:  # warming is an optimization only
            logger.warning("usage report warm skipped: no user list", exc_info=True)
            return
        for user_id in user_ids:
            for period in periods:
                try:
                    await self.get_model_usage_report(
                        user_id,
                        period=period,
                        time_zone=None,
                        from_date=None,
                        to_date=None,
                        filters={},
                    )
                except Exception:  # one period must not stop the rest
                    logger.exception(
                        "usage report warm failed user_id=%s period=%s", user_id, period
                    )

    async def _close_usage_reports(self) -> None:
        self._usage_reports_closed = True
        self.invalidate_usage_report_cache()
        tasks = [flight.task for flight in self._usage_report_flights.values()]
        for task in tasks:
            task.cancel()
        if tasks:
            await asyncio.gather(*tasks, return_exceptions=True)

    async def _usage_selection(
        self,
        conn: AsyncConnection,
        user_id: str,
        period: UsageReportPeriod,
        time_zone: str | None,
        from_date: date | None,
        to_date: date | None,
        filters: Mapping[str, tuple[str, ...]],
        now: datetime,
    ) -> UsageReportSelection:
        if time_zone is None:
            time_zone = (
                await self.get_model_usage_display(user_id, connection=conn)
            ).timeZone
        if time_zone in {"localtime", "posixrules"} or time_zone.startswith(
            ("posix/", "right/")
        ):
            # Some hosts expose these zoneinfo files even though they are not
            # IANA time zone identifiers for a portable report.
            raise UsageReportError("invalid IANA time zone")
        try:
            dates = UsageReportRange.resolve(
                period, time_zone, from_date, to_date, now=now
            )
        except ValueError as exc:
            raise UsageReportError(str(exc)) from exc
        if (
            dates.from_date is not None
            and dates.to_date is not None
            and (dates.to_date - dates.from_date).days >= MAX_CUSTOM_DAYS
        ):
            raise UsageReportError(f"custom range cannot exceed {MAX_CUSTOM_DAYS} days")
        return UsageReportSelection(dates=dates, **filters)

    async def _build_model_usage_report(
        self,
        conn: AsyncConnection,
        user_id: str,
        selection: UsageReportSelection,
        c,
        now: datetime,
    ) -> ModelUsageReport:
        totals_row, days, hours, day_hours, day_only, rankings = await _report_metrics(conn, c)
        totals = UsageTotals(**usage_metrics(totals_row))
        largest = await _largest_sessions(conn, c)
        options = await _report_options(conn, user_id)
        prices = await self.list_model_usage_prices(user_id, connection=conn)
        return ModelUsageReport(
            timeZone=selection.dates.time_zone.key,
            fromDate=selection.dates.from_date or (days[0].date if days else None),
            toDate=selection.dates.to_date or (days[-1].date if days else None),
            totals=totals,
            averageCostCny=average_cost(totals),
            cacheHitRate=cache_hit_rate(totals_row),
            days=days,
            hours=hours,
            dayHours=day_hours,
            dayOnly=day_only,
            rankings=rankings,
            largestSessions=largest,
            options=options,
            peak=model_peak_status(prices, now),
        )

    async def get_model_usage_report(
        self,
        user_id: str,
        *,
        period: UsageReportPeriod,
        time_zone: str | None,
        from_date: date | None,
        to_date: date | None,
        filters: Mapping[str, tuple[str, ...]],
    ) -> ModelUsageReport:
        if time_zone is None:
            # Key on the resolved zone: "no timeZone" and "the display's zone"
            # are the same report and must share one cache entry.
            async with read_connection(self._engine) as conn:
                time_zone = (
                    await self.get_model_usage_display(user_id, connection=conn)
                ).timeZone
        key = (
            user_id,
            period,
            time_zone,
            from_date,
            to_date,
            tuple(sorted((name, tuple(values)) for name, values in filters.items())),
        )
        while True:
            if self._usage_reports_closed:
                raise RuntimeError("usage report store is closed")
            cached = self._usage_report_cache.get(key)
            if cached is not None:
                expires_at, report = cached
                if _monotonic() < expires_at:
                    self._usage_report_cache.move_to_end(key)
                    return report
                del self._usage_report_cache[key]
            epoch = self._usage_report_epoch
            flight_key = (epoch, key)
            flight = self._usage_report_flights.get(flight_key)
            if flight is None or not flight.task.cancelling():
                break
            # A departed last waiter cancelled this job. Let the query release
            # its connection before replacing it; never join a cancelled result.
            await asyncio.wait({flight.task})
            if self._usage_report_flights.get(flight_key) is flight:
                self._usage_report_flights.pop(flight_key)

        if flight is None:
            async def build() -> ModelUsageReport:
                async with self._usage_report_query_slots:
                    report = await self._build_usage_report(
                        user_id,
                        period=period,
                        time_zone=time_zone,
                        from_date=from_date,
                        to_date=to_date,
                        filters=filters,
                    )
                if epoch == self._usage_report_epoch and not self._usage_reports_closed:
                    self._usage_report_cache[key] = (_monotonic() + _REPORT_CACHE_TTL, report)
                    self._usage_report_cache.move_to_end(key)
                    while len(self._usage_report_cache) > _REPORT_CACHE_ENTRIES:
                        self._usage_report_cache.popitem(last=False)
                return report

            task = asyncio.create_task(build(), name="model-usage-report")
            flight = self._usage_report_flights[flight_key] = _ReportFlight(task)

            def forget(done: asyncio.Task[ModelUsageReport]) -> None:
                current = self._usage_report_flights.get(flight_key)
                if current is not None and current.task is done:
                    self._usage_report_flights.pop(flight_key)
                if not done.cancelled():
                    done.exception()  # Also collect an error after the last caller disconnected.

            task.add_done_callback(forget)
        flight.waiters += 1
        try:
            return await asyncio.shield(flight.task)
        finally:
            flight.waiters -= 1
            if not flight.waiters and not flight.task.done():
                # Keep its registry entry until cancellation completes. A new
                # request can replace it only after it has finished releasing its DB connection.
                flight.task.cancel()

    async def _build_usage_report(
        self,
        user_id: str,
        *,
        period: UsageReportPeriod,
        time_zone: str | None,
        from_date: date | None,
        to_date: date | None,
        filters: Mapping[str, tuple[str, ...]],
    ) -> ModelUsageReport:
        now = datetime.now(UTC)
        async with _report_snapshot(self._engine) as conn:
            selection = await self._usage_selection(
                conn, user_id, period, time_zone, from_date, to_date, filters, now
            )
            c = _selected_facts(user_id, selection).c
            return await self._build_model_usage_report(
                conn, user_id, selection, c, now
            )

    @asynccontextmanager
    async def export_model_usage_facts(
        self,
        user_id: str,
        *,
        include_report: bool,
        period: UsageReportPeriod,
        time_zone: str | None,
        from_date: date | None,
        to_date: date | None,
        filters: Mapping[str, tuple[str, ...]],
    ) -> AsyncIterator[
        tuple[ModelUsageReport | None, AsyncIterator[list[UsageExportFact]]]
    ]:
        now = datetime.now(UTC)
        async with _report_snapshot(self._engine) as conn:
            selection = await self._usage_selection(
                conn, user_id, period, time_zone, from_date, to_date, filters, now
            )
            facts = _selected_facts(user_id, selection)
            c = facts.c
            report = (
                await self._build_model_usage_report(conn, user_id, selection, c, now)
                if include_report
                else None
            )
            query = (
                select(facts)
                .order_by(c.occurred_at, c.tool, c.origin, c.event_id)
                .limit(MAX_EXPORT_FACTS + 1)
            )
            async with conn.stream(query) as rows:

                async def batches() -> AsyncIterator[list[UsageExportFact]]:
                    count = 0
                    async for batch in rows.mappings().partitions(_EXPORT_BATCH):
                        count += len(batch)
                        if count > MAX_EXPORT_FACTS:
                            raise UsageReportError(
                                f"export exceeds {MAX_EXPORT_FACTS} facts; narrow the filters"
                            )
                        yield [_export_fact(row) for row in batch]

                yield report, batches()

    async def get_model_usage_session(
        self, user_id: str, tool: UsageTool, session_id: str
    ) -> ModelUsageSession:
        filters = (
            records.c.user_id == user_id,
            records.c.tool == tool,
            records.c.origin != "synthetic",
        )
        key = usage_session_key(tool, session_id, "native")
        alias = usage_session_key(tool, session_id)
        if key != alias:
            # Accept the Splitrail alias returned for a history-only session,
            # without confusing it with an actual native ID of the same shape.
            original = (
                select(literal(1))
                .where(*filters, records.c.session_key == key)
                .correlate(None)
                .exists()
            )
            key = case((original, key), else_=alias)
        is_total = func.grouping(records.c.turn_id).label("is_total")
        query = (
            select(records.c.turn_id, is_total, *_metric_columns(records.c))
            .where(
                *_effective_facts(user_id), *filters[1:], records.c.session_key == key
            )
            .group_by(func.grouping_sets(tuple_(), records.c.turn_id))
            .order_by(func.min(records.c.occurred_at), records.c.turn_id)
        )
        async with _report_snapshot(self._engine) as conn:
            display = await self.get_model_usage_display(user_id, connection=conn)
            rows = (await conn.execute(query)).mappings().all()
        total = next(row for row in rows if row["is_total"])
        return ModelUsageSession(
            display=display,
            totals=UsageTotals(**usage_metrics(total)),
            cacheHitRate=cache_hit_rate(total),
            turns=[
                UsageTurn(turnId=row["turn_id"], **usage_metrics(row))
                for row in rows
                if not row["is_total"] and row["turn_id"] is not None
            ],
        )
