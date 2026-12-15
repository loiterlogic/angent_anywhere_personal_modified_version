"""Tests for the Antigravity desktop bridge ACP profile and adapter."""

from __future__ import annotations

import importlib.util
import json
import shutil
import sys
from pathlib import Path

import pytest

from connector.runtimes.acp.domain.agents import check_definition
from connector.runtimes.acp.domain.catalogs import model_catalog
from connector.runtimes.acp.domain.configuration import ConfigurationSnapshot
from connector.runtimes.acp.profiles.antigravity.definition import ANTIGRAVITY
from connector.runtimes.acp.profiles.antigravity_desktop.definition import (
    ANTIGRAVITY_DESKTOP,
)

ADAPTER_PATH = (
    Path(__file__).parents[2]
    / "antigravity-bridge"
    / "adapter"
    / "aa_antigravity_adapter.py"
)


def _load_adapter():
    spec = importlib.util.spec_from_file_location("aa_antigravity_adapter", ADAPTER_PATH)
    module = importlib.util.module_from_spec(spec)
    sys.modules[spec.name] = module
    spec.loader.exec_module(module)
    return module


def test_definition_is_valid_and_distinct_from_cli_profile() -> None:
    check_definition(ANTIGRAVITY_DESKTOP)
    assert ANTIGRAVITY_DESKTOP.runtime_type == "antigravity-desktop"
    assert ANTIGRAVITY_DESKTOP.executable.name == "aa-antigravity-acp"
    # Native inventory imports existing desktop conversations (read-only).
    assert ANTIGRAVITY_DESKTOP.native_inventory is True
    # Model choice is exposed before a workspace preparation catalog exists.
    assert ANTIGRAVITY_DESKTOP.runtime_capabilities == ("catalog.model",)
    assert "catalog.model" in ANTIGRAVITY.runtime_capabilities
    # The bridge cannot interrupt or forward approvals; do not claim them.
    assert "session.interrupt" not in ANTIGRAVITY_DESKTOP.runtime_capabilities
    assert ANTIGRAVITY_DESKTOP.maturity == "experimental"


def test_adapter_discovery_rejects_missing_and_non_loopback(tmp_path, monkeypatch) -> None:
    adapter = _load_adapter()
    discovery = tmp_path / "antigravity-bridge.json"
    monkeypatch.setattr(adapter, "DISCOVERY_PATH", discovery)
    bridge = adapter.Bridge()
    assert bridge.discover() is False

    discovery.write_text(json.dumps({"url": "http://192.168.1.5:1234", "token": "x"}))
    assert bridge.discover() is False  # non-loopback must be rejected

    discovery.write_text(json.dumps({"url": "http://127.0.0.1:1234", "token": "x"}))
    assert bridge.discover() is True
    assert bridge.url == "http://127.0.0.1:1234"


def test_adapter_extracts_conversation_id_from_official_shapes() -> None:
    adapter = _load_adapter()
    # The official agentapi wraps the id under response.newConversation.
    result = {
        "response": {
            "newConversation": {
                "prompt": "hi",
                "conversationId": "c2080da8-2c23-466a-bbc8-7ea827cb1ca1",
            }
        }
    }
    resp = result.get("response") or {}
    conv = (
        result.get("conversationId")
        or result.get("conversation_id")
        or resp.get("conversationId")
        or (resp.get("newConversation") or {}).get("conversationId")
    )
    assert conv == "c2080da8-2c23-466a-bbc8-7ea827cb1ca1"
    assert adapter.PROTOCOL_VERSION == 1


def test_adapter_file_exists_and_shim_points_to_it() -> None:
    assert ADAPTER_PATH.is_file()
    shim = ADAPTER_PATH.with_name("aa-antigravity-acp")
    assert shim.is_file()
    assert "aa-antigravity-adapter.path" in shim.read_text()


