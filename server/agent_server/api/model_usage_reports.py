"""Authenticated reports, downloads and per-session usage."""

from __future__ import annotations

import csv
import io
from collections.abc import Iterable, Iterator
from datetime import date
from tempfile import SpooledTemporaryFile
from typing import Annotated, BinaryIO

from fastapi import APIRouter, Depends, HTTPException, Query, Request
from fastapi.responses import Response, StreamingResponse
from pydantic import BaseModel, ConfigDict, Field, StringConstraints
from starlette.background import BackgroundTask
from starlette.concurrency import run_in_threadpool

from agent_server.core.model_usage import Key, PathText, UsageTool
from agent_server.core.model_usage_report import (
    ModelUsageReport,
    ModelUsageSession,
    UsageExportFact,
    UsageExportFormat,
    UsageReportDay,
    UsageReportPeriod,
)
from agent_server.core.models import UserView
from agent_server.deps import current_user, get_store
from agent_server.infra.repositories.facade import Store
from agent_server.infra.repositories.model_usage_report import UsageReportError

User = Annotated[UserView, Depends(current_user)]
Database = Annotated[Store, Depends(get_store)]
_DateText = Annotated[str, StringConstraints(pattern=r"^[0-9]{4}-[0-9]{2}-[0-9]{2}$")]
_TimeZone = Annotated[str, StringConstraints(min_length=1, max_length=100)]
_REPEATABLE = frozenset(("tool", "model", "project", "channel", "group"))
_MAX_QUERY_BYTES = 32 * 1024
_MAX_QUERY_FIELDS = 128
_MAX_FILTER_VALUES = 32


async def _bounded_query(request: Request) -> None:
    raw = request.scope["query_string"]
    if len(raw) > _MAX_QUERY_BYTES or raw.count(b"&") >= _MAX_QUERY_FIELDS:
        raise HTTPException(status_code=422, detail="usage query is too large")
    seen: set[str] = set()
    for key, _ in request.query_params.multi_items():
        if key in seen and key not in _REPEATABLE:
            raise HTTPException(
                status_code=422, detail="repeated scalar query parameter"
            )
        seen.add(key)


router = APIRouter(
    prefix="/usage", tags=["model-usage"], dependencies=[Depends(_bounded_query)]
)


class _ReportQuery(BaseModel):
    model_config = ConfigDict(extra="forbid")

    period: UsageReportPeriod = "7d"
    fromDate: _DateText | None = None
    toDate: _DateText | None = None
    timeZone: _TimeZone | None = None
    tool: list[UsageTool] = Field(default_factory=list, max_length=_MAX_FILTER_VALUES)
    model: list[Key] = Field(default_factory=list, max_length=_MAX_FILTER_VALUES)
    project: list[PathText] = Field(default_factory=list, max_length=_MAX_FILTER_VALUES)
    channel: list[Key] = Field(default_factory=list, max_length=_MAX_FILTER_VALUES)
    group: list[Key] = Field(default_factory=list, max_length=_MAX_FILTER_VALUES)

    def repository_args(self) -> dict:
        if self.period != "custom" and (
            self.fromDate is not None or self.toDate is not None
        ):
            raise HTTPException(
                status_code=422, detail="fromDate and toDate require period=custom"
            )
        try:
            from_date = (
                date.fromisoformat(self.fromDate) if self.fromDate is not None else None
            )
            to_date = (
                date.fromisoformat(self.toDate) if self.toDate is not None else None
            )
        except ValueError as exc:
            raise HTTPException(
                status_code=422, detail="invalid calendar date"
            ) from exc
        return {
            "period": self.period,
            "time_zone": self.timeZone,
            "from_date": from_date,
            "to_date": to_date,
            "filters": {
                name + "s": tuple(dict.fromkeys(getattr(self, name)))
                for name in _REPEATABLE
            },
        }


class _ExportQuery(_ReportQuery):
    format: UsageExportFormat


class _SessionQuery(BaseModel):
    model_config = ConfigDict(extra="forbid")

    tool: UsageTool
    sessionId: Key


