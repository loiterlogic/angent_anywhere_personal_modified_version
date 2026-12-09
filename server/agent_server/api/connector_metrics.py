"""Device health API: read a work machine's live system metrics.

Contract: ``docs/api/device-metrics.md``. The Server authenticates, checks
ownership and forwards ``system.metrics`` to the Connector; sampling itself
stays on the work device, because only that process can read its sensors.

The phone polls this while a device page is open, so the endpoint does no
server-side caching of its own. The Connector memoises a sample for a couple of
seconds, which is what keeps a burst of polls from touching the filesystem more
than once.
"""

from __future__ import annotations

from typing import Any

from fastapi import APIRouter, Depends, HTTPException
from pydantic import BaseModel, Field, ValidationError

from agent_server.api.connector_common import require_owned_online_connector
from agent_server.core.utc import utc_now
from agent_server.deps import current_user_id, get_rpc, get_store
from agent_server.infra.connector_rpc import (
    ConnectorOfflineError,
    ConnectorRpcError,
    ConnectorRpcManager,
)
from agent_server.infra.repositories.facade import Store

router = APIRouter(prefix="/connectors", tags=["connector-metrics"])


class DeviceCpuView(BaseModel):
    percent: float | None = None
    cores: int | None = None


class DeviceMemoryView(BaseModel):
    totalBytes: int | None = None
    usedBytes: int | None = None
    percent: float | None = None


class DeviceBatteryView(BaseModel):
    percent: float | None = None
    plugged: bool | None = None
    secondsRemaining: int | None = None


class DeviceTemperatureView(BaseModel):
    celsius: float | None = None
    cpuCelsius: float | None = None
    gpuCelsius: float | None = None


class DeviceFansView(BaseModel):
    rpm: int | None = None
    perFanRpm: list[int] = Field(default_factory=list)


class DeviceMetricsResponse(BaseModel):
    connectorId: str
    capturedAt: str | None = None
    cpu: DeviceCpuView | None = None
    memory: DeviceMemoryView | None = None
    battery: DeviceBatteryView | None = None
    temperature: DeviceTemperatureView | None = None
    fans: DeviceFansView | None = None
    platform: dict[str, Any] | None = None
    serverTime: str


async def _request_metrics_rpc(
    manager: ConnectorRpcManager,
    connector_id: str,
) -> Any:
    try:
        return await manager.request(connector_id, "system.metrics", {}, timeout=15)
    except ConnectorOfflineError as exc:
        raise HTTPException(status_code=409, detail=str(exc)) from exc
    except ConnectorRpcError as exc:
        if exc.code == "unsupported_method":
            raise HTTPException(status_code=501, detail="connector does not report metrics") from exc
        raise HTTPException(
            status_code=502,
            detail={"code": exc.code, "message": exc.message or exc.code},
        ) from exc


@router.get("/{connector_id}/metrics", response_model=DeviceMetricsResponse)
async def get_connector_metrics(
    connector_id: str,
    user_id: str = Depends(current_user_id),
    store: Store = Depends(get_store),
    manager: ConnectorRpcManager = Depends(get_rpc),
) -> DeviceMetricsResponse:
    await require_owned_online_connector(connector_id, user_id, store, manager)
    result = await _request_metrics_rpc(manager, connector_id)
    if not isinstance(result, dict):
        raise HTTPException(
            status_code=502,
            detail={"code": "invalid_metrics_response", "message": "metrics must be an object"},
        )
    try:
        metrics = DeviceMetricsResponse.model_validate(
            {"connectorId": connector_id, **result, "serverTime": utc_now()}
        )
    except ValidationError as exc:
        raise HTTPException(
            status_code=502,
            detail={"code": "invalid_metrics_response", "message": str(exc)},
        ) from exc
    return metrics
