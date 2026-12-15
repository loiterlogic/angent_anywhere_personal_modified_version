"""Raccoon's model choice is an immutable session property.

The desktop runtime publishes no ACP configuration options and implements no
``session/set_config_option``. It binds the model only when ``session/new`` is
asked for, through ``_meta.llm_binding``, and the frozen profile that binding
names carries the endpoint and login the runtime already owns. AA therefore
publishes the locally known models as a session-creation catalog, opens the
real session with the chosen binding, and refuses later switches instead of
pretending to change a model that stays fixed for the native session.
"""

from __future__ import annotations

import json
import os
import uuid
from pathlib import Path
from typing import Any

from connector.logging import logger

from ...domain.catalogs import decode_selection
from ...domain.definitions import AcpError
from ...domain.dialect import AcpDialect

MODEL_OPTION_ID = "model"
DEFAULT_HOME = "~/.config/office-raccoon/agent"


def _read_profiles(home: Path) -> list[dict[str, Any]]:
    """Read the profile registry the desktop writes next to its agent state.

    Every profile is a frozen model binding snapshot: it carries the profile
    identity the runtime validates, the endpoint and the models the desktop
    last saw for it. AA never reads a credential from it; only the identity and
    the model names are used.
    """
    path = home / "config" / "model-profiles.json"
    try:
        parsed = json.loads(path.read_text())
    except (OSError, ValueError):
        return []
    profiles = parsed.get("profiles") if isinstance(parsed, dict) else None
    if not isinstance(profiles, dict):
        return []
    rows = []
    for revision, profile in profiles.items():
        if not isinstance(revision, str) or not isinstance(profile, dict):
            continue
        if not isinstance(profile.get("profileId"), str):
            continue
        rows.append({**profile, "profileRevision": revision})
    # Newest first: the desktop freezes a profile whenever its model settings
    # change, so the newest one describes the model it last used.
    rows.sort(key=lambda row: str(row.get("createdAt") or ""), reverse=True)
    return rows


def _configured_model(home: Path) -> str | None:
    """The model the runtime itself binds by default, from its own config.

    The desktop rewrites ``config/config.yaml`` when the user changes model, so
    this is the value a preparation session actually opened with. Only the
    top-level scalar is read; everything else stays the runtime's business.
    """
    path = home / "config" / "config.yaml"
    try:
        text = path.read_text()
    except OSError:
        return None
    for line in text.splitlines():
        if line.startswith("model:"):
            value = line.removeprefix("model:").split(" #", 1)[0].strip().strip("'\"")
            return value or None
    return None


def _models(profile: dict[str, Any] | None, configured: str | None) -> tuple[str, ...]:
    if not profile:
        return (configured,) if configured else ()
    capabilities = profile.get("raccoonThinkingModels")
    discovered = capabilities.keys() if isinstance(capabilities, dict) else ()
    ordered = [configured] if configured else []
    if not ordered and isinstance(profile.get("defaultModel"), str):
        ordered.append(profile["defaultModel"])
    ordered += sorted(model for model in discovered if isinstance(model, str))
    return tuple(dict.fromkeys(model for model in ordered if model))


