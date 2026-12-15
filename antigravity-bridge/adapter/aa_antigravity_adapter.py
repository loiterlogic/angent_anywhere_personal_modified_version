#!/usr/bin/env python3
"""ACP adapter for the Antigravity desktop bridge (Agents Anywhere).

Speaks Agent Client Protocol on stdio so the AA Connector can drive the
*desktop* Antigravity as a runtime — no `agy` CLI involved. All work is
executed by the unmodified Antigravity runtime through the official sidecar
plugin (see antigravity-bridge/plugin). This adapter only:

  * discovers the running sidecar via ~/.agents-anywhere/antigravity-bridge.json
  * sends prompts through the sidecar's loopback HTTP API (official agentapi)
  * tails the official transcript.jsonl for replies, tool calls and results

It never reads OAuth tokens and never calls model APIs (ToS 2026-12-01).
"""

from __future__ import annotations

import hashlib
import json
import os
import re
import sys
import time
import urllib.error
import urllib.request
import uuid
from pathlib import Path

DISCOVERY_PATH = Path(
    os.environ.get("AA_ANTIGRAVITY_DISCOVERY")
    or (Path.home() / ".agents-anywhere" / "antigravity-bridge.json")
)
POLL_SECONDS = 0.5
PROMPT_TIMEOUT_SECONDS = 600
PROTOCOL_VERSION = 1

DEFAULT_MODEL = "gemini-4-neon-high"
FALLBACK_MODELS = (
    {"id": "gemini-4-neon-high", "name": "Gemini 4 Neon · 高", "description": "Gemini 4 Neon, high thinking"},
    {"id": "gemini-4-neon-xhigh", "name": "Gemini 4 Neon · 超高", "description": "Gemini 4 Neon, extra-high thinking"},
    {"id": "gemini-4-carbon-medium", "name": "Gemini 4 Carbon · 中", "description": "Gemini 4 Carbon, medium thinking"},
    {"id": "gemini-4-carbon-high", "name": "Gemini 4 Carbon · 高", "description": "Gemini 4 Carbon, high thinking"},
    {"id": "gemini-4-hydrogen-medium", "name": "Gemini 4 Hydrogen · 中", "description": "Gemini 4 Hydrogen, medium thinking"},
    {"id": "gemini-4-hydrogen-high", "name": "Gemini 4 Hydrogen · 高", "description": "Gemini 4 Hydrogen, high thinking"},
    {"id": "claude-opus-5-5-medium", "name": "Claude Opus 5.5 · 中", "description": "Claude Opus 5.5, medium thinking"},
    {"id": "claude-opus-5-5-high", "name": "Claude Opus 5.5 · 高", "description": "Claude Opus 5.5, high thinking"},
    {"id": "claude-sonnet-5-5-medium", "name": "Claude Sonnet 5.5 · 中", "description": "Claude Sonnet 5.5, medium thinking"},
    {"id": "claude-sonnet-5-5-high", "name": "Claude Sonnet 5.5 · 高", "description": "Claude Sonnet 5.5, high thinking"},
)


def _log(msg: str) -> None:
    print(f"[aa-antigravity-adapter] {msg}", file=sys.stderr, flush=True)


class Bridge:
    def __init__(self) -> None:
        self.url: str | None = None
        self.token: str | None = None

    def discover(self) -> bool:
        try:
            data = json.loads(DISCOVERY_PATH.read_text())
        except (OSError, ValueError):
            return False
        url = data.get("url")
        if not isinstance(url, str) or not url.startswith("http://127.0.0.1:"):
            return False
        self.url = url
        self.token = data.get("token") or ""
        return True

    def call(self, path: str, payload: dict, timeout: float = 30) -> dict:
        if not self.url and not self.discover():
            raise RuntimeError(
                "Antigravity desktop bridge is not running. Open Antigravity "
                "and enable the Agents Anywhere Bridge plugin."
            )
        body = json.dumps(payload).encode()
        req = urllib.request.Request(
            self.url + path, data=body, method="POST",
            headers={
                "content-type": "application/json",
                "x-sidecar-token": self.token or "",
            },
        )
        try:
            with urllib.request.urlopen(req, timeout=timeout) as resp:
                return json.loads(resp.read())
        except urllib.error.HTTPError as exc:
            detail = exc.read().decode(errors="replace")[:300]
            raise RuntimeError(f"bridge error {exc.code}: {detail}") from exc
        except (urllib.error.URLError, OSError) as exc:
            # Stale discovery file: force re-discovery on the next call.
            self.url = None
            raise RuntimeError(f"bridge unreachable: {exc}") from exc


