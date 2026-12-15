"""The Connector's collected payload is what the Server ingests.

`connector/tests` proves each collector reads native logs; `test_model_usage_import`
proves the Server stores facts. This file joins the two across the real wire
shape, so a field renamed on one side fails here instead of in production.
"""

from __future__ import annotations

import json
import subprocess
from pathlib import Path

import pytest
from test_backend_mvp import auth_headers, make_client

REPO = Path(__file__).resolve().parents[2]


def _device_headers(client, connector: dict) -> dict[str, str]:
    """The Connector uploads with the access token `/connector/auth` issues."""
    pair = {"Authorization": f"Connector {connector['connector']['id']}:{connector['connectorToken']}"}
    response = client.post("/connector/auth", headers=pair)
    assert response.status_code == 200, response.text
    return {"Authorization": f"Bearer {response.json()['accessToken']}"}
CONNECTOR_PYTHON = REPO / "connector" / ".venv" / "bin" / "python"


def _connector_records() -> list[dict]:
    """Run the real DSH collector over a synthetic session log."""
    if not CONNECTOR_PYTHON.exists():
        pytest.skip("connector virtualenv is not installed")
    script = """
import json, sys
from connector.usage.dsh import records
rows = [
    {"type": "session", "id": "session-e2e", "cwd": "/work/e2e", "time": 1_800_000_000_000},
    {"type": "model/selection", "data": {"model": "deepseek-v4.1-flash", "provider": "deepseek"}},
    {"type": "assistant/message", "seq": 7, "time": 1_800_000_060_000, "data": {
        "turn": 1,
        "usage": {"inputTokens": 100, "outputTokens": 40, "cacheReadTokens": 20,
                  "cacheWriteTokens": 5, "reasoningTokens": 3},
        "message": {"content": [{"type": "text", "text": "hi"},
                                {"type": "tool-call", "name": "bash"},
                                {"type": "tool-call", "name": "read"}]},
    }},
]
print(json.dumps([dict(record) for record in records(rows)]))
"""
    output = subprocess.run(
        [str(CONNECTOR_PYTHON), "-c", script],
        cwd=REPO / "connector",
        capture_output=True,
        text=True,
        timeout=120,
        check=True,
    )
    return json.loads(output.stdout)


def test_connector_payload_is_accepted_by_the_server(tmp_path) -> None:
    client = make_client(tmp_path)
    headers = auth_headers(client)
    connector = client.post("/connectors", headers=headers, json={"name": "e2e"}).json()
    device_headers = _device_headers(client, connector)

    records = _connector_records()
    assert records, "the DSH collector returned no records"
    response = client.post("/connector/usage", headers=device_headers, json={"records": records})
    assert response.status_code == 200, response.text
    assert response.json()["inserted"] == len(records)
    # A retried batch is idempotent, which is what lets the Connector move its cursor.
    again = client.post("/connector/usage", headers=device_headers, json={"records": records})
    assert again.json()["inserted"] == 0

    report = client.get("/api/v2/usage/report", headers=headers, params={"period": "all"})
    assert report.status_code == 200, report.text
    totals = report.json()["totals"]
    assert totals["calls"] == 1
    assert totals["inputTokens"] == 100
    assert totals["outputTokens"] == 40
    assert totals["cacheReadTokens"] == 20
    assert totals["cacheWriteTokens"] == 5
    assert totals["toolCalls"] == 2

    session = client.get(
        "/api/v2/usage/session", headers=headers,
        params={"tool": "dsh", "sessionId": "session-e2e"},
    ).json()
    assert [turn["turnId"] for turn in session["turns"]] == ["1"]
    assert session["totals"]["costCny"] == "0"


def test_a_device_token_cannot_read_reports(tmp_path) -> None:
    """Ingest is device-scoped; every read and write is the account's."""
    client = make_client(tmp_path)
    headers = auth_headers(client)
    connector = client.post("/connectors", headers=headers, json={"name": "e2e"}).json()
    device_headers = _device_headers(client, connector)
    assert client.get("/api/v2/usage/report", headers=device_headers).status_code == 401
    assert client.get("/api/v2/usage/settings", headers=device_headers).status_code == 401


