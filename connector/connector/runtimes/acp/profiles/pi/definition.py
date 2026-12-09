"""Pi's definition: OpenMA's published ACP executable bound to a Pi SDK."""

from __future__ import annotations

import asyncio
import hashlib
import json
import os
from dataclasses import dataclass
from pathlib import Path

from ...domain.agents import AcpAgentDefinition, ConfigSchema
from ...domain.definitions import AcpError, LaunchDefinition
from ...infrastructure.npm import (
    install_npm_runtime,
    node_environment,
    node_launch_arguments,
)
from .adapter import prepare_adapter
from .dialect import GUARD, PiDialect
from .environment import DEPENDENCIES, bundled_runtime, npm_root
from .installation import (
    PiInstallation,
    agent_directory,
    history_directories,
    installation_identity,
    probe_sdk,
    resolve_local,
)
from .settings import private_json

CONFIG_SCHEMA = ConfigSchema(
    schema={
        "type": "object",
        "additionalProperties": False,
        "properties": {
            "cliPath": {
                "type": "string",
                "title": "本机 pi 路径（可选）",
                "maxLength": 4096,
            },
            "agentDir": {
                "type": "string",
                "title": "Pi 配置目录（可选）",
                "maxLength": 4096,
            },
            "historyDirs": {
                "type": "array",
                "title": "额外历史目录",
                "maxItems": 32,
                "items": {"type": "string", "minLength": 1, "maxLength": 4096},
            },
        },
    },
    ui_schema={
        "order": [
            "cliPath",
            "agentDir",
            "historyDirs",
        ],
    },
    defaults={"historyDirs": []},
)


def source_changed(previous: dict | None, current: dict) -> bool:
    """Pi, Node and adapter upgrades are re-checked on every launch.

    Only a different mode or native configuration directory makes this a
    different source.
    """
    if not previous:
        return False
    return previous.get("mode") != current["mode"] or previous.get("agentDir") != current["agentDir"]


def normalize_config(values, normalized: dict) -> dict:
    return normalized


@dataclass(frozen=True)
class PiLayout:
    managed: bool
    settings_root: Path
    agent_dir: Path
    permission_file: Path


def layout(context) -> PiLayout:
    values = context.config.values
    settings_root = context.root
    agent_dir = agent_directory(dict(values))
    permission_file = context.root / "aa-permissions.json"
    return PiLayout(False, settings_root, agent_dir, permission_file)


def dialect(context) -> PiDialect:
    paths = layout(context)
    return PiDialect(agent_dir=paths.agent_dir, permission_file=paths.permission_file)


def prepare_launch(context):
    config, host, root = context.config, context.host, context.root
    paths = layout(context)
    agent_dir = paths.agent_dir

    async def launch() -> LaunchDefinition:
        installation = await asyncio.to_thread(resolve_local, dict(config.values))
        if installation:
            # Reject an unusable local SDK before downloading the adapter.
            await asyncio.to_thread(probe_sdk, installation)
        node, entry = await asyncio.to_thread(
            install_npm_runtime,
            npm_root(host.runtime_kv.path.parent / "npm-runtimes"),
            DEPENDENCIES,
            "@openma/pi-acp/dist/bin.js",
            bundle=bundled_runtime(),
        )
        provenance = await asyncio.to_thread(installation_identity, installation)
        adapter_version = json.loads(
            (entry.parent.parent / "package.json").read_text(encoding="utf-8")
        )["version"]
        adapter_dependencies = await asyncio.to_thread(
            installation_identity,
            PiInstallation(entry, node, entry.parent.parent, adapter_version),
        )
        patched, adapter = await asyncio.to_thread(
            prepare_adapter,
            entry,
            installation.sdk,
            host.runtime_kv.path.parent / "pi-adapters",
        )
        identity = {
            "installation": provenance,
            "adapter": adapter,
            "adapterDependencies": adapter_dependencies,
            "guardSha256": hashlib.sha256(GUARD.read_bytes()).hexdigest(),
            "agentDir": str(agent_dir),
            "mode": "local",
        }
        previous = root / "execution-source.json"
        old_identity = (
            json.loads(previous.read_text(encoding="utf-8")) if previous.exists() else None
        )
        if source_changed(old_identity, identity):
            raise AcpError(
                "pi_execution_source_changed",
                "此 Pi 实例的运行模式或配置目录已变化；请恢复原配置，或新建 Pi 实例。",
            )
        private_json(previous, identity)
        env = [
            ("PI_CODING_AGENT_DIR", str(agent_dir)),
            ("AA_PI_PERMISSIONS_FILE", str(paths.permission_file)),
            ("AA_PI_PLANNING_DIR", str(paths.permission_file.with_suffix(".planning"))),
            ("AA_PI_GUARD_DIGEST", "sha256:" + identity["guardSha256"]),
            ("AA_PI_GUARD", str(GUARD)),
        ]
        electron = node_environment(installation.node)
        if electron:
            # Desktop's Electron runs as Node only for this process; its
            # directory holds no `node` for the agent's own commands.
            env.extend(electron.items())
        else:
            env.append(("PATH", str(installation.node.parent) + os.pathsep + os.environ.get("PATH", "")))
        args = [*node_launch_arguments(installation.node), str(patched), "--agent-dir", str(agent_dir), "--quiet-startup", "--no-delegation"]
        return LaunchDefinition(
            str(installation.node),
            tuple(args),
            "openma-pi-acp-" + adapter["version"],
            environment=tuple(env),
        )

    return launch


def runtime(context, client_factory):
    """Pi installs in the background; local Pi adds native history browsing and handoff."""
    from .native_runtime import NativePiRuntime

    paths = layout(context)
    launch = prepare_launch(context)
    return NativePiRuntime(
        context.config,
        context.host,
        context.definition.profile,
        LaunchDefinition(str(context.root / ".pending-node"), (), "openma-pi-acp"),
        prepare_launch=launch,
        client_factory=client_factory,
        history_roots=history_directories(dict(context.config.values), paths.agent_dir),
    )


PI = AcpAgentDefinition(
    runtime_type="pi",
    display_name="Pi",
    config_schema=CONFIG_SCHEMA,
    normalize_config=normalize_config,
    permission_options=(
        ("ask", "写入与命令审批"),
        ("ask_all", "全部工具审批"),
        ("readonly", "只读"),
    ),
    # The dialect verifies AA's permission extension before exposing a writable session.
    required_guarantees=frozenset({"managed_tool_permissions"}),
    metadata={
        "managedInstallation": True,
        "localInstallation": True,
        "nativeHistory": True,
        "package": "@openma/pi-acp",
    },
    maturity="beta",
    planning=("session.planning", "session.plan_document", "session.plan_review"),
    dialect=dialect,
    prepare_launch=prepare_launch,
    runtime=runtime,
)
