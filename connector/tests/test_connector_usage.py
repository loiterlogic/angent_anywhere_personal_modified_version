from __future__ import annotations

import asyncio
import json
import sqlite3
from contextlib import asynccontextmanager, closing
from pathlib import Path
from threading import Event
from unittest.mock import AsyncMock

import httpx
import pytest
import zstandard

from connector.core.config import ConnectorConfig
from connector.server import client as client_module
from connector.server.client import BackendRpcClient
from connector.usage.record import call, timestamp
from connector.usage.source import DesktopSources
from connector.usage.state import UsageState

AT = "2026-12-09T13:00:00Z"
SECRET = "PRIVATE_PROMPT_OR_TOOL_ARGUMENT"


@pytest.fixture
def usage(tmp_path, monkeypatch):
    sources = DesktopSources(
        tmp_path / "codex",
        (tmp_path / "antigravity",),
        tmp_path / "dsh",
        tmp_path / "raccoon",
    )
    monkeypatch.setattr(DesktopSources, "local", classmethod(lambda cls: sources))
    monkeypatch.setattr("connector.usage.state.connector_data_dir", lambda: tmp_path)
    monkeypatch.delenv("AGENT_CONNECTOR_USAGE_ENABLED", raising=False)
    config = ConnectorConfig("https://backend.test", "device-1", "fixture", state_path=str(tmp_path / "runtime.json"))
    client = BackendRpcClient(config, agent_runtime_providers=())
    monkeypatch.setattr(client._egress, "refresh", AsyncMock())
    monkeypatch.setattr(client, "ensure_access_token", AsyncMock(return_value="access"))
    return client, UsageState.for_connector(config), sources


