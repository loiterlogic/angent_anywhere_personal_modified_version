from types import SimpleNamespace
from unittest.mock import AsyncMock

from fastapi import FastAPI
from fastapi.testclient import TestClient

from agent_server.api import sessions
from agent_server.core.models import SessionView


def _as_dependency(value):
    return lambda: value


def test_history_mode_skips_live_dependencies_and_preserves_cursor():
    app = FastAPI()
    app.include_router(sessions.router)
    session = SessionView(
        id="session", connectorId="connector", projectId="project", runtime="codex",
        createdAt="2026-01-01T00:00:00Z", updatedAt="2026-01-01T00:00:00Z",
        lastActivityAt="2026-01-01T00:00:00Z", updatedSeq=5,
        status="idle", connectorStatus="online",
    )
    read_history = AsyncMock(return_value=(session, [], False, 12))
    store = SimpleNamespace(read_session_history_snapshot=read_history)
    sentinel = object()  # Any accidental live I/O/usage touch fails the test.
    for dependency, value in (
        (sessions.current_user_id, "owner"), (sessions.get_store, store),
        (sessions.get_rpc, sentinel), (sessions.get_timeline_broker, sentinel),
        (sessions.get_session_runtime_state_cache, sentinel), (sessions.get_catalog_service, sentinel),
        (sessions.get_timeline_write_buffer, SimpleNamespace(committed_history_needs_fence=False)),
        (sessions.get_usage_recorder, sentinel),
    ):
        app.dependency_overrides[dependency] = _as_dependency(value)
    client = TestClient(app)
    response = client.get("/sessions/session/snapshot?mode=history&limit=7")
    assert response.status_code == 200, response.text
    data = response.json()
    assert set(data) == {"mode", "session", "timeline", "eventCursor", "serverTime"}
    assert data["mode"] == "history"
    assert data["eventCursor"] == "seq:12"
    assert data["timeline"] == {"items": [], "nextSeq": 12, "hasMore": False}
    read_history.assert_awaited_once_with("session", user_id="owner", limit=7)
    read_history.side_effect = KeyError("session")
    assert client.get("/sessions/session/snapshot?mode=history").status_code == 404
    assert client.get("/sessions/session/snapshot?mode=history&limit=501").status_code == 422
