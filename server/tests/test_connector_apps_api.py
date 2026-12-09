"""Device apps API tests (docs/api/device-apps.md).

Drives the real routes with a fake Connector RPC manager, following the
``app.state.rpc`` replacement pattern used by the runtime config tests.
"""

from __future__ import annotations

from typing import Any

from fastapi.testclient import TestClient
from test_backend_mvp import auth_headers, make_client

from agent_server.infra.connector_rpc import ConnectorOfflineError, ConnectorRpcError


class FakeAppsRpc:
    def __init__(self) -> None:
        self.online = True
        self.requests: list[tuple[str, str, dict[str, Any]]] = []
        self.list_result: Any = {
            "apps": [
                {
                    "appId": "antigravity",
                    "name": "Antigravity",
                    "icon": "antigravity",
                    "running": False,
                }
            ]
        }
        self.launch_result: Any = {
            "appId": "antigravity",
            "launched": True,
            "alreadyRunning": False,
        }
        self.errors: dict[str, Exception] = {}

    async def is_online(self, _connector_id: str) -> bool:
        return self.online

    async def request(
        self,
        connector_id: str,
        method: str,
        params: dict[str, Any],
        **_: Any,
    ) -> Any:
        self.requests.append((connector_id, method, params))
        error = self.errors.get(method)
        if error is not None:
            raise error
        if method == "apps.list":
            return self.list_result
        if method == "apps.launch":
            return self.launch_result
        raise AssertionError(f"unexpected method {method}")


def _setup(tmp_path) -> tuple[TestClient, FakeAppsRpc, str, dict[str, str]]:
    client = make_client(tmp_path)
    app = client.app
    headers = auth_headers(client)
    created = client.post("/connectors", headers=headers, json={"name": "dev"})
    assert created.status_code == 200, created.text
    connector_id = created.json()["connector"]["id"]
    rpc = FakeAppsRpc()
    app.state.rpc = rpc
    return client, rpc, connector_id, headers


def test_list_apps_forwards_and_returns_views(tmp_path) -> None:
    client, rpc, connector_id, headers = _setup(tmp_path)
    response = client.get(f"/connectors/{connector_id}/apps", headers=headers)
    assert response.status_code == 200, response.text
    body = response.json()
    assert body["connectorId"] == connector_id
    assert body["apps"] == [
        {
            "appId": "antigravity",
            "name": "Antigravity",
            "icon": "antigravity",
            "running": False,
        }
    ]
    assert rpc.requests == [(connector_id, "apps.list", {})]


def test_list_apps_offline_returns_409(tmp_path) -> None:
    client, rpc, connector_id, headers = _setup(tmp_path)
    rpc.online = False
    response = client.get(f"/connectors/{connector_id}/apps", headers=headers)
    assert response.status_code == 409


def test_list_apps_unknown_connector_returns_404(tmp_path) -> None:
    client, _rpc, _connector_id, headers = _setup(tmp_path)
    response = client.get("/connectors/conn_missing/apps", headers=headers)
    assert response.status_code == 404


def test_list_apps_requires_auth(tmp_path) -> None:
    client, _rpc, connector_id, _headers = _setup(tmp_path)
    response = client.get(f"/connectors/{connector_id}/apps")
    assert response.status_code in (401, 403)


def test_list_apps_invalid_connector_payload_returns_502(tmp_path) -> None:
    client, rpc, connector_id, headers = _setup(tmp_path)
    rpc.list_result = {"apps": "not-a-list"}
    response = client.get(f"/connectors/{connector_id}/apps", headers=headers)
    assert response.status_code == 502
    assert response.json()["detail"]["code"] == "invalid_apps_response"


def test_list_apps_old_connector_returns_502(tmp_path) -> None:
    client, rpc, connector_id, headers = _setup(tmp_path)
    rpc.errors["apps.list"] = ConnectorRpcError(
        "unsupported_method", "unsupported connector method: apps.list"
    )
    response = client.get(f"/connectors/{connector_id}/apps", headers=headers)
    assert response.status_code == 502
    assert response.json()["detail"]["code"] == "unsupported_method"


def test_launch_app_forwards_app_id(tmp_path) -> None:
    client, rpc, connector_id, headers = _setup(tmp_path)
    response = client.post(
        f"/connectors/{connector_id}/apps/antigravity/launch",
        headers=headers,
        json={},
    )
    assert response.status_code == 200, response.text
    body = response.json()
    assert body["appId"] == "antigravity"
    assert body["launched"] is True
    assert body["alreadyRunning"] is False
    assert rpc.requests == [(connector_id, "apps.launch", {"appId": "antigravity"})]


def test_launch_reports_already_running(tmp_path) -> None:
    client, rpc, connector_id, headers = _setup(tmp_path)
    rpc.launch_result = {"appId": "antigravity", "launched": True, "alreadyRunning": True}
    response = client.post(
        f"/connectors/{connector_id}/apps/antigravity/launch",
        headers=headers,
        json={},
    )
    assert response.status_code == 200
    assert response.json()["alreadyRunning"] is True


def test_launch_unknown_app_returns_404(tmp_path) -> None:
    client, rpc, connector_id, headers = _setup(tmp_path)
    rpc.errors["apps.launch"] = ConnectorRpcError("app_not_found", "app not found: x")
    response = client.post(
        f"/connectors/{connector_id}/apps/x/launch", headers=headers, json={}
    )
    assert response.status_code == 404


def test_launch_no_graphical_session_returns_502(tmp_path) -> None:
    client, rpc, connector_id, headers = _setup(tmp_path)
    rpc.errors["apps.launch"] = ConnectorRpcError(
        "no_graphical_session", "no graphical session available on the device"
    )
    response = client.post(
        f"/connectors/{connector_id}/apps/antigravity/launch",
        headers=headers,
        json={},
    )
    assert response.status_code == 502
    assert response.json()["detail"]["code"] == "no_graphical_session"


def test_launch_offline_returns_409(tmp_path) -> None:
    client, rpc, connector_id, headers = _setup(tmp_path)
    rpc.errors["apps.launch"] = ConnectorOfflineError("connector is offline")
    response = client.post(
        f"/connectors/{connector_id}/apps/antigravity/launch",
        headers=headers,
        json={},
    )
    assert response.status_code == 409


def test_launch_invalid_connector_payload_returns_502(tmp_path) -> None:
    client, rpc, connector_id, headers = _setup(tmp_path)
    rpc.launch_result = {"launched": False}
    response = client.post(
        f"/connectors/{connector_id}/apps/antigravity/launch",
        headers=headers,
        json={},
    )
    assert response.status_code == 502
    assert response.json()["detail"]["code"] == "invalid_launch_response"