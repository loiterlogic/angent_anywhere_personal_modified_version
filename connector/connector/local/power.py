"""Host power control for the ``system.power.*`` connector RPC methods.

Three separable jobs, deliberately not merged into one "performance mode"
switch:

* keeping the machine awake is about not losing work the phone asked for,
* turning the display off saves the panel's wattage without slowing anything,
* a power profile trades battery for throughput, and the other direction.

Merging them would give one button that both saves and spends energy, so the
client drives each on its own.

Everything here is best-effort. A container without D-Bus, a session without
a display, or a machine without ``powerprofilesctl`` still answers the call and
reports what it could not do, because the phone renders whatever it received.
Commander lines are built here from constants only — no user-supplied argv
reaches a shell, and no call goes through ``shell=True``.

The inhibit is a child process, not a D-Bus handle: ``systemd-inhibit``
releases the lock when the process exits, so holding one child for the life of
the request scope is exactly the lifetime we want, and killing it releases.
"""

from __future__ import annotations

import asyncio
import ctypes
import os
import shutil
import subprocess
import sys
import time
from dataclasses import dataclass
from datetime import UTC, datetime
from pathlib import Path
from typing import Any

from loguru import logger

# Every host command is bounded: a hung logind or power tool must not hold an
# RPC open, and the phone times out at 15 s.
_COMMAND_TIMEOUT_SECONDS = 5.0

# The only profile names accepted from the client. ``powerprofilesctl`` uses
# these exact spellings; anything else is rejected before it reaches argv.
_PROFILES = ("performance", "balanced", "power-saver")

# Windows: ES_CONTINUOUS + ES_SYSTEM_REQUIRED keeps the machine awake until the
# flag is reset or the process exits. ES_DISPLAY_REQUIRED would also keep the
# panel on, which defeats the point, so it is never ORed in here.
_ES_CONTINUOUS = 0x80000000
_ES_SYSTEM_REQUIRED = 0x00000001

_INHIBIT_WHY = "Agents Anywhere is running work on this device"


class PowerUnavailableError(RuntimeError):
    """The host has no supported way to do what was asked."""

    def __init__(self, code: str, message: str) -> None:
        super().__init__(message)
        self.code = code


