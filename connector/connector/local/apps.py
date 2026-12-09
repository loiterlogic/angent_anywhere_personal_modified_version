"""Desktop application discovery and launch on the work device.

Backs the ``apps.list`` / ``apps.launch`` connector RPC methods (see
``docs/api/device-apps.md``). Linux reads ``.desktop`` entries; launching
detaches the app from the Connector process group and injects the graphical
session environment when the Connector itself runs headless (systemd service).
"""

from __future__ import annotations

import asyncio
import os
import re
import shlex
import shutil
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from connector.logging import logger

_FIELD_CODE_RE = re.compile(r"%[fFuUdDnNickvm]")
_TRY_EXEC_PREFIX = "tryexec="


class AppLaunchError(RuntimeError):
    """Raised with a stable ``code`` attribute for the backend to surface."""

    def __init__(self, code: str, message: str) -> None:
        super().__init__(message)
        self.code = code


@dataclass(slots=True)
class DesktopApp:
    app_id: str
    name: str
    exec_line: str
    icon: str | None
    try_exec: str | None

    def view(self, running: bool) -> dict[str, Any]:
        return {
            "appId": self.app_id,
            "name": self.name,
            "icon": self.icon,
            "running": running,
        }


def _application_dirs() -> list[Path]:
    dirs: list[Path] = []
    data_home = Path(
        os.environ.get("XDG_DATA_HOME") or (Path.home() / ".local" / "share")
    )
    dirs.append(data_home / "applications")
    data_dirs = os.environ.get("XDG_DATA_DIRS") or "/usr/local/share:/usr/share"
    for raw in data_dirs.split(":"):
        if raw:
            dirs.append(Path(raw) / "applications")
    return dirs


def _parse_desktop_file(path: Path) -> DesktopApp | None:
    try:
        text = path.read_text(encoding="utf-8", errors="replace")
    except OSError:
        return None
    in_entry = False
    fields: dict[str, str] = {}
    for line in text.splitlines():
        line = line.strip()
        if line.startswith("["):
            in_entry = line == "[Desktop Entry]"
            continue
        if not in_entry or "=" not in line or line.startswith("#"):
            continue
        key, _, value = line.partition("=")
        key = key.strip()
        # Prefer the unlocalized key; ignore localized variants (Name[zh_CN]).
        if "[" not in key and key not in fields:
            fields[key] = value.strip()
    if fields.get("Type", "Application") != "Application":
        return None
    if fields.get("NoDisplay", "").lower() == "true":
        return None
    if fields.get("Hidden", "").lower() == "true":
        return None
    exec_line = fields.get("Exec")
    if not exec_line:
        return None
    return DesktopApp(
        app_id=path.stem,
        name=fields.get("Name") or path.stem,
        exec_line=exec_line,
        icon=fields.get("Icon") or None,
        try_exec=fields.get("TryExec") or None,
    )


def discover_apps() -> list[DesktopApp]:
    """Return launchable desktop entries, user dirs shadowing system ones."""

    if sys.platform != "linux":
        return []
    seen: dict[str, DesktopApp] = {}
    for directory in _application_dirs():
        if not directory.is_dir():
            continue
        try:
            entries = sorted(directory.glob("*.desktop"))
        except OSError:
            continue
        for entry in entries:
            if entry.stem in seen:
                continue
            app = _parse_desktop_file(entry)
            if app is None:
                continue
            if (
                app.try_exec
                and shutil.which(app.try_exec) is None
                and not Path(app.try_exec).is_file()
            ):
                continue
            seen[app.app_id] = app
    return sorted(seen.values(), key=lambda app: app.name.lower())


def _exec_argv(exec_line: str) -> list[str]:
    cleaned = _FIELD_CODE_RE.sub("", exec_line)
    try:
        argv = shlex.split(cleaned)
    except ValueError as exc:
        raise AppLaunchError("invalid_exec", f"cannot parse Exec: {exc}") from exc
    return [part for part in argv if part]


_ENV_VALUE_FLAGS = {"-u", "--unset", "-C", "--chdir", "-S", "--split-string"}


def _app_executable(argv: list[str]) -> str | None:
    """The real executable behind wrapper prefixes like ``env -u VAR app``.

    Desktop entries frequently launch through ``env``; argv[0] alone would
    match every ``env`` process instead of the app itself.
    """

    index = 0
    while index < len(argv):
        part = argv[index]
        name = Path(part).name
        if name != "env":
            return part
        index += 1
        while index < len(argv):
            flag = argv[index]
            if flag in _ENV_VALUE_FLAGS:
                index += 2
                continue
            if flag.startswith("-"):
                index += 1
                continue
            if "=" in flag and not flag.startswith("/"):
                index += 1
                continue
            break
    return None


