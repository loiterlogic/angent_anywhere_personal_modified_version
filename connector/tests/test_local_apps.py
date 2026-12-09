"""Tests for the device apps backend (apps.list / apps.launch)."""

from __future__ import annotations

import asyncio
from pathlib import Path

import pytest

from connector.local.apps import (
    AppLaunchError,
    AppsBackend,
    DesktopApp,
    _app_executable,
    _app_running,
    _exec_argv,
    _parse_desktop_file,
    discover_apps,
)


def _write_entry(dir_path: Path, name: str, body: str) -> Path:
    path = dir_path / name
    path.write_text(body, encoding="utf-8")
    return path


def test_exec_argv_strips_field_codes() -> None:
    assert _exec_argv("/usr/bin/app --flag %F %u") == ["/usr/bin/app", "--flag"]


def test_app_executable_unwraps_env() -> None:
    assert (
        _app_executable(_exec_argv("env -u ELECTRON_RUN_AS_NODE /opt/antigravity/antigravity %F"))
        == "/opt/antigravity/antigravity"
    )
    assert _app_executable(_exec_argv("env FOO=bar BAZ=1 /usr/bin/app")) == "/usr/bin/app"
    assert _app_executable(_exec_argv("env -u A -u B VAR=x app")) == "app"
    assert _app_executable(_exec_argv("/usr/bin/plain --flag")) == "/usr/bin/plain"
    assert _app_executable(_exec_argv("env -u A")) is None


def test_app_running_matches_real_executable_not_env() -> None:
    app = DesktopApp(
        app_id="antigravity",
        name="Antigravity",
        exec_line="env -u ELECTRON_RUN_AS_NODE /opt/antigravity/antigravity %F",
        icon=None,
        try_exec=None,
    )
    assert _app_running(app, {"antigravity"})
    assert not _app_running(app, {"env"})


def test_parse_desktop_file_filters(tmp_path: Path) -> None:
    good = _write_entry(
        tmp_path,
        "good.desktop",
        "[Desktop Entry]\nType=Application\nName=Good App\nExec=/usr/bin/good %F\nIcon=good\n",
    )
    _write_entry(
        tmp_path,
        "nodisplay.desktop",
        "[Desktop Entry]\nType=Application\nName=Hidden\nExec=/usr/bin/h\nNoDisplay=true\n",
    )
    _write_entry(
        tmp_path,
        "noexec.desktop",
        "[Desktop Entry]\nType=Application\nName=NoExec\n",
    )
    _write_entry(
        tmp_path,
        "link.desktop",
        "[Desktop Entry]\nType=Link\nName=Link\nURL=https://example.com\n",
    )
    app = _parse_desktop_file(good)
    assert app is not None and app.app_id == "good" and app.name == "Good App"
    assert _parse_desktop_file(tmp_path / "nodisplay.desktop") is None
    assert _parse_desktop_file(tmp_path / "noexec.desktop") is None
    assert _parse_desktop_file(tmp_path / "link.desktop") is None


def test_parse_desktop_file_prefers_unlocalized_name(tmp_path: Path) -> None:
    path = _write_entry(
        tmp_path,
        "loc.desktop",
        "[Desktop Entry]\nName=English Name\nName[zh_CN]=中文名\nExec=/usr/bin/x\n",
    )
    app = _parse_desktop_file(path)
    assert app is not None and app.name == "English Name"


def test_discover_apps_user_shadows_system(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    user = tmp_path / "user" / "applications"
    system = tmp_path / "system" / "applications"
    user.mkdir(parents=True)
    system.mkdir(parents=True)
    _write_entry(user, "dup.desktop", "[Desktop Entry]\nName=User Version\nExec=/usr/bin/u\n")
    _write_entry(system, "dup.desktop", "[Desktop Entry]\nName=System Version\nExec=/usr/bin/s\n")
    _write_entry(system, "only.desktop", "[Desktop Entry]\nName=Only System\nExec=/usr/bin/o\n")
    monkeypatch.setenv("XDG_DATA_HOME", str(tmp_path / "user"))
    monkeypatch.setenv("XDG_DATA_DIRS", str(tmp_path / "system"))
    monkeypatch.setattr("connector.local.apps.sys.platform", "linux")
    apps = {app.app_id: app for app in discover_apps()}
    assert apps["dup"].name == "User Version"
    assert apps["only"].name == "Only System"


def test_launch_rejects_bad_app_id() -> None:
    backend = AppsBackend()

    async def run() -> None:
        for bad in ("", "../etc/passwd", "a/b", None):
            with pytest.raises(AppLaunchError) as excinfo:
                await backend.launch_app({"appId": bad})
            assert excinfo.value.code == "invalid_app_id"

    asyncio.run(run())


def test_launch_unknown_app(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr("connector.local.apps.discover_apps", list)
    backend = AppsBackend()

    async def run() -> None:
        with pytest.raises(AppLaunchError) as excinfo:
            await backend.launch_app({"appId": "missing"})
        assert excinfo.value.code == "app_not_found"

    asyncio.run(run())


def test_launch_without_graphical_session(monkeypatch: pytest.MonkeyPatch) -> None:
    app = DesktopApp("x", "X", "/usr/bin/x", None, None)
    monkeypatch.setattr("connector.local.apps.discover_apps", lambda: [app])
    monkeypatch.setattr("connector.local.apps.sys.platform", "linux")
    monkeypatch.setattr(
        "connector.local.apps._graphical_environ", lambda: {"PATH": "/usr/bin"}
    )
    backend = AppsBackend()

    async def run() -> None:
        with pytest.raises(AppLaunchError) as excinfo:
            await backend.launch_app({"appId": "x"})
        assert excinfo.value.code == "no_graphical_session"

    asyncio.run(run())


def test_launch_spawns_detached_and_reports_already_running(
    monkeypatch: pytest.MonkeyPatch,
) -> None:
    app = DesktopApp("x", "X", "env -u FOO /usr/bin/x %F", None, None)
    monkeypatch.setattr("connector.local.apps.discover_apps", lambda: [app])
    monkeypatch.setattr("connector.local.apps.sys.platform", "linux")
    monkeypatch.setattr(
        "connector.local.apps._graphical_environ",
        lambda: {"DISPLAY": ":0", "PATH": "/usr/bin"},
    )

    async def fake_names() -> set[str]:
        return {"x"}

    monkeypatch.setattr("connector.local.apps._process_names", fake_names)
    spawned: dict[str, object] = {}

    class FakeProcess:
        pid = 4242
        returncode = None

        async def wait(self) -> int:
            await asyncio.sleep(3600)
            return 0

    async def fake_exec(*argv: str, **kwargs: object) -> FakeProcess:
        spawned["argv"] = argv
        spawned["kwargs"] = kwargs
        return FakeProcess()

    monkeypatch.setattr(
        "connector.local.apps.asyncio.create_subprocess_exec", fake_exec
    )
    backend = AppsBackend()

    async def run() -> None:
        result = await backend.launch_app({"appId": "x"})
        assert result == {"appId": "x", "launched": True, "alreadyRunning": True}
        assert spawned["argv"] == ("env", "-u", "FOO", "/usr/bin/x")
        kwargs = spawned["kwargs"]
        assert kwargs["start_new_session"] is True  # type: ignore[index]
        assert kwargs["env"]["DISPLAY"] == ":0"  # type: ignore[index]

    asyncio.run(run())