class Session:
    def __init__(self, session_id: str, cwd: str, conversation_id: str | None = None) -> None:
        self.session_id = session_id
        self.cwd = cwd
        self.conversation_id: str | None = conversation_id
        self.model = DEFAULT_MODEL
        self.last_step = -1
        # Transcript steps are append-only in normal turns, but a RUNNING step
        # may be rewritten when it finishes. Revisions keep live updates exact.
        self.seen_revisions: dict[int, str] = {}
        self.emitted_text: dict[int, str] = {}
        self.emitted_thinking: dict[int, str] = {}
        self.emitted_tools: set[str] = set()
        self.pending_tools: list[str] = []


def _step_index(step: dict) -> int:
    value = step.get("step_index", -1)
    if isinstance(value, str):
        value = value.strip()
    try:
        return int(value)
    except (TypeError, ValueError):
        return -1


def _model_rows(bridge: Bridge) -> tuple[list[dict], str]:
    """Model labels come from the sidecar; fall back for an older sidecar."""
    try:
        result = bridge.call("/aa/models", {}, timeout=8)
    except RuntimeError:
        return [dict(item) for item in FALLBACK_MODELS], DEFAULT_MODEL
    rows = [
        {"id": str(item["id"]), "name": str(item.get("name") or item["id"]),
         "description": item.get("description")}
        for item in result.get("models", [])
        if isinstance(item, dict) and isinstance(item.get("id"), str) and item["id"]
    ]
    return (rows or [dict(item) for item in FALLBACK_MODELS],
            str(result.get("default") or DEFAULT_MODEL))


def _model_config(session: Session, bridge: Bridge) -> list[dict]:
    rows, default = _model_rows(bridge)
    ids = {row["id"] for row in rows}
    if session.model in ids:
        current = session.model
    elif default in ids:
        current = default
    else:
        current = rows[0]["id"] if rows else DEFAULT_MODEL
    session.model = current
    return [{
        "id": "model",
        "category": "model",
        "type": "select",
        "name": "Model",
        "description": "Antigravity desktop model for a new conversation",
        "currentValue": current,
        "options": [
            {"value": row["id"], "name": row["name"]}
            for row in rows
        ],
    }]


def _model_from_metadata(value: object) -> str | None:
    """Find a model id in the official metadata shape without guessing keys."""
    if isinstance(value, dict):
        for key in ("model", "modelId", "model_id", "modelName", "model_name"):
            candidate = value.get(key)
            if isinstance(candidate, str) and candidate.strip():
                return candidate.strip()
        for nested in value.values():
            found = _model_from_metadata(nested)
            if found:
                return found
    elif isinstance(value, list):
        for nested in value:
            found = _model_from_metadata(nested)
            if found:
                return found
    return None


def _user_request_text(content: str) -> str:
    """Extract the user's own words from the official USER_INPUT wrapper."""
    match = re.search(r"<USER_REQUEST>\s*(.*?)\s*</USER_REQUEST>", content, re.DOTALL)
    return (match.group(1) if match else content).strip()


def _first_arg(args: dict, *keys: str) -> str | None:
    """First non-empty string argument under any of ``keys``, unquoted.

    The desktop stores arguments as display strings, so values arrive wrapped in
    quotes (`{"Path": "\"/home/chen/AGC/a.md\""}`).
    """
    for key in keys:
        value = args.get(key)
        if isinstance(value, str) and value.strip():
            return value.strip().strip('"') or None
    return None


