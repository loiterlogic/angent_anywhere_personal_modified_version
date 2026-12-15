from __future__ import annotations

import asyncio
import json
import time
from typing import Annotated, Any

from fastapi import APIRouter, Depends, WebSocket
from starlette.requests import HTTPConnection

from agent_server.api.server_push_websocket import (
    run_server_push_until_disconnect,
)
from agent_server.core.dashboard_updates import (
    dashboard_session_ids,
    merge_dashboard_ids,
)
from agent_server.core.device_runtime import DeviceRuntimeView, public_runtime_view
from agent_server.core.utc import utc_now
from agent_server.deps import (
    get_rpc,
    get_session_runtime_state_cache,
    get_store,
    get_timeline_broker,
)
from agent_server.infra.connector_rpc import ConnectorRpcManager
from agent_server.infra.repositories.facade import Store
from agent_server.infra.shared_message import SharedMessage
from agent_server.infra.timeline_broker import TimelineBroker
from agent_server.infra.ws_tickets import ClientWsTicketManager
from agent_server.services.connector_presence import (
    with_effective_connector_statuses,
)
from agent_server.services.session_meta_projection import (
    project_session_meta_for_dashboard,
)
from agent_server.services.session_runtime_state_cache import SessionRuntimeStateCache

router = APIRouter(prefix="/dashboard", tags=["dashboard"])
DASHBOARD_DELTA_PROTOCOL = "delta-v1"
DASHBOARD_RECONCILE_SECONDS = 300.0
MAX_DASHBOARD_DELTA_BYTES = 256 * 1024


def _dashboard_json(payload: dict[str, Any]) -> str:
    return json.dumps(payload, ensure_ascii=False, separators=(",", ":"), allow_nan=False)


def _get_ws_tickets(conn: HTTPConnection) -> ClientWsTicketManager:
    return conn.app.state.ws_tickets


async def _dashboard_snapshot(
    *,
    db: Store,
    manager: ConnectorRpcManager,
    runtime_state_cache: SessionRuntimeStateCache,
    user_id: str,
) -> dict[str, Any]:
    connectors = await db.list_connectors(user_id=user_id)
    projects = await db.list_projects(user_id=user_id)
    sessions = await db.list_session_inventory(user_id=user_id)
    sessions = await project_session_meta_for_dashboard(
        manager,
        runtime_state_cache,
        sessions,
    )
    runtimes = await db.list_user_device_runtimes(user_id=user_id)
    return {
        "type": "dashboard.snapshot",
        "connectors": [
            connector.model_dump(mode="json")
            for connector in await with_effective_connector_statuses(
                manager,
                connectors,
            )
        ],
        "projects": [project.model_dump(mode="json") for project in projects],
        "sessions": [
            session.model_dump(mode="json")
            for session in sessions
        ],
        # Device pages render runtime lifecycle from this list, so a status
        # change reaches them without a manual refresh.
        "runtimes": [
            public_runtime_view(DeviceRuntimeView.model_validate(row)).model_dump(
                mode="json",
                by_alias=True,
            )
            for row in runtimes
        ],
        "sessionPages": {
            "active": {
                "hasMore": False,
                "nextCursor": None,
            },
            "archived": {
                "hasMore": False,
                "nextCursor": None,
            },
        },
        "serverTime": utc_now(),
    }


async def _dashboard_delta(
    *, db: Store, manager: ConnectorRpcManager, runtime_state_cache: SessionRuntimeStateCache,
    user_id: str, ids: frozenset[str],
) -> dict[str, Any] | None:
    sessions = await db.list_dashboard_sessions_by_ids(user_id=user_id, session_ids=ids)
    sessions = await project_session_meta_for_dashboard(manager, runtime_state_cache, sessions)
    missing = ids - {session.id for session in sessions}
    if missing:
        # No raw IDs outside this account need to leave the server. A subagent
        # row is in no list, so a hint naming one changes nothing a client can
        # see. If anything else is absent, ownership/revocation/deletion may
        # affect broader inventories too: use a full replacement rather than
        # guessing which edges to remove.
        hidden = await db.list_subagent_session_ids(
            user_id=user_id, session_ids=missing
        )
        if hidden != missing:
            return None
        return {
            "type": "dashboard.delta",
            "sessionsUpsert": [],
            "sessionIdsRemoved": [],
            "serverTime": utc_now(),
        }
    delta = {
        "type": "dashboard.delta",
        "sessionsUpsert": [session.model_dump(mode="json") for session in sessions],
        "sessionIdsRemoved": [],
        "serverTime": utc_now(),
    }
    if len(_dashboard_json(delta).encode("utf-8")) > MAX_DASHBOARD_DELTA_BYTES:
        return None
    return delta


