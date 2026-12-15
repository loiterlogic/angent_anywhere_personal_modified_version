"""Raccoon binds its model at session/new; AA exposes that as a creation choice."""

import asyncio
import json
import sys
from typing import ClassVar

import pytest

from connector.runtimes.acp.application.sessions import SessionService
from connector.runtimes.acp.domain.catalogs import decode_selection, model_catalog, selection_id
from connector.runtimes.acp.domain.configuration import ConfigurationSnapshot
from connector.runtimes.acp.domain.definitions import (
    AcpError,
    AgentProfile,
    LaunchDefinition,
)
from connector.runtimes.acp.infrastructure.acp.client import AgentClient
from connector.runtimes.acp.infrastructure.persistence import Store
from connector.runtimes.acp.infrastructure.projection import Projection
from connector.runtimes.acp.profiles.raccoon.definition import RACCOON
from connector.runtimes.acp.profiles.raccoon.dialect import RaccoonDialect

DEFAULT_MODEL = "sn-default"


def profile_registry(
    home,
    models=("sn-default", "sn-second"),
    *,
    default=DEFAULT_MODEL,
    revision="profile-revision",
    created="2026-12-10T00:00:00.000Z",
    thinking=None,
):
    config = home / "config"
    config.mkdir(parents=True, exist_ok=True)
    registry = {
        "version": 1,
        "profiles": {
            revision: {
                "profileId": "hosted:fixture",
                "defaultModel": default,
                "contextWindow": 1_000_000,
                "maxTokens": 100_000,
                "createdAt": created,
                "raccoonThinkingModels": thinking
                if thinking is not None
                else {model: {"managed": True} for model in models},
            }
        },
    }
    (config / "model-profiles.json").write_text(json.dumps(registry))
    return home


def client(dialect=None):
    async def on_update(*_values):
        return None

    async def on_interaction(*_values):
        return {"action": "accept", "optionId": "allow"}

    return AgentClient(on_update, on_interaction, dialect=dialect)


class RecordingConnection:
    def __init__(self):
        self.opened = []
        self.closed = []

    async def new_session(self, **values):
        self.opened.append(values)
        return {"sessionId": f"acp-{len(self.opened)}", "configOptions": []}

    async def close_session(self, session_id):
        self.closed.append(session_id)


def catalog_options(dialect, session_id="prep"):
    options = dialect.adapt_configuration(session_id, [])
    return model_catalog(ConfigurationSnapshot(tuple(options), 1), "raccoon")


def test_runtime_advertises_the_model_catalog_capability():
    assert "catalog.model" in RACCOON.profile.runtime_capabilities


def test_catalog_is_the_model_list_frozen_by_the_desktop(tmp_path):
    home = profile_registry(tmp_path)
    agent = client(RaccoonDialect(home))
    catalog = catalog_options(agent.dialect)
    assert [model.id for model in catalog.models] == ["sn-default", "sn-second"]
    assert [model.title for model in catalog.models] == ["sn-default", "sn-second"]
    assert [model.default for model in catalog.models] == [True, False]
    assert [model.selection_id for model in catalog.models] == ["sn-default", "sn-second"]


def test_the_runtimes_own_configured_model_leads_the_catalog(tmp_path):
    home = profile_registry(tmp_path)
    (home / "config" / "config.yaml").write_text('model: "sn-second"\n')
    agent = client(RaccoonDialect(home))
    assert agent.dialect.default_model == "sn-second"
    catalog = catalog_options(agent.dialect)
    assert catalog.models[0].id == "sn-second"
    assert catalog.models[0].default is True




def test_catalog_publishes_each_models_own_thinking_levels(tmp_path):
    thinking = {
        "sn-default": {
            "managed": True,
            "display_levels": [
                {"value": "level_1", "label": "Minimal"},
                {"value": "level_3", "label": "Medium"},
            ],
            "default_level": "level_3",
            "can_disable": True,
        },
        "sn-second": {
            "managed": True,
            "display_levels": [{"value": "level_1", "label": "Minimal"}],
            "default_level": "level_1",
            "can_disable": False,
        },
    }
    catalog = catalog_options(client(RaccoonDialect(profile_registry(tmp_path, thinking=thinking))).dialect)
    first, second = catalog.models
    assert [item.id for item in first.reasoning_items] == ["level_1", "level_3", "off"]
    assert [item.default for item in first.reasoning_items] == [False, True, False]
    assert decode_selection(first.reasoning_items[1].selection_id) == {
        "model": "sn-default",
        "effort": "level_3",
    }
    assert [item.id for item in second.reasoning_items] == ["level_1"]
    assert second.reasoning_items[0].default is True


