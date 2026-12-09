"""Antigravity *desktop* through the official sidecar bridge — no agy CLI.

Distinct from the ``antigravity`` profile (which drives the installed `agy`
CLI over its native ACP entry point). This profile talks to the running
Antigravity desktop app via the Agents Anywhere Bridge sidecar plugin; all
tasks execute in the unmodified official runtime (ToS 2026-12-01 compliant:
no OAuth extraction, no model proxying).
"""

from ...domain.agents import AcpAgentDefinition, Executable

ANTIGRAVITY_DESKTOP = AcpAgentDefinition(
    runtime_type="antigravity-desktop",
    display_name="Antigravity Desktop (Bridge)",
    description=(
        "Drive the running Antigravity desktop app from Agents Anywhere via "
        "the official plugin bridge. Requires the Agents Anywhere Bridge "
        "plugin enabled in Antigravity; no agy CLI needed."
    ),
    executable=Executable(
        "aa-antigravity-acp",
        candidates=(
            "~/.agents-anywhere/bin/aa-antigravity-acp",
            "%LOCALAPPDATA%/agents-anywhere/bin/aa-antigravity-acp",
        ),
    ),
    arguments=(),
    check=("--check",),
    version=("--version",),
    native_inventory=True,
    maturity="experimental",
    # The bridge cannot interrupt turns or forward approvals yet; report only
    # what it can actually do (capability-driven clients hide the rest).
    # Model choice is offered for a new conversation and carried by the
    # adapter's session/new configOptions.
    runtime_capabilities=("catalog.model",),
)