from __future__ import annotations

from connector.runtime_protocol import RuntimeProvider
from connector.runtimes.acp.profiles.antigravity.definition import ANTIGRAVITY
from connector.runtimes.acp.profiles.raccoon.definition import RACCOON
from connector.runtimes.acp.provider import AcpAgentProvider
from connector.runtimes.codex.provider import CodexProvider
from connector.runtimes.dsh.provider import DshProvider


def default_runtime_providers() -> tuple[RuntimeProvider, ...]:
    return (
        CodexProvider(),
        DshProvider(),
        AcpAgentProvider(ANTIGRAVITY),
        AcpAgentProvider(RACCOON),
    )