def test_creation_selection_carries_the_thinking_level_to_prompts(tmp_path):
    thinking = {
        "sn-default": {
            "managed": True,
            "display_levels": [
                {"value": "level_1", "label": "Minimal"},
                {"value": "level_3", "label": "Medium"},
            ],
            "default_level": "level_3",
            "can_disable": False,
        }
    }
    home = profile_registry(tmp_path, thinking=thinking)

    async def scenario():
        dialect = RaccoonDialect(home)
        dialect.adapt_configuration("prep", [])
        assert dialect.prompt_metadata("prep") == {"raccoon_thinking_level": "level_3"}
        replacement = await dialect.activate_creation(
            None, "prep", "/work", {"selections": {"model": selection_id("sn-default", "level_1")}}
        )
        assert replacement is None
        assert dialect.prompt_metadata("prep") == {"raccoon_thinking_level": "level_1"}

    asyncio.run(scenario())


def test_missing_registry_publishes_no_model_row(tmp_path):
    agent = client(RaccoonDialect(tmp_path))
    assert catalog_options(agent.dialect).models == ()


def test_creation_selection_opens_the_session_with_its_binding(tmp_path):
    home = profile_registry(tmp_path)

    async def scenario():
        agent = client(RaccoonDialect(home))
        agent.capabilities = {"sessionCapabilities": {"close": {}}}
        agent.connection = RecordingConnection()
        replacement = await agent.dialect.activate_creation(
            agent, "prepared", "/work", {"selections": {"model": "sn-second"}}
        )
        assert replacement == "acp-1"
        assert agent.connection.closed == ["prepared"]
        binding = agent.connection.opened[0]["llm_binding"]
        assert binding["model"] == "sn-second"
        assert binding["profileId"] == "hosted:fixture"
        assert binding["profileRevision"] == "profile-revision"
        assert binding["source"] == "profile" and binding["version"] == 2
        assert binding["routingMode"] == "manual"

    asyncio.run(scenario())


def test_choosing_the_already_bound_model_keeps_the_prepared_session(tmp_path):
    home = profile_registry(tmp_path)

    async def scenario():
        agent = client(RaccoonDialect(home))
        agent.connection = RecordingConnection()
        agent.dialect.session_models["prepared"] = "sn-default"
        assert await agent.dialect.activate_creation(
            agent, "prepared", "/work", {"selections": {"model": "sn-default"}}
        ) is None
        assert agent.connection.opened == []

    asyncio.run(scenario())


def test_a_model_switch_is_refused_instead_of_being_recorded_only(tmp_path):
    home = profile_registry(tmp_path)

    async def scenario():
        agent = client(RaccoonDialect(home))
        dialect = agent.dialect
        dialect.session_models["acp-1"] = "sn-second"
        options = await dialect.configure(agent, "acp-1", "model", "sn-second")
        assert options[0]["currentValue"] == "sn-second"
        with pytest.raises(AcpError) as error:
            await dialect.configure(agent, "acp-1", "model", "sn-default")
        assert error.value.code == "model_locked"

    asyncio.run(scenario())


def test_resume_relearns_the_model_from_the_persisted_configuration(tmp_path):
    dialect = RaccoonDialect(profile_registry(tmp_path))
    dialect.restore_configuration(
        "acp-1", [{"id": "model", "category": "model", "currentValue": "sn-second"}]
    )
    assert dialect.session_models == {"acp-1": "sn-second"}


def test_resume_does_not_overwrite_the_persisted_model_option(tmp_path):
    home = profile_registry(tmp_path)

    async def scenario():
        agent = client(RaccoonDialect(home))
        agent.capabilities = {"sessionCapabilities": {"resume": {}}}

        async def resume_session(**_values):
            return {"sessionId": "acp-1"}

        agent.connection = type(
            "Connection", (), {"resume_session": staticmethod(resume_session)}
        )()
        result = await agent.resume("acp-1", "/work")
        assert "configOptions" not in result

    asyncio.run(scenario())


class InertProcess:
    async def wait(self):
        await asyncio.Event().wait()


