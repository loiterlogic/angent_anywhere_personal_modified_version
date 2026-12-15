"""The sub-agent link has to reach the Server for native and already bound rows.

A sub-agent conversation is listed inside its parent only when its
``session.meta.upsert`` carries ``metadata.subagent`` and ``metadata.parentSession``.
Events-mode ACP runtimes publish native rows themselves, so the link must survive
that path, and a row that was bound before the desktop reported a parent has to
catch up exactly once.
"""

import asyncio
import sys
from types import SimpleNamespace

from connector.runtimes.acp.application.sessions import SessionService
from connector.runtimes.acp.domain.definitions import AgentProfile, LaunchDefinition
from connector.runtimes.acp.infrastructure.acp.client import AgentClient
from connector.runtimes.acp.infrastructure.persistence import Store
from connector.runtimes.acp.infrastructure.projection import Projection
from connector.runtimes.acp.runtime import AcpRuntime


class _InventoryClient:
    def __init__(self, page):
        self.capabilities = {"sessionCapabilities": {"list": {}}}
        self.page = page

    async def list_sessions(self, cursor=None):
        return self.page

    async def extension(self, method, params):
        assert method == "aa/read_history"
        return {"updates": []}


class _Projection:
    def __init__(self):
        self.items = {}

    def apply(self, update):
        pass

    def finish(self):
        pass


async def _flush():
    return None


class _App:
    runtime_type = "antigravity-desktop"

    def __init__(self, tmp_path, page):
        self.store = Store(tmp_path / "state.sqlite")
        self.service = SessionService(
            self.store,
            AgentProfile("antigravity_desktop", "Antigravity"),
            LaunchDefinition(sys.executable, ("-c", "pass"), "fixture"),
            AgentClient,
            Projection,
            tmp_path,
        )
        self.client = _InventoryClient(page)
        self.emitted = []
        self.launch_for_preparation = None

    async def inventory_client(self):
        return self.client

    def meta(self, session_id):
        return self.service.meta(session_id)

    def projection_factory(self, session_id, scope_id):
        return _Projection()

    def _emit(self, method, params):
        self.emitted.append((method, params))


def _binding(agent_session_id: str) -> dict:
    """A stored binding as an older Connector wrote it: no parent link yet."""
    return {
        "session_id": "bound-1",
        "profile_id": "antigravity_desktop",
        "release_id": "fixture",
        "workspace": {"registered_path": "/repo"},
        "owner_generation": "o",
        "connection_generation": "c",
        "agent_session_id": agent_session_id,
        "attachment": "attached",
        "foreground": "idle",
        "revision": 1,
    }


def _runtime(app):
    runtime = AcpRuntime.__new__(AcpRuntime)
    runtime.app = app
    runtime.config = SimpleNamespace(runtime="antigravity-desktop", runtime_id="rt-1")
    runtime.profile = SimpleNamespace(native_inventory=True)
    runtime.sync = SimpleNamespace(flush=_flush)
    runtime._native_digests = {}
    runtime._inventory_task = None
    return runtime


def _upserts(app):
    return [params for method, params in app.emitted if method == "session.meta.upsert"]


def test_native_subagent_row_is_published_with_its_parent_link(tmp_path) -> None:
    async def scenario():
        page = {"sessions": [{
            "sessionId": "native-child",
            "cwd": "/repo",
            "title": "child",
            "_meta": {"aa": {"parentSessionId": "native-parent"}},
        }]}
        app = _App(tmp_path, page)
        await _runtime(app)._publish_native_inventory()

        upserts = _upserts(app)
        assert len(upserts) == 1
        assert upserts[0]["externalSessionId"] == "native-child"
        assert upserts[0]["metadata"]["subagent"] is True
        assert upserts[0]["metadata"]["parentSession"] == "native-parent"

    asyncio.run(scenario())


def test_bound_row_reports_a_new_parent_link_once(tmp_path) -> None:
    async def scenario():
        page = {"sessions": [
            {"sessionId": "bound-native", "_meta": {"aa": {"parentSessionId": "native-parent"}}},
            {"sessionId": "plain-native"},
        ]}
        app = _App(tmp_path, page)
        app.store.put("binding", "bound-1", _binding("bound-native"))
        runtime = _runtime(app)

        rows = await runtime.list_sessions()

        # The first scan stores the link and republishes the canonical bound row.
        assert app.store.require("binding", "bound-1")["parent_session_id"] == "native-parent"
        upserts = _upserts(app)
        assert len(upserts) == 1
        assert upserts[0]["sessionId"] == "bound-1"
        assert upserts[0]["metadata"]["subagent"] is True
        assert upserts[0]["metadata"]["parentSession"] == "native-parent"
        # A row without a parent link stays an ordinary conversation.
        assert len(rows) == 2
        assert all("subagent" not in row.metadata for row in rows if row.external_session_id == "plain-native")

        # A later scan sees the stored link and stays silent.
        await runtime.list_sessions()
        assert len(_upserts(app)) == 1

    asyncio.run(scenario())