def _write_jsonl(path: Path, rows: list[dict]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    data = "".join(json.dumps(row) + "\n" for row in rows).encode()
    path.write_bytes(zstandard.ZstdCompressor().compress(data) if path.suffix == ".zst" else data)


def _codex_rows(count: int) -> list[dict]:
    return [
        {"type": "session_meta", "payload": {"id": "session", "cwd": "/fixture/project", "model": "gpt-fixture"}},
        {"type": "event_msg", "payload": {"type": "user_message", "message": SECRET}},
        *[
            {
                "type": "token_usage_record",
                "timestamp": AT,
                "payload": {
                    "response_id": f"call-{i}", "usage": {"input_tokens": 100, "cached_input_tokens": 10},
                    "prompt": SECRET,
                },
            }
            for i in range(count)
        ],
    ]


def _http(monkeypatch, client, handler):
    clients = []

    def make_client(timeout):
        http = httpx.AsyncClient(transport=httpx.MockTransport(handler), timeout=timeout)
        clients.append(http)
        return http

    monkeypatch.setattr(client, "_new_http_client", make_client)
    return clients


@asynccontextmanager
async def _running(monkeypatch, client):
    connected = asyncio.Event()

    async def run_once() -> None:
        connected.set()
        await asyncio.Future()

    monkeypatch.setattr(client, "run_once", run_once)
    task = asyncio.create_task(client.run_forever())
    try:
        await asyncio.wait_for(connected.wait(), 3)
        yield task
    finally:
        if not task.cancelling():
            task.cancel()
        with pytest.raises(asyncio.CancelledError):
            await asyncio.wait_for(task, 3)


def _received_records(request: httpx.Request, token: str = "access") -> list[dict]:
    assert request.method == "POST"
    assert request.url == "https://backend.test/api/v2/connector/usage"
    assert request.headers["Authorization"] == f"Bearer {token}"
    assert request.headers["Content-Type"] == "application/json"
    assert SECRET.encode() not in request.content
    return json.loads(request.content)["records"]


def test_usage_initial_and_periodic_scan(usage, monkeypatch):
    client, state, sources = usage
    path = sources.codex_home / "sessions" / "rollout-first.jsonl"
    _write_jsonl(path, _codex_rows(251))
    monkeypatch.setattr(client_module, "USAGE_SCAN_INTERVAL_SECONDS", 0.1)

    async def exercise():
        received = []
        batch_seen = asyncio.Queue()

        def post(request):
            records = _received_records(request)
            # A valid count of zero means the rows already exist; ack them too.
            received.extend(records)
            batch_seen.put_nowait(len(records))
            return httpx.Response(200, json={"inserted": 0})

        clients = _http(monkeypatch, client, post)
        async with _running(monkeypatch, client):
            assert await asyncio.wait_for(batch_seen.get(), 3) == 250
            assert await asyncio.wait_for(batch_seen.get(), 3) == 1
            _write_jsonl(path, _codex_rows(252))
            assert await asyncio.wait_for(batch_seen.get(), 3) == 1
        assert all(http.is_closed for http in clients)
        assert len(received) == len({record["id"] for record in received}) == 252
        assert {record["inputTokens"] for record in received} == {90}
        assert {record["origin"] for record in received} == {"native"}
        assert not state.batch()

    asyncio.run(exercise())


def test_usage_disabled_does_not_access_sources_or_state(usage, monkeypatch):
    client, state, _ = usage
    monkeypatch.setenv("AGENT_CONNECTOR_USAGE_ENABLED", "0")

    def reject(*args):
        raise AssertionError("disabled collector accessed local state")

    monkeypatch.setattr(DesktopSources, "local", reject)
    monkeypatch.setattr(UsageState, "for_connector", reject)

    async def exercise():
        clients = _http(monkeypatch, client, reject)
        async with _running(monkeypatch, client):
            pass
        assert len(clients) == 1  # General Connector HTTP pool only.
        assert clients[0].is_closed
        assert not state.path.exists()
        client.ensure_access_token.assert_not_awaited()

    asyncio.run(exercise())


@pytest.mark.parametrize(("status", "headers"), [(404, {}), (405, {"Allow": "HEAD, GET"})])
def test_usage_unsupported_pauses_and_keeps_backlog(usage, monkeypatch, status, headers):
    client, state, sources = usage
    _write_jsonl(sources.codex_home / "sessions" / "rollout-first.jsonl", _codex_rows(252))
    attempts = []

    def post(request):
        attempts.append(_received_records(request))
        return httpx.Response(status, headers=headers)

    clients = _http(monkeypatch, client, post)
    asyncio.run(asyncio.wait_for(client._usage_loop(), 3))
    assert len(attempts) == 1
    assert len(attempts[0]) == len(state.batch()) == 250
    client.ensure_access_token.assert_awaited_once_with()
    assert clients[0].is_closed


def test_usage_retries_network_rate_limit_and_server_failure(usage, monkeypatch):
    client, state, sources = usage
    _write_jsonl(sources.codex_home / "sessions" / "rollout-first.jsonl", _codex_rows(1))
    monkeypatch.setattr(client_module, "USAGE_RETRY_INITIAL_SECONDS", 0.01)

    async def exercise():
        accepted = asyncio.Event()
        attempts = []

        def post(request):
            attempts.append(_received_records(request))
            assert state.batch() == attempts[0]
            if len(attempts) == 1:
                raise httpx.ReadTimeout(SECRET, request=request)
            if len(attempts) in (2, 3):
                return httpx.Response(429 if len(attempts) == 2 else 503, json={"detail": SECRET})
            accepted.set()
            return httpx.Response(201, json={"inserted": 1})

        _http(monkeypatch, client, post)
        async with _running(monkeypatch, client):
            await asyncio.wait_for(accepted.wait(), 3)
        assert attempts == [attempts[0]] * 4
        assert not state.batch()

    asyncio.run(exercise())


def test_usage_invalid_batch_is_retained_and_logged_without_body(usage, monkeypatch):
    client, state, sources = usage
    _write_jsonl(sources.codex_home / "sessions" / "rollout-first.jsonl", _codex_rows(1))

    async def exercise():
        deferred = asyncio.Event()
        logs = []
        requests = []

        def post(request):
            requests.append(_received_records(request))
            return httpx.Response(422, json={"detail": SECRET})

        def capture(message):
            if "connector usage batch deferred" in message:
                logs.append(message)
                deferred.set()

        _http(monkeypatch, client, post)
        sink = client_module.logger.add(capture)
        try:
            async with _running(monkeypatch, client):
                await asyncio.wait_for(deferred.wait(), 3)
        finally:
            client_module.logger.remove(sink)
        assert state.batch() == requests[0]
        assert len(requests) == len(logs) == 1
        assert "HTTP 422" in logs[0] and SECRET not in logs[0]

    asyncio.run(exercise())


@pytest.mark.parametrize("body", [b"", b"[]", b"{}", b'{"inserted":true}', b'{"inserted":"1"}',
                                  b'{"inserted":1.0}', b'{"inserted":-1}', b'{"inserted":2}',
                                  b'{"inserted":1,"inserted":0}', b'{"inserted":0,"extra":NaN}'])
def test_usage_invalid_ack_cannot_mark_batch_as_accepted(usage, body):
    client, _, _ = usage
    record = call("dsh", "session", 1, AT, project=None, model=None, turn=None, channel=None, tokens=[1] * 5)

    async def exercise():
        def handler(request):
            return httpx.Response(200, content=body)

        async with httpx.AsyncClient(transport=httpx.MockTransport(handler)) as http:
            with pytest.raises(client_module._UsageRetry, match="invalid usage acknowledgment"):
                await client._post_usage_batch(http, [record])

    asyncio.run(exercise())


def test_usage_refreshes_auth_and_allowlists_queued_payload(usage):
    client, _, _ = usage
    client.ensure_access_token.side_effect = ("expired", "fresh")
    record = call("dsh", "session", 1, AT, project=None, model=None, turn=None, channel=None, tokens=[1] * 5)
    record.update({"messages": SECRET, "group": SECRET, "inputTokens": SECRET, "project": SECRET})
    posts = []

    def post(request):
        posts.extend(_received_records(request, "expired" if not posts else "fresh"))
        return httpx.Response(401) if len(posts) == 1 else httpx.Response(200, json={"inserted": 1})

    async def exercise():
        async with httpx.AsyncClient(transport=httpx.MockTransport(post)) as http:
            assert await client._post_usage_batch(http, [record]) == 1

    asyncio.run(exercise())
    assert posts[0] == posts[1]
    assert posts[0]["inputTokens"] is posts[0]["project"] is posts[0]["group"] is None
    assert [attempt.kwargs for attempt in client.ensure_access_token.await_args_list] == [{}, {"force": True}]


def test_usage_cleanup_joins_cancelled_scan_thread(usage, monkeypatch):
    client, _, _ = usage

    async def exercise():
        loop = asyncio.get_running_loop()
        started, stopped = asyncio.Event(), asyncio.Event()
        release = Event()
        calls = []

        def scan(self, sources, stop_event):
            calls.append("start")
            loop.call_soon_threadsafe(started.set)
            assert stop_event.wait(3)
            loop.call_soon_threadsafe(stopped.set)
            assert release.wait(3)
            calls.append("finish")

        monkeypatch.setattr(UsageState, "scan", scan)
        clients = _http(monkeypatch, client, lambda request: pytest.fail("posted after shutdown"))
        async with _running(monkeypatch, client) as task:
            await asyncio.wait_for(started.wait(), 3)
            task.cancel()
            try:
                await asyncio.wait_for(stopped.wait(), 3)
                assert not task.done()
                assert not clients[-1].is_closed
            finally:
                release.set()
        assert calls == ["start", "finish"]
        assert all(http.is_closed for http in clients)

    asyncio.run(exercise())


def test_usage_scope_depends_on_server_and_connector_id(usage):
    client, state, _ = usage
    assert state.path == UsageState.for_connector(ConnectorConfig("https://backend.test/", "device-1", "rotated")).path
    assert state.path != UsageState.for_connector(ConnectorConfig("https://other.test", "device-1", "fixture")).path
    assert state.path != UsageState.for_connector(ConnectorConfig("https://backend.test", "device-2", "fixture")).path
    assert client.config.connector_id not in state.path.name


def test_usage_normalizes_compressed_native_dsh_records(usage):
    _, state, sources = usage
    path = sources.dsh_home / "sessions" / "workspace" / "session" / "session.jsonl.zst"
    _write_jsonl(path, [
        {"type": "session", "id": "session", "cwd": "/project\u007f"},
        {"type": "request/context", "data": {"model": "model\u007f", "provider": "provider"}},
        {"type": "assistant/message", "seq": 1, "time": "1999-01-01T00:00:00Z", "data": {"usage": {"inputTokens": 1}}},
        {"type": "assistant/message", "seq": 2, "time": AT, "data": {
            "message": {"content": [{"type": "text", "text": SECRET}, {"type": "tool-call", "name": "bash", "arguments": SECRET}]},
            "usage": {"inputTokens": 10**15, "outputTokens": 10**15 + 1},
        }},
    ])
    state.scan(sources)
    record, = state.batch()
    assert record["inputTokens"] == 10**15
    assert record["outputTokens"] is record["project"] is record["model"] is None
    assert record["shellCommands"] == record["replies"] == 1
    assert SECRET not in json.dumps(record)
    assert timestamp("2201-01-01T00:00:00Z") is None


def test_usage_antigravity_omits_uri_credentials_and_transcript(usage):
    _, state, sources = usage
    root, = sources.antigravity_homes
    session = "257215ed-e2a6-4dc0-8b17-f0d8714476b3"
    _write_jsonl(root / "brain" / session / ".system_generated" / "logs" / "transcript.jsonl", [
        {"type": "USER_INPUT", "step_index": 0, "content": SECRET},
        {"type": "PLANNER_RESPONSE", "step_index": 1, "created_at": AT, "model": "model",
         "input_tokens": 12, "content": SECRET, "tool_calls": [{"name": "read_file", "args": SECRET}]},
    ])
    with closing(sqlite3.connect(root / "conversation_summaries.db")) as db, db:
        db.execute("CREATE TABLE conversation_summaries(conversation_id TEXT, workspace_uris TEXT)")
        db.execute("INSERT INTO conversation_summaries VALUES (?, ?)", (session, json.dumps([
            f"file://user:{SECRET}@host/workspace", "file:///valid%20project",
        ])))
    state.scan(sources)
    record, = state.batch()
    assert record["project"] == "/valid project"
    assert record["fileReads"] == record["replies"] == 1
    assert SECRET not in json.dumps(record)


def test_usage_raccoon_reads_per_call_tokens_and_drops_prompts(usage):
    _, state, sources = usage
    session = "be24e090-a442-4adf-bd97-9c9d80a7ffcd"
    _write_jsonl(sources.raccoon_home / "sessions" / "hash" / "session.jsonl", [
        {"type": "session", "id": session, "cwd": "/fixture/project", "createdAt": 1},
        {"type": "request/header", "seq": 1,
         "data": {"turn": 1, "step": 1, "header": {"config": {"model": "sn-minimax-m4"}}}},
        {"type": "user/message", "seq": 2, "data": {"role": "user", "content": SECRET}},
        {"type": "assistant/message", "seq": 3, "time": 1796882504917, "data": {
            "turn": 1, "step": 1,
            "message": {
                "role": "assistant", "content": SECRET,
                "usage": {"prompt_tokens": 14149, "completion_tokens": 235, "total_tokens": 14384},
                "tool_calls": [{"type": "function",
                                "function": {"name": "read_file", "arguments": {"path": SECRET}}}],
            },
        }},
        {"type": "assistant/message", "seq": 4, "time": 1796882566831, "data": {
            "turn": 1, "step": 2,
            "message": {"role": "assistant", "content": "",
                        "usage": {"prompt_tokens": 22151, "completion_tokens": 202}},
        }},
    ])
    state.scan(sources)
    first, second = state.batch()
    assert first["tool"] == "raccoon"
    assert first["sessionId"] == session
    assert first["project"] == "/fixture/project"
    assert first["model"] == "sn-minimax-m4"
    assert first["inputTokens"] == 14149
    assert first["outputTokens"] == 235
    assert first["cacheReadTokens"] is None
    assert first["replies"] == 1
    assert first["fileReads"] == 1
    assert second["inputTokens"] == 22151
    assert second["replies"] == 0
    assert first["id"] != second["id"]
    assert SECRET not in json.dumps([first, second])