def _tool_updates(step: dict) -> list[dict]:
    """One ``tool_call`` update per tool the planner invoked.

    The desktop records the call (name + arguments) on the PLANNER_RESPONSE step
    and the result on a following GENERIC step; without these updates a replayed
    conversation shows only the final answer and none of the work.
    """
    updates: list[dict] = []
    step_index = _step_index(step)
    for index, call in enumerate(step.get("tool_calls") or []):
        if not isinstance(call, dict):
            continue
        name = call.get("name")
        if not isinstance(name, str) or not name:
            continue
        raw = call.get("args") if isinstance(call.get("args"), dict) else {}
        update = {
            "sessionUpdate": "tool_call",
            "toolCallId": str(call.get("id") or f"{step_index}-{index}-{name}"),
            "title": name,
            "kind": "other",
            "status": "completed",
            "rawInput": raw,
        }
        if name == "invoke_subagent":
            # Desktop sub-agents are conversations of their own in the official
            # store, but in the parent they are one agent-call entry. Publish
            # the role and the same-step grouping key so the client groups the
            # fan-out instead of rendering raw tool cards or separate chats.
            role = _first_arg(raw, "Role", "role") or "Sub-agent"
            update.update({
                "title": role,
                "status": "in_progress"
                if step.get("status") in ("RUNNING", "PENDING", "STREAMING")
                else "completed",
                "_meta": {
                    "aa": {
                        "agentCall": {
                            "action": "invoke",
                            "description": role,
                            "agentType": _first_arg(raw, "TypeName", "typeName", "Type"),
                            "prompt": _first_arg(raw, "Prompt", "prompt"),
                            "parentItemId": f"step-{step_index}",
                        }
                    }
                },
            })
            updates.append(update)
            continue
        # Clients render the target from `toolName` + `input`; the desktop names
        # its arguments in CamelCase (`CommandLine`, `Path`), so map them here
        # instead of leaving every call as a bare tool name.
        command = _first_arg(raw, "CommandLine", "command", "Command")
        path = _first_arg(raw, "Path", "path", "AbsolutePath", "TargetFile", "file_path")
        if command:
            update["title"] = command
            update["kind"] = "execute"
            update["rawInput"] = {**raw, "command": command}
        elif path:
            update["title"] = path
            update["rawInput"] = {**raw, "path": path}
        updates.append(update)
    return updates


def _local_revision(step: dict) -> str:
    payload = json.dumps(
        [step.get("step_index"), step.get("status"), step.get("content"),
         step.get("thinking"), step.get("tool_calls"), step.get("truncated_fields")],
        ensure_ascii=False, sort_keys=True,
    )
    return hashlib.sha1(payload.encode()).hexdigest()


def _delta(previous: str, current: str) -> str:
    """Append-only transcript fields: emit only the newly written suffix."""
    if not previous:
        return current
    return current[len(previous):] if current.startswith(previous) else ""


def _step_updates(session: Session, step: dict, *, history: bool) -> list[dict]:
    """Translate one transcript step into ACP timeline updates."""
    index = _step_index(step)
    kind = step.get("type")
    updates: list[dict] = []
    if kind == "USER_INPUT" and history:
        text = _user_request_text(step.get("content") or "")
        if text:
            updates.append({
                "sessionUpdate": "user_message_chunk",
                "messageId": f"user-{index}",
                "content": {"type": "text", "text": text},
            })
        return updates
    if kind == "PLANNER_RESPONSE":
        thinking = step.get("thinking")
        if isinstance(thinking, str) and thinking.strip():
            previous = session.emitted_thinking.get(index, "")
            text = thinking if history else _delta(previous, thinking)
            if text:
                session.emitted_thinking[index] = thinking
                updates.append({
                    "sessionUpdate": "agent_thought_chunk",
                    "messageId": f"thought-{index}",
                    "content": {"type": "text", "text": text},
                })
        content = step.get("content")
        if isinstance(content, str) and content.strip():
            previous = session.emitted_text.get(index, "")
            text = content if history else _delta(previous, content)
            if text:
                session.emitted_text[index] = content
                updates.append({
                    "sessionUpdate": "agent_message_chunk",
                    "messageId": f"step-{index}",
                    "content": {"type": "text", "text": text},
                })
        for update in _tool_updates(step):
            tool_id = update["toolCallId"]
            if tool_id in session.emitted_tools:
                continue
            session.emitted_tools.add(tool_id)
            session.pending_tools.append(tool_id)
            updates.append(update)
    elif kind == "GENERIC":
        # A GENERIC step after a PLANNER_RESPONSE carries the output of the
        # next outstanding tool call. Pairing them by order is how the desktop
        # transcript itself links tool execution to its result.
        content = step.get("content")
        if isinstance(content, str) and content.strip() and session.pending_tools:
            tool_id = session.pending_tools.pop(0)
            status = {"RUNNING": "running", "ERROR": "failed", "DONE": "completed"}.get(
                step.get("status"), "completed"
            )
            updates.append({
                "sessionUpdate": "tool_call_update",
                "toolCallId": tool_id,
                "status": status,
                "rawOutput": {"output": content},
            })
    return updates


