"""Device power API: blank a work machine's display, keep it awake, set profile.

Contract: ``docs/api/device-power.md``. As with device metrics, the Server only
authenticates, checks ownership and forwards to the Connector; every side effect
happens on the work device, because only that process owns its session.

The three actions are separate endpoints on purpose. "Keep awake" and "save
power" pull in opposite directions, so a single combined switch would have to
pick one meaning and quietly ignore the other.
"""

from __future__ import annotations

from typing import Any, Literal

from fastapi import APIRouter, Depends, HTTPException
from pydantic import BaseModel, Field

from agent_server.api.connector_common import require_owned_online_connector
from agent_server.deps import current_user_id, get_rpc, get_store
from agent_server.infra.connector_rpc import (
    ConnectorOfflineError,
    ConnectorRpcError,
    ConnectorRpcManager,
)
from agent_server.infra.repositories.facade import Store

router = APIRouter(prefix="/connectors", tags=["connector-power"])

# Matches the Connector's own allowlist; anything else is rejected here so the
# phone gets a 422 instead of a round trip that ends in an argv rejection.
PowerProfile = Literal["performance", "balanced", "power-saver"]


class PowerInhibitRequest(BaseModel):
    active: bool


class PowerProfileRequest(BaseModel):
    profile: PowerProfile


class DevicePowerSupportView(BaseModel):
    inhibit: bool = False
    displayOff: bool = False
    profile: bool = False


class DevicePowerStateResponse(BaseModel):
    connectorId: str
    platform: str | None = None
    supported: DevicePowerSupportView = Field(default_factory=DevicePowerSupportView)
    # True while this Connector holds a sleep inhibit for the phone's work.
    inhibited: bool = False
    inhibitSince: str | None = None
    profile: str | None = None
    availableProfiles: list[str] = Field(default_factory=list)


async def _forward(
    manager: ConnectorRpcManager,
    connector_id: str,
    method: str,
    params: dict[str, Any],
) -> Any:
    try:
        return await manager.request(connector_id, method, params, timeout=15)
    except ConnectorOfflineError as exc:
        raise HTTPException(status_code=409, detail=str(exc)) from exc
    except ConnectorRpcError as exc:
        if exc.code == "unsupported_method":
            raise HTTPException(
                status_code=501, detail="connector does not support power control"
            ) from exc
        # ``unsupported_platform`` and ``no_graphical_session`` mean the host
        # cannot do it at all, which is a 409 rather than a server fault.
        if exc.code in {"unsupported_platform", "no_graphical_session"}:
            raise HTTPException(
                status_code=409,
                detail={"code": exc.code, "message": exc.message or exc.code},
            ) from exc
        if exc.code == "invalid_argument":
            raise HTTPException(
                status_code=422,
                detail={"code": exc.code, "message": exc.message or exc.code},
            ) from exc
        raise HTTPException(
            status_code=502,
            detail={"code": exc.code, "message": exc.message or exc.code},
        ) from exc


def _state_response(connector_id: str, result: Any) -> DevicePowerStateResponse:
    if not isinstance(result, dict):
        raise HTTPException(
            status_code=502,
            detail={"code": "invalid_power_response", "message": "power state must be an object"},
        )
    return DevicePowerStateResponse.model_validate({"connectorId": connector_id, **result})


@router.get("/{connector_id}/power", response_model=DevicePowerStateResponse)
async def get_connector_power(
    connector_id: str,
    user_id: str = Depends(current_user_id),
    store: Store = Depends(get_store),
    manager: ConnectorRpcManager = Depends(get_rpc),
) -> DevicePowerStateResponse:
    await require_owned_online_connector(connector_id, user_id, store, manager)
    result = await _forward(manager, connector_id, "system.power.state", {})
    return _state_response(connector_id, result)


@router.post("/{connector_id}/power/inhibit", response_model=DevicePowerStateResponse)
async def set_connector_power_inhibit(
    connector_id: str,
    payload: PowerInhibitRequest,
    user_id: str = Depends(current_user_id),
    store: Store = Depends(get_store),
    manager: ConnectorRpcManager = Depends(get_rpc),
) -> DevicePowerStateResponse:
    await require_owned_online_connector(connector_id, user_id, store, manager)
    result = await _forward(
        manager, connector_id, "system.power.inhibit", {"active": payload.active}
    )
    return _state_response(connector_id, result)


@router.post("/{connector_id}/power/display", response_model=DevicePowerStateResponse)
async def turn_off_connector_display(
    connector_id: str,
    user_id: str = Depends(current_user_id),
    store: Store = Depends(get_store),
    manager: ConnectorRpcManager = Depends(get_rpc),
) -> DevicePowerStateResponse:
    await require_owned_online_connector(connector_id, user_id, store, manager)
    await _forward(manager, connector_id, "system.power.displayOff", {})
    # The display action has no readable state of its own: the panel comes back
    # on any local input, so report the authoritative host state instead of
    # claiming the screen is still off.
    state = await _forward(manager, connector_id, "system.power.state", {})
    return _state_response(connector_id, state)


@router.post("/{connector_id}/power/profile", response_model=DevicePowerStateResponse)
async def set_connector_power_profile(
    connector_id: str,
    payload: PowerProfileRequest,
    user_id: str = Depends(current_user_id),
    store: Store = Depends(get_store),
    manager: ConnectorRpcManager = Depends(get_rpc),
) -> DevicePowerStateResponse:
    await require_owned_online_connector(connector_id, user_id, store, manager)
    result = await _forward(
        manager, connector_id, "system.power.profile", {"profile": payload.profile}
    )
    return _state_response(connector_id, result)