@router.get("/report")
async def get_usage_report(
    user: User, db: Database, query: Annotated[_ReportQuery, Query()]
) -> ModelUsageReport:
    try:
        return await db.get_model_usage_report(user.userId, **query.repository_args())
    except UsageReportError as exc:
        raise HTTPException(status_code=422, detail=str(exc)) from exc


@router.get("/session")
async def get_usage_session(
    user: User,
    db: Database,
    query: Annotated[_SessionQuery, Query()],
    request: Request,
) -> ModelUsageSession:
    if len(request.query_params.getlist("tool")) != 1:
        raise HTTPException(status_code=422, detail="session requires exactly one tool")
    return await db.get_model_usage_session(user.userId, query.tool, query.sessionId)


def _csv_value(value: object) -> object:
    if isinstance(value, str):
        stripped = value.lstrip().lstrip("\ufeff").lstrip()
        if value.startswith(("\t", "\r", "\n")) or stripped.startswith(
            ("=", "+", "-", "@", "＝", "＋", "－", "＠")
        ):
            return "'" + value
    return value


def _csv_rows(
    fields: tuple[str, ...], rows: Iterable[BaseModel], *, header: bool = False
) -> bytes:
    output = io.StringIO(newline="")
    writer = csv.writer(output)
    if header:
        writer.writerow(fields)
    for row in rows:
        obj = row.model_dump(mode="json")
        writer.writerow([_csv_value(obj[field]) for field in fields])
    return output.getvalue().encode("utf-8")


def _download_chunks(output: BinaryIO) -> Iterator[bytes]:
    with output:
        while chunk := output.read(64 * 1024):
            yield chunk


@router.get(
    "/export", responses={200: {"content": {"text/csv": {}, "application/json": {}}}}
)
async def export_usage(
    user: User, db: Database, query: Annotated[_ExportQuery, Query()]
) -> Response:
    args = query.repository_args()
    if query.format == "summary-csv":
        try:
            report = await db.get_model_usage_report(user.userId, **args)
        except UsageReportError as exc:
            raise HTTPException(status_code=422, detail=str(exc)) from exc
        # Put the grouping key first, followed by the stable wire metric names.
        fields = (
            "date",
            *(field for field in UsageReportDay.model_fields if field != "date"),
        )
        return Response(
            _csv_rows(fields, report.days, header=True),
            media_type="text/csv",
            headers={"Content-Disposition": 'attachment; filename="usage-summary.csv"'},
        )

    is_json = query.format == "json"
    fields = tuple(UsageExportFact.model_fields)
    # Bounded spool: don't commit a 200 until the export limit is checked, and
    # release the snapshot before sending the download to a slow client.
    output = SpooledTemporaryFile(max_size=1024 * 1024, mode="w+b")  # noqa: SIM115 - response takes ownership
    try:
        async with db.export_model_usage_facts(
            user.userId, include_report=is_json, **args
        ) as (report, batches):
            if is_json:
                assert report is not None
                prefix = (
                    b'{"report":'
                    + report.model_dump_json().encode("utf-8")
                    + b',"records":['
                )
            else:
                prefix = _csv_rows(fields, (), header=True)
            await run_in_threadpool(output.write, prefix)
            first = True
            async for batch in batches:
                if is_json:
                    chunk = b",".join(
                        fact.model_dump_json().encode("utf-8") for fact in batch
                    )
                    if not first:
                        chunk = b"," + chunk
                    first = False
                else:
                    chunk = _csv_rows(fields, batch)
                await run_in_threadpool(output.write, chunk)
            if is_json:
                await run_in_threadpool(output.write, b"]}")
        await run_in_threadpool(output.seek, 0)
    except UsageReportError as exc:
        output.close()
        raise HTTPException(status_code=422, detail=str(exc)) from exc
    except BaseException:
        output.close()
        raise

    filename = "usage.json" if is_json else "usage-calls.csv"
    return StreamingResponse(
        _download_chunks(output),
        media_type="application/json" if is_json else "text/csv",
        headers={"Content-Disposition": f'attachment; filename="{filename}"'},
        background=BackgroundTask(output.close),
    )