def test_rejects_a_record_the_contract_forbids(tmp_path) -> None:
    client = make_client(tmp_path)
    headers = auth_headers(client)
    connector = client.post("/connectors", headers=headers, json={"name": "e2e"}).json()
    device_headers = _device_headers(client, connector)
    base = {
        "id": "bad", "tool": "dsh", "origin": "native", "at": "2026-12-09T12:00:00Z",
        "precision": "call", "sessionId": "s", "calls": 1,
    }
    # Control characters would leak prompt or path bytes past the allowlist.
    for broken in (
        {**base, "id": "bad\x07id"},
        {**base, "tool": "unknown"},
        {**base, "calls": 1.5},
        {**base, "at": "1999-01-01T00:00:00Z"},
    ):
        response = client.post("/connector/usage", headers=device_headers, json={"records": [broken]})
        assert response.status_code == 422, (broken, response.text)


def test_import_requires_an_account_token(tmp_path) -> None:
    client = make_client(tmp_path)
    headers = auth_headers(client)
    connector = client.post("/connectors", headers=headers, json={"name": "e2e"}).json()
    device_headers = _device_headers(client, connector)
    response = client.post(
        "/api/v2/usage/import/synthetic", headers=device_headers, json={"days": []},
    )
    assert response.status_code == 401


def _raccoon_records() -> list[dict]:
    """Run the real Raccoon collector over a synthetic ``session.jsonl``."""
    if not CONNECTOR_PYTHON.exists():
        pytest.skip("connector virtualenv is not installed")
    script = """
import json
from connector.usage.raccoon import records
rows = [
    {"type": "session", "id": "raccoon-e2e", "cwd": "/work/raccoon", "createdAt": 1_800_000_000_000},
    {"type": "request/header", "seq": 1,
     "data": {"turn": 1, "step": 1, "header": {"config": {"model": "sn-minimax-m4"}}}},
    {"type": "user/message", "seq": 2, "data": {"role": "user", "content": "PRIVATE_PROMPT"}},
    {"type": "assistant/message", "seq": 3, "time": 1_800_000_060_000, "data": {
        "turn": 1, "step": 1,
        "message": {
            "role": "assistant", "content": "done",
            "usage": {"prompt_tokens": 100, "completion_tokens": 40, "total_tokens": 140},
            "tool_calls": [{"type": "function", "function": {"name": "read_file",
                                                            "arguments": {"path": "PRIVATE_PROMPT"}}}],
        },
    }},
]
print(json.dumps([dict(record) for record in records(rows)]))
"""
    output = subprocess.run(
        [str(CONNECTOR_PYTHON), "-c", script],
        cwd=REPO / "connector",
        capture_output=True,
        text=True,
        timeout=120,
        check=True,
    )
    return json.loads(output.stdout)


def test_raccoon_payload_is_accepted_by_the_server(tmp_path) -> None:
    """The Raccoon collector's wire shape survives ingest, pricing and reporting."""
    client = make_client(tmp_path)
    headers = auth_headers(client)
    connector = client.post("/connectors", headers=headers, json={"name": "e2e"}).json()
    device_headers = _device_headers(client, connector)

    records = _raccoon_records()
    assert records, "the Raccoon collector returned no records"
    assert "PRIVATE_PROMPT" not in json.dumps(records)
    response = client.post("/connector/usage", headers=device_headers, json={"records": records})
    assert response.status_code == 200, response.text
    assert response.json()["inserted"] == len(records)

    report = client.get("/api/v2/usage/report", headers=headers, params={"period": "all"})
    assert report.status_code == 200, report.text
    body = report.json()
    assert body["totals"]["calls"] == 1
    assert body["totals"]["inputTokens"] == 100
    assert body["totals"]["outputTokens"] == 40
    assert body["totals"]["fileReads"] == 1
    # Raccoon reports no cache split, so the field stays empty rather than guessed.
    assert body["totals"]["cacheReadTokens"] is None
    # The tool shows up as its own bucket in the report's filters.
    assert "raccoon" in [option["key"] for option in body["options"]["tools"]]

    session = client.get(
        "/api/v2/usage/session", headers=headers,
        params={"tool": "raccoon", "sessionId": "raccoon-e2e"},
    ).json()
    assert [turn["turnId"] for turn in session["turns"]] == ["1"]
    # The model reached the report under Raccoon's "sn-" namespace, which is the
    # name the pricing table has to know to bill it.
    models = {item["key"]: item for item in body["options"]["models"]}
    assert "sn-minimax-m4" in models