def _cli_probe() -> int:
    """Handle --version / --check without entering the ACP stdio loop."""
    argv = sys.argv[1:]
    if "--version" in argv:
        print("aa-antigravity-adapter 0.3.0")
        return 0
    if "--check" in argv:
        bridge = Bridge()
        if not bridge.discover():
            print(
                "Antigravity desktop bridge not found. Open Antigravity and "
                "enable the Agents Anywhere Bridge plugin.",
                file=sys.stderr,
            )
            return 1
        try:
            info = bridge.call("/aa/ping", {}, timeout=8)
        except RuntimeError as exc:
            print(f"bridge unreachable: {exc}", file=sys.stderr)
            return 1
        if not info.get("ok"):
            print("bridge did not confirm readiness", file=sys.stderr)
            return 1
        print(f"antigravity-desktop bridge ready (LS {info.get('lsVersion')})")
        return 0
    return -1


def main() -> None:
    probe = _cli_probe()
    if probe >= 0:
        raise SystemExit(probe)
    bridge = Bridge()
    sessions: dict[str, Session] = {}
    out = sys.stdout

    def send(msg: dict) -> None:
        out.write(json.dumps(msg, ensure_ascii=False) + "\n")
        out.flush()

    def notify_update(session: Session, update: dict) -> None:
        send({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {"sessionId": session.session_id, "update": update},
        })

    def drain_steps(session: Session) -> bool:
        """Emit changed transcript steps; True when the turn looks finished."""
        if not session.conversation_id:
            return False
        # Re-read the previous step too: it may have changed from RUNNING to
        # DONE since the last poll, and its final text/tool output matters.
        result = bridge.call(
            "/aa/steps",
            {"conversationId": session.conversation_id,
             "after": max(-1, session.last_step - 1), "limit": 500},
        )
        steps = result.get("steps", [])
        finished = False
        for step in steps:
            index = _step_index(step)
            revision = step.get("_aa_revision") or _local_revision(step)
            if session.seen_revisions.get(index) == revision:
                continue
            session.seen_revisions[index] = revision
            for update in _step_updates(session, step, history=False):
                notify_update(session, update)
            if index > session.last_step:
                session.last_step = index
            if (step.get("type") == "PLANNER_RESPONSE"
                    and step.get("status") == "DONE"
                    and not step.get("tool_calls")
                    and isinstance(step.get("content"), str)
                    and step["content"].strip()):
                finished = True
        return finished

    def handle_initialize(req_id, params: dict) -> None:
        send({
            "jsonrpc": "2.0", "id": req_id,
            "result": {
                "protocolVersion": PROTOCOL_VERSION,
                "agentCapabilities": {
                    "loadSession": True,
                    "promptCapabilities": {},
                    "sessionCapabilities": {"list": {}},
                },
                "agentInfo": {
                    "name": "antigravity-desktop-bridge",
                    "title": "Antigravity Desktop (Agents Anywhere)",
                    "version": "0.3.0",
                },
                "authMethods": [],
            },
        })

    def handle_new_session(req_id, params: dict) -> None:
        session_id = f"aa-ag-{uuid.uuid4().hex[:12]}"
        session = Session(session_id, params.get("cwd") or os.getcwd())
        sessions[session_id] = session
        send({"jsonrpc": "2.0", "id": req_id,
              "result": {"sessionId": session_id,
                         "configOptions": _model_config(session, bridge)}})

    def handle_list_sessions(req_id, params: dict) -> None:
        """Native inventory: existing desktop conversations, read-only first.

        A conversation's workspace comes from the desktop's own summary row.
        Reporting the adapter process cwd instead would invent a project for
        every conversation (and once leaked the Connector's private state
        directory into the project list), so an unknown workspace stays null.
        """
        try:
            result = bridge.call("/aa/conversations", {})
            items = []
            for conv in result.get("conversations", []):
                cid = conv.get("conversationId")
                if not cid:
                    continue
                parent = conv.get("parentConversationId")
                agent_name = conv.get("agentName")
                is_subagent = bool(parent) or int(conv.get("nestingDepth") or 0) > 0
                workspace = conv.get("workspace")
                title = str(conv.get("title") or "")[:80] or None
                if is_subagent and not title:
                    title = f"子代理 · {agent_name}" if agent_name else "子代理"
                meta: dict = {"aa": {"cooperative": True}}
                if is_subagent:
                    # A sub-agent conversation remains a native row, but it is
                    # not a top-level chat: reporting it archived lets the
                    # server move rows imported by older bridges out of the
                    # active conversation list.
                    meta["aa"]["sourceState"] = {
                        "availability": "archived",
                        "reason": "subagent",
                    }
                    if isinstance(parent, str) and parent:
                        meta["aa"]["parentSessionId"] = parent
                items.append({
                    "sessionId": str(cid),
                    "cwd": str(workspace) if isinstance(workspace, str) and workspace.strip() else None,
                    "title": title,
                    "updatedAt": None,
                    # Cooperative means aa/observe can report the real status;
                    # without it the Connector pins every native session to
                    # "blocked" and clients never show it as working.
                    "_meta": meta,
                })
            send({"jsonrpc": "2.0", "id": req_id,
                  "result": {"sessions": items}})
        except RuntimeError as exc:
            send({"jsonrpc": "2.0", "id": req_id,
                  "error": {"code": -32000, "message": str(exc)}})

    def handle_load_session(req_id, params: dict) -> None:
        """Attach to an existing desktop conversation and replay its history."""
        conv = params.get("sessionId")
        if not isinstance(conv, str) or not conv:
            send({"jsonrpc": "2.0", "id": req_id,
                  "error": {"code": -32602, "message": "sessionId required"}})
            return
        session_id = f"aa-ag-{uuid.uuid4().hex[:12]}"
        session = Session(session_id, params.get("cwd") or os.getcwd(), conversation_id=conv)
        sessions[session_id] = session
        # ACP session/load keeps the caller's sessionId; map it too so a
        # follow-up prompt can address the conversation directly.
        sessions[conv] = session
        try:
            model = None
            try:
                metadata = bridge.call("/aa/metadata", {"conversationId": conv})
                model = _model_from_metadata(metadata)
            except RuntimeError:
                # Older sidecars may not expose metadata; history still loads.
                pass
            if model:
                session.model = model
            result = bridge.call("/aa/steps",
                                 {"conversationId": conv, "after": -1, "limit": 5000})
            for step in result.get("steps", []):
                index = _step_index(step)
                if index > session.last_step:
                    session.last_step = index
                for update in _step_updates(session, step, history=True):
                    notify_update(session, update)
            response: dict = {}
            if model:
                response["configOptions"] = _model_config(session, bridge)
            send({"jsonrpc": "2.0", "id": req_id, "result": response})
        except RuntimeError as exc:
            send({"jsonrpc": "2.0", "id": req_id,
                  "error": {"code": -32000, "message": str(exc)}})

    def handle_set_config_option(req_id, params: dict) -> None:
        session = sessions.get(str(params.get("sessionId") or ""))
        if session is None:
            send({"jsonrpc": "2.0", "id": req_id,
                  "error": {"code": -32602, "message": "unknown session"}})
            return
        config_id = params.get("configId") or params.get("id")
        value = params.get("value")
        rows, _default = _model_rows(bridge)
        if config_id != "model" or value not in {row["id"] for row in rows}:
            send({"jsonrpc": "2.0", "id": req_id,
                  "error": {"code": -32602, "message": "unsupported configuration option"}})
            return
        if session.conversation_id is not None:
            send({"jsonrpc": "2.0", "id": req_id,
                  "error": {"code": -32000,
                            "message": "模型只能在新建会话时选择；当前桌面会话已经创建。"}})
            return
        session.model = str(value)
        send({"jsonrpc": "2.0", "id": req_id,
              "result": {"configOptions": _model_config(session, bridge)}})

    def handle_ext_method(req_id, method: str, params: dict) -> None:
        """AA native-inventory extensions (aa/read_history, aa/observe)."""
        if method == "aa/read_history":
            conv = params.get("sessionId")
            updates: list[dict] = []
            try:
                result = bridge.call("/aa/steps",
                                     {"conversationId": str(conv), "after": -1, "limit": 5000})
                history = Session("history", str(conv), conversation_id=str(conv))
                for step in result.get("steps", []):
                    updates.extend(_step_updates(history, step, history=True))
                send({"jsonrpc": "2.0", "id": req_id, "result": {"updates": updates}})
            except RuntimeError as exc:
                send({"jsonrpc": "2.0", "id": req_id,
                      "error": {"code": -32000, "message": str(exc)}})
        elif method == "aa/observe":
            # The desktop marks the step it is still working on as RUNNING, so
            # the tail of the transcript is the only running signal available;
            # reporting a constant "idle" made every native session look done.
            conv = str(params.get("sessionId") or "")
            status = "idle"
            try:
                result = bridge.call("/aa/steps", {"conversationId": conv, "after": -1})
                steps = result.get("steps") or []
                if any(step.get("status") == "RUNNING" for step in steps[-3:]):
                    status = "running"
            except RuntimeError:
                status = "idle"
            send({"jsonrpc": "2.0", "id": req_id, "result": {"status": status}})
        else:
            send({"jsonrpc": "2.0", "id": req_id,
                  "error": {"code": -32601, "message": f"unknown extension: {method}"}})

    def handle_prompt(req_id, params: dict) -> None:
        session = sessions.get(params.get("sessionId", ""))
        if session is None:
            send({"jsonrpc": "2.0", "id": req_id,
                  "error": {"code": -32602, "message": "unknown session"}})
            return
        parts = []
        for block in params.get("prompt") or []:
            if isinstance(block, dict) and block.get("type") == "text":
                parts.append(block.get("text") or "")
        message = "\n".join(p for p in parts if p).strip()
        if not message:
            send({"jsonrpc": "2.0", "id": req_id,
                  "result": {"stopReason": "end_turn"}})
            return
        session.pending_tools.clear()
        try:
            if session.conversation_id is None:
                result = bridge.call(
                    "/aa/new-conversation",
                    {"message": message, "workspace": session.cwd,
                     "model": session.model or DEFAULT_MODEL},
                    timeout=120,
                )
                resp = result.get("response") or {}
                conv = (
                    result.get("conversationId")
                    or result.get("conversation_id")
                    or resp.get("conversationId")
                    or (resp.get("newConversation") or {}).get("conversationId")
                )
                if not conv:
                    raise RuntimeError(f"no conversation id in response: {result}")
                session.conversation_id = str(conv)
                _log(f"conversation created: {session.conversation_id} (model {session.model})")
            else:
                bridge.call(
                    "/aa/send-message",
                    {"conversationId": session.conversation_id, "message": message},
                    timeout=120,
                )
            deadline = time.monotonic() + PROMPT_TIMEOUT_SECONDS
            while time.monotonic() < deadline:
                time.sleep(POLL_SECONDS)
                if drain_steps(session):
                    break
            send({"jsonrpc": "2.0", "id": req_id, "result": {"stopReason": "end_turn"}})
        except RuntimeError as exc:
            notify_update(session, {
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text", "text": f"\n\n[Bridge error] {exc}\n"},
            })
            send({"jsonrpc": "2.0", "id": req_id,
                  "error": {"code": -32000, "message": str(exc)}})

    def handle_cancel(params: dict) -> None:
        # agentapi has no interrupt; report honestly and stop polling by
        # marking the session idle (the desktop turn keeps running there).
        session = sessions.get(params.get("sessionId", ""))
        if session is not None:
            notify_update(session, {
                "sessionUpdate": "agent_message_chunk",
                "content": {"type": "text",
                            "text": "\n\n[Bridge] 桌面版暂不支持远程中断；任务仍在 Antigravity 中继续。\n"},
            })

    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        try:
            msg = json.loads(line)
        except ValueError:
            continue
        method = msg.get("method")
        req_id = msg.get("id")
        params = msg.get("params") or {}
        if method == "initialize":
            handle_initialize(req_id, params)
        elif method == "session/new":
            handle_new_session(req_id, params)
        elif method == "session/list":
            handle_list_sessions(req_id, params)
        elif method == "session/load":
            handle_load_session(req_id, params)
        elif method == "session/set_config_option":
            handle_set_config_option(req_id, params)
        elif method == "session/prompt":
            handle_prompt(req_id, params)
        elif method == "session/cancel":
            handle_cancel(params)
        elif method in ("initialized", "notifications/initialized"):
            pass
        elif isinstance(method, str) and method.startswith(("_aa/", "aa/")):
            handle_ext_method(req_id, method.removeprefix("_"), params)
        elif req_id is not None:
            send({"jsonrpc": "2.0", "id": req_id,
                  "error": {"code": -32601, "message": f"method not found: {method}"}})


if __name__ == "__main__":
    main()
