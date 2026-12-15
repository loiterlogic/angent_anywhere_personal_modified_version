from __future__ import annotations

import asyncio
from types import SimpleNamespace
from unittest.mock import AsyncMock

import pytest
from test_codex_runtime import FakeCodexClient, FakeHost, _config

from connector.runtime_protocol import RuntimeUpstreamError
from connector.runtimes.codex.runtime import CodexRuntime
from connector.runtimes.codex.sdk.shapes import thread_list_result
from connector.runtimes.codex.sessions import reader


@pytest.mark.parametrize(
    "page", [{}, {"threads": [{}, None]}, {"threads": [], "nextCursor": 1}]
)
def test_codex_sdk_rejects_malformed_inventory_page(page):
    with pytest.raises(RuntimeUpstreamError):
        thread_list_result(page)
    assert thread_list_result({"data": [], "nextCursor": None}).threads == ()


@pytest.mark.parametrize("failure", ["repeated-cursor", "missing-id"])
def test_codex_complete_inventory_rejects_incomplete_pages(monkeypatch, failure):
    client = FakeCodexClient()
    alleged_thread = {} if failure == "missing-id" else {"id": "seen"}
    list_threads = AsyncMock(
        return_value=SimpleNamespace(threads=(alleged_thread,), next_cursor="page-2")
    )
    monkeypatch.setattr(client, "list_threads", list_threads)
    runtime = CodexRuntime(config=_config(), host=FakeHost(), client=client)
    with pytest.raises(RuntimeUpstreamError):
        asyncio.run(runtime.list_complete_session_inventory())
    assert list_threads.await_count == (2 if failure == "repeated-cursor" else 1)


def test_codex_inventory_probes_each_active_thread_once_and_not_archived(monkeypatch):
    client = FakeCodexClient()
    client.results["thread/list"] = {"threads": [{"id": "active"}, {"id": "both"}]}
    client.results["thread/list/archived"] = {
        "threads": [{"id": "both"}, {"id": "archived"}]
    }
    host = FakeHost()
    host.sync_state_read = AsyncMock(wraps=host.sync_state_read)
    runtime = CodexRuntime(config=_config(), host=host, client=client)
    probes = []

    def read_sync_source(thread):
        probes.append(thread["id"])
        return None, None

    monkeypatch.setattr(reader, "read_thread_sync_source", read_sync_source)
    inventory = asyncio.run(runtime.list_complete_session_inventory())
    assert probes == ["active"]  # Four ref projections before, one probe now.
    assert [session.external_session_id for session in inventory] == [
        "active",
        "both",
        "archived",
    ]
    assert [session.source_state.availability for session in inventory] == [
        "available",
        "archived",
        "archived",
    ]
    assert all(
        "timeline-sync" not in call.args[0]
        for call in host.sync_state_read.await_args_list
    )