def _drain_dashboard_hints(
    queue: asyncio.Queue[SharedMessage], message: SharedMessage,
) -> tuple[SharedMessage, frozenset[str] | None]:
    # The last message is a valid shared full-snapshot key: preparing it can
    # only begin after that message and all drained predecessors were delivered.
    ids = dashboard_session_ids(message)
    while not queue.empty():
        message = queue.get_nowait()
        ids = merge_dashboard_ids(ids, dashboard_session_ids(message))
    return message, ids


@router.websocket("/ws")
async def dashboard_ws(
    websocket: WebSocket,
    db: Annotated[Store, Depends(get_store)],
    broker: Annotated[TimelineBroker, Depends(get_timeline_broker)],
    manager: Annotated[ConnectorRpcManager, Depends(get_rpc)],
    runtime_state_cache: Annotated[
        SessionRuntimeStateCache,
        Depends(get_session_runtime_state_cache),
    ],
    tickets: Annotated[ClientWsTicketManager, Depends(_get_ws_tickets)],
) -> None:
    ticket_value = websocket.query_params.get("ticket")
    if not isinstance(ticket_value, str) or not ticket_value:
        await websocket.close(code=1008, reason="missing ticket")
        return
    ticket = await tickets.consume_scope(ticket_value, scope="dashboard")
    if ticket is None:
        await websocket.close(code=1008, reason="invalid ticket")
        return

    await websocket.accept()
    await websocket.app.state.usage_recorder.touch_user(ticket.user_id)
    queue = await broker.register_dashboard(ticket.user_id)
    recovery_signal = broker.recovery_signal

    negotiated = websocket.query_params.get("mode") == DASHBOARD_DELTA_PROTOCOL

    async def snapshot() -> dict[str, Any]:
        return await _dashboard_snapshot(
            db=db, manager=manager, runtime_state_cache=runtime_state_cache,
            user_id=ticket.user_id,
        )

    async def snapshot_text() -> str:
        return _dashboard_json(await snapshot())

    async def send_dashboard_updates() -> None:
        revision = 0
        full_snapshot_at = time.monotonic()

        async def send(payload: dict[str, Any]) -> None:
            nonlocal revision
            revision += 1
            # The snapshot may have been built once for several sockets. Do
            # not attach a per-socket revision to the shared object.
            await websocket.send_text(_dashboard_json({
                **payload, "dashboardProtocol": DASHBOARD_DELTA_PROTOCOL,
                "revision": revision,
            }))

        async def send_authoritative(*, initial: bool = False) -> bool:
            nonlocal full_snapshot_at
            for retry in range(3):
                epoch = queue.full_epoch
                if initial and retry == 0:
                    payload = await broker.prepare_dashboard_initial(ticket.user_id, snapshot)
                else:
                    # Read after all currently delivered hints; this full
                    # snapshot supersedes them. Keep hints arriving later.
                    while not queue.empty():
                        queue.get_nowait()
                    payload = await snapshot()
                if epoch == queue.full_epoch:
                    await send(payload)
                    full_snapshot_at = time.monotonic()
                    return True
            await websocket.close(code=1012, reason="dashboard changed during sync; reconnect")
            return False

        if negotiated:
            if not await send_authoritative(initial=True):
                return
        else:
            await websocket.send_json(await snapshot())
        while True:
            remaining = DASHBOARD_RECONCILE_SECONDS - (time.monotonic() - full_snapshot_at)
            if negotiated and remaining <= 0:
                if not await send_authoritative():
                    return
                continue
            try:
                message = await asyncio.wait_for(queue.get(), timeout=min(15.0, remaining) if negotiated else 15.0)
            except TimeoutError:
                if not negotiated or time.monotonic() - full_snapshot_at < DASHBOARD_RECONCILE_SECONDS:
                    await websocket.send_json({"type": "keepalive", "serverTime": utc_now()})
                continue
            if not negotiated:
                while not queue.empty():
                    message = queue.get_nowait()
                await websocket.send_text(await message.prepared(snapshot_text))
                continue

            _, ids = _drain_dashboard_hints(queue, message)
            delta = None
            if ids is not None:
                epoch = queue.full_epoch
                delta = await _dashboard_delta(
                    db=db, manager=manager, runtime_state_cache=runtime_state_cache,
                    user_id=ticket.user_id, ids=ids,
                )
                if epoch != queue.full_epoch:
                    delta = None
            if delta is None:
                if not await send_authoritative():
                    return
            else:
                await send(delta)

    try:
        await run_server_push_until_disconnect(
            websocket,
            send_dashboard_updates(),
            recovery_signal=recovery_signal,
        )
    finally:
        await broker.unregister_dashboard(ticket.user_id, queue)