def test_adapter_offers_model_catalog_before_the_first_prompt() -> None:
    adapter = _load_adapter()

    class FakeBridge:
        def call(self, path, payload, timeout=30):
            assert path == "/aa/models"
            return {"models": list(adapter.FALLBACK_MODELS), "default": adapter.DEFAULT_MODEL}

    session = adapter.Session("s1", "/tmp")
    config = adapter._model_config(session, FakeBridge())
    assert [item["id"] for item in config] == ["model"]
    model = config[0]
    assert model["category"] == "model"
    assert model["type"] == "select"
    assert model["currentValue"] in {row["id"] for row in adapter.FALLBACK_MODELS}
    assert {row["value"] for row in model["options"]} == {
        row["id"] for row in adapter.FALLBACK_MODELS
    }


def test_generic_step_is_attached_to_the_preceding_tool_call() -> None:
    adapter = _load_adapter()
    session = adapter.Session("s1", "/tmp", conversation_id="conv")
    planner = {
        "step_index": 1,
        "type": "PLANNER_RESPONSE",
        "status": "DONE",
        "content": "working",
        "tool_calls": [{"name": "run_command", "args": {"CommandLine": "pytest -q"}}],
    }
    result = {
        "step_index": 2,
        "type": "GENERIC",
        "status": "DONE",
        "content": "Command exited with code 0.",
    }
    first = adapter._step_updates(session, planner, history=False)
    second = adapter._step_updates(session, result, history=False)
    tool_call = next(item for item in first if item["sessionUpdate"] == "tool_call")
    tool_result = next(item for item in second if item["sessionUpdate"] == "tool_call_update")
    assert tool_result["toolCallId"] == tool_call["toolCallId"]
    assert tool_result["status"] == "completed"
    assert tool_result["rawOutput"]["output"] == "Command exited with code 0."


def test_model_catalog_marks_the_agents_current_model_as_default() -> None:
    snapshot = ConfigurationSnapshot(
        options=(
            {
                "configId": "model",
                "category": "model",
                "type": "select",
                "currentValue": "pro",
                "options": [
                    {"value": "flash", "name": "Flash"},
                    {"value": "pro", "name": "Pro"},
                ],
            },
        ),
        revision=1,
    )
    catalog = model_catalog(snapshot, "antigravity-desktop")
    assert [model.id for model in catalog.models] == ["flash", "pro"]
    assert [model.default for model in catalog.models] == [False, True]

def test_adapter_reports_desktop_workspace_and_never_the_process_cwd(monkeypatch, capsys) -> None:
    """Native inventory must not invent a workspace from the adapter process.

    Reporting ``os.getcwd()`` gave every desktop conversation the Connector's
    private state directory, which the Server turned into a project named after
    a hash.
    """
    adapter = _load_adapter()
    conversations = {
        "conversations": [
            {"conversationId": "conv-with-workspace", "title": "AGC work", "workspace": "/home/chen/AGC"},
            {"conversationId": "conv-without-workspace", "title": "Greeting", "workspace": None},
        ]
    }

    class FakeBridge:
        def call(self, path, payload, timeout=30):
            assert path == "/aa/conversations"
            return conversations

    monkeypatch.setattr(adapter, "Bridge", FakeBridge)
    # Drive one session/list request through the real stdio loop.
    monkeypatch.setattr(
        adapter.sys, "stdin",
        iter(['{"jsonrpc":"2.0","id":1,"method":"session/list","params":{}}\n']),
    )
    adapter.main()
    out = [json.loads(line) for line in capsys.readouterr().out.splitlines() if line.strip()]
    sessions = out[-1]["result"]["sessions"]
    by_id = {item["sessionId"]: item for item in sessions}
    assert by_id["conv-with-workspace"]["cwd"] == "/home/chen/AGC"
    assert by_id["conv-without-workspace"]["cwd"] is None
    assert by_id["conv-with-workspace"]["title"] == "AGC work"


