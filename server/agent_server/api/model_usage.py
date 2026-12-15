"""Account settings and authenticated usage ingestion."""

from __future__ import annotations

import json
from typing import Annotated, Any

from fastapi import APIRouter, Depends, Header, HTTPException, Query, Request
from pydantic import BaseModel, ValidationError
from starlette.concurrency import run_in_threadpool

from agent_server.api.connector_ingress import (
    _access_token_connector_id,
    _require_active_connector,
)
from agent_server.core.model_usage import (
    DEFAULT_TIME_ZONE,
    UsageChannel,
    UsageDisplay,
    UsageGroup,
    UsageImportFormat,
    UsageIngest,
    UsagePrice,
    UsagePriceVersion,
    UsageSettings,
    usage_time_zone,
)
from agent_server.core.models import UserView
from agent_server.deps import current_user, get_store
from agent_server.infra.repositories.facade import Store
from agent_server.infra.repositories.model_usage import (
    UsageAccountUnavailable,
    UsageGroupUnavailable,
)
from agent_server.services.model_usage_import import parse_import

router = APIRouter(tags=["model-usage"])
User = Annotated[UserView, Depends(current_user)]
Database = Annotated[Store, Depends(get_store)]


class IngestResult(BaseModel):
    inserted: int


class ImportResult(IngestResult):
    records: int
    notices: list[str]


async def _read_limited(request: Request, limit: int) -> bytearray:
    if (
        request.headers.get("content-type", "").partition(";")[0].strip().lower()
        != "application/json"
    ):
        raise HTTPException(status_code=415, detail="expected an application/json body")
    body = bytearray()
    async for chunk in request.stream():
        if len(body) + len(chunk) > limit:
            raise HTTPException(status_code=413, detail="usage request is too large")
        body.extend(chunk)
    return body


@router.post(
    "/connector/usage",
    response_model=IngestResult,
    openapi_extra={
        "requestBody": {
            "required": True,
            "content": {
                "application/json": {
                    "schema": UsageIngest.model_json_schema(),
                }
            },
        },
    },
)
async def ingest_usage(
    request: Request,
    db: Database,
    authorization: str | None = Header(None),
) -> IngestResult:
    connector_id = _access_token_connector_id(authorization)
    await _require_active_connector(authorization, db)
    body = await _read_limited(request, 2 * 1024 * 1024)
    try:
        payload = UsageIngest.model_validate_json(body)
    except ValidationError as exc:
        raise HTTPException(
            status_code=422,
            detail=exc.errors(include_input=False, include_context=False),
        ) from exc
    async with db.connector_lifecycle(connector_id):
        await _require_active_connector(authorization, db)
        try:
            connector = await db.get_connector(connector_id)
            inserted = await db.ingest_model_usage(connector.userId, payload.records)
        except KeyError as exc:
            raise HTTPException(
                status_code=401, detail="device no longer paired"
            ) from exc
        except UsageAccountUnavailable as exc:
            raise HTTPException(status_code=403, detail="account unavailable") from exc
    return IngestResult(inserted=inserted)


@router.get("/usage/settings")
async def settings(user: User, db: Database) -> UsageSettings:
    return await db.get_model_usage_settings(user.userId)


@router.put("/usage/price")
async def save_price(price: UsagePrice, user: User, db: Database) -> UsagePriceVersion:
    try:
        return await db.save_model_usage_price(user.userId, price)
    except UsageAccountUnavailable as exc:
        raise HTTPException(status_code=403, detail="account unavailable") from exc


@router.put("/usage/display")
async def save_display(display: UsageDisplay, user: User, db: Database) -> UsageDisplay:
    try:
        return await db.save_model_usage_display(user.userId, display)
    except UsageAccountUnavailable as exc:
        raise HTTPException(status_code=403, detail="account unavailable") from exc


@router.put("/usage/group")
async def save_group(group: UsageGroup, user: User, db: Database) -> UsageGroup:
    try:
        return await db.save_model_usage_group(user.userId, group)
    except UsageAccountUnavailable as exc:
        raise HTTPException(status_code=403, detail="account unavailable") from exc


@router.put("/usage/channel")
async def save_channel(channel: UsageChannel, user: User, db: Database) -> UsageChannel:
    try:
        return await db.save_model_usage_channel(user.userId, channel)
    except UsageGroupUnavailable as exc:
        raise HTTPException(
            status_code=409, detail="channel group is missing or deleted"
        ) from exc
    except UsageAccountUnavailable as exc:
        raise HTTPException(status_code=403, detail="account unavailable") from exc


def _invalid_constant(_: str) -> Any:
    raise ValueError("the file contains a non-finite number")


@router.post("/usage/import/{format}")
async def import_usage(
    format: UsageImportFormat,
    request: Request,
    user: User,
    db: Database,
    time_zone: str = Query(DEFAULT_TIME_ZONE, alias="timeZone", max_length=100),
) -> ImportResult:
    body = await _read_limited(request, 32 * 1024 * 1024)
    try:
        zone = usage_time_zone(time_zone)
        document = await run_in_threadpool(
            json.loads, body, parse_constant=_invalid_constant
        )
    except (ValueError, RecursionError) as exc:
        raise HTTPException(
            status_code=422, detail="invalid JSON or IANA time zone"
        ) from exc
    try:
        facts, notices = await run_in_threadpool(parse_import, format, document, zone)
    except (TypeError, ValueError, RecursionError) as exc:
        raise HTTPException(status_code=422, detail=str(exc)[:250]) from exc
    try:
        inserted = await db.ingest_model_usage(user.userId, facts, historical=True)
    except UsageAccountUnavailable as exc:
        raise HTTPException(status_code=403, detail="account unavailable") from exc
    return ImportResult(inserted=inserted, records=len(facts), notices=notices)