class RaccoonDialect(AcpDialect):
    def __init__(self, home: str | os.PathLike[str] | None = None):
        self.home = Path(os.path.expanduser(str(home or DEFAULT_HOME)))
        self.profiles: list[dict[str, Any]] = []
        # The profile chosen for a binding is the one the desktop last froze.
        self.profile: dict[str, Any] | None = None
        self.configured_model: str | None = None
        self.refresh()
        # Session id -> model the native session was opened with.
        self.session_models: dict[str, str] = {}
        # Session id -> raccoon_thinking_level for prompts in that session.
        self.session_thinking: dict[str, str] = {}

    def refresh(self) -> None:
        """Republish the registry: the desktop rewrites it whenever it logs in or switches model."""
        self.profiles = _read_profiles(self.home)
        self.profile = self.profiles[0] if self.profiles else None
        self.configured_model = _configured_model(self.home)

    @property
    def models(self) -> tuple[str, ...]:
        return _models(self.profile, self.configured_model)

    @property
    def default_model(self) -> str | None:
        if self.configured_model:
            return self.configured_model
        if not self.profile:
            return None
        configured = self.profile.get("defaultModel")
        return configured if isinstance(configured, str) and configured else None

    def _thinking(self, model: str) -> tuple[tuple[dict[str, str], ...], str | None]:
        """The model's own thinking ladder from the frozen desktop profile.

        ``display_levels`` is already the list the desktop shows for that
        model. ``can_disable`` adds the off switch models that support it; the
        profile's ``default_level`` selects the initial row.
        """
        capabilities = self.profile.get("raccoonThinkingModels") if self.profile else None
        entry = capabilities.get(model) if isinstance(capabilities, dict) else None
        if not isinstance(entry, dict):
            return (), None
        rows: list[dict[str, str]] = []
        levels = entry.get("display_levels")
        if isinstance(levels, list):
            for level in levels:
                if not isinstance(level, dict):
                    continue
                value = level.get("value")
                if isinstance(value, str) and value:
                    rows.append({"value": value, "name": str(level.get("label") or value)})
        if entry.get("can_disable") is True and not any(row["value"] == "off" for row in rows):
            rows.append({"value": "off", "name": "关闭"})
        default = entry.get("default_level")
        if not isinstance(default, str) or not any(row["value"] == default for row in rows):
            default = rows[0]["value"] if rows else None
        return tuple(rows), default

    def default_thinking(self, model: str) -> str | None:
        return self._thinking(model)[1]

    def prompt_metadata(self, session_id: str) -> dict[str, str]:
        level = self.session_thinking.get(session_id)
        return {"raccoon_thinking_level": level} if level else {}

    def adapt_configuration(self, session_id, options):
        """Publish the frozen model list before ``session/new`` returns options.

        Raccoon sends no ``configOptions`` at all, so the model option is the
        one thing AA adds: without it the workspace preparation has no catalog
        and clients never render a model row.
        """
        self.refresh()
        current = self.session_models.get(session_id) or self.default_model
        if current is None:
            return options
        self.session_models[session_id] = current
        if session_id not in self.session_thinking:
            default_thinking = self.default_thinking(current)
            if default_thinking:
                self.session_thinking[session_id] = default_thinking
        return [
            *(
                option
                for option in options
                if option.get("id") != MODEL_OPTION_ID
                and option.get("category") != "model"
            ),
            self._option(current, self.session_thinking.get(session_id)),
        ]

    async def activate_creation(self, client: Any, session_id: str, cwd: str, values: dict) -> str | None:
        """Open the native session with the model the client picked for creation.

        A preparation session is created with the desktop's own configured
        model; a creation-time selection has to reach ``session/new`` instead.
        The ACP process is reused, the superseded session is closed, and the
        new native id replaces it.
        """
        selector = (values.get("selections") or {}).get("model")
        if not isinstance(selector, str) or not selector:
            return None
        decoded = decode_selection(selector)
        requested = decoded.get("model")
        if not isinstance(requested, str) or not requested:
            return None
        effort = decoded.get("effort")
        if not isinstance(effort, str) or not effort:
            effort = self.default_thinking(requested)
        if requested == self.session_models.get(session_id):
            if effort:
                self.session_thinking[session_id] = effort
            return None
        binding = self.binding(requested)
        if binding is None:
            raise AcpError(
                "model_unavailable",
                "本机小浣熊的模型档案不可用，请先在桌面端打开一次并登录。",
            )
        try:
            await client.close_session(session_id)
        except Exception as error:  # noqa: BLE001 -- preparation is consumed either way
            logger.debug(
                "raccoon prepared session close failed session_id={} error={}",
                session_id,
                error,
            )
        result = await client.open_session(cwd, llm_binding=binding)
        self.session_models.pop(session_id, None)
        self.session_thinking.pop(session_id, None)
        self.session_models[result["sessionId"]] = requested
        if effort:
            self.session_thinking[result["sessionId"]] = effort
        return result["sessionId"]

    async def configure(self, client: Any, session_id: str, key: str, value: Any):
        """Accept the creation-time model; refuse changes the runtime cannot make."""
        if key != MODEL_OPTION_ID:
            return None
        current = self.session_models.get(session_id)
        decoded = decode_selection(value)
        requested = decoded.get("model")
        if isinstance(requested, str) and requested and requested == current:
            effort = decoded.get("effort")
            if isinstance(effort, str) and effort:
                self.session_thinking[session_id] = effort
            return [self._option(current, self.session_thinking.get(session_id))]
        raise AcpError(
            "model_locked",
            "小浣熊的模型在新建会话时确定；如需更换模型，请新建会话。",
        )

    def restore_configuration(self, session_id: str, options: list[dict]) -> None:
        for option in options:
            if option.get("category") == "model" and isinstance(option.get("currentValue"), str):
                self.session_models[session_id] = option["currentValue"]
                meta = option.get("_meta") if isinstance(option.get("_meta"), dict) else {}
                aa = meta.get("aa") if isinstance(meta, dict) else {}
                level = aa.get("currentReasoning") if isinstance(aa, dict) else None
                if isinstance(level, str) and level:
                    self.session_thinking[session_id] = level
                return

    def binding(self, model: str) -> dict[str, Any] | None:
        profile = self.profile
        if not profile or not isinstance(profile.get("profileRevision"), str):
            return None
        return {
            "source": "profile",
            "version": 2,
            "bindingId": str(uuid.uuid4()),
            "profileId": profile["profileId"],
            "profileRevision": profile["profileRevision"],
            "routingMode": "manual",
            "model": model,
            **(
                {"contextWindow": profile["contextWindow"]}
                if isinstance(profile.get("contextWindow"), int)
                else {}
            ),
            **(
                {"maxTokens": profile["maxTokens"]}
                if isinstance(profile.get("maxTokens"), int)
                else {}
            ),
        }

    def _option(self, current: str, current_reasoning: str | None = None) -> dict[str, Any]:
        models = tuple(dict.fromkeys((current, *self.models)))
        options = []
        for model in models:
            levels, default = self._thinking(model)
            option: dict[str, Any] = {"value": model, "name": model}
            aa: dict[str, Any] = {}
            if levels:
                aa["reasoning"] = [
                    {
                        "value": level["value"],
                        "name": level["name"],
                        "default": level["value"] == default,
                    }
                    for level in levels
                ]
            if model == current and current_reasoning:
                aa["currentReasoning"] = current_reasoning
            if aa:
                option["_meta"] = {"aa": aa}
            options.append(option)
        return {
            "id": MODEL_OPTION_ID,
            "name": "Model",
            "category": "model",
            "type": "select",
            "currentValue": current,
            "options": options,
        }