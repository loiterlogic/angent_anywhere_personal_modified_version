"""SenseTime Raccoon (商汤小浣熊) desktop runtime through its bundled ACP entry.

The desktop app ships a self-contained stdio ACP server at
``resources/box-agent-runtime/bin/box-agent-acp`` and spawns it with exactly
these environment variables, so AA drives the same unmodified official binary
the desktop itself drives. The app does not need to be running: the runtime
reads its own login state from ``BOX_AGENT_HOME/config`` and calls its own
service, so AA never sees a credential and never proxies a model API.

Deliberately no ``check`` or ``version`` argument: the binary rejects every
command-line argument (``Unsupported ACP runtime argument``) and only speaks
ACP over stdin, so a probe would always fail. Availability is proven by the
ACP handshake itself.
"""

import os

from ...domain.agents import AcpAgentDefinition, Executable, PathSetting
from .dialect import RaccoonDialect

# The desktop writes its agent state to ``~/.config/office-raccoon/agent`` on
# Linux; the runtime derives ``config/config.yaml`` from this directory.
DEFAULT_HOME = "~/.config/office-raccoon/agent"


def _normalize(values, normalized):
    """Fill the agent directory when the instance configuration leaves it empty.

    ``launch_environment`` only exports settings that carry a value, so the
    default has to become an explicit path here.
    """
    if not normalized.get("raccoonHome"):
        normalized["raccoonHome"] = os.path.expanduser(DEFAULT_HOME)
    return normalized


RACCOON = AcpAgentDefinition(
    runtime_type="raccoon",
    display_name="商汤小浣熊",
    description=(
        "Drive the installed SenseTime Raccoon desktop runtime over its own ACP "
        "entry point. No sign-in inside Agents Anywhere: the runtime reuses the "
        "login state the desktop app already stored."
    ),
    executable=Executable(
        "box-agent-acp",
        candidates=(
            "/opt/商汤小浣熊/resources/box-agent-runtime/bin/box-agent-acp",
            "~/.raccoon/resources/box-agent-runtime/bin/box-agent-acp",
        ),
    ),
    arguments=(),
    # The runtime keeps its own state (sessions, skills, MCP config) under this
    # directory and reads its login token from ``config/auth.json`` inside it.
    settings=(
        PathSetting("raccoonHome", "小浣熊 Agent 目录（可选）", "BOX_AGENT_HOME"),
    ),
    native_inventory=False,
    maturity="experimental",
    # The runtime publishes model choice through session/new only; it cannot be
    # interrupted mid-turn and forwards no approvals, so clients hide those.
    # ``catalog.model`` makes the new-session model row reachable: the catalog
    # itself is the model list frozen in the desktop's profile registry.
    runtime_capabilities=("runtime.attachment", "catalog.model"),
    metadata={"localInstallation": True, "nativeHistory": False},
    normalize_config=_normalize,
    dialect=lambda context: RaccoonDialect(
        context.config.values.get("raccoonHome") or DEFAULT_HOME
    ),
)