def _graphical_environ() -> dict[str, str]:
    """Environment for GUI apps when the Connector runs headless.

    A systemd user service does not inherit DISPLAY / WAYLAND_DISPLAY /
    DBUS_SESSION_BUS_ADDRESS. Import them from the systemd user manager (which
    the desktop session updates) so launched apps reach the running display.
    """

    env = dict(os.environ)
    # Never leak an embedder's library overrides into unrelated GUI apps.
    env.pop("LD_LIBRARY_PATH", None)
    env.pop("LD_PRELOAD", None)
    if env.get("DISPLAY") or env.get("WAYLAND_DISPLAY"):
        return env
    if sys.platform != "linux":
        return env
    try:
        import subprocess

        result = subprocess.run(
            [
                "systemctl",
                "--user",
                "show-environment",
            ],
            capture_output=True,
            text=True,
            timeout=5,
            check=False,
        )
        for line in result.stdout.splitlines():
            key, sep, value = line.partition("=")
            if sep and key in {
                "DISPLAY",
                "WAYLAND_DISPLAY",
                "XAUTHORITY",
                "DBUS_SESSION_BUS_ADDRESS",
                "XDG_RUNTIME_DIR",
            }:
                env[key] = value
    except (OSError, ValueError, TimeoutError) as exc:
        logger.debug("apps graphical environment probe failed error={}", exc)
    if not env.get("DISPLAY") and not env.get("WAYLAND_DISPLAY"):
        # Common fallback for a single-seat X session.
        if Path("/tmp/.X11-unix/X0").exists():
            env.setdefault("DISPLAY", ":0")
        elif Path("/tmp/.X11-unix/X1").exists():
            env.setdefault("DISPLAY", ":1")
    return env


async def _process_names() -> set[str]:
    names: set[str] = set()
    try:
        proc = await asyncio.create_subprocess_exec(
            "ps",
            "-u",
            str(os.getuid()),
            "-o",
            "comm=",
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.DEVNULL,
        )
        stdout, _ = await asyncio.wait_for(proc.communicate(), timeout=5)
        for line in stdout.decode(errors="replace").splitlines():
            name = line.strip()
            if name:
                names.add(name[:15])  # comm is truncated to 15 chars
    except (OSError, TimeoutError):
        pass
    return names


def _app_running(app: DesktopApp, process_names: set[str]) -> bool:
    try:
        argv = _exec_argv(app.exec_line)
    except AppLaunchError:
        return False
    executable = _app_executable(argv)
    if not executable:
        return False
    return Path(executable).name[:15] in process_names


class AppsBackend:
    """``apps.list`` / ``apps.launch`` implementation for LocalOps."""

    async def list_apps(self, params: dict[str, Any]) -> dict[str, Any]:
        apps = discover_apps()
        names = await _process_names()
        return {"apps": [app.view(_app_running(app, names)) for app in apps]}

    async def launch_app(self, params: dict[str, Any]) -> dict[str, Any]:
        app_id = params.get("appId")
        if not isinstance(app_id, str) or not app_id or "/" in app_id:
            raise AppLaunchError("invalid_app_id", "appId must be a desktop entry id")
        app = next(
            (item for item in discover_apps() if item.app_id == app_id), None
        )
        if app is None:
            raise AppLaunchError("app_not_found", f"app not found: {app_id}")
        env = _graphical_environ()
        if sys.platform == "linux" and not (
            env.get("DISPLAY") or env.get("WAYLAND_DISPLAY")
        ):
            raise AppLaunchError(
                "no_graphical_session",
                "no graphical session available on the device",
            )
        names = await _process_names()
        already = _app_running(app, names)
        argv = _exec_argv(app.exec_line)
        if not argv:
            raise AppLaunchError("invalid_exec", "empty Exec line")
        try:
            process = await asyncio.create_subprocess_exec(
                *argv,
                stdin=asyncio.subprocess.DEVNULL,
                stdout=asyncio.subprocess.DEVNULL,
                stderr=asyncio.subprocess.DEVNULL,
                start_new_session=True,
                env=env,
                cwd=str(Path.home()),
            )
        except FileNotFoundError as exc:
            raise AppLaunchError(
                "executable_not_found", f"executable not found: {argv[0]}"
            ) from exc
        except OSError as exc:
            raise AppLaunchError("launch_failed", str(exc)) from exc
        # Give the app a moment to fail fast (missing libs, bad flags) without
        # holding the RPC for its whole lifetime.
        try:
            await asyncio.wait_for(process.wait(), timeout=1.5)
        except TimeoutError:
            pass
        else:
            if process.returncode not in (0, None):
                raise AppLaunchError(
                    "launch_failed",
                    f"app exited immediately with code {process.returncode}",
                )
        logger.info(
            "device app launched app={} pid={} already_running={}",
            app_id,
            process.pid,
            already,
        )
        return {"appId": app_id, "launched": True, "alreadyRunning": already}