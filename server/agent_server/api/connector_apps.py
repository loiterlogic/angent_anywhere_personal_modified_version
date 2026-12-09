"""Device apps API: list launchable desktop apps and launch them remotely.

Contract: ``docs/api/device-apps.md``. The Server only authenticates, checks
ownership and forwards ``apps.list`` / ``apps.launch`` to the Connector; app
discovery and process launch stay on the work device.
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

router = APIRouter(prefix="/connectors", tags=["connector-apps"])


class DeviceAppView(BaseModel):
    appId: str
    name: str
    icon: str | None = None
    running: bool = False


class DeviceAppListResponse(BaseModel):
    connectorId: str
    apps: list[DeviceAppView]
    serverTime: str


class DeviceAppLaunchResponse(BaseModel):
    connectorId: str
    appId: str
    launched: bool
    alreadyRunning: bool = False
    serverTime: str


class DeviceAppLaunchRequest(BaseModel):
    appId: str | None = Field(default=None, max_length=255)


async def _request_apps_rpc(
    manager: ConnectorRpcManager,
    connector_id: str,
    method: str,
    params: dict[str, Any],
) -> Any:
    try:
        return await manager.request(connector_id, method, params, timeout=30)
    except ConnectorOfflineError as exc:
        raise HTTPException(status_code=409, detail=str(exc)) from exc
    except ConnectorRpcError as exc:
        if exc.code == "app_not_found":
            raise HTTPException(status_code=404, detail="app not found") from exc
        raise HTTPException(
            status_code=502,
            detail={"code": exc.code, "message": exc.message or exc.code},
        ) from exc


@router.get("/{connector_id}/apps", response_model=DeviceAppListResponse)
async def list_connector_apps(
    connector_id: str,
    user_id: str = Depends(current_user_id),
    store: Store = Depends(get_store),
    manager: ConnectorRpcManager = Depends(get_rpc),
) -> DeviceAppListResponse:
    await require_owned_online_connector(connector_id, user_id, store, manager)
    result = await _request_apps_rpc(manager, connector_id, "apps.list", {})
    raw_apps = result.get("apps") if isinstance(result, dict) else None
    if not isinstance(raw_apps, list):
        raise HTTPException(
            status_code=502,
            detail={"code": "invalid_apps_response", "message": "apps must be a list"},
        )
    try:
        apps = [DeviceAppView.model_validate(item) for item in raw_apps]
    except ValidationError as exc:
        raise HTTPException(
            status_code=502,
            detail={"code": "invalid_apps_response", "message": str(exc)},
        ) from exc
    return DeviceAppListResponse(
        connectorId=connector_id, apps=apps, serverTime=utc_now()
    )


@router.post(
    "/{connector_id}/apps/{app_id}/launch",
    response_model=DeviceAppLaunchResponse,
)
async def launch_connector_app(
    connector_id: str,
    app_id: str,
    user_id: str = Depends(current_user_id),
    store: Store = Depends(get_store),
    manager: ConnectorRpcManager = Depends(get_rpc),
) -> DeviceAppLaunchResponse:
    await require_owned_online_connector(connector_id, user_id, store, manager)
    result = await _request_apps_rpc(
        manager, connector_id, "apps.launch", {"appId": app_id}
    )
    if not isinstance(result, dict) or result.get("launched") is not True:
        raise HTTPException(
            status_code=502,
            detail={"code": "invalid_launch_response", "message": "launched must be true"},
        )
    return DeviceAppLaunchResponse(
        connectorId=connector_id,
        appId=app_id,
        launched=True,
        alreadyRunning=result.get("alreadyRunning") is True,
        serverTime=utc_now(),
    )