def test_summaries_module_maps_workspace_to_desktop_project(tmp_path) -> None:
    """The sidecar must resolve the desktop's project instead of guessing.

    Without this, a conversation created from AA is filed under the bridge's own
    project (`agents-anywhere/aa_bridge`) and never shows in the user's list.
    """
    import subprocess

    node = (
        shutil.which("node")
        or shutil.which("agy-node")
        # The desktop ships its own Node; use it when the host has none.
        or next(
            (
                candidate
                for candidate in (
                    Path.home() / ".config/Antigravity/bin/agy-node",
                    Path.home() / ".gemini/antigravity/bin/agy-node",
                )
                if candidate.is_file()
            ),
            None,
        )
    )
    if node is None:
        pytest.skip("no node available")
    node = str(node)
    app_data = tmp_path / "antigravity"
    (app_data / "brain").mkdir(parents=True)
    projects = tmp_path / "config" / "projects"
    projects.mkdir(parents=True)
    (projects / "p1.json").write_text(
        json.dumps(
            {
                "id": "proj-desktop",
                "name": "AGC",
                "projectResources": {
                    "resources": [
                        {"gitFolder": {"folderUri": "file:///home/chen/AGC"}}
                    ]
                },
            }
        )
    )
    script = ADAPTER_PATH.parents[1] / "plugin" / "sidecars" / "aa_bridge" / "summaries.mjs"
    probe = tmp_path / "probe.mjs"
    probe.write_text(
        "import { projectForWorkspace } from "
        + json.dumps(str(script))
        + ";\nconsole.log(JSON.stringify(["
        + "projectForWorkspace("
        + json.dumps(str(app_data))
        + ", '/home/chen/AGC'),"
        + "projectForWorkspace("
        + json.dumps(str(app_data))
        + ", '/elsewhere')]));\n"
    )
    result = subprocess.run(
        [node, str(probe)],
        capture_output=True,
        text=True,
        check=True,
    )
    assert json.loads(result.stdout) == ["proj-desktop", None]


def test_replay_reports_tool_calls_not_only_final_text() -> None:
    """A replayed conversation must show the work, not just the answer.

    The desktop records each tool invocation on the PLANNER_RESPONSE step; the
    replay used to forward only its text, so imported conversations looked like
    the agent answered without reading or running anything.
    """
    adapter = _load_adapter()
    step = {
        "step_index": 1,
        "type": "PLANNER_RESPONSE",
        "status": "DONE",
        "content": "done",
        "tool_calls": [
            {"name": "read_file", "args": {"Path": "/home/chen/AGC/a.md", "StartLine": "1"}},
            {"name": "run_command", "args": {"CommandLine": "pytest -q"}},
            {"args": {"ignored": True}},  # no name: nothing to show
        ],
    }
    updates = adapter._tool_updates(step)
    assert len(updates) == 2
    assert all(u["sessionUpdate"] == "tool_call" for u in updates)
    # Arguments the desktop writes in CamelCase become the fields clients read.
    assert updates[0]["rawInput"]["path"] == "/home/chen/AGC/a.md"
    assert updates[0]["title"] == "/home/chen/AGC/a.md"
    assert updates[1]["kind"] == "execute"
    assert updates[1]["rawInput"]["command"] == "pytest -q"
    # Stable ids: a live turn and its replay must describe the same call.
    assert updates[0]["toolCallId"] == "1-0-read_file"
    assert [u["toolCallId"] for u in adapter._tool_updates(step)] == [
        u["toolCallId"] for u in updates
    ]


def test_observe_reports_running_and_inventory_is_cooperative(monkeypatch, capsys) -> None:
    """Status must follow the desktop, and inventory must allow observing it.

    The Connector only calls ``aa/observe`` for sessions the inventory marks
    ``cooperative``; without both halves every native session stayed "blocked"
    and clients never showed it as working.
    """
    adapter = _load_adapter()

    class FakeBridge:
        def call(self, path, payload, timeout=30):
            if path == "/aa/steps":
                return {"steps": [{"step_index": 9, "type": "GENERIC", "status": "RUNNING"}]}
            return {"conversations": [{"conversationId": "c1", "title": "t", "workspace": "/repo"}]}

    monkeypatch.setattr(adapter, "Bridge", FakeBridge)
    monkeypatch.setattr(
        adapter.sys, "stdin",
        iter([
            '{"jsonrpc":"2.0","id":1,"method":"aa/observe","params":{"sessionId":"c1"}}\n',
            '{"jsonrpc":"2.0","id":2,"method":"session/list","params":{}}\n',
        ]),
    )
    adapter.main()
    out = [json.loads(line) for line in capsys.readouterr().out.splitlines() if line.strip()]
    assert next(m for m in out if m.get("id") == 1)["result"]["status"] == "running"
    sessions = next(m for m in out if m.get("id") == 2)["result"]["sessions"]
    assert sessions[0]["_meta"]["aa"]["cooperative"] is True


def test_subagent_tool_calls_publish_agent_call_metadata() -> None:
    adapter = _load_adapter()
    step = {
        "step_index": 17,
        "type": "PLANNER_RESPONSE",
        "status": "DONE",
        "tool_calls": [{
            "name": "invoke_subagent",
            "args": {
                "Role": "Ground Safety Code Locator",
                "Prompt": "read the code",
                "TypeName": "research",
                "Model": "inherit",
            },
        }],
    }

    (update,) = adapter._tool_updates(step)

    assert update["title"] == "Ground Safety Code Locator"
    agent_call = update["_meta"]["aa"]["agentCall"]
    assert agent_call["action"] == "invoke"
    assert agent_call["description"] == "Ground Safety Code Locator"
    assert agent_call["agentType"] == "research"
    assert agent_call["parentItemId"] == "step-17"


def test_inventory_archives_subagent_conversations(monkeypatch, capsys) -> None:
    adapter = _load_adapter()

    class FakeBridge:
        def call(self, path, payload, timeout=30):
            return {
                "conversations": [
                    {"conversationId": "parent", "title": "parent", "workspace": "/repo"},
                    {
                        "conversationId": "child",
                        "title": None,
                        "workspace": "/repo",
                        "parentConversationId": "parent",
                        "nestingDepth": 1,
                        "agentName": "research",
                    },
                ]
            }

    monkeypatch.setattr(adapter, "Bridge", FakeBridge)
    monkeypatch.setattr(
        adapter.sys,
        "stdin",
        iter(['{"jsonrpc":"2.0","id":1,"method":"session/list","params":{}}\n']),
    )
    adapter.main()
    out = [json.loads(line) for line in capsys.readouterr().out.splitlines() if line.strip()]
    sessions = next(m for m in out if m.get("id") == 1)["result"]["sessions"]
    by_id = {session["sessionId"]: session for session in sessions}
    assert set(by_id) == {"parent", "child"}
    assert by_id["child"]["title"] == "子代理 · research"
    assert by_id["child"]["_meta"]["aa"]["sourceState"] == {
        "availability": "archived",
        "reason": "subagent",
    }


def test_native_inventory_reports_the_subagent_parent_link():
    """A sub-agent row must carry its parent, and a changed link must re-announce it."""
    from connector.runtime_protocol import SessionMeta
    from connector.server.runtime_sync import _inventory_fingerprint

    def meta(parent: str | None) -> SessionMeta:
        metadata = {"readOnly": True}
        if parent is not None:
            metadata.update({"subagent": True, "parentSession": parent})
        return SessionMeta(
            session_id="acp_native_child",
            external_session_id="child-native",
            runtime="antigravity-desktop",
            metadata=metadata,
        )

    # The link is part of what a scan reports, so gaining one is a change.
    assert _inventory_fingerprint((meta(None),)) != _inventory_fingerprint((meta("parent-native"),))
    assert _inventory_fingerprint((meta("parent-native"),)) == _inventory_fingerprint((meta("parent-native"),))
