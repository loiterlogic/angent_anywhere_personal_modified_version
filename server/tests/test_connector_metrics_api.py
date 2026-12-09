"""Device metrics API tests (docs/api/device-metrics.md).

Drives the real route with a fake Connector RPC manager, following the
``app.state.rpc`` replacement pattern used by the device apps tests.
"""

from __future__ import annotations

from typing import Any

from fastapi.testclient import TestClient
from test_backend_mvp import auth_headers, make_client

from agent_server.infra.connector_rpc import ConnectorOfflineError, ConnectorRpcError


class FakeMetricsRpc:
    def __init__(self) -> None:
        self.online = True
        self.requests: list[tuple[str, str, dict[str, Any]]] = []
        self.result: Any = {
            "capturedAt": "2026-12-08T06:57:03.725395Z",
            "cpu": {"percent": 12.5, "cores": 32},
            "memory": {"totalBytes": 16_000_000_000, "usedBytes": 6_000_000_000, "percent": 37.5},
            "battery": {"percent": 88.0, "plugged": False, "secondsRemaining": 7200},
            "temperature": {"celsius": 73.0, "cpuCelsius": 73.0, "gpuCelsius": 47.0},
            "fans": {"rpm": 2700, "perFanRpm": [2500, 2700]},
            "platform": {"system": "linux"},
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
        if method == "system.metrics":
            return self.result
        raise AssertionError(f"unexpected method {method}")


def _setup(tmp_path) -> tuple[TestClient, FakeMetricsRpc, str, dict[str, str]]:
    client = make_client(tmp_path)
    app = client.app
    headers = auth_headers(client)
    created = client.post("/connectors", headers=headers, json={"name": "dev"})
    assert created.status_code == 200, created.text
    connector_id = created.json()["connector"]["id"]
    rpc = FakeMetricsRpc()
    app.state.rpc = rpc
    return client, rpc, connector_id, headers


def test_metrics_forwards_to_connector_and_returns_views(tmp_path) -> None:
    client, rpc, connector_id, headers = _setup(tmp_path)
    response = client.get(f"/connectors/{connector_id}/metrics", headers=headers)
    assert response.status_code == 200, response.text
    body = response.json()
    assert body["connectorId"] == connector_id
    assert body["cpu"] == {"percent": 12.5, "cores": 32}
    assert body["memory"]["percent"] == 37.5
    assert body["battery"]["plugged"] is False
    assert body["temperature"]["cpuCelsius"] == 73.0
    assert body["fans"]["rpm"] == 2700
    assert body["fans"]["perFanRpm"] == [2500, 2700]
    assert body["serverTime"]
    assert rpc.requests == [(connector_id, "system.metrics", {})]


def test_metrics_omits_absent_hardware(tmp_path) -> None:
    """A desktop without a battery must still return the rest of the sample."""
    client, rpc, connector_id, headers = _setup(tmp_path)
    rpc.result = {
        "capturedAt": "2026-12-08T06:57:03.725395Z",
        "cpu": {"percent": 4.0, "cores": 8},
        "memory": {"totalBytes": 1, "usedBytes": 1, "percent": 1.0},
    }
    response = client.get(f"/connectors/{connector_id}/metrics", headers=headers)
    assert response.status_code == 200, response.text
    body = response.json()
    assert body["cpu"]["percent"] == 4.0
    assert body["battery"] is None
    assert body["fans"] is None
    assert body["temperature"] is None


def test_metrics_rejects_non_object_payload(tmp_path) -> None:
    client, rpc, connector_id, headers = _setup(tmp_path)
    rpc.result = ["not", "an", "object"]
    response = client.get(f"/connectors/{connector_id}/metrics", headers=headers)
    assert response.status_code == 502, response.text
    assert response.json()["detail"]["code"] == "invalid_metrics_response"


def test_metrics_rejects_malformed_field(tmp_path) -> None:
    client, rpc, connector_id, headers = _setup(tmp_path)
    rpc.result = {"cpu": {"percent": "very fast"}}
    response = client.get(f"/connectors/{connector_id}/metrics", headers=headers)
    assert response.status_code == 502, response.text
    assert response.json()["detail"]["code"] == "invalid_metrics_response"


def test_metrics_requires_online_connector(tmp_path) -> None:
    client, rpc, connector_id, headers = _setup(tmp_path)
    rpc.online = False
    response = client.get(f"/connectors/{connector_id}/metrics", headers=headers)
    assert response.status_code == 409, response.text


def test_metrics_reports_unsupported_connector(tmp_path) -> None:
    client, rpc, connector_id, headers = _setup(tmp_path)
    rpc.errors["system.metrics"] = ConnectorRpcError("unsupported_method", "no such method")
    response = client.get(f"/connectors/{connector_id}/metrics", headers=headers)
    assert response.status_code == 501, response.text


def test_metrics_maps_offline_rpc_error(tmp_path) -> None:
    client, rpc, connector_id, headers = _setup(tmp_path)
    rpc.errors["system.metrics"] = ConnectorOfflineError("connector went away")
    response = client.get(f"/connectors/{connector_id}/metrics", headers=headers)
    assert response.status_code == 409, response.text


def test_metrics_requires_ownership(tmp_path) -> None:
    client, _rpc, connector_id, _headers = _setup(tmp_path)
    other = auth_headers(client, user_id="other")
    response = client.get(f"/connectors/{connector_id}/metrics", headers=other)
    assert response.status_code in {401, 403, 404}, response.text