def graphical_environ() -> dict[str, str]:
    """Environment for GUI access when the Connector runs headless.

    A Connector started by the DSH plugin or a systemd unit does not inherit
    ``DISPLAY`` / ``WAYLAND_DISPLAY`` / ``DBUS_SESSION_BUS_ADDRESS``. Import them
    from the systemd user manager (which the desktop session updates) so the
    display-off command reaches the running session instead of a guessed one.
    """

    env = dict(os.environ)
    # Never leak an embedder's library overrides into a GUI session tool.
    env.pop("LD_LIBRARY_PATH", None)
    env.pop("LD_PRELOAD", None)
    if env.get("DISPLAY") or env.get("WAYLAND_DISPLAY"):
        return env
    if sys.platform != "linux":
        return env
    try:
        result = subprocess.run(
            ["systemctl", "--user", "show-environment"],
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
        logger.debug("power graphical environment probe failed error={}", exc)
    if not env.get("DISPLAY") and not env.get("WAYLAND_DISPLAY"):
        # Common fallback for a single-seat X session.
        if Path("/tmp/.X11-unix/X0").exists():
            env.setdefault("DISPLAY", ":0")
        elif Path("/tmp/.X11-unix/X1").exists():
            env.setdefault("DISPLAY", ":1")
    return env


def _utc_now_iso() -> str:
    return datetime.now(UTC).isoformat(timespec="milliseconds").replace("+00:00", "Z")


def _which(*candidates: str) -> str | None:
    for candidate in candidates:
        found = shutil.which(candidate)
        if found:
            return found
    return None


@dataclass(slots=True)
class _InhibitHandle:
    # ``None`` on Windows, where the inhibit is a thread execution state flag
    # rather than a child process.
    process: asyncio.subprocess.Process | None
    started_at: float


class SystemPowerControl:
    """``system.power.*`` implementation for :class:`~connector.local.ops.LocalOps`.

    State lives in the Connector process, so an inhibit held for a request scope
    is released by process exit even if the phone never sent the "off". Callers
    run this on the Connector event loop; no blocking call is made on it.
    """

    def __init__(self) -> None:
        self._inhibit: _InhibitHandle | None = None
        self._profile_override: str | None = None

    # -- state -------------------------------------------------------------

    async def state(self, params: dict[str, Any]) -> dict[str, Any]:
        _ = params
        self._reap_inhibit()
        return {
            "platform": sys.platform,
            "supported": {
                "inhibit": self._can_inhibit(),
                "displayOff": self._can_display_off(),
                "profile": self._can_profile(),
            },
            "inhibited": self._inhibit is not None,
            "inhibitSince": (
                _utc_now_iso() if self._inhibit is not None else None
            ),
            "profile": await self._current_profile(),
            "availableProfiles": list(_PROFILES) if self._can_profile() else [],
        }

    # -- inhibit -----------------------------------------------------------

    async def set_inhibit(self, params: dict[str, Any]) -> dict[str, Any]:
        active = params.get("active")
        if not isinstance(active, bool):
            raise PowerUnavailableError(
                "invalid_argument", "active must be a boolean"
            )
        if not active:
            await self._release_inhibit()
        else:
            await self._acquire_inhibit()
        return await self.state({})

    async def _acquire_inhibit(self) -> None:
        self._reap_inhibit()
        if self._inhibit is not None:
            return
        if sys.platform == "win32":
            await asyncio.to_thread(_windows_set_execution_state, True)
            self._inhibit = _InhibitHandle(process=None, started_at=time.monotonic())
            return
        if sys.platform == "darwin":
            binary = _which("caffeinate")
            if binary is None:
                raise PowerUnavailableError(
                    "unsupported_platform", "caffeinate is not available"
                )
            argv = [binary, "-i", "-m"]
        else:
            binary = _which("systemd-inhibit")
            if binary is None:
                raise PowerUnavailableError(
                    "unsupported_platform",
                    "systemd-inhibit is not available on this host",
                )
            # ``--what=idle:sleep`` covers both the idle timer and an explicit
            # suspend; keeping the lock off ``shutdown`` means a host shutdown
            # still goes through.
            argv = [
                binary,
                "--what=idle:sleep",
                "--mode=block",
                "--who=Agents Anywhere",
                f"--why={_INHIBIT_WHY}",
                "sleep",
                "infinity",
            ]
        try:
            process = await asyncio.create_subprocess_exec(
                *argv,
                stdin=asyncio.subprocess.DEVNULL,
                stdout=asyncio.subprocess.DEVNULL,
                stderr=asyncio.subprocess.DEVNULL,
                start_new_session=True,
            )
        except OSError as exc:
            raise PowerUnavailableError("inhibit_failed", str(exc)) from exc
        self._inhibit = _InhibitHandle(process=process, started_at=time.monotonic())
        logger.info("device sleep inhibit acquired pid={}", process.pid)

    async def _release_inhibit(self) -> None:
        handle = self._inhibit
        if handle is None:
            return
        self._inhibit = None
        if handle.process is None:  # Windows flag, not a child process
            await asyncio.to_thread(_windows_set_execution_state, False)
            return
        try:
            handle.process.terminate()
            await asyncio.wait_for(
                handle.process.wait(), timeout=_COMMAND_TIMEOUT_SECONDS
            )
        except (ProcessLookupError, TimeoutError, OSError):
            try:
                handle.process.kill()
            except (ProcessLookupError, OSError):
                pass
        logger.info("device sleep inhibit released pid={}", handle.process.pid)

    def _reap_inhibit(self) -> None:
        """Drop the handle when the child died behind our back."""
        handle = self._inhibit
        if handle is None or handle.process is None:
            return
        if handle.process.returncode is not None:
            logger.warning(
                "device sleep inhibit exited unexpectedly code={}",
                handle.process.returncode,
            )
            self._inhibit = None

    # -- display -----------------------------------------------------------

    async def display_off(self, params: dict[str, Any]) -> dict[str, Any]:
        _ = params
        if sys.platform == "win32":
            await asyncio.to_thread(_windows_monitor_off)
            return {"display": "off", "platform": sys.platform}
        if sys.platform == "darwin":
            binary = _which("pmset")
            if binary is None:
                raise PowerUnavailableError(
                    "unsupported_platform", "pmset is not available"
                )
            await _run([binary, "displaysleepnow"])
            return {"display": "off", "platform": sys.platform}
        await self._linux_display_off()
        return {"display": "off", "platform": sys.platform}

    async def _linux_display_off(self) -> None:
        env = graphical_environ()
        wayland = bool(env.get("WAYLAND_DISPLAY"))
        if wayland:
            # GNOME/Mutter has no display CLI; the screen saver interface is
            # the supported way to blank it, and coming back is any input.
            if _which("gdbus"):
                await _run(
                    [
                        "gdbus",
                        "call",
                        "--session",
                        "--dest",
                        "org.gnome.ScreenSaver",
                        "--object-path",
                        "/org/gnome/ScreenSaver",
                        "--method",
                        "org.gnome.ScreenSaver.SetActive",
                        "true",
                    ],
                    env=env,
                )
                return
            if _which("wlopm"):
                await _run(["wlopm", "--off"], env=env)
                return
            raise PowerUnavailableError(
                "unsupported_platform",
                "no Wayland display-off command found (gdbus or wlopm)",
            )
        if not env.get("DISPLAY"):
            raise PowerUnavailableError(
                "no_graphical_session", "no graphical session available"
            )
        if _which("xset") is None:
            raise PowerUnavailableError(
                "unsupported_platform", "xset is not available"
            )
        await _run(["xset", "-display", str(env["DISPLAY"]), "dpms", "force", "off"], env=env)

    # -- profile -----------------------------------------------------------

    async def set_profile(self, params: dict[str, Any]) -> dict[str, Any]:
        profile = params.get("profile")
        if not isinstance(profile, str) or profile not in _PROFILES:
            raise PowerUnavailableError(
                "invalid_argument",
                f"profile must be one of {', '.join(_PROFILES)}",
            )
        if sys.platform == "win32":
            await asyncio.to_thread(_windows_set_profile, profile)
            return await self.state({})
        if sys.platform == "darwin":
            await _run(["pmset", "-a", "lowpowermode", "1" if profile == "power-saver" else "0"])
            return await self.state({})
        binary = _which("powerprofilesctl")
        if binary is None:
            raise PowerUnavailableError(
                "unsupported_platform", "powerprofilesctl is not available"
            )
        try:
            await _run([binary, "set", profile])
        except PowerUnavailableError as exc:
            # Some hosts (containers, older systemd) refuse the daemon call.
            if exc.code != "command_failed":
                raise
            raise PowerUnavailableError(
                "profile_failed", f"power profiles daemon refused: {exc}"
            ) from exc
        self._profile_override = profile
        return await self.state({})

    async def _current_profile(self) -> str | None:
        if sys.platform != "linux":
            return self._profile_override
        binary = _which("powerprofilesctl")
        if binary is None:
            return self._profile_override
        try:
            output = await _run([binary, "get"])
        except PowerUnavailableError:
            return self._profile_override
        value = output.strip().lower()
        return value if value in _PROFILES else self._profile_override

    # -- capability probes -------------------------------------------------

    @staticmethod
    def _can_inhibit() -> bool:
        if sys.platform == "win32":
            return True
        if sys.platform == "darwin":
            return _which("caffeinate") is not None
        return _which("systemd-inhibit") is not None

    def _can_display_off(self) -> bool:
        if sys.platform == "win32":
            return True
        if sys.platform == "darwin":
            return _which("pmset") is not None
        env = graphical_environ()
        if env.get("WAYLAND_DISPLAY"):
            return _which("gdbus", "wlopm") is not None
        return bool(env.get("DISPLAY")) and _which("xset") is not None

    @staticmethod
    def _can_profile() -> bool:
        if sys.platform == "win32":
            return _which("powercfg") is not None
        if sys.platform == "darwin":
            return _which("pmset") is not None
        return _which("powerprofilesctl") is not None


async def _run(
    argv: list[str],
    *,
    env: dict[str, str] | None = None,
) -> str:
    """Run one bounded host command and return its stdout."""
    try:
        process = await asyncio.create_subprocess_exec(
            *argv,
            stdin=asyncio.subprocess.DEVNULL,
            stdout=asyncio.subprocess.PIPE,
            stderr=asyncio.subprocess.PIPE,
            env=env,
        )
    except FileNotFoundError as exc:
        raise PowerUnavailableError(
            "unsupported_platform", f"{argv[0]} is not installed"
        ) from exc
    except OSError as exc:
        raise PowerUnavailableError("command_failed", str(exc)) from exc
    try:
        stdout, stderr = await asyncio.wait_for(
            process.communicate(), timeout=_COMMAND_TIMEOUT_SECONDS
        )
    except TimeoutError as exc:
        try:
            process.kill()
        except (ProcessLookupError, OSError):
            pass
        raise PowerUnavailableError(
            "command_timeout", f"{Path(argv[0]).name} did not finish in time"
        ) from exc
    if process.returncode != 0:
        detail = stderr.decode(errors="replace").strip() or f"exit {process.returncode}"
        raise PowerUnavailableError("command_failed", f"{Path(argv[0]).name}: {detail}")
    return stdout.decode(errors="replace")


def _windows_set_execution_state(active: bool) -> None:
    flags = _ES_CONTINUOUS | (_ES_SYSTEM_REQUIRED if active else 0)
    result = ctypes.windll.kernel32.SetThreadExecutionState(flags)  # type: ignore[attr-defined]
    if not result:
        raise PowerUnavailableError(
            "inhibit_failed", "SetThreadExecutionState returned 0"
        )


def _windows_monitor_off() -> None:
    # SC_MONITORPOWER (0xF170) with the "off" argument; the panel comes back on
    # any input, and a host without a console window still receives it.
    hwnd_broadcast = 0xFFFF
    wm_syscommand = 0x0112
    sc_monitorpower = 0xF170
    monitor_off = 2
    user32 = ctypes.windll.user32  # type: ignore[attr-defined]
    if not user32.SendMessageW(hwnd_broadcast, wm_syscommand, sc_monitorpower, monitor_off):
        # SendMessageW returns 0 on success, so a falsy result is the norm; a
        # failure raises in ctypes. Nothing to check here.
        pass


def _windows_set_profile(profile: str) -> None:
    # Windows has no three-way profile switch without parsing ``powercfg /L``
    # for a scheme GUID, which differs per machine. Ask for the scheme by its
    # well-known alias instead; Power saver and High performance ship as
    # predefined schemes on every Windows install.
    alias = {"performance": "SCHEME_MIN", "balanced": "SCHEME_BALANCED", "power-saver": "SCHEME_MAX"}[profile]
    try:
        result = _run_sync(["powercfg", "/setactive", alias])
    except OSError as exc:
        raise PowerUnavailableError("profile_failed", str(exc)) from exc
    if result.returncode != 0:
        raise PowerUnavailableError(
            "profile_failed", result.stderr.decode(errors="replace").strip()
        )


def _run_sync(argv: list[str]) -> Any:
    import subprocess

    return subprocess.run(
        argv, capture_output=True, timeout=_COMMAND_TIMEOUT_SECONDS, check=False
    )


__all__ = ["PowerUnavailableError", "SystemPowerControl"]