class RecordingClient(AgentClient):
    """A preparation/creation client that reuses one in-process fake ACP server."""

    created: ClassVar[list] = []

    def __init__(self, on_update, on_interaction, *, home):
        super().__init__(on_update, on_interaction, dialect=RaccoonDialect(home))
        self.opened = []
        self.closed = []
        self.prompts = []
        RecordingClient.created.append(self)

    async def start(self, launch, root):
        self.capabilities = {"sessionCapabilities": {"close": {}}}
        self.process.process = InertProcess()

    async def open_session(self, cwd, **metadata):
        session_id = f"acp-{len(self.opened) + 1}"
        self.opened.append((session_id, metadata))
        return self.adapt_session(session_id, {"sessionId": session_id, "configOptions": []})

    async def close_session(self, session_id):
        self.closed.append(session_id)

    async def prompt(self, session_id, text, operation_id, blocks=None):
        self.prompts.append((session_id, text))
        return {"stopReason": "end_turn"}


def service(home, tmp_path):
    return SessionService(
        Store(tmp_path / "state.sqlite"),
        AgentProfile("raccoon", "商汤小浣熊"),
        LaunchDefinition(sys.executable, ("-c", "pass"), "fixture"),
        lambda on_update, on_interaction: RecordingClient(
            on_update, on_interaction, home=home
        ),
        Projection,
        tmp_path,
        runtime_type="raccoon",
    )


def test_creation_reopens_the_prepared_session_with_the_chosen_model(tmp_path):
    home = profile_registry(tmp_path)

    async def scenario():
        app = service(home, tmp_path)
        workspace = tmp_path / "workspace"
        workspace.mkdir()
        app.prepare(
            {"preparationId": "prep", "clientPreparationId": "c", "cwd": str(workspace)}
        )
        async with asyncio.timeout(5):
            while app.preparation_view("prep")["phase"] == "opening":
                await asyncio.sleep(0.01)
        view = app.preparation_view("prep")
        assert [model["id"] for model in view["catalog"]["models"]] == [
            "sn-default",
            "sn-second",
        ]
        values = {
            "preparationId": "prep",
            "createOperationId": "op",
            "clientMessageId": "message",
            "sessionId": "platform",
            "expectedRevision": view["revision"],
            "catalogRevision": view["catalogRevision"],
            "selections": {"model": "sn-second"},
            "content": "hello",
        }
        assert app.reserve(
            {
                **values,
                "platformSessionId": "platform",
            }
        )["reserved"] is True
        app.begin(values)
        async with asyncio.timeout(5):
            while app.creation_view("op")["phase"] not in {"accepted", "rejected"}:
                await asyncio.sleep(0.01)
        assert app.creation_view("op")["phase"] == "accepted"
        agent = RecordingClient.created[0]
        assert agent.closed == ["acp-1"]
        assert [session for session, _ in agent.opened] == ["acp-1", "acp-2"]
        assert agent.opened[1][1]["llm_binding"]["model"] == "sn-second"
        assert agent.prompts == [("acp-2", "hello")]
        binding = app.store.require("binding", "platform")
        assert binding["agent_session_id"] == "acp-2"
        snapshot = app.configurations.snapshot("platform")
        assert snapshot.options[0]["currentValue"] == "sn-second"
        assert "sn-second" in {
            item["value"] for item in snapshot.options[0]["options"]
        }
        app.stopping = True
        for task in list(app.tasks):
            task.cancel()

    asyncio.run(scenario())

def test_prompt_carries_the_thinking_level_metadata(tmp_path):
    thinking = {
        "sn-default": {
            "managed": True,
            "display_levels": [{"value": "level_3", "label": "Medium"}],
            "default_level": "level_3",
        }
    }
    agent = client(RaccoonDialect(profile_registry(tmp_path, thinking=thinking)))
    agent.dialect.session_thinking["acp-1"] = "level_3"

    class Connection:
        def __init__(self):
            self.kwargs = {}

        async def prompt(self, **kwargs):
            self.kwargs = kwargs
            return {"stopReason": "end_turn"}

    connection = Connection()
    agent.connection = connection

    asyncio.run(agent.send_prompt("acp-1", "hello", "operation"))

    assert connection.kwargs["aa"] == {"clientMessageId": "operation"}
    assert connection.kwargs["raccoon_thinking_level"] == "level_3"
