from __future__ import annotations

import asyncio

from test_backend_mvp import create_connector_and_session


def test_subagent_sessions_are_hidden_from_lists_and_listed_under_their_parent(tmp_path):
    from test_backend_mvp import make_client

    client = make_client(tmp_path)
    connector_id, _token, parent_id, headers = create_connector_and_session(client)

    store = client.app.state.store
    parent = asyncio.run(store.get_session(parent_id))
    child = asyncio.run(store.upsert_connector_session(
        connector_id=connector_id,
        session_id="sess_subagent_child",
        runtime="codex",
        external_session_id="child-native-1",
        title="子代理 · research",
        kind="subagent",
        parent_external_session_id=parent.externalSessionId,
    ))
    assert child.kind == "subagent"
    assert child.parentSessionId == parent_id

    listed = client.get("/api/v2/sessions", headers=headers, params={"archived": False})
    assert listed.status_code == 200, listed.text
    assert parent_id in {item["id"] for item in listed.json()["sessions"]}
    assert "sess_subagent_child" not in {item["id"] for item in listed.json()["sessions"]}

    inventory = client.get("/api/v2/sessions/list", headers=headers)
    assert inventory.status_code == 200, inventory.text
    assert "sess_subagent_child" not in {item["id"] for item in inventory.json()["sessions"]}

    subagents = client.get(f"/api/v2/sessions/{parent_id}/subagents", headers=headers)
    assert subagents.status_code == 200, subagents.text
    rows = subagents.json()["subagents"]
    assert [row["id"] for row in rows] == ["sess_subagent_child"]
    assert rows[0]["kind"] == "subagent"
    assert rows[0]["parentSessionId"] == parent_id

    empty = client.get(f"/api/v2/sessions/{child.id}/subagents", headers=headers)
    assert empty.status_code == 200
    assert empty.json()["subagents"] == []
    assert client.get("/api/v2/sessions/missing/subagents", headers=headers).status_code